//! Ash collaboration v1 on the Cloud HTTP listener. State and credentials are
//! deliberately separate from the content catalog and device pairing.
mod admin;
mod config;
use anyhow::{Result, ensure};
use ash_cloud_call as calls;
use ash_cloud_channel as channels;
use ash_cloud_collab as documents;
use ash_cloud_collaboration_api::{CallAccess, Input, OpenCall, RecorderMedia, unauthorized};
use ash_cloud_media as media;
use ash_cloud_meeting as meetings;
use axum::{
    Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
pub use config::Proxy;
pub use media::MediaMode;

use std::{env, path::Path, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::{Semaphore, watch};

pub const DATABASE: &str = "collaboration.sqlite3";
pub const TOKEN: &str = "collaboration.token";
#[derive(Clone)]
pub struct Collaboration(Arc<Host>);

struct Host {
    proxy: Option<Proxy>,
    rooms: documents::Documents,
    channels: channels::Channels,
    media: Option<Arc<media::Media>>,
    meetings: meetings::Meetings,
    calls: Option<calls::CallRuntime>,
    bootstrap: ash_secrets::SecretValue,
    origins: std::sync::RwLock<Vec<HeaderValue>>,
    file: tokio::sync::Mutex<config::HostFile>,
    monitor: tokio::sync::Mutex<sqlx::SqliteConnection>,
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
        let (settings, file) = config::HostFile::load(dir)?;
        let media = media::Media::configured(dir, settings.livekit)?.map(Arc::new);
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
        let updates = watch::Sender::new(());
        let rooms = documents::Documents::open(&path, updates.clone()).await?;
        let channels = channels::Channels::open(&path, updates.clone()).await?;
        let calls = match &media {
            Some(media) => {
                Some(calls::CallRuntime::open(&path, media.clone(), updates.clone()).await?)
            }
            None => None,
        };
        Ok(Self(Arc::new(Host {
            proxy: settings.proxy,
            rooms,
            channels,
            meetings: meetings::Meetings::open(&path).await?,
            calls,
            media,
            origins: std::sync::RwLock::new(origins),
            file: tokio::sync::Mutex::new(file),
            monitor: tokio::sync::Mutex::new({
                use sqlx::Connection;
                sqlx::SqliteConnection::connect_with(
                    &sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(&path)
                        .read_only(true)
                        .busy_timeout(Duration::from_secs(3)),
                )
                .await?
            }),
            bootstrap: ash_secrets::SecretValue::new(bootstrap.into_bytes()),
            requests: Semaphore::new(64),
            polls: Semaphore::new(48),
            updates,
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
        self.0.media.as_ref()?.running()
    }

    pub fn calls_enabled(&self) -> bool {
        self.0.calls.is_some()
    }

    pub fn media_mode(&self) -> MediaMode {
        self.0
            .media
            .as_ref()
            .map_or(MediaMode::Disabled, |m| m.mode())
    }

    pub async fn start_media(&self) {
        if let Some(media) = &self.0.media
            && let Err(error) = media.ensure_running().await
        {
            eprintln!("LiveKit unavailable at startup, will retry: {error:#}");
        }
    }

    pub async fn supervise_media(&self) {
        let Some(media) = &self.0.media else { return };
        let mut delay = 1;
        loop {
            tokio::time::sleep(Duration::from_secs(delay)).await;
            match media.ensure_running().await {
                Ok(()) => delay = 1,
                Err(error) => {
                    delay = (delay * 2).min(30);
                    eprintln!("LiveKit unavailable, retrying in {delay}s: {error:#}");
                }
            }
        }
    }

    pub async fn recover(&self) {
        let (Some(media), Some(calls)) = (self.0.media.as_deref(), self.0.calls.as_ref()) else {
            return;
        };
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // The store keeps unfinished operations durable across failed attempts.
            let _ = self.0.meetings.recover(calls, media).await;
            let _ = calls.recover().await;
        }
    }

    pub async fn shutdown(&self) {
        if let Some(media) = &self.0.media {
            media.shutdown().await;
        }
    }
}

async fn handle(State(service): State<Collaboration>, req: Request) -> Response {
    let host = &*service.0;
    let mut origins = req.headers().get_all(header::ORIGIN).iter();
    let origin = origins.next().cloned();
    if origins.next().is_some()
        || origin
            .as_ref()
            .is_some_and(|v| !host.origins.read().is_ok_and(|values| values.contains(v)))
    {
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
        meetings::handle(
            &meetings::Context {
                channels: &host.channels,
                meetings: &host.meetings,
                updates: &host.updates,
                calls: host
                    .calls
                    .as_ref()
                    .zip(host.media.as_deref())
                    .map(|(c, m)| (c as &dyn CallAccess, m as &dyn RecorderMedia)),
            },
            &input,
        )
        .await
    } else if path.starts_with("/v1/channels/") {
        channels::handle(
            &host.channels,
            host.calls.as_ref().map(|c| c as &dyn OpenCall),
            &input,
        )
        .await
    } else if path.starts_with("/v1/calls/") {
        calls::handle(host.calls.as_ref(), &host.meetings, &input).await
    } else {
        documents::handle(&host.rooms, &input)
            .await
            .unwrap_or_else(IntoResponse::into_response)
    }
}
