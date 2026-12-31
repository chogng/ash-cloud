use super::{
    connection::{Connection, IDLE, Socket, next, send},
    jobs::{Jobs, Workspace},
};
use crate::cli::remote::snapshot;
use anyhow::{Result, bail, ensure};
use ash_cloud_protocol::execution::{Base, Dispatch, Pack, READY, Reply, Report, Request};
use futures_util::{SinkExt, StreamExt};
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncSeekExt, AsyncWriteExt},
    time::{Instant, interval, sleep, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::Message;

pub async fn serve(
    conn: &Connection,
    controller: &str,
    cwd: &Path,
    limit: Duration,
    status: fn(bool),
) -> Result<()> {
    let endpoint = format!("serve/{controller}?os={}&version=2", std::env::consts::OS);
    // Retain jobs even if the controller also hosts the relay and goes to sleep.
    // Connecting again never changes the local grant or the chosen controller ID.
    let mut jobs = Jobs::new(controller);
    let mut socket = conn.socket(&endpoint).await?;
    loop {
        let result = accept(&mut socket, &mut jobs, controller, cwd, limit, status).await;
        status(false);
        drop(socket);
        match result {
            Ok(()) => bail!("Cloud revoked this grant"),
            Err(error) => {
                eprintln!("Cloud disconnected: {error}. Reconnecting without replaying jobs.")
            }
        }
        let mut delay = 1;
        loop {
            jobs.refresh()?;
            sleep(Duration::from_secs(delay)).await;
            match conn.directory().await {
                Ok(list) => {
                    ensure!(
                        list.peers.iter().any(|p| p.device.id == controller),
                        "Authorized device was removed"
                    );
                    if let Ok(connected) = conn.socket(&endpoint).await {
                        socket = connected;
                        break;
                    }
                }
                Err(error) if Connection::unauthorized(&error) => return Err(error),
                Err(_) => {}
            }
            delay = (delay * 2).min(15);
        }
    }
}

async fn report(socket: &mut Socket, jobs: &Jobs, reply: Option<Reply>) -> Result<()> {
    let report = Report {
        busy: jobs.busy(),
        bases: Some(jobs.bases()),
        reply,
    };
    send(
        socket,
        Message::Text(serde_json::to_string(&report)?.into()),
    )
    .await
}

async fn accept(
    socket: &mut Socket,
    jobs: &mut Jobs,
    controller: &str,
    cwd: &Path,
    limit: Duration,
    status: fn(bool),
) -> Result<()> {
    ensure!(
        matches!(next(socket).await?, Message::Text(t) if t==READY),
        "Incompatible Cloud registration"
    );
    jobs.refresh()?;
    report(socket, jobs, None).await?;
    status(true);
    eprintln!("Ready. Listening for authorized commands.");
    let mut tick = interval(Duration::from_millis(500));
    let mut deadline = Instant::now() + IDLE;
    loop {
        let message = tokio::select! {
            _ = sleep_until(deadline) => bail!("Cloud heartbeat lost"),
            _ = tick.tick() => {
                let was_busy = jobs.busy();
                jobs.refresh()?;
                if was_busy != jobs.busy() {
                    report(socket, jobs, None).await?;
                }
                continue;
            }
            frame = socket.next() => match frame {
                Some(Ok(frame)) => frame,
                _ => bail!("Cloud session ended"),
            }
        };
        let header = match message {
            Message::Ping(_) => {
                deadline = Instant::now() + IDLE;
                timeout(IDLE, socket.flush()).await??;
                continue;
            }
            Message::Pong(_) => continue,
            Message::Text(t) if t == "revoked" => return Ok(()),
            Message::Text(t) => t,
            _ => bail!("Invalid job header"),
        };
        let Dispatch { from, request } = serde_json::from_str(&header)?;
        ensure!(
            from == controller && request.valid(),
            "Unauthorized or invalid job"
        );
        jobs.refresh()?;
        let result = match request {
            Request::Start(job) => {
                let started = Instant::now();
                let prepare = async {
                    ensure!(
                        job.os == std::env::consts::OS,
                        "Target operating system changed"
                    );
                    ensure!(!jobs.busy(), "Target is busy");
                    let workspace = match job.snapshot {
                        Some(pack) => Some(checkout(socket, pack, jobs).await?),
                        None => None,
                    };
                    let remaining = limit.saturating_sub(started.elapsed());
                    ensure!(remaining >= Duration::from_millis(1), "Time limit exceeded");
                    let reply = jobs.start(job.command, workspace, cwd, remaining)?;
                    Ok((reply, Vec::new()))
                };
                timeout(limit, prepare)
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Time limit exceeded")))
            }
            other => jobs.query(other),
        };
        let (reply, frames) = result.unwrap_or_else(|e| (Reply::Error(format!("{e:#}")), vec![]));
        for frame in frames {
            send(socket, Message::Binary(frame.into())).await?;
        }
        report(socket, jobs, Some(reply)).await?;
        deadline = Instant::now() + IDLE;
    }
}

async fn checkout(socket: &mut Socket, snapshot: Pack, jobs: &mut Jobs) -> Result<Workspace> {
    let mut pack = tokio::fs::File::from_std(tempfile::tempfile()?);
    let mut remaining = snapshot.bytes;
    while remaining > 0 {
        let Message::Binary(data) = next(socket).await? else {
            bail!("Incomplete upload")
        };
        ensure!(
            !data.is_empty() && data.len() as u64 <= remaining,
            "Invalid snapshot length"
        );
        pack.write_all(&data).await?;
        remaining -= data.len() as u64;
    }
    pack.flush().await?;
    pack.rewind().await?;
    let file = pack.into_std().await;
    let previous = snapshot.sync.as_ref().and_then(|s| jobs.take(&s.project));
    let mut prepare = tokio::task::spawn_blocking(move || -> Result<_> {
        let expected = snapshot.sync.as_ref().and_then(|s| s.base.as_deref());
        let base = snapshot.sync.as_ref().map(|s| Base {
            project: s.project.clone(),
            tree: snapshot.tree.clone(),
        });
        if let Some(mut workspace) = previous
            && let Some(old) = &workspace.base
            && old.tree.len() == snapshot.tree.len()
        {
            ensure!(
                expected.is_none_or(|t| t == old.tree),
                "Snapshot base changed. Submit again."
            );
            workspace.updates += usize::from(snapshot.bytes > 0);
            workspace.reused = snapshot::update(
                workspace.dir.path(),
                &old.tree,
                &snapshot.tree,
                (snapshot.bytes > 0).then_some(file),
                workspace.updates >= 32,
            )?;
            workspace.updates %= 32;
            workspace.base = base;
            return Ok(workspace);
        }
        ensure!(expected.is_none(), "Snapshot base expired. Submit again.");
        let dir = snapshot::private_dir()?;
        snapshot::checkout(dir.path(), &snapshot.tree, file)?;
        Ok(Workspace {
            dir,
            base,
            updates: 0,
            reused: false,
        })
    });
    tokio::select! {
        biased;
        _ = next(socket) => bail!("Lost session during checkout"),
        result = &mut prepare => result?,
    }
}
