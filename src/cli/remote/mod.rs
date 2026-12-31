//! One authenticated OpenSSH session per invocation. No HTTP route, saved
//! credentials, persistent worker or automatic retry of a test command.
pub(super) mod snapshot;
#[cfg(test)]
mod tests;
mod wire;

use anyhow::{Context, Result, ensure};
use snapshot::Snapshot;
use std::{
    io::{self, Read, Seek, Write},
    path::PathBuf,
    process::{Command, Stdio},
};
use wire::{Hello, Request};

#[derive(clap::Subcommand)]
pub enum Remote {
    /// Verify SSH, the remote ash-cloud helper and Git without sending source.
    Check { host: String },
    /// Run a command at the root of a disposable copy of the current Git tree.
    #[command(
        after_help = "Example: ash-cloud remote test win --os windows -- cargo test --locked"
    )]
    Test {
        /// SSH config alias or [user@]hostname.
        host: String,
        /// Directory inside the local Git repository to send.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Require this target OS before uploading (e.g. windows, linux, macos).
        #[arg(long)]
        os: Option<String>,
        /// Also send untracked files that Git does not ignore.
        #[arg(long)]
        include_untracked: bool,
        /// Prepare and describe the snapshot locally without opening SSH.
        #[arg(long)]
        dry_run: bool,
        /// Executable and arguments. Use -- before the executable.
        #[arg(last = true, required = true, num_args = 1..)]
        command: Vec<String>,
    },
    // Fixed SSH entry point. Never interpolate the source path or command
    // into a shell string on either machine.
    #[command(hide = true)]
    ReceiveV1,
}

fn validate_host(host: &str) -> Result<()> {
    let valid = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let (user, name) = host
        .split_once('@')
        .map_or((None, host), |(u, h)| (Some(u), h));
    ensure!(
        valid(name) && user.is_none_or(valid),
        "Use an SSH host alias or [user@]hostname. Set ports and other options in SSH config."
    );
    Ok(())
}

pub fn login(host: &str) -> Result<i32> {
    validate_host(host)?;
    let status = Command::new("ssh")
        .args(["-a", "--", host])
        .status()
        .context("Could not start the system SSH client")?;
    Ok(status.code().unwrap_or(1))
}

impl Remote {
    pub fn run(self) -> Result<i32> {
        match self {
            Self::ReceiveV1 => {
                receive(io::stdin().lock(), io::stdout().lock())?;
                Ok(0)
            }
            Self::Check { host } => {
                validate_host(&host)?;
                connect(&host, None, None)
            }
            Self::Test {
                host,
                repo,
                os,
                include_untracked,
                dry_run,
                command,
            } => {
                validate_host(&host)?;
                let snapshot = Snapshot::prepare(&repo, include_untracked, dry_run)?;
                if dry_run {
                    eprintln!("Dry run: no connection made to {host}");
                    return Ok(0);
                }
                connect(&host, os.as_deref(), Some((snapshot, command)))
            }
        }
    }
}

fn connect(host: &str, os: Option<&str>, test: Option<(Snapshot, Vec<String>)>) -> Result<i32> {
    let mut ssh = Command::new("ssh")
        .args([
            "-T",
            "-a",
            "-x",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=15",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "--",
            host,
            "ash-cloud remote receive-v1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("Could not start the system SSH client")?;
    let result = exchange(
        ssh.stdout.take().unwrap(),
        ssh.stdin.take().unwrap(),
        os,
        test,
        io::stdout().lock(),
    );
    if result.is_err() {
        let _ = ssh.kill();
    }
    let status = ssh.wait()?;
    let code = result?;
    ensure!(
        status.success(),
        "SSH session failed ({status}). The command was not retried."
    );
    Ok(code)
}

fn exchange(
    mut reader: impl Read,
    mut writer: impl Write,
    os: Option<&str>,
    test: Option<(Snapshot, Vec<String>)>,
    mut stdout: impl Write,
) -> Result<i32> {
    let hello: Hello = wire::read_json(&mut reader)
        .context("SSH handshake failed. Check the host key, key-based login, and ash-cloud and Git on the remote PATH")?;
    ensure!(
        hello.protocol == wire::PROTOCOL,
        "Incompatible remote helper"
    );
    if let Some(os) = os {
        ensure!(
            hello.os == os,
            "Expected {os}, reached {}. No files sent.",
            hello.os
        );
    }
    let Some((mut snapshot, command)) = test else {
        wire::write_json(&mut writer, &None::<Request>)?;
        drop(writer);
        let code = wire::read_result(&mut reader, &mut stdout)?;
        writeln!(stdout, "{}", serde_json::to_string_pretty(&hello)?)?;
        return Ok(code);
    };
    eprintln!("Target: {} {} ({})", hello.os, hello.arch, hello.git);
    let request = Request {
        tree: snapshot.tree,
        bytes: snapshot.bytes,
        command,
    };
    wire::write_json(&mut writer, &request)?;
    ensure!(
        io::copy(&mut snapshot.pack, &mut writer)? == request.bytes,
        "Incomplete upload"
    );
    drop(writer);
    drop(snapshot.pack);
    wire::read_result(&mut reader, &mut stdout)
        .context("No complete remote test result. Check the remote output before rerunning.")
}

fn receive(mut reader: impl Read, mut writer: impl Write) -> Result<()> {
    let hello = Hello {
        protocol: wire::PROTOCOL.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        git: snapshot::version()?,
    };
    wire::write_json(&mut writer, &hello)?;
    let Some(request): Option<Request> = wire::read_json(&mut reader)? else {
        return wire::finish(&mut writer, 0);
    };
    let (program, args) = request
        .command
        .split_first()
        .context("Missing test command")?;
    let mut pack = tempfile::tempfile()?;
    ensure!(
        io::copy(&mut reader.take(request.bytes), &mut pack)? == request.bytes,
        "Incomplete upload. Test command was not started."
    );
    pack.rewind()?;
    let workspace = snapshot::private_dir()?;
    snapshot::checkout(workspace.path(), &request.tree, pack)?;
    eprintln!(
        "Running in temporary checkout {}",
        workspace.path().display()
    );
    let mut child = Command::new(program)
        .args(args)
        .current_dir(workspace.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("Cannot start {program:?} on the test host"))?;
    let streamed = wire::stream(child.stdout.take().unwrap(), &mut writer);
    if streamed.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    streamed?;
    workspace
        .close()
        .context("Could not remove the remote test checkout")?;
    wire::finish(&mut writer, status.code().unwrap_or(1))
}
