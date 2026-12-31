//! One request per private pipe from the desktop main process. The renderer
//! never receives a bearer or a process handle. An open pipe owns the grant.
use super::{Connection, Invocation, Project, launch, open, page, query, runner};
use anyhow::{Result, bail, ensure};
use ash_cloud_protocol::execution::{Reply, Request};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Pair {
        origin: String,
        code: String,
    },
    List,
    Disconnect,
    Serve {
        controller: String,
    },
    Run {
        target: String,
        os: String,
        command: Vec<String>,
        repo: Option<PathBuf>,
        #[serde(default, rename = "requireRoot")]
        require_root: bool,
        // Older clients approved tracked files only.
        #[serde(default, rename = "includeUntracked")]
        include_untracked: bool,
    },
    Jobs {
        target: String,
    },
    Read {
        target: String,
        id: String,
        cursor: u64,
    },
    Cancel {
        target: String,
        id: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    connection: Option<Connection>,
    action: Action,
}

fn device(id: &str) -> Result<()> {
    ensure!(
        id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "Expected full device ID"
    );
    Ok(())
}

fn status(ready: bool) {
    let _ = writeln!(io::stdout().lock(), "{}", json!({"ready":ready}));
}

async fn serve(conn: &Connection, controller: &str) -> Result<()> {
    device(controller)?;
    let (closed, end) = tokio::sync::oneshot::channel();
    // Dropping the parent (including a crash) must end the authorization.
    std::thread::spawn(move || {
        let _ = io::stdin().read(&mut [0]);
        let _ = closed.send(());
    });
    let cwd = std::env::current_dir()?;
    tokio::select! {
        biased;
        _ = end => Ok(()),
        _ = super::stop_serving() => Ok(()),
        result = runner::serve(conn, controller, &cwd, Duration::from_secs(3600), status) => result,
    }
}

async fn execute(input: Input, data: &Path) -> Result<Value> {
    if let Action::Pair { origin, code } = input.action {
        let conn = Connection::enroll(&origin, &code).await?;
        return Ok(serde_json::to_value(conn)?);
    }
    let Some(conn) = input.connection else {
        bail!("Missing device credential")
    };
    conn.validate()?;
    match input.action {
        Action::Pair { .. } => unreachable!(),
        // A verified 401 lets the desktop retire a revoked identity. A
        // network failure must preserve the encrypted grant for reconnect.
        Action::List => match conn.directory().await {
            Ok(mut directory) => {
                // Keep project identifiers inside the native helper.
                for peer in &mut directory.peers {
                    peer.bases = None;
                }
                Ok(serde_json::to_value(directory)?)
            }
            Err(error) if Connection::unauthorized(&error) => Ok(Value::Null),
            Err(error) => Err(error),
        },
        Action::Disconnect => {
            conn.revoke().await?;
            Ok(Value::Null)
        }
        Action::Serve { controller } => {
            serve(&conn, &controller).await?;
            Ok(Value::Null)
        }
        Action::Run {
            target,
            os,
            command,
            repo,
            require_root,
            include_untracked,
        } => {
            device(&target)?;
            ensure!(!require_root || repo.is_some(), "Missing project root");
            ensure!(
                require_root || !include_untracked,
                "New files require a bound project root"
            );
            let project = repo.map(|repo| Project {
                repo,
                require_root,
                include_untracked,
                data,
            });
            let invocation = Invocation {
                target,
                os: Some(os),
                command,
                detach: true,
            };
            let result = launch(&conn, invocation, project).await?;
            let mut receipt = match result.receipt {
                Some(r) if require_root => serde_json::to_value(r)?,
                _ => json!({}),
            };
            receipt["id"] = json!(result.id);
            Ok(receipt)
        }
        Action::Jobs { target } => {
            device(&target)?;
            let (_, mut socket) = open(&conn, &target).await?;
            let Reply::Jobs(jobs) = query(&mut socket, &Request::List).await? else {
                bail!("Invalid jobs")
            };
            Ok(serde_json::to_value(jobs)?)
        }
        Action::Read { target, id, cursor } => {
            device(&target)?;
            let (_, mut socket) = open(&conn, &target).await?;
            let (reply, frames) = page(&mut socket, &id, cursor).await?;
            match reply {
                Reply::Output {
                    start,
                    next,
                    outcome,
                } => {
                    // The desktop presents one transcript. Preserve bytes across page boundaries.
                    let bytes: Vec<_> = frames
                        .iter()
                        .flat_map(|frame| frame[1..].iter().copied())
                        .collect();
                    Ok(
                        json!({"start":start,"next":next,"outcome":outcome,"bytes":STANDARD.encode(bytes)}),
                    )
                }
                Reply::Error(reason) => bail!("{reason}"),
                _ => bail!("Invalid log response"),
            }
        }
        Action::Cancel { target, id } => {
            device(&target)?;
            let (_, mut socket) = open(&conn, &target).await?;
            ensure!(
                matches!(
                    query(&mut socket, &Request::Cancel { id }).await?,
                    Reply::Cancelling
                ),
                "Invalid cancellation response"
            );
            Ok(Value::Null)
        }
    }
}

pub(super) async fn run(data: &Path) -> Result<i32> {
    let mut line = String::new();
    io::stdin().lock().take(128 * 1024).read_line(&mut line)?;
    ensure!(line.ends_with('\n'), "Incomplete desktop request");
    let input =
        serde_json::from_str(&line).map_err(|_| anyhow::anyhow!("Invalid desktop request"))?;
    let result = execute(input, data).await?;
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(0)
}
