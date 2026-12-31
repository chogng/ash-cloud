use crate::{ApiError, App, Result};
use ash_cloud_auth::{Pairing, PairingError};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
fn denied() -> ApiError {
    ApiError(StatusCode::UNAUTHORIZED, "Invalid or expired pairing code")
}

impl From<PairingError> for ApiError {
    fn from(error: PairingError) -> Self {
        match error {
            PairingError::Denied => denied(),
            PairingError::Unavailable => Self::internal(),
        }
    }
}

// Mounted on separate listeners. Neither route is available to browser CORS clients.
pub fn routes(loopback: bool) -> Router<App> {
    if loopback {
        Router::new()
            .route("/v1/pair/code", post(issue))
            .route("/v1/pair/device-code", post(issue_device))
            .layer(DefaultBodyLimit::max(512))
    } else {
        Router::new()
            .route("/v1/pair", get(challenge).post(redeem))
            .route("/v1/pair/device", post(enroll))
            .layer(DefaultBodyLimit::max(512))
    }
}

fn pairing(app: &App) -> Result<&Pairing> {
    app.network.pairing.as_ref().ok_or_else(ApiError::missing)
}

async fn issue(State(app): State<App>, headers: HeaderMap) -> Result<String> {
    if !app.master(&headers) {
        return Err(denied());
    }
    Ok(pairing(&app)?.issue()?)
}

async fn challenge(State(app): State<App>) -> Result<Json<Value>> {
    let pairing = pairing(&app)?;
    Ok(Json(
        json!({ "ca": pairing.ca(), "proof": pairing.proof(&app.url(""))? }),
    ))
}

#[derive(Deserialize)]
struct Request {
    code: String,
}

async fn redeem(State(app): State<App>, Json(request): Json<Request>) -> Result<Json<Value>> {
    let device = app.accounts.pair(pairing(&app)?, &request.code).await?;
    Ok(Json(json!({"token": device.token,"deviceId":device.id})))
}

async fn issue_device(
    State(app): State<App>,
    headers: HeaderMap,
    Json(enrollment): Json<ash_cloud_protocol::execution::Enrollment>,
) -> Result<Json<Value>> {
    if !app.master(&headers) {
        return Err(denied());
    }
    if !enrollment.valid() {
        return Err(ApiError::bad("Invalid account or device name"));
    }
    let account = enrollment.account.clone();
    let names = app.db.run(move |tx| tx.account_devices(&account)).await?;
    if names.iter().any(|(_, name)| *name == enrollment.name) {
        return Err(crate::storage::Error::DeviceNameTaken.into());
    }
    let code = pairing(&app)?.issue_device(enrollment)?;
    Ok(Json(
        json!({"code":code,"ttl":ash_cloud_protocol::CODE_LIFETIME.as_secs()}),
    ))
}

async fn enroll(State(app): State<App>, Json(request): Json<Request>) -> Result<Json<Value>> {
    let device = app.accounts.enroll(pairing(&app)?, &request.code).await?;
    Ok(Json(json!({"token": device.token,"deviceId":device.id})))
}
