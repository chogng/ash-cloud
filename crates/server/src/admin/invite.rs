//! Local master only. Keep the pairing code out of URLs, logs and other origins.
use crate::{ApiError, App, Result};
use ash_cloud_protocol::{CODE_LIFETIME, PairingInvite};
use axum::{Json, extract::State, http::StatusCode};
use qrcode::{Color, QrCode};
use serde_json::{Value, json};

pub(super) async fn status(State(app): State<App>) -> Result<Json<Value>> {
    let pairing = app.network.pairing.as_ref();
    let pending = pairing.map(|p| p.pending()).transpose()?.unwrap_or(false);
    Ok(Json(json!({"enabled":pairing.is_some(),"pending":pending})))
}

pub(super) async fn issue(State(app): State<App>) -> Result<Json<Value>> {
    let pairing = app.network.pairing.as_ref().ok_or_else(ApiError::missing)?;
    let code = pairing.issue()?;
    let invite = PairingInvite::new(app.network.ip, app.network.port, &code.replace('-', ""))
        .ok_or_else(ApiError::internal)?;
    let qr = QrCode::new(invite.encode()).map_err(|_| ApiError::internal())?;
    let modules: String = qr
        .to_colors()
        .into_iter()
        .map(|c| if c == Color::Dark { '1' } else { '0' })
        .collect();
    Ok(Json(
        json!({"code":code,"modules":modules,"ttl":CODE_LIFETIME.as_secs()}),
    ))
}

pub(super) async fn cancel(State(app): State<App>) -> Result<StatusCode> {
    app.network
        .pairing
        .as_ref()
        .ok_or_else(ApiError::missing)?
        .cancel()?;
    Ok(StatusCode::NO_CONTENT)
}
