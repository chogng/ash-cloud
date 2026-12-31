//! Space membership and resource grants. Call startup is provided by the host.
use ash_cloud_collaboration_api::{ChannelAccess, ChannelMember, Input, OpenCall, OpenError};
use ash_collab::channels::{self, ChannelResourceParams, ChannelStore};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use tokio::sync::watch;

pub struct Channels {
    store: ChannelStore,
    updates: watch::Sender<()>,
}
impl Channels {
    pub async fn open(path: &std::path::Path, updates: watch::Sender<()>) -> anyhow::Result<Self> {
        Ok(Self {
            store: ChannelStore::open(path).await?,
            updates,
        })
    }
}

#[async_trait::async_trait]
impl ChannelAccess for Channels {
    async fn grant(
        &self,
        token: &str,
        space_id: String,
        channel_id: String,
    ) -> anyhow::Result<String> {
        let account = ChannelCredential::parse(token.into())?;
        Ok(self
            .store
            .resource(
                &account,
                ChannelResourceParams {
                    space_id,
                    channel_id,
                },
                ChannelResourceKind::Call,
            )
            .await?
            .credential)
    }
    async fn identity(
        &self,
        db: &mut SqliteConnection,
        token: &str,
    ) -> anyhow::Result<(String, ChannelMember)> {
        let digest = format!("{:x}", Sha256::digest(token.as_bytes()));
        Ok(
            channels::resource_identity(db, &digest, ChannelResourceKind::Call)
                .await?
                .ok_or(ChannelError::Denied)?,
        )
    }
    async fn members(
        &self,
        db: &mut SqliteConnection,
        call: &str,
    ) -> anyhow::Result<Vec<ChannelMember>> {
        Ok(channels::resource_members(db, call)
            .await?
            .ok_or(ChannelError::Denied)?)
    }
}

use ash_collab::channels::{
    ChannelCreate, ChannelCredential, ChannelEditParams, ChannelError, ChannelInvite,
    ChannelResourceKind,
};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub async fn handle(
    host: &Channels,
    calls: Option<&dyn OpenCall>,
    request: &Input<'_>,
) -> Response {
    match dispatch(host, calls, request, request.uri.path()).await {
        Ok(body) => Json(body).into_response(),
        Err(error) => failure(error),
    }
}
fn failure(error: ChannelError) -> Response {
    let (status, code) = match error {
        ChannelError::Invalid => (StatusCode::BAD_REQUEST, "invalidInput"),
        ChannelError::Denied => (StatusCode::FORBIDDEN, "accessDenied"),
        ChannelError::Conflict => (StatusCode::CONFLICT, "revisionConflict"),
        ChannelError::Storage => (StatusCode::INTERNAL_SERVER_ERROR, "storageFailure"),
        ChannelError::Transport => (StatusCode::SERVICE_UNAVAILABLE, "transportFailure"),
    };
    (status, Json(json!({"error":{"code":code}}))).into_response()
}

async fn dispatch(
    host: &Channels,
    calls: Option<&dyn OpenCall>,
    request: &Input<'_>,
    path: &str,
) -> Result<Value, ChannelError> {
    let token = request.token;
    let snapshot = if request.method == "POST" && path == "/v1/channels/create" {
        if !request.bootstrap {
            return Err(ChannelError::Denied);
        }
        let params: ChannelCreate =
            serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
        host.store
            .create(
                &ChannelCredential::parse(params.credential)?,
                &params.name,
                &params.member_name,
            )
            .await?
    } else {
        let credential =
            ChannelCredential::parse(token.into()).map_err(|_| ChannelError::Denied)?;
        if request.method == "POST" && path == "/v1/channels/messages" {
            let params =
                serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
            return serde_json::to_value(host.store.messages(&credential, params).await?)
                .map_err(|_| ChannelError::Storage);
        }
        if request.method == "POST" && matches!(path, "/v1/channels/notes" | "/v1/channels/call") {
            let params =
                serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
            let kind = if path.ends_with("/notes") {
                ChannelResourceKind::Notes
            } else {
                ChannelResourceKind::Call
            };
            if path.ends_with("/call") && calls.is_none() {
                return Err(ChannelError::Transport);
            }
            let access = host.store.resource(&credential, params, kind).await?;
            if path.ends_with("/call") {
                calls
                    .as_ref()
                    .ok_or(ChannelError::Transport)?
                    .open_channel(&access.credential)
                    .await
                    .map_err(|e| match e {
                        OpenError::Denied => ChannelError::Denied,
                        OpenError::Storage => ChannelError::Storage,
                        OpenError::Unavailable => ChannelError::Transport,
                    })?;
                host.updates.send_replace(());
            }
            return serde_json::to_value(access).map_err(|_| ChannelError::Storage);
        }
        match (request.method.as_str(), path) {
            ("GET", "/v1/channels/read") => host.store.read(&credential).await?,
            ("POST", "/v1/channels/edit") => {
                let edit: ChannelEditParams =
                    serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
                let result = host.store.edit(&credential, edit).await?;
                host.updates.send_replace(());
                result
            }
            ("POST", "/v1/channels/invite") => {
                let invite: ChannelInvite =
                    serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
                host.store.invite(&credential, invite).await?
            }
            _ => return Err(ChannelError::Invalid),
        }
    };
    serde_json::to_value(snapshot).map_err(|_| ChannelError::Storage)
}
pub mod admin;
