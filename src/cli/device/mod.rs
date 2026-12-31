//! Outbound Cloud connections. The serving device, not the controller, grants
//! access for the lifetime of a foreground process.
mod connection;
mod desktop;
mod jobs;
mod output;
mod runner;

use super::remote::snapshot::{Destination, Snapshot};
use anyhow::{Context, Result, bail, ensure};
use ash_cloud_protocol::execution::{
    BATCH, BATCH_FRAMES, Directory, FRAME, Job, MAX_PACK, Outcome, Pack, Peer, Reply, Request,
    STDERR, STDOUT, valid_id,
};
use connection::{Connection, Socket, next, send};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncReadExt;
use tokio_tungstenite::tungstenite::Message;

#[derive(clap::Subcommand)]
pub enum DeviceCommand {
    /// Internal, parent-owned desktop transport. Credentials are passed over stdin.
    #[command(hide = true)]
    Desktop,
    /// Join a Cloud account using an invitation from ash-cloud pair --account ... --name ...
    Connect { origin: String },
    /// Revoke this device and remove its saved connection.
    Disconnect {
        /// Forget an unreachable server locally. Revoke the old device on the host separately.
        #[arg(long)]
        local_only: bool,
    },
    /// Show this identity and peers in the same Cloud account.
    List,
    /// Allow one named device to run arbitrary code as this OS user until Ctrl+C.
    Serve {
        /// Trusted controller name or full device ID. Pinned to the ID at startup.
        #[arg(long)]
        allow: String,
        /// Starting directory for exec. Tests use private project checkouts.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Maximum seconds per command or test.
        #[arg(long, default_value_t=3600, value_parser=clap::value_parser!(u64).range(1..=43200))]
        timeout: u64,
    },
    /// List recent jobs retained by the current target grant (newest first).
    Jobs { target: String },
    /// Read saved logs and follow a job through completion, returning its exit code.
    Resume {
        target: String,
        id: String,
        /// Byte position in the combined output stream. Default replays from the start.
        #[arg(long, default_value_t = 0)]
        from: u64,
    },
    /// Stop a running job on the target.
    Cancel { target: String, id: String },
    /// Run an executable with literal arguments on an authorized device.
    Exec(Invocation),
    /// Send a local Git snapshot and run a command in a temporary checkout.
    Test {
        #[command(flatten)]
        invocation: Invocation,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Include non-ignored new files. Tracked working changes are always included.
        #[arg(long)]
        include_untracked: bool,
        /// Preview the snapshot locally without opening a connection.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(clap::Args)]
pub struct Invocation {
    /// Device name or full device ID from device list.
    target: String,
    /// Require the target OS to match before sending any command or source.
    #[arg(long)]
    os: Option<String>,
    /// Print the job ID and return after the target accepts the job.
    #[arg(long)]
    detach: bool,
    /// Executable and arguments after --.
    #[arg(last=true,required=true,num_args=1..)]
    command: Vec<String>,
}

fn lookup(list: &Directory, name: &str) -> Result<Peer> {
    list.peers
        .iter()
        .find(|p| p.device.id == name || p.device.name == name)
        .cloned()
        .context("No such peer in this Cloud account. Check ash-cloud device list.")
}

impl DeviceCommand {
    #[tokio::main]
    pub async fn run(self, data_dir: Option<PathBuf>) -> Result<i32> {
        let dir = match data_dir {
            Some(d) => d,
            None => super::control::default_dir()?,
        };
        match self {
            Self::Desktop => return desktop::run(&dir).await,
            Self::Connect { origin } => {
                let entry = Connection::pair(&dir, &origin).await?.directory().await?.me;
                println!(
                    "Connected as {}/{} ({})",
                    entry.account, entry.name, entry.id
                );
            }
            Self::Disconnect { local_only } => {
                if local_only {
                    Connection::forget(&dir)?;
                    eprintln!(
                        "Local credential removed. Revoke the old device on the Cloud host to end access."
                    );
                } else {
                    Connection::load(&dir)?.disconnect(&dir).await?;
                    println!("Device disconnected and credential removed.");
                }
            }
            Self::List => {
                let list = Connection::load(&dir)?.directory().await?;
                println!("{}", serde_json::to_string_pretty(&list)?);
            }
            Self::Serve {
                allow,
                dir: cwd,
                timeout,
            } => {
                let conn = Connection::load(&dir)?;
                let list = conn.directory().await?;
                let peer = lookup(&list, &allow)?;
                let cwd = cwd.canonicalize()?;
                ensure!(cwd.is_dir(), "Choose an existing directory");
                eprintln!(
                    "Granting {}/{} ({}) full command execution as the current OS user on {}. Ctrl+C stops access.",
                    list.me.account, peer.device.name, peer.device.id, list.me.name
                );
                tokio::select! {
                    res = runner::serve(&conn,&peer.device.id,&cwd,Duration::from_secs(timeout), |_| {}) => res?,
                    res = stop_serving() => res?,
                }
            }
            Self::Jobs { target } => {
                let conn = Connection::load(&dir)?;
                let (_, mut socket) = open(&conn, &target).await?;
                let Reply::Jobs(jobs) = query(&mut socket, &Request::List).await? else {
                    bail!("Invalid job list")
                };
                println!("{}", serde_json::to_string_pretty(&jobs)?);
            }
            Self::Resume { target, id, from } => {
                ensure!(valid_id(&id), "Use the full job ID from device jobs");
                let conn = Connection::load(&dir)?;
                let (peer, socket) = open(&conn, &target).await?;
                return follow(&conn, &peer.device.id, socket, &id, from).await;
            }
            Self::Cancel { target, id } => {
                let conn = Connection::load(&dir)?;
                let (_, mut socket) = open(&conn, &target).await?;
                ensure!(
                    matches!(
                        query(&mut socket, &Request::Cancel { id }).await?,
                        Reply::Cancelling
                    ),
                    "Invalid cancellation response"
                );
                println!("Cancellation requested.");
            }
            Self::Exec(invocation) => {
                return invoke(&Connection::load(&dir)?, invocation, None).await;
            }
            Self::Test {
                invocation,
                repo,
                include_untracked,
                dry_run,
            } => {
                if dry_run {
                    let snapshot = Snapshot::prepare(&repo, include_untracked, true)?;
                    ensure!(
                        snapshot.bytes <= MAX_PACK,
                        "Compressed snapshot exceeds 512 MiB"
                    );
                    eprintln!("Dry run: no connection made");
                    return Ok(0);
                }
                let project = Project {
                    repo,
                    include_untracked,
                    require_root: false,
                    data: &dir,
                };
                return invoke(&Connection::load(&dir)?, invocation, Some(project)).await;
            }
        }
        Ok(0)
    }
}

async fn stop_serving() -> io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            res = tokio::signal::ctrl_c() => res,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

struct Project<'a> {
    repo: PathBuf,
    include_untracked: bool,
    require_root: bool,
    data: &'a Path,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    tree: String,
    included_untracked: usize,
    skipped_untracked: usize,
    sync_mode: &'static str,
    uploaded_bytes: u64,
    cache_reused: bool,
}

struct Submission {
    peer: Peer,
    socket: Socket,
    id: String,
    receipt: Option<Receipt>,
}

async fn invoke(
    conn: &Connection,
    invocation: Invocation,
    project: Option<Project<'_>>,
) -> Result<i32> {
    let detach = invocation.detach;
    let Submission {
        peer, socket, id, ..
    } = launch(conn, invocation, project).await?;
    if detach {
        println!("{id}");
        return Ok(0);
    }
    eprintln!(
        "Job {id}. Ctrl+C detaches. Resume with: ash-cloud device resume {} {id}",
        peer.device.name
    );
    follow(conn, &peer.device.id, socket, &id, 0).await
}

async fn launch(
    conn: &Connection,
    invocation: Invocation,
    project: Option<Project<'_>>,
) -> Result<Submission> {
    let directory = conn.directory().await?;
    let peer = lookup(&directory, &invocation.target)?;
    let os = peer
        .os
        .as_deref()
        .context("Target offline or not authorized")?;
    ensure!(!peer.busy, "Target is busy");
    if let Some(expected) = invocation.os {
        ensure!(
            os == expected,
            "Expected {expected}, reached {os}. No command or source sent."
        );
    }
    let snapshot = project
        .as_ref()
        .map(|p| {
            let dest = peer.bases.as_deref().map(|bases| Destination {
                data: p.data,
                controller: &directory.me.id,
                target: &peer.device.id,
                bases,
            });
            Snapshot::prepare_project(&p.repo, p.include_untracked, p.require_root, dest)
        })
        .transpose()?;
    ensure!(
        snapshot.as_ref().is_none_or(|s| s.bytes <= MAX_PACK),
        "Compressed snapshot exceeds 512 MiB"
    );
    let mut socket = conn.socket(&format!("run/{}", peer.device.id)).await?;
    let start = Request::Start(Job {
        os: os.to_owned(),
        command: invocation.command,
        snapshot: snapshot.as_ref().map(|s| Pack {
            tree: s.tree.clone(),
            bytes: s.bytes,
            sync: s.transfer.as_ref().map(|t| t.header.clone()),
        }),
    });
    eprintln!(
        "Running on {}/{} ({os})",
        peer.device.account, peer.device.name
    );
    let result = async {
        send_request(&mut socket, &start).await?;
        if let Some(snapshot) = &snapshot {
            let mut file = tokio::fs::File::from_std(snapshot.pack.try_clone()?);
            let mut buffer = vec![0; FRAME];
            let mut remaining = snapshot.bytes;
            while remaining > 0 {
                let n = file.read(&mut buffer).await?;
                ensure!(n > 0 && n as u64 <= remaining, "Incomplete local snapshot");
                send(&mut socket, Message::Binary(buffer[..n].to_vec().into())).await?;
                remaining -= n as u64;
            }
        }
        receive_reply(&mut socket).await
    }.await.with_context(|| format!(
        "Start unconfirmed. Never automatically retried. Check ash-cloud device jobs {} before resubmitting.",peer.device.id
    ))?;
    let (id, reused) = match result {
        Reply::Started(id) => (id, false),
        Reply::Synced { id, reused } => (id, reused),
        Reply::Error(reason) => bail!("Target rejected the job: {reason}"),
        _ => bail!("Invalid start acknowledgement"),
    };
    ensure!(valid_id(&id), "Invalid job ID");
    let receipt = snapshot.zip(project).map(|(s, project)| {
        let sync_mode = match &s.transfer {
            Some(_) if s.bytes == 0 => "unchanged",
            Some(t) if t.header.base.is_some() => "incremental",
            _ => "full",
        };
        if let Some(t) = s.transfer
            && let Err(e) = t.save()
        {
            eprintln!("Could not save snapshot index: {e}");
        }
        eprintln!(
            "Sync: {sync_mode}, {} bytes uploaded, cache reused: {reused}",
            s.bytes
        );
        Receipt {
            tree: s.tree,
            included_untracked: if project.include_untracked {
                s.untracked
            } else {
                0
            },
            skipped_untracked: if project.include_untracked {
                0
            } else {
                s.untracked
            },
            sync_mode,
            uploaded_bytes: s.bytes,
            cache_reused: reused,
        }
    });
    Ok(Submission {
        peer,
        socket,
        id,
        receipt,
    })
}

async fn open(conn: &Connection, target: &str) -> Result<(Peer, Socket)> {
    let peer = lookup(&conn.directory().await?, target)?;
    ensure!(
        peer.os.is_some(),
        "Target offline or not authorized. Run device serve --allow on the target."
    );
    let socket = conn.socket(&format!("run/{}", peer.device.id)).await?;
    Ok((peer, socket))
}

async fn send_request(socket: &mut Socket, request: &Request) -> Result<()> {
    let header = serde_json::to_string(request)?;
    ensure!(
        request.valid() && header.len() <= FRAME - 128,
        "Invalid or oversized request"
    );
    send(socket, Message::Text(header.into())).await
}

async fn receive_reply(socket: &mut Socket) -> Result<Reply> {
    let Message::Text(text) = next(socket).await? else {
        bail!("Invalid target response")
    };
    Ok(serde_json::from_str(&text)?)
}

async fn query(socket: &mut Socket, request: &Request) -> Result<Reply> {
    send_request(socket, request).await?;
    match receive_reply(socket).await? {
        Reply::Error(message) => bail!("Target failed: {message}"),
        reply => Ok(reply),
    }
}

// Buffer one small page until its cursor is confirmed. A connection loss
// midway through a page can then retry just that read without duplicating logs.
async fn page(socket: &mut Socket, id: &str, cursor: u64) -> Result<(Reply, Vec<Vec<u8>>)> {
    send_request(
        socket,
        &Request::Read {
            id: id.to_owned(),
            cursor,
        },
    )
    .await?;
    let mut frames = Vec::new();
    let mut bytes = 0;
    loop {
        match next(socket).await? {
            Message::Binary(data) => {
                ensure!(
                    data.len() > 1 && matches!(data[0], STDOUT | STDERR),
                    "Invalid output channel"
                );
                bytes += data.len() - 1;
                ensure!(
                    bytes <= BATCH && frames.len() < BATCH_FRAMES,
                    "Oversized log page"
                );
                frames.push(data.to_vec());
            }
            Message::Text(text) => {
                let reply: Reply = serde_json::from_str(&text)?;
                if let Reply::Output { start, next, .. } = &reply {
                    ensure!(
                        *start >= cursor && next.checked_sub(*start) == Some(bytes as u64),
                        "Invalid output cursor"
                    );
                }
                return Ok((reply, frames));
            }
            _ => bail!("Invalid response from target"),
        }
    }
}

async fn follow(
    conn: &Connection,
    target: &str,
    mut socket: Socket,
    id: &str,
    mut cursor: u64,
) -> Result<i32> {
    loop {
        let (reply, frames) = match page(&mut socket, id, cursor).await {
            Ok(result) => result,
            Err(error) => {
                eprintln!("Connection lost ({error}). Resuming job {id} from byte {cursor}.");
                let retry = async {
                    let mut delay = 1;
                    loop {
                        tokio::time::sleep(Duration::from_secs(delay)).await;
                        match conn.directory().await {
                            Ok(list) => {
                                ensure!(
                                    list.peers.iter().any(|p| p.device.id == target),
                                    "Target was removed"
                                );
                                if let Ok(mut connected) =
                                    conn.socket(&format!("run/{target}")).await
                                    && let Ok(result) = page(&mut connected, id, cursor).await
                                {
                                    socket = connected;
                                    return Ok::<_, anyhow::Error>(result);
                                }
                            }
                            Err(e) if Connection::unauthorized(&e) => return Err(e),
                            Err(_) => {}
                        }
                        delay = (delay * 2).min(5);
                    }
                };
                tokio::time::timeout(Duration::from_secs(30), retry)
                    .await
                    .with_context(|| {
                        format!(
                            "Resume later: ash-cloud device resume {target} {id} --from {cursor}"
                        )
                    })??
            }
        };
        let (start, next, outcome) = match reply {
            Reply::Error(reason) => bail!("Target failed: {reason}"),
            Reply::Output {
                start,
                next,
                outcome,
            } => (start, next, outcome),
            _ => bail!("Unexpected log response"),
        };
        if start > cursor {
            eprintln!(
                "Warning: {} earlier log bytes expired on the target",
                start - cursor
            );
        }
        for bytes in frames {
            if bytes[0] == STDOUT {
                io::stdout().write_all(&bytes[1..])?;
                io::stdout().flush()?;
            } else {
                io::stderr().write_all(&bytes[1..])?;
                io::stderr().flush()?;
            }
        }
        if let Some(result) = outcome {
            return match result {
                Outcome::Exit(code) => Ok(code),
                Outcome::TimedOut => bail!("Time limit exceeded"),
                Outcome::Cancelled => bail!("Job cancelled"),
                Outcome::Error(message) => bail!("Target failed: {message}"),
            };
        }
        if next == cursor {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        cursor = next;
    }
}
