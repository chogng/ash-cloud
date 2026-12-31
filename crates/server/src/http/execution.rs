//! A rendezvous between two outbound, authenticated device sockets. The server
//! never runs commands and never stores command lines, files or output.
use super::credentials::bearer;
use crate::{ApiError, App, Result, storage::Tx};
use ash_cloud_protocol::execution::{
    BATCH, BATCH_FRAMES, Base, Device, Directory, Dispatch, FRAME, MAX_BASES, Peer, READY, Reply,
    Report, Request, STDERR, STDOUT,
};
use axum::{
    Json, Router,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::get,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, interval, timeout},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Default)]
pub(crate) struct Hub(Arc<Mutex<HashMap<String, Arc<Slot>>>>);

struct Slot {
    controller: String,
    os: String,
    busy: AtomicBool,
    bases: Mutex<Option<Vec<Base>>>,
    requests: mpsc::Sender<Session>,
    stop: CancellationToken,
}

struct Session {
    socket: WebSocket,
    request: Request,
    complete: oneshot::Sender<WebSocket>,
}

// Also removes the reservation if the HTTP upgrade itself fails.
struct Registration {
    hub: Hub,
    target: String,
    slot: Arc<Slot>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Ok(mut slots) = self.hub.0.lock()
            && slots
                .get(&self.target)
                .is_some_and(|s| Arc::ptr_eq(s, &self.slot))
        {
            slots.remove(&self.target);
        }
    }
}

impl Hub {
    pub(crate) fn status(&self, id: &str) -> Option<serde_json::Value> {
        let slots = self.0.lock().ok()?;
        let slot = slots.get(id)?;
        Some(serde_json::json!({
            "controller":slot.controller, "os":slot.os, "busy":slot.busy.load(Ordering::Acquire)
        }))
    }

    fn revoke(&self, id: &str) {
        let mut slots = self.0.lock().expect("execution registry");
        slots.retain(|target, slot| {
            let remove = id == target || id == slot.controller;
            if remove {
                slot.stop.cancel();
            }
            !remove
        });
    }
}

impl App {
    // Cancel on commit even if the revoking HTTP request disconnects.
    pub(crate) async fn revoke_device(
        &self,
        id: String,
        actor: crate::storage::Actor,
    ) -> Result<()> {
        let hub = self.execution.clone();
        self.db
            .as_actor(actor)
            .run(move |tx| {
                tx.revoke_device(&id)?;
                tx.on_commit(move || hub.revoke(&id));
                Ok(())
            })
            .await?;
        Ok(())
    }
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/execution/devices", get(directory))
        .route("/v1/execution/device", axum::routing::delete(disconnect))
        .route("/v1/execution/serve/{controller}", get(serve))
        .route("/v1/execution/run/{target}", get(run))
}

async fn identify(app: &App, headers: &HeaderMap) -> Result<Device> {
    if headers.contains_key(header::ORIGIN) {
        return Err(ApiError(StatusCode::FORBIDDEN, "Native clients only"));
    }
    app.accounts
        .execution_device(bearer(headers)?)
        .await?
        .ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "Enrolled device required",
        ))
}

async fn disconnect(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode> {
    let me = identify(&app, &headers).await?;
    app.revoke_device(me.id.clone(), crate::storage::Actor::Device(me.id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn same_account(tx: &Tx<'_>, me: &Device, peer: &str) -> Result<()> {
    if peer == me.id
        || tx.device_account(&me.id)?.0 != me.account
        || tx.device_account(peer)?.0 != me.account
    {
        return Err(ApiError::missing());
    }
    Ok(())
}

async fn directory(State(app): State<App>, headers: HeaderMap) -> Result<Json<Directory>> {
    let me = identify(&app, &headers).await?;
    let account = me.account.clone();
    let devices = app.db.run(move |tx| tx.account_devices(&account)).await?;
    let slots = app.execution.0.lock().map_err(|_| ApiError::internal())?;
    let peers = devices
        .into_iter()
        .filter(|(id, _)| *id != me.id)
        .map(|(id, name)| {
            let slot = slots.get(&id).filter(|slot| slot.controller == me.id);
            Peer {
                os: slot.map(|s| s.os.clone()),
                busy: slot.is_some_and(|s| s.busy.load(Ordering::Acquire)),
                bases: slot.and_then(|s| s.bases.lock().ok()?.clone()),
                device: Device {
                    id,
                    name,
                    account: me.account.clone(),
                },
            }
        })
        .collect();
    Ok(Json(Directory { me, peers }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Platform {
    os: String,
    version: u8,
}

async fn serve(
    State(app): State<App>,
    headers: HeaderMap,
    Path(controller): Path<String>,
    Query(platform): Query<Platform>,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let me = identify(&app, &headers).await?;
    if platform.version != 2 {
        return Err(ApiError::bad("Unsupported execution protocol"));
    }
    if !matches!(platform.os.as_str(), "windows" | "macos" | "linux") {
        return Err(ApiError::bad("Unsupported runner OS"));
    }
    let hub = app.execution;
    let (requests, incoming) = mpsc::channel(8);
    // Register while serialized with device revocations, after rechecking both
    // identities. Authorization lives only as long as this particular socket.
    let registration = app
        .db
        .transaction(move |tx| -> Result<_> {
            same_account(tx, &me, &controller)?;
            let slot = Arc::new(Slot {
                controller,
                os: platform.os,
                requests,
                busy: AtomicBool::new(false),
                bases: Mutex::new(None),
                stop: CancellationToken::new(),
            });
            let mut slots = hub.0.lock().map_err(|_| ApiError::internal())?;
            if slots.contains_key(&me.id) {
                return Err(ApiError(StatusCode::CONFLICT, "Device already serving"));
            }
            slots.insert(me.id.clone(), slot.clone());
            drop(slots);
            Ok(Registration {
                hub,
                target: me.id,
                slot,
            })
        })
        .await?;
    Ok(ws
        .max_frame_size(FRAME)
        .max_message_size(FRAME)
        .on_upgrade(move |mut socket| async move {
            let slot = &registration.slot;
            tokio::select! {
                biased;
                _ = slot.stop.cancelled() => {
                    let _ = timeout(Duration::from_secs(1), socket.send(Message::Text("revoked".into()))).await;
                }
                _ = listen(&mut socket, incoming, slot) => {}
            }
            drop(registration);
        }))
}

async fn run(
    State(app): State<App>,
    headers: HeaderMap,
    Path(target): Path<String>,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let me = identify(&app, &headers).await?;
    let slot = app
        .db
        .transaction(move |tx| -> Result<_> {
            same_account(tx, &me, &target)?;
            let slots = app.execution.0.lock().map_err(|_| ApiError::internal())?;
            slots
                .get(&target)
                .filter(|s| s.controller == me.id)
                .cloned()
                .ok_or(ApiError(
                    StatusCode::FORBIDDEN,
                    "Target offline or permission denied",
                ))
        })
        .await?;
    Ok(ws
        .max_frame_size(FRAME)
        .max_message_size(FRAME)
        .on_upgrade(move |socket| async move {
            tokio::select! {
                biased;
                _ = slot.stop.cancelled() => {}
                _ = controller(socket, &slot) => {}
            }
        }))
}

const PULSE: Duration = Duration::from_secs(15);
const STALE: Duration = Duration::from_secs(60);

async fn send(socket: &mut WebSocket, message: Message) -> anyhow::Result<()> {
    timeout(STALE, socket.send(message)).await??;
    Ok(())
}

// Hand off the controller socket for one bounded exchange. Idle observers
// don't occupy the worker, so another client can list or cancel a live job.
async fn controller(mut socket: WebSocket, slot: &Slot) -> anyhow::Result<()> {
    loop {
        let header = match timeout(STALE, socket.recv()).await? {
            Some(Ok(Message::Text(header))) => header,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return Ok(()),
        };
        let request: Request = serde_json::from_str(&header)?;
        anyhow::ensure!(request.valid());
        let (complete, done) = oneshot::channel();
        if slot
            .requests
            .try_send(Session {
                socket,
                request,
                complete,
            })
            .is_err()
        {
            return Ok(());
        }
        socket = done.await?;
    }
}

fn parse_report(slot: &Slot, text: &str) -> anyhow::Result<Option<Reply>> {
    let report: Report = serde_json::from_str(text)?;
    anyhow::ensure!(
        report
            .bases
            .as_ref()
            .is_none_or(|bases| bases.len() <= MAX_BASES && bases.iter().all(Base::valid))
    );
    *slot
        .bases
        .lock()
        .map_err(|_| anyhow::anyhow!("Runner state unavailable"))? = report.bases;
    slot.busy.store(report.busy, Ordering::Release);
    Ok(report.reply)
}

async fn listen(
    worker: &mut WebSocket,
    mut incoming: mpsc::Receiver<Session>,
    slot: &Slot,
) -> anyhow::Result<()> {
    send(worker, Message::Text(READY.into())).await?;
    let mut heartbeat = interval(PULSE);
    let mut seen = Instant::now();
    loop {
        tokio::select! {
            session = incoming.recv() => {
                let Some(session) = session else { return Ok(()) };
                relay(worker, session, slot).await?;
                seen = Instant::now();
            },
            message = worker.recv() => match message {
                Some(Ok(Message::Pong(_) | Message::Ping(_))) => seen = Instant::now(),
                Some(Ok(Message::Text(text))) => {
                    anyhow::ensure!(parse_report(slot, &text)?.is_none());
                    seen = Instant::now();
                }
                _ => return Ok(()),
            },
            _ = heartbeat.tick() => {
                if seen.elapsed() >= STALE { return Ok(()) }
                send(worker,Message::Ping(Default::default())).await?;
            }
        }
    }
}

async fn relay(worker: &mut WebSocket, session: Session, slot: &Slot) -> anyhow::Result<()> {
    let Session {
        socket: mut client,
        request,
        complete,
    } = session;
    let mut remaining = request.upload_bytes();
    let reading = matches!(request, Request::Read { .. });
    if let Request::Start(job) = &request {
        let issue = if job.os != slot.os {
            Some("Target operating system changed")
        } else if slot.busy.load(Ordering::Acquire) {
            Some("Target is busy")
        } else {
            None
        };
        if let Some(reason) = issue {
            let error = serde_json::to_string(&Reply::Error(reason.into()))?;
            let _ = send(&mut client, Message::Text(error.into())).await;
            return Ok(());
        }
    }
    let start = serde_json::to_string(&Dispatch {
        from: slot.controller.clone(),
        request,
    })?;
    if start.len() > FRAME {
        return Ok(());
    }
    send(worker, Message::Text(start.into())).await?;
    let mut heartbeat = interval(PULSE);
    let mut from_worker = Instant::now();
    let mut from_client = Instant::now();
    let (mut bytes, mut frames) = (0, 0);
    let mut observing = true;
    // Once the pack is complete the caller can disappear. Drain the final
    // report even if it missed the acknowledgement. Never repeat a start.
    loop {
        tokio::select! {
            message = client.recv(), if remaining > 0 => {
                from_client = Instant::now();
                match message {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Binary(data))) if !data.is_empty() && data.len() as u64 <= remaining => {
                        remaining -= data.len() as u64;
                        send(worker,Message::Binary(data)).await?;
                    },
                    _ => anyhow::bail!("Incomplete upload"),
                }
            },
            message = worker.recv() => {
                from_worker = Instant::now();
                match message {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Binary(data))) if reading && data.len()>1 && matches!(data.first(),Some(&STDOUT | &STDERR)) => {
                        bytes += data.len()-1;
                        frames += 1;
                        anyhow::ensure!(bytes <= BATCH && frames <= BATCH_FRAMES);
                        if observing {
                            observing = send(&mut client, Message::Binary(data)).await.is_ok();
                        }
                    },
                    Some(Ok(Message::Text(text))) => {
                        let Some(reply) = parse_report(slot, &text)? else { continue };
                        let result = serde_json::to_string(&reply)?;
                        let sent = observing && send(&mut client,Message::Text(result.into())).await.is_ok();
                        // An early failure leaves unconsumed pack frames. Force a
                        // fresh registration before the next command in that case.
                        anyhow::ensure!(remaining == 0, "Runner rejected upload");
                        if sent {
                            let _ = complete.send(client);
                        }
                        return Ok(());
                    },
                    _ => anyhow::bail!("Runner disconnected or invalid result"),
                }
            },
            _ = heartbeat.tick() => {
                anyhow::ensure!(from_worker.elapsed() < STALE);
                send(worker,Message::Ping(Default::default())).await?;
                if remaining > 0 {
                    anyhow::ensure!(from_client.elapsed() < STALE);
                    send(&mut client,Message::Ping(Default::default())).await?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn relay_checks_persisted_membership_on_both_sides() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::Db::open(&dir.path().join("cloud.sqlite3")).unwrap();
        db.transaction(|tx| -> Result<_> {
            let create = |name: &str, account: &str| -> Result<_> {
                let id = tx.pair_device(name, 1)?;
                tx.enroll_device(&id, account, name)?;
                Ok(Device {
                    id,
                    name: name.into(),
                    account: account.into(),
                })
            };
            let mac = create("mac", "team")?;
            let win = create("win", "team")?;
            let mut stranger = create("stranger", "different")?;
            assert!(same_account(tx, &mac, &win.id).is_ok());
            assert!(same_account(tx, &mac, &mac.id).is_err());
            assert!(same_account(tx, &mac, &stranger.id).is_err());
            stranger.account = mac.account.clone();
            assert!(same_account(tx, &stranger, &win.id).is_err());
            tx.revoke_device(&mac.id)?;
            assert!(same_account(tx, &mac, &win.id).is_err());
            assert!(same_account(tx, &win, &mac.id).is_err());
            Ok(())
        })
        .await
        .unwrap();
    }
}
