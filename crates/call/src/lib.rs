//! Durable call operations, per-room serialization and media reconciliation.
use ash_cloud_collaboration_api::{
    CallAccess, CallEvents, CallMedia, EXTERNAL_HOST_RECHECK, Input, OpenCall, OpenError,
    POLL_TIMEOUT,
};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use call::{CallError, CallRole, CallSnapshot, CallStore, MediaState, MemberCredential};
use sqlx::SqliteConnection;
use tokio::sync::watch;

use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub struct CallRuntime {
    store: CallStore,
    media: Arc<dyn CallMedia>,
    updates: watch::Sender<()>,
    // A room operation and its durable completion cannot race another room operation.
    operations: Mutex<std::collections::HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
}

impl CallRuntime {
    pub async fn open(
        path: &Path,
        media: Arc<dyn CallMedia>,
        updates: watch::Sender<()>,
    ) -> Result<Self, CallError> {
        Ok(Self {
            store: CallStore::open(path).await?,
            media,
            updates,
            operations: Mutex::new(std::collections::HashMap::new()),
        })
    }

    fn operation_lock(&self, key: &str) -> Result<Arc<tokio::sync::Mutex<()>>, Failure> {
        let mut locks = self.operations.lock().map_err(|_| CallError::Storage)?;
        locks.retain(|_, value| value.strong_count() > 0);
        if let Some(lock) = locks.get(key).and_then(std::sync::Weak::upgrade) {
            return Ok(lock);
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(key.to_owned(), Arc::downgrade(&lock));
        Ok(lock)
    }

    pub async fn recover(&self) -> Result<(), Failure> {
        self.store.refresh_channels().await?;
        for pending in self.store.pending_media().await? {
            let lock = self.operation_lock(&pending.id)?;
            // A foreground operation owns its own completion. Never hold up
            // recovery of other rooms while it is making an administrative request.
            let Ok(_operation) = lock.try_lock() else {
                continue;
            };
            // The scan precedes the lock. Reload to avoid replaying a rotation
            // that a foreground request has already completed.
            let Some(current) = self
                .store
                .pending_media()
                .await?
                .into_iter()
                .find(|call| call.id == pending.id)
            else {
                continue;
            };
            if self.reconcile(current).await.is_ok() {
                self.updates.send_replace(());
            }
        }
        Ok(())
    }

    async fn reconcile(&self, snapshot: CallSnapshot) -> Result<CallSnapshot, Failure> {
        match &snapshot.media_state {
            MediaState::Preparing => self.media.create_room(&snapshot.media_room).await?,
            MediaState::Rotating { previous_room } => {
                let service = &self.media;
                service.delete_room(previous_room).await?;
                service.create_room(&snapshot.media_room).await?;
            }
            MediaState::Closing => self.media.delete_room(&snapshot.media_room).await?,
            MediaState::Ready | MediaState::Closed => return Ok(snapshot),
        }
        self.store
            .media_completed(&snapshot.id, snapshot.revision)
            .await
            .map_err(Failure::from)
    }
}
#[async_trait::async_trait]
impl OpenCall for CallRuntime {
    async fn open_channel(&self, credential: &str) -> Result<(), OpenError> {
        let map = |error| match error {
            CallError::Denied => OpenError::Denied,
            _ => OpenError::Unavailable,
        };
        let credential = MemberCredential::parse(credential.into()).map_err(map)?;
        let snapshot = self.store.open_channel(&credential).await.map_err(map)?;
        let lock = self
            .operation_lock(&snapshot.id)
            .map_err(|_| OpenError::Storage)?;
        let _operation = lock.lock().await;
        self.reconcile(self.store.read(&credential).await.map_err(map)?)
            .await
            .map_err(|_| OpenError::Unavailable)?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    operation_id: String,
    owner_credential: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Invite {
    operation_id: String,
    revision: u64,
    member_credential: String,
    role: CallRole,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Remove {
    operation_id: String,
    revision: u64,
    member_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct End {
    operation_id: String,
    revision: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Join {
    device_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Device {
    operation_id: String,
    revision: u64,
    device_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Role {
    operation_id: String,
    revision: u64,
    member_id: String,
    role: CallRole,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    operation_id: String,
    revision: u64,
    change: call::CallDocumentChange,
}

pub enum Failure {
    Domain(CallError),
    Media,
}
impl From<CallError> for Failure {
    fn from(value: CallError) -> Self {
        Self::Domain(value)
    }
}
impl From<anyhow::Error> for Failure {
    fn from(_: anyhow::Error) -> Self {
        Self::Media
    }
}

pub async fn handle(
    runtime: Option<&CallRuntime>,
    events: &dyn CallEvents,
    request: &Input<'_>,
) -> Response {
    let Some(runtime) = runtime else {
        return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"error":{"code":"mediaUnavailable","message":"No media deployment is configured"}}))).into_response();
    };
    match dispatch(runtime, events, request, request.uri.path()).await {
        Ok(result) => Json(result).into_response(),
        Err(error) => {
            let (status, code) = match error {
                Failure::Domain(CallError::Invalid) => (StatusCode::BAD_REQUEST, "invalidInput"),
                Failure::Domain(CallError::Denied) => (StatusCode::FORBIDDEN, "accessDenied"),
                Failure::Domain(CallError::Conflict) => (StatusCode::CONFLICT, "revisionConflict"),
                Failure::Domain(CallError::NotReady) => (StatusCode::CONFLICT, "mediaNotReady"),
                Failure::Domain(CallError::Storage) => {
                    (StatusCode::INTERNAL_SERVER_ERROR, "storageFailure")
                }
                Failure::Domain(CallError::Transport | CallError::Deployment) | Failure::Media => {
                    (StatusCode::SERVICE_UNAVAILABLE, "mediaUnavailable")
                }
            };
            (
                status,
                Json(json!({"error":{"code":code,"message":"Call operation did not complete"}})),
            )
                .into_response()
        }
    }
}

async fn dispatch(
    runtime: &CallRuntime,
    events: &dyn CallEvents,
    request: &Input<'_>,
    path: &str,
) -> Result<Value, Failure> {
    let token = request.token;
    let (credential, create) = if path == "/v1/calls/create" && request.method == "POST" {
        if !request.bootstrap {
            return Err(CallError::Denied.into());
        }
        let params: Create = decode(request)?;
        (
            MemberCredential::parse(params.owner_credential)?,
            Some(params.operation_id),
        )
    } else {
        (
            MemberCredential::parse(token.into()).map_err(|_| CallError::Denied)?,
            None,
        )
    };
    let key = if let Some(operation) = create {
        runtime.store.create(&credential, &operation).await?.id
    } else {
        runtime.store.read(&credential).await?.id
    };
    if request.method == "GET" && path == "/v1/calls/watch" {
        let revision = request.cursor("afterRevision").ok_or(CallError::Invalid)?;
        let mut updates = runtime.updates.subscribe();
        let started = std::time::Instant::now();
        loop {
            let snapshot = runtime.store.read(&credential).await?;
            if snapshot.revision != revision || started.elapsed() >= POLL_TIMEOUT {
                return serde_json::to_value(snapshot).map_err(|_| CallError::Storage.into());
            }
            let _ = tokio::time::timeout(EXTERNAL_HOST_RECHECK, updates.changed()).await;
        }
    }
    let lock = runtime.operation_lock(&key)?;
    let _operation = lock.lock().await;
    let snapshot = match (request.method.as_str(), path) {
        ("POST", "/v1/calls/create") | ("GET", "/v1/calls/read") => {
            runtime.store.read(&credential).await?
        }
        ("POST", "/v1/calls/invite") => {
            let params: Invite = decode(request)?;
            runtime
                .store
                .invite(
                    &credential,
                    &params.operation_id,
                    params.revision,
                    &MemberCredential::parse(params.member_credential)?,
                    params.role,
                )
                .await?
        }
        ("POST", "/v1/calls/documents") => {
            let params: Document = decode(request)?;
            runtime
                .store
                .update_document(
                    &credential,
                    &params.operation_id,
                    params.revision,
                    &params.change,
                )
                .await?
        }
        ("POST", "/v1/calls/remove") => {
            let params: Remove = decode(request)?;
            runtime
                .store
                .remove_member(
                    &credential,
                    &params.operation_id,
                    params.revision,
                    &params.member_id,
                )
                .await?
        }
        ("POST", "/v1/calls/end") => {
            let params: End = decode(request)?;
            runtime
                .store
                .end(&credential, &params.operation_id, params.revision)
                .await?
        }
        ("POST", "/v1/calls/role") => {
            let params: Role = decode(request)?;
            runtime
                .store
                .set_role(
                    &credential,
                    &params.operation_id,
                    params.revision,
                    &params.member_id,
                    params.role,
                )
                .await?
        }
        ("POST", "/v1/calls/join") => {
            let grant = runtime
                .store
                .join(&credential, &decode::<Join>(request)?.device_id)
                .await?;
            if grant.call.channel_id.is_some() {
                events
                    .register(
                        &grant.call.id,
                        grant.call.media_epoch,
                        &grant.participant_id,
                        &grant.member.id,
                        grant.microphone,
                    )
                    .await
                    .map_err(|_| CallError::Storage)?;
            }
            let ticket = runtime
                .media
                .join(
                    &grant.call.media_room,
                    &grant.participant_id,
                    grant.microphone,
                    grant.member.role.can_share_screen(),
                )
                .await?;
            return Ok(
                json!({"call":grant.call,"member":grant.member,"microphone":grant.microphone,"participantId":ticket.participant_id,"serverUrl":ticket.server_url,"participantToken":ticket.token,"expiresAt":ticket.expires_at}),
            );
        }
        ("POST", "/v1/calls/device") => {
            let params: Device = decode(request)?;
            runtime
                .store
                .select_device(
                    &credential,
                    &params.operation_id,
                    params.revision,
                    &params.device_id,
                )
                .await?
        }
        _ => return Err(CallError::Invalid.into()),
    };
    if snapshot.media_state == MediaState::Closing {
        events
            .finish(&snapshot.id)
            .await
            .map_err(|_| CallError::Storage)?;
    }
    let snapshot = runtime.reconcile(snapshot).await?;
    runtime.updates.send_replace(());
    serde_json::to_value(snapshot).map_err(|_| CallError::Storage.into())
}

fn decode<T: serde::de::DeserializeOwned>(request: &Input<'_>) -> Result<T, Failure> {
    request.decode().ok_or(CallError::Invalid.into())
}

#[async_trait::async_trait]
impl CallAccess for CallRuntime {
    async fn read(&self, token: &str) -> anyhow::Result<CallSnapshot> {
        Ok(self
            .store
            .read(&MemberCredential::parse(token.into())?)
            .await?)
    }
    fn operation_lock(&self, key: &str) -> anyhow::Result<Arc<tokio::sync::Mutex<()>>> {
        self.operation_lock(key)
            .map_err(|_| CallError::Storage.into())
    }
    async fn snapshot(
        &self,
        db: &mut SqliteConnection,
        call_id: &str,
    ) -> anyhow::Result<CallSnapshot> {
        let row = sqlx::query("SELECT snapshot FROM media_calls WHERE id=?")
            .bind(call_id)
            .fetch_one(db)
            .await?;
        Ok(serde_json::from_str(&sqlx::Row::try_get::<String, _>(
            &row, 0,
        )?)?)
    }

    // Invalidate the room itself on explicit withdrawal. Removing a participant
    // alone leaves a previously issued self-hosted LiveKit ticket usable.
    async fn rotate(
        &self,
        db: &mut SqliteConnection,
        mut call: CallSnapshot,
    ) -> anyhow::Result<()> {
        call.media_state = MediaState::Rotating {
            previous_room: call.media_room.clone(),
        };
        call.media_epoch = call.media_epoch.checked_add(1).ok_or(CallError::Conflict)?;
        call.revision = call.revision.checked_add(1).ok_or(CallError::Conflict)?;
        call.media_room = MemberCredential::generate().expose().to_owned();
        sqlx::query("UPDATE media_calls SET snapshot=? WHERE id=?")
            .bind(serde_json::to_string(&call)?)
            .bind(&call.id)
            .execute(db)
            .await?;
        Ok(())
    }
}
pub mod admin;
