//! One explicitly opted-in systemd user service. Never replace an unrelated unit.
use anyhow::{Result, ensure};
use std::path::Path;

fn quote(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Expected a UTF-8 path"))?;
    ensure!(
        path.is_absolute() && !text.contains(char::is_control),
        "Expected an absolute path without control characters"
    );
    Ok(format!(
        " \"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$")
    ))
}

fn unit(exe: &Path, data: &Path, port: u16, network: &str) -> Result<String> {
    let command = format!(
        "{} start --data-dir{} --port {port}{network}",
        quote(exe)?,
        quote(data)?
    );
    Ok(format!(
        "# Installed by ash-cloud service install
[Unit]
Description=Ash Cloud
After=network-online.target

[Service]
Type=exec
ExecStart={command}
UnsetEnvironment=ASH_CLOUD_LAN
Restart=on-failure
RestartSec=10
TimeoutStopSec=45
KillMode=mixed
UMask=0077

[Install]
WantedBy=default.target
"
    ))
}

#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::cli::{control, update};
    use anyhow::{Context, bail};
    use std::{env, fs, io::Write, net::Ipv4Addr, path::PathBuf, process::Command, time::Duration};

    const NAME: &str = "ash-cloud.service";

    #[derive(clap::Subcommand)]
    pub enum Action {
        /// Enable and start at login. Use loginctl enable-linger for boot without login.
        Install {
            /// Only listen on loopback.
            #[arg(long, conflicts_with = "lan")]
            local: bool,
            /// Bind a fixed private IPv4 address instead of detecting it at startup.
            #[arg(long, env = "ASH_CLOUD_LAN")]
            lan: Option<Ipv4Addr>,
        },
        Start,
        Stop,
        Restart,
        Status,
        /// Stop, disable and remove the generated unit. Keep the program and data.
        Uninstall,
    }

    fn location() -> Result<PathBuf> {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
            .context("Set HOME or XDG_CONFIG_HOME")?;
        ensure!(config.is_absolute(), "Expected an absolute config path");
        Ok(config.join("systemd/user").join(NAME))
    }

    fn executable() -> Result<PathBuf> {
        let exe = env::current_exe()?;
        Ok(update::brew_prefix(&exe).map_or(exe, |p| p.join("opt/ash-cloud/bin/ash-cloud")))
    }

    // Check the executable and directory before stopping or removing a user unit.
    pub fn managed(dir: &Path) -> Result<bool> {
        let path = location()?;
        if !path.try_exists()? {
            return Ok(false);
        }
        let contents = fs::read_to_string(&path)?;
        if !contents.starts_with("# Installed by ash-cloud service install\n") {
            return Ok(false);
        }
        let prefix = format!("ExecStart={} start --data-dir", quote(&executable()?)?);
        if !contents.lines().any(|line| line.starts_with(&prefix)) {
            return Ok(false);
        }
        let expected = format!("{prefix}{} --port ", quote(&std::path::absolute(dir)?)?);
        ensure!(
            contents.lines().any(|line| line.starts_with(&expected)),
            "The service uses a different --data-dir. Check {}",
            path.display()
        );
        Ok(true)
    }

    pub fn systemctl(args: &[&str]) -> Result<()> {
        let mut cmd = Command::new("systemctl");
        cmd.args(["--user", "--no-pager"]).args(args);
        if args != ["daemon-reload"] {
            cmd.arg(NAME);
        }
        ensure!(
            cmd.status()
                .context("Requires systemd and a user login session")?
                .success(),
            "systemctl --user {} failed",
            args.join(" ")
        );
        Ok(())
    }

    pub async fn start(dir: &Path, restart: bool) -> Result<()> {
        systemctl(&[if restart { "restart" } else { "start" }])?;
        for _ in 0..200 {
            if control::running(dir).await.is_ok() {
                return control::status(dir).await;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        bail!("No healthy service. Check journalctl --user -u ash-cloud.service")
    }

    pub fn active() -> Result<bool> {
        Ok(Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", NAME])
            .status()?
            .success())
    }

    impl Action {
        pub async fn run(self, dir: &Path, port: u16) -> Result<()> {
            let path = location()?;
            if let Self::Install { local, lan } = self {
                let network = if let Some(ip) = lan {
                    ensure!(ip.is_private(), "Use a private LAN IPv4 address");
                    format!(" --lan {ip}")
                } else if local {
                    String::new()
                } else {
                    " --auto-lan".into()
                };
                ensure!(
                    !dir.join("cloud.lock").exists() || !ash_cloud_server::instance::locked(dir)?,
                    "Run ash-cloud down before enabling systemd"
                );
                let contents = unit(&executable()?, &std::path::absolute(dir)?, port, &network)?;
                let parent = path.parent().unwrap();
                fs::create_dir_all(parent)?;
                let mut temp = tempfile::NamedTempFile::new_in(parent)?;
                temp.write_all(contents.as_bytes())?;
                temp.persist_noclobber(&path).with_context(|| {
                    format!(
                        "Cannot install {}. Remove any existing service first",
                        path.display()
                    )
                })?;
                if let Err(error) =
                    systemctl(&["daemon-reload"]).and_then(|_| systemctl(&["enable"]))
                {
                    fs::remove_file(&path)?;
                    return Err(error);
                }
                println!(
                    "Enabled {}. Use ash-cloud service uninstall to remove it.",
                    path.display()
                );
                start(dir, false).await?;
                if !local {
                    println!("Use ash-cloud pair to connect a device.");
                }
                return Ok(());
            }
            ensure!(
                managed(dir)? && path.symlink_metadata()?.is_file(),
                "No matching Ash Cloud user service at {}",
                path.display()
            );
            match self {
                Self::Install { .. } => unreachable!(),
                Self::Start => start(dir, false).await,
                Self::Restart => start(dir, true).await,
                Self::Stop => systemctl(&["stop"]),
                Self::Status => systemctl(&["status"]),
                Self::Uninstall => {
                    systemctl(&["disable", "--now"])?;
                    fs::remove_file(path)?;
                    systemctl(&["daemon-reload"])
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(unix)]
    fn unit_quotes_paths_and_has_no_shell() {
        let body = unit(
            Path::new("/opt/my cloud/bin"),
            Path::new("/srv/$data %n \"a\""),
            8900,
            " --auto-lan",
        )
        .unwrap();
        assert!(body.contains(r#"ExecStart= "/opt/my cloud/bin" start --data-dir "/srv/$$data %%n \"a\"" --port 8900 --auto-lan"#));
        assert!(quote(Path::new("/tmp/test\nExecStart=/bin/false")).is_err());
    }
}
