use super::{Host, Input};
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

pub(super) async fn handle(host: &Host, request: &Input<'_>) -> Response {
    match dispatch(host, request, request.uri.path()).await {
        Ok(body) => Json(body).into_response(),
        Err(error) => {
            let (status, code) = match error {
                ChannelError::Invalid => (StatusCode::BAD_REQUEST, "invalidInput"),
                ChannelError::Denied => (StatusCode::FORBIDDEN, "accessDenied"),
                ChannelError::Conflict => (StatusCode::CONFLICT, "revisionConflict"),
                ChannelError::Storage => (StatusCode::INTERNAL_SERVER_ERROR, "storageFailure"),
                ChannelError::Transport => (StatusCode::SERVICE_UNAVAILABLE, "transportFailure"),
            };
            (status, Json(json!({"error":{"code":code}}))).into_response()
        }
    }
}

async fn dispatch(host: &Host, request: &Input<'_>, path: &str) -> Result<Value, ChannelError> {
    let token = request.token;
    let snapshot = if request.method == "POST" && path == "/v1/channels/create" {
        if !request.bootstrap {
            return Err(ChannelError::Denied);
        }
        let params: ChannelCreate =
            serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
        host.channels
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
            return serde_json::to_value(host.channels.messages(&credential, params).await?)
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
            if path.ends_with("/call") && host.calls.is_none() {
                return Err(ChannelError::Transport);
            }
            let access = host.channels.resource(&credential, params, kind).await?;
            if path.ends_with("/call") {
                host.calls
                    .as_ref()
                    .ok_or(ChannelError::Transport)?
                    .open_channel(&access.credential)
                    .await?;
                host.updates.send_replace(());
            }
            return serde_json::to_value(access).map_err(|_| ChannelError::Storage);
        }
        match (request.method.as_str(), path) {
            ("GET", "/v1/channels/read") => host.channels.read(&credential).await?,
            ("POST", "/v1/channels/edit") => {
                let edit: ChannelEditParams =
                    serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
                let result = host.channels.edit(&credential, edit).await?;
                host.updates.send_replace(());
                result
            }
            ("POST", "/v1/channels/invite") => {
                let invite: ChannelInvite =
                    serde_json::from_slice(&request.body).map_err(|_| ChannelError::Invalid)?;
                host.channels.invite(&credential, invite).await?
            }
            _ => return Err(ChannelError::Invalid),
        }
    };
    serde_json::to_value(snapshot).map_err(|_| ChannelError::Storage)
}
