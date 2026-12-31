//! The wire format is shared with Ash's standalone local call host.
use ash_cloud_collaboration_api::{
    DOCUMENTS, EXTERNAL_HOST_RECHECK, Input, POLL_TIMEOUT, unauthorized,
};
use ash_collab::SqliteRoomStore;
use tokio::sync::watch;

pub struct Documents {
    rooms: SqliteRoomStore,
    updates: watch::Sender<()>,
}
impl Documents {
    pub async fn open(path: &std::path::Path, updates: watch::Sender<()>) -> anyhow::Result<Self> {
        Ok(Self {
            rooms: SqliteRoomStore::open_at(path)
                .await
                .map_err(anyhow::Error::msg)?,
            updates,
        })
    }
}
use ash_collab::{
    RoomOpenParams, RoomPrincipal, RoomReplay, RoomRole, RoomStatusParams, RoomSubmitParams,
    RoomSubmitResult,
};
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use tokio::time::{Instant, timeout};

pub enum Error {
    Unauthorized,
    Bad(&'static str),
    Domain(String),
}

impl From<String> for Error {
    fn from(e: String) -> Self {
        Self::Domain(e)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            Self::Unauthorized => return unauthorized(),
            Self::Bad(message) => (StatusCode::BAD_REQUEST, *message),
            Self::Domain(e) if e.starts_with("Collaboration database") => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "The collaboration server could not process the request",
            ),
            Self::Domain(e) if e.contains("does not exist") => (StatusCode::NOT_FOUND, e.as_str()),
            Self::Domain(e)
                if e.contains("not a room member")
                    || e.contains("read-only")
                    || e.starts_with("Only collaboration room owners")
                    || e.contains("cannot revoke themselves") =>
            {
                (StatusCode::FORBIDDEN, e.as_str())
            }
            Self::Domain(e) => (StatusCode::UNPROCESSABLE_ENTITY, e.as_str()),
        };
        (status, Json(json!({"error":message}))).into_response()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Invite {
    room_id: String,
    display_name: String,
    role: RoomRole,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    room_id: String,
    principal_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Presence {
    room_id: String,
    client_id: String,
    selection: Option<String>,
}

async fn principal(
    host: &Documents,
    input: &Input<'_>,
    id: Option<&str>,
) -> Result<RoomPrincipal, Error> {
    if input.bootstrap && !id.is_some_and(|s| s.starts_with("channel-notes-")) {
        let owner = RoomPrincipal {
            id: "server-admin".into(),
            display_name: "Server administrator".into(),
        };
        if let Some(id) = id {
            host.rooms.initialize_owner_if_unowned(id, &owner).await?;
        }
        return Ok(owner);
    }
    let id = id.ok_or(Error::Unauthorized)?;
    host.rooms
        .principal_for_access_token(id, input.token)
        .await?
        .ok_or(Error::Unauthorized)
}

fn decode<T: DeserializeOwned>(input: &Input<'_>) -> Result<T, Error> {
    input
        .decode()
        .ok_or(Error::Bad("Invalid collaboration room request"))
}

pub async fn handle(host: &Documents, input: &Input<'_>) -> Result<Response, Error> {
    let action = input.uri.path().strip_prefix(DOCUMENTS).unwrap_or_default();
    let rooms = &host.rooms;
    let response = match (input.method.as_str(), action) {
        ("POST", "open") => {
            let p: RoomOpenParams = decode(input)?;
            let who = principal(host, input, p.room_id.as_deref()).await?;
            let result = rooms.open_as(&who, p).await?;
            let role = rooms.room_role_as(&who, &result.snapshot.room_id).await?;
            Json(json!({
                "clientId": result.client_id, "principalId": who.id, "schemaId": result.schema_id,
                "snapshot": result.snapshot, "canEdit": role.can_submit(),
                "canManageMembers": role.can_manage_members(),
            }))
            .into_response()
        }
        ("POST", "status") => {
            let p: RoomStatusParams = decode(input)?;
            let who = principal(host, input, Some(&p.room_id)).await?;
            Json(rooms.status_as(Some(&who), p).await?).into_response()
        }
        ("POST", "submit") => {
            let p: RoomSubmitParams = decode(input)?;
            let who = principal(host, input, Some(&p.room_id)).await?;
            let result = rooms.submit_as(&who, p).await?;
            if matches!(result, RoomSubmitResult::Accepted { .. }) {
                host.updates.send_replace(());
            }
            Json(result).into_response()
        }
        ("POST", "invites") => {
            let p: Invite = decode(input)?;
            let who = principal(host, input, Some(&p.room_id)).await?;
            let invite = rooms
                .create_invite(&p.room_id, &who, &p.display_name, p.role)
                .await?;
            (StatusCode::CREATED, Json(invite)).into_response()
        }
        ("POST", "members/revoke" | "members/rotate-token") => {
            let p: Member = decode(input)?;
            let who = principal(host, input, Some(&p.room_id)).await?;
            if action == "members/revoke" {
                rooms
                    .revoke_member(&p.room_id, &who, &p.principal_id)
                    .await?;
                host.updates.send_replace(());
                StatusCode::NO_CONTENT.into_response()
            } else {
                let result = rooms
                    .rotate_member_access_token(&p.room_id, &who, &p.principal_id)
                    .await?;
                host.updates.send_replace(());
                Json(result).into_response()
            }
        }
        ("POST", "presence") => {
            let p: Presence = decode(input)?;
            let who = principal(host, input, Some(&p.room_id)).await?;
            rooms
                .update_presence_as(&who, &p.room_id, &p.client_id, p.selection.as_deref())
                .await?;
            host.updates.send_replace(());
            StatusCode::NO_CONTENT.into_response()
        }
        ("GET", _) => read(host, input, action).await?,
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    Ok(response)
}

async fn read(host: &Documents, input: &Input<'_>, action: &str) -> Result<Response, Error> {
    let Some((id, kind @ ("audit" | "members" | "updates" | "presence"))) = action.split_once('/')
    else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let who = principal(host, input, Some(id)).await?;
    let rooms = &host.rooms;
    let cursor = match kind {
        "audit" => {
            return Ok(Json(json!({"events":rooms.audit_events(id,&who).await?})).into_response());
        }
        "members" => {
            return Ok(Json(json!({"members":rooms.list_members(id,&who).await?})).into_response());
        }
        "presence" => input.cursor("afterGeneration").ok_or(Error::Bad(
            "afterGeneration must be a non-negative safe integer",
        ))?,
        _ => input.cursor("afterVersion").ok_or(Error::Bad(
            "afterVersion must be a non-negative safe integer",
        ))?,
    };
    let deadline = Instant::now() + POLL_TIMEOUT;
    let mut updates = host.updates.subscribe();
    loop {
        if kind == "presence" {
            let replay = rooms.replay_presence_as(&who, id, cursor).await?;
            if replay.generation != cursor || Instant::now() >= deadline {
                return Ok(Json(replay).into_response());
            }
        } else {
            match rooms.replay_as(&who, id, cursor).await? {
                RoomReplay::Updates(changes) if changes.is_empty() && Instant::now() < deadline => {
                }
                RoomReplay::Updates(changes) => {
                    return Ok(Json(json!({"status":"updates","updates":changes})).into_response());
                }
                RoomReplay::Resync(snapshot) => {
                    return Ok(Json(json!({"status":"resync","snapshot":snapshot})).into_response());
                }
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let _ = timeout(remaining.min(EXTERNAL_HOST_RECHECK), updates.changed()).await;
        // The role can stay unchanged while a token rotates during a long poll.
        if !input.bootstrap && principal(host, input, Some(id)).await?.id != who.id {
            return Err(Error::Unauthorized);
        }
    }
}
pub mod admin;
