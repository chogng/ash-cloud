//! An opaque WebSocket relay. The independently deployed Web origin serves all
//! executable content. Only the phone and desktop handle session credentials.
use super::credentials::bearer;
use ash_cloud_auth::valid_token;
use ash_cloud_storage::digest;
use axum::{
    Router,
    body::Bytes,
    extract::{
        State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    middleware,
    response::Response,
    routing::get,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::{Instant, interval, timeout},
};
use tokio_util::sync::CancellationToken;
use tower_http::services::{ServeDir, ServeFile};

#[cfg(test)]
#[path = "mobile_tests.rs"]
mod tests;

const HOST_PROTOCOL: &str = "ash-mobile-v2";
const FRAME: usize = 32 * 1024 * 1024;
const HANDSHAKE: Duration = Duration::from_secs(12);
const STALE: Duration = Duration::from_secs(60);
const UNAVAILABLE: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
const DENIED: StatusCode = StatusCode::UNAUTHORIZED;

#[derive(Clone)]
struct Hub {
    origin: Arc<str>,
    capacity: Arc<Semaphore>,
    routes: Arc<Mutex<HashMap<String, Arc<Slot>>>>,
}

struct Slot {
    owner: String,
    ticket: String,
    commands: mpsc::Sender<Phone>,
    paired: AtomicBool,
    cancel: CancellationToken,
    permit: Arc<OwnedSemaphorePermit>,
}

impl Slot {
    fn accepts(&self, claim: bool) -> bool {
        let paired = self.paired.load(Ordering::Acquire);
        if claim { !paired } else { paired }
    }
}

struct Phone {
    claim: bool,
    socket: WebSocket,
}

// A desktop-only secret proves ownership across reconnects. Neither public
// capability lets a browser replace an active desktop registration.
struct Registration {
    hub: Hub,
    ticket: String,
    token: String,
    slot: Arc<Slot>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Ok(mut routes) = self.hub.routes.lock() {
            for key in [&self.ticket, &self.token] {
                if routes.get(key).is_some_and(|s| Arc::ptr_eq(s, &self.slot)) {
                    routes.remove(key);
                }
            }
        }
    }
}

impl Hub {
    fn register(
        &self,
        owner: &str,
        ticket: String,
        token: String,
        paired: bool,
    ) -> Result<(Registration, mpsc::Receiver<Phone>), StatusCode> {
        if !valid_token(&ticket) || !valid_token(&token) || ticket == token {
            return Err(DENIED);
        }
        let owner = digest(owner);
        let mut routes = self.routes.lock().map_err(|_| UNAVAILABLE)?;
        // Replace only an exact pair, including when the service is full. A late
        // connection from before pairing must never re-enable a spent ticket.
        let permit = match (routes.get(&ticket), routes.get(&token)) {
            (Some(first), Some(second))
                if Arc::ptr_eq(first, second)
                    && first.owner == owner
                    && first.ticket == ticket
                    && (paired || !first.paired.load(Ordering::Acquire)) =>
            {
                first.cancel.cancel();
                first.permit.clone()
            }
            (None, None) => Arc::new(
                self.capacity
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| UNAVAILABLE)?,
            ),
            _ => return Err(StatusCode::CONFLICT),
        };
        let (commands, incoming) = mpsc::channel(1);
        let slot = Arc::new(Slot {
            owner,
            ticket: ticket.clone(),
            commands,
            paired: AtomicBool::new(paired),
            cancel: CancellationToken::new(),
            permit,
        });
        routes.insert(ticket.clone(), slot.clone());
        routes.insert(token.clone(), slot.clone());
        Ok((
            Registration {
                hub: self.clone(),
                ticket,
                token,
                slot,
            },
            incoming,
        ))
    }

    fn lookup(&self, headers: &HeaderMap, key: &str, claim: bool) -> Result<Arc<Slot>, StatusCode> {
        if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(&self.origin) {
            return Err(StatusCode::FORBIDDEN);
        }
        let routes = self.routes.lock().map_err(|_| UNAVAILABLE)?;
        let slot = routes.get(key).ok_or(DENIED)?;
        if (slot.ticket == key) != claim || !slot.accepts(claim) {
            return Err(DENIED);
        }
        Ok(slot.clone())
    }
}

pub(crate) fn relay(origin: String) -> Router {
    let hub = Hub {
        origin: origin.into(),
        capacity: Arc::new(Semaphore::new(1024)),
        routes: Default::default(),
    };
    Router::new()
        .route("/ash/mobile/host", get(host))
        .route("/ash/mobile/connect", get(browser))
        .layer(middleware::from_fn(super::common_headers))
        .with_state(hub)
}

pub(crate) fn web(assets: PathBuf, relay: String) -> Router {
    let mut router = Router::new()
        .route(
            "/ash/mobile/config",
            get(move || async move {
                axum::Json(serde_json::json!({"protocol": HOST_PROTOCOL, "relay": relay}))
            }),
        )
        .route_service(
            "/ash/mobile/",
            ServeFile::new(assets.join("browser/sessions/sessions.html")),
        )
        .nest_service(
            "/assets",
            ServeDir::new(assets.join("assets")).append_index_html_on_directories(false),
        );
    for path in [
        "web-version.json",
        "manifest.json",
        "favicon.ico",
        "ash-192.png",
        "ash-512.png",
    ] {
        router = router.route_service(&format!("/{path}"), ServeFile::new(assets.join(path)));
    }
    router.layer(middleware::from_fn(super::common_headers))
}

async fn host(
    State(hub): State<Hub>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    if headers.contains_key(header::ORIGIN)
        || headers
            .get(header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|v| v.to_str().ok())
            != Some(HOST_PROTOCOL)
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let owner = bearer(&headers).map_err(|_| DENIED)?;
    let paired = match headers
        .get("x-ash-mobile-state")
        .and_then(|v| v.to_str().ok())
    {
        Some("invite") => false,
        Some("paired") => true,
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let route = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .ok_or(DENIED)
    };
    let (registration, incoming) = hub.register(
        owner,
        route("x-ash-invite-id")?,
        route("x-ash-session-id")?,
        paired,
    )?;
    Ok(ws.protocols([HOST_PROTOCOL]).max_frame_size(FRAME).max_message_size(FRAME)
        .on_upgrade(move |socket| async move {
            let stop = registration.slot.cancel.clone();
            let result = tokio::select! {
                _ = stop.cancelled() => return,
                result = timeout(Duration::from_secs(8 * 3600), listen(socket, &registration, incoming)) => result,
            };
            // An explicit stop is final. A network loss temporarily returns 503
            // so the browser can renew after the desktop restores the same route.
            if matches!(result, Ok(Err(_))) {
                let _ = timeout(STALE, stop.cancelled()).await;
            }
        }))
}

async fn browser(
    State(hub): State<Hub>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let protocol = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .ok_or(DENIED)?;
    let (claim, route) = protocol
        .strip_prefix("ash-mobile-v2.")
        .and_then(|v| v.split_once('.'))
        .and_then(|(action, key)| match action {
            "claim" => Some((true, key)),
            "renew" => Some((false, key)),
            _ => None,
        })
        .filter(|(_, key)| valid_token(key))
        .ok_or(DENIED)?;
    // The browser API hides HTTP upgrade errors. Signal permanent revocation
    // inside the socket so transient gateway failures remain retryable.
    let permit = match hub.lookup(&headers, route, claim) {
        Ok(slot) => Some(
            slot.commands
                .clone()
                .try_reserve_owned()
                .map_err(|_| UNAVAILABLE)?,
        ),
        Err(DENIED) => None,
        Err(status) => return Err(status),
    };
    Ok(ws
        .protocols([protocol.to_owned()])
        .max_frame_size(FRAME)
        .max_message_size(FRAME)
        .on_upgrade(move |mut socket| async move {
            if let Some(permit) = permit {
                permit.send(Phone { socket, claim });
            } else {
                reject(&mut socket).await;
            }
        }))
}

async fn reject(socket: &mut WebSocket) {
    let _ = send(
        socket,
        Message::Close(Some(CloseFrame {
            code: 4401,
            reason: "Pair again".into(),
        })),
    )
    .await;
}

async fn send(socket: &mut WebSocket, message: Message) -> anyhow::Result<()> {
    timeout(Duration::from_secs(15), socket.send(message)).await??;
    Ok(())
}

// Text is reserved for fixed desktop control messages. The phone can only
// exchange opaque binary records. Never parse or log the encrypted payload.
async fn listen(
    mut worker: WebSocket,
    registration: &Registration,
    mut commands: mpsc::Receiver<Phone>,
) -> anyhow::Result<()> {
    send(&mut worker, Message::Text("ready".into())).await?;
    let mut heartbeat = interval(Duration::from_secs(15));
    let mut seen = Instant::now();
    let mut phone: Option<WebSocket> = None;
    let mut deadline = None;
    loop {
        let mut detach = false;
        tokio::select! {
            _ = async {tokio::time::sleep_until(deadline.unwrap()).await}, if deadline.is_some() => detach = true,
            _ = heartbeat.tick() => {
                anyhow::ensure!(seen.elapsed() < STALE);
                send(&mut worker, Message::Text("ping".into())).await?;
                if let Some(socket) = &mut phone {
                    detach = send(socket, Message::Ping(Bytes::new())).await.is_err();
                }
            }
            command = commands.recv(), if deadline.is_none() => {
                let Some(Phone {claim, mut socket}) = command else { return Ok(()) };
                if !registration.slot.accepts(claim) {
                    reject(&mut socket).await;
                    continue;
                }
                if phone.replace(socket).is_some() {
                    send(&mut worker, Message::Text("detach".into())).await?;
                }
                deadline = Some(Instant::now() + HANDSHAKE);
                let command = if claim { "claim" } else { "renew" };
                send(&mut worker, Message::Text(command.into())).await?;
            }
            message = worker.recv() => {
                seen = Instant::now();
                match message.transpose()? {
                    Some(Message::Pong(_) | Message::Ping(_)) => {}
                    Some(Message::Text(text)) if text == "pong" => {}
                    Some(Message::Text(text)) if text == "revoke" => return Ok(()),
                    Some(Message::Text(text)) if text == "paired" => {
                        registration.slot.paired.store(true, Ordering::Release);
                    }
                    Some(Message::Text(text)) if text == "attached" => deadline = None,
                    Some(Message::Text(text)) if text == "detached" || text == "denied" => {
                        if let Some(mut socket) = phone.take() && text == "denied" {
                            reject(&mut socket).await;
                        }
                        deadline = None;
                    }
                    Some(Message::Binary(bytes)) => {
                        if let Some(socket) = &mut phone {
                            detach = send(socket, Message::Binary(bytes)).await.is_err();
                        }
                    }
                    _ => anyhow::bail!("Desktop disconnected"),
                }
            }
            message = async { phone.as_mut().unwrap().recv().await }, if phone.is_some() => {
                match message {
                    Some(Ok(Message::Binary(bytes))) => send(&mut worker, Message::Binary(bytes)).await?,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => detach = true,
                }
            }
        }
        if detach {
            phone = None;
            deadline = None;
            send(&mut worker, Message::Text("detach".into())).await?;
        }
    }
}
