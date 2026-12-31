//! Ash collaboration v1 on the Cloud HTTP listener. State and credentials are
//! deliberately separate from the content catalog and device pairing.
mod calls;
mod channels;
mod config;
mod documents;
mod media;
mod meetings;

use anyhow::{Result, ensure};
use ash_collab::{SqliteRoomStore, channels::ChannelStore};
use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::any,
};
pub use config::Proxy;
pub use media::MediaMode;
use serde::de::DeserializeOwned;
use std::{env, path::Path, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::{Semaphore, watch};

pub const DATABASE: &str = "collaboration.sqlite3";
pub const TOKEN: &str = "collaboration.token";
const POLL_TIMEOUT: Duration = Duration::from_secs(25);
const EXTERNAL_HOST_RECHECK: Duration = Duration::from_millis(250);
const DOCUMENTS: &str = "/v1/document-collaboration/rooms/";

#[derive(Clone)]
pub struct Collaboration(Arc<Host>);

struct Host {
    proxy: Option<Proxy>,
    rooms: SqliteRoomStore,
    channels: ChannelStore,
    meetings: meetings::Meetings,
    calls: Option<calls::CallRuntime>,
    bootstrap: ash_secrets::SecretValue,
    origins: Vec<HeaderValue>,
    requests: Semaphore,
    polls: Semaphore,
    updates: watch::Sender<()>,
}

fn setting(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => anyhow::bail!("Invalid {name}"),
    }
}

pub fn valid_token(value: &str) -> bool {
    value.len() >= 32 && value.bytes().all(|b| b.is_ascii_graphic())
}

impl Collaboration {
    pub async fn open(dir: &Path, bootstrap: String) -> Result<Self> {
        ensure!(
            valid_token(&bootstrap),
            "Invalid collaboration bootstrap credential"
        );
        let settings = config::Config::load(dir)?;
        let media = media::Media::configured(dir, settings.livekit)?;
        let path = dir.join(DATABASE);
        let env_origins = setting("ASH_COLLABORATION_ALLOWED_ORIGIN")?.unwrap_or_default();
        let origins = env_origins
            .split(',')
            .chain(settings.allowed_origins.iter().map(String::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                ensure!(
                    s != "*" && s != "null",
                    "Expected an explicit collaboration origin"
                );
                Ok(HeaderValue::from_str(s)?)
            })
            .collect::<Result<Vec<_>>>()?;
        let rooms = SqliteRoomStore::open_at(&path)
            .await
            .map_err(anyhow::Error::msg)?;
        let channels = ChannelStore::open(&path).await?;
        let calls = match media {
            Some(media) => Some(calls::CallRuntime::open(&path, media).await?),
            None => None,
        };
        Ok(Self(Arc::new(Host {
            proxy: settings.proxy,
            rooms,
            channels,
            meetings: meetings::Meetings::open(&path).await?,
            calls,
            origins,
            bootstrap: ash_secrets::SecretValue::new(bootstrap.into_bytes()),
            requests: Semaphore::new(64),
            polls: Semaphore::new(48),
            updates: watch::Sender::new(()),
        })))
    }

    pub fn routes<S: Clone + Send + Sync + 'static>(&self) -> Router<S> {
        Router::new()
            .route("/v1/document-collaboration/rooms/{*action}", any(handle))
            .route("/v1/channels/{action}", any(handle))
            .route("/v1/calls/{action}", any(handle))
            .with_state(self.clone())
    }

    pub fn proxy(&self) -> Option<&Proxy> {
        self.0.proxy.as_ref()
    }

    /// None for external/disabled media or while the launcher owns the lock.
    pub fn managed_media_running(&self) -> Option<bool> {
        self.0.calls.as_ref()?.media.running()
    }

    pub fn calls_enabled(&self) -> bool {
        self.0.calls.is_some()
    }

    pub fn media_mode(&self) -> MediaMode {
        self.0
            .calls
            .as_ref()
            .map_or(MediaMode::Disabled, |c| c.media.mode())
    }

    pub async fn start_media(&self) {
        if let Some(calls) = &self.0.calls
            && let Err(error) = calls.media.ensure_running().await
        {
            eprintln!("LiveKit unavailable at startup, will retry: {error:#}");
        }
    }

    pub async fn supervise_media(&self) {
        let Some(calls) = &self.0.calls else { return };
        let mut delay = 1;
        loop {
            tokio::time::sleep(Duration::from_secs(delay)).await;
            match calls.media.ensure_running().await {
                Ok(()) => delay = 1,
                Err(error) => {
                    delay = (delay * 2).min(30);
                    eprintln!("LiveKit unavailable, retrying in {delay}s: {error:#}");
                }
            }
        }
    }

    pub async fn recover(&self) {
        let Some(calls) = &self.0.calls else { return };
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // The store keeps unfinished operations durable across failed attempts.
            let _ = self.0.meetings.recover(&calls.media).await;
            let _ = calls.recover(&self.0.updates).await;
        }
    }

    pub async fn shutdown(&self) {
        if let Some(calls) = &self.0.calls {
            calls.media.shutdown().await;
        }
    }
}

struct Input<'a> {
    method: Method,
    uri: Uri,
    token: &'a str,
    bootstrap: bool,
    body: Bytes,
    json: bool,
}

impl Input<'_> {
    fn decode<T: DeserializeOwned>(&self) -> Option<T> {
        if !self.json {
            return None;
        }
        serde_json::from_slice(&self.body).ok()
    }

    fn cursor(&self, key: &str) -> Option<u64> {
        let (name, raw) = self.uri.query()?.split_once('=')?;
        let value = raw.parse::<u64>().ok()?;
        (name == key && value <= 9_007_199_254_740_991).then_some(value)
    }
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
    )
        .into_response()
}

async fn handle(State(service): State<Collaboration>, req: Request) -> Response {
    let host = &*service.0;
    let mut origins = req.headers().get_all(header::ORIGIN).iter();
    let origin = origins.next().cloned();
    if origins.next().is_some() || origin.as_ref().is_some_and(|v| !host.origins.contains(v)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = if req.method() == Method::OPTIONS {
        (
            StatusCode::NO_CONTENT,
            [
                (
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    "authorization, content-type",
                ),
                (header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, OPTIONS"),
                (header::ACCESS_CONTROL_MAX_AGE, "600"),
            ],
        )
            .into_response()
    } else {
        dispatch(host, req).await
    };
    if let Some(origin) = origin {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    response
}

async fn dispatch(host: &Host, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let mut auth = parts.headers.get_all(header::AUTHORIZATION).iter();
    let Some(token) = auth
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty())
    else {
        return unauthorized();
    };
    if auth.next().is_some() {
        return unauthorized();
    }
    let Ok(_permit) = host.requests.try_acquire() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let path = parts.uri.path();
    let _poll = if parts.method == Method::GET
        && ["/watch", "/updates", "/presence"]
            .iter()
            .any(|s| path.ends_with(s))
    {
        let Ok(permit) = host.polls.try_acquire() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        Some(permit)
    } else {
        None
    };
    let limit = if path.starts_with("/v1/calls/") {
        16 * 1024
    } else {
        12 * 1024 * 1024
    };
    let Ok(body) = to_bytes(body, limit).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let input = Input {
        method: parts.method,
        uri: parts.uri,
        body,
        token,
        bootstrap: bool::from(token.as_bytes().ct_eq(host.bootstrap.expose())),
        json: parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(';').next() == Some("application/json")),
    };
    let path = input.uri.path();
    if matches!(
        path,
        "/v1/calls/meeting"
            | "/v1/channels/meetings"
            | "/v1/channels/meeting-minutes"
            | "/v1/channels/meeting-assignment"
    ) {
        meetings::handle(host, &input).await
    } else if path.starts_with("/v1/channels/") {
        channels::handle(host, &input).await
    } else if path.starts_with("/v1/calls/") {
        calls::handle(host, &input).await
    } else {
        documents::handle(host, &input)
            .await
            .unwrap_or_else(IntoResponse::into_response)
    }
}
