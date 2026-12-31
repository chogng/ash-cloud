//! Mounted exclusively inside the server's local master middleware.
//! Metadata uses an independent read-only transaction. A master never
//! becomes a space member or room owner by inspecting the installation.
use super::*;
use ash_cloud_collaboration_api::{DOCUMENTS, Page};
use axum::{
    Json,
    extract::{Path as Route, Query},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Connection;

impl Collaboration {
    pub fn admin_routes<S: Clone + Send + Sync + 'static>(&self) -> Router<S> {
        Router::new()
            .route("/v1/admin/collaboration/{section}", get(list))
            .route("/v1/admin/collaboration/manage", post(manage))
            .with_state(self.clone())
    }
    pub async fn clean_meetings(&self) -> Result<()> {
        self.0.meetings.clean().await
    }
}

type Reply = std::result::Result<Response, StatusCode>;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const FAILURE: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;
const STALE: StatusCode = StatusCode::CONFLICT;

async fn list(
    State(service): State<Collaboration>,
    Route(section): Route<String>,
    Query(p): Query<Page>,
) -> Reply {
    let host = &service.0;
    match (section.as_str(), p.filter.as_str()) {
        ("channels", "")
        | ("documents", "" | "notes" | "standalone")
        | ("meetings", "" | "active" | "ended")
        | ("calls", "" | "open" | "closed") => {}
        ("media", "") => {
            let mut report = match host.media.as_ref() {
                Some(media) => media.diagnostics().await,
                None => json!({"mode":"disabled","state":"disabled"}),
            };
            report["editable"] = json!(host.file.lock().await.managed);
            return Ok(Json(report).into_response());
        }
        _ => return Err(BAD),
    }
    let usage = if section == "calls"
        && let Some(media) = host.media.as_ref()
    {
        media.usage().await.ok().map(|rows| {
            rows.into_iter()
                .map(|u| {
                    (
                        u.room,
                        calls::admin::RoomUsage {
                            connected: u.connected,
                            created: u.created,
                        },
                    )
                })
                .collect()
        })
    } else {
        None
    };
    let mut monitor = host.monitor.lock().await;
    let mut tx = monitor.begin().await.map_err(|_| FAILURE)?;
    let mut data = match section.as_str() {
        "channels" => channels::admin::list(&mut tx, &p).await,
        "documents" => documents::admin::list(&mut tx, &p).await,
        "meetings" => meetings::admin::list(&mut tx, &p).await,
        "calls" => calls::admin::list(&mut tx, &p, usage.as_ref()).await,
        _ => return Err(BAD),
    }
    .map_err(|_| FAILURE)?;
    tx.commit().await.map_err(|_| FAILURE)?;
    drop(monitor);
    if section == "documents" {
        let file = host.file.lock().await;
        data["origins"] = json!(file.origins);
        data["environment"] = json!(environment_origins().map_err(|_| FAILURE)?);
    }
    Ok(Json(data).into_response())
}

fn environment_origins() -> Result<Vec<String>> {
    Ok(setting("ASH_COLLABORATION_ALLOWED_ORIGIN")?
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    Retention {
        days: u32,
        previous: u32,
    },
    Origins {
        origins: Vec<String>,
        previous: Vec<String>,
    },
    Mode {
        always: bool,
        previous: bool,
    },
    Start,
    Restart,
    Space {
        operation: String,
        credential: String,
        params: Value,
    },
    Room {
        operation: String,
        credential: String,
        params: Value,
    },
    End {
        number: i64,
        credential: String,
        params: Value,
    },
}

fn scoped<'a>(
    host: &Host,
    credential: &'a str,
    method: Method,
    path: &str,
    params: &Value,
) -> std::result::Result<Input<'a>, StatusCode> {
    if credential.is_empty() {
        return Err(BAD);
    }
    Ok(Input {
        method,
        uri: path.parse().map_err(|_| BAD)?,
        token: credential,
        bootstrap: bool::from(credential.as_bytes().ct_eq(host.bootstrap.expose())),
        body: serde_json::to_vec(params).map_err(|_| BAD)?.into(),
        json: true,
    })
}

async fn manage(State(service): State<Collaboration>, Json(cmd): Json<Command>) -> Reply {
    let host = &service.0;
    match cmd {
        Command::Retention { days, previous } => {
            if days > 3650 {
                return Err(BAD);
            }
            if !host
                .meetings
                .set_retention(days, previous)
                .await
                .map_err(|_| FAILURE)?
            {
                return Err(STALE);
            }
        }
        Command::Origins { origins, previous } => {
            if origins.len() > 20
                || origins.iter().any(|s| {
                    !url::Url::parse(s).is_ok_and(|u| {
                        matches!(u.scheme(), "http" | "https")
                            && u.origin().ascii_serialization() == *s
                    })
                })
            {
                return Err(BAD);
            }
            let mut file = host.file.lock().await;
            if file.origins != previous {
                return Err(STALE);
            }
            let values = environment_origins()
                .map_err(|_| FAILURE)?
                .into_iter()
                .chain(origins.iter().cloned())
                .map(|s| HeaderValue::from_str(&s).map_err(|_| BAD))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            file.save(|v| v["allowedOrigins"] = json!(origins))
                .map_err(|_| STALE)?;
            file.origins = origins;
            *host.origins.write().map_err(|_| FAILURE)? = values;
        }
        Command::Mode { always, previous } => {
            let media = host.media.as_ref().ok_or(BAD)?;
            let mut file = host.file.lock().await;
            if !file.managed {
                return Err(BAD);
            }
            if matches!(media.mode(), MediaMode::Always) != previous {
                return Err(STALE);
            }
            file.save(|v| v["livekit"]["mode"] = json!(if always { "always" } else { "onDemand" }))
                .map_err(|_| STALE)?;
            media.set_always(always);
        }
        Command::Start | Command::Restart => {
            let media = host.media.as_ref().ok_or(BAD)?;
            if matches!(media.mode(), MediaMode::External) {
                return Err(BAD);
            }
            media
                .control(matches!(cmd, Command::Restart))
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        }
        Command::Space {
            operation,
            credential,
            params,
        } => {
            let method = match operation.as_str() {
                "read" => Method::GET,
                "invite" | "create" | "edit" => Method::POST,
                _ => return Err(BAD),
            };
            let input = scoped(
                host,
                &credential,
                method,
                &format!("/v1/channels/{operation}"),
                &params,
            )?;
            return Ok(channels::admin::manage(&host.channels, &input).await);
        }
        Command::Room {
            operation,
            credential,
            params,
        } => {
            let id = params["roomId"].as_str().ok_or(BAD)?;
            if id.is_empty()
                || id.starts_with("channel-notes-")
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err(BAD);
            }
            let (method, action) = match operation.as_str() {
                "members" => (Method::GET, format!("{id}/members")),
                "invites" | "members/revoke" | "members/rotate-token" => (Method::POST, operation),
                _ => return Err(BAD),
            };
            let input = scoped(
                host,
                &credential,
                method,
                &format!("{DOCUMENTS}{action}"),
                &params,
            )?;
            let result = documents::handle(&host.rooms, &input)
                .await
                .unwrap_or_else(IntoResponse::into_response);
            return if result.status() == StatusCode::UNAUTHORIZED {
                Err(StatusCode::FORBIDDEN)
            } else {
                Ok(result)
            };
        }
        Command::End {
            number,
            credential,
            params,
        } => {
            let calls = host.calls.as_ref().ok_or(BAD)?;
            let input = scoped(host, &credential, Method::POST, "/v1/calls/end", &params)?;
            let mut db = host.monitor.lock().await;
            let status = calls::admin::end(calls, &host.meetings, &mut db, number, &input)
                .await
                .map_err(|_| FAILURE)?;
            return Ok(status.into_response());
        }
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}
