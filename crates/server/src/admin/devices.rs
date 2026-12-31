use crate::{ApiError, App, Result};
use ash_cloud_accounts::Error;

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        match error {
            Error::Pairing(err) => err.into(),
            Error::Storage(err) => err.into(),
            Error::InvalidLabel => Self::bad("Expected a device name of 1 to 64 characters"),
        }
    }
}
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/admin/devices", get(list))
        .route("/v1/admin/devices/{id}", patch(rename).delete(revoke))
}

async fn list(
    State(app): State<App>,
    axum::extract::Query(page): axum::extract::Query<crate::http::ListQuery>,
) -> Result<Json<Vec<Value>>> {
    let selection = page.selection()?;
    let devices = app.db.run(move |tx| tx.select_devices(selection)).await?;
    Ok(Json(
        devices
            .into_iter()
            .map(|d| {
                let mut record = json!({
                    "id":d.id,"label":d.label,"createdAt":d.created,"lastSeenAt":d.last_seen,
                });
                if let Some(account) = d.account {
                    record["execution"] = json!(app.execution.status(&d.id));
                    record["account"] = json!(account);
                    record["deviceName"] = json!(d.device_name);
                }
                record
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    label: String,
}

async fn rename(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<Rename>,
) -> Result<StatusCode> {
    app.accounts.rename(id, input.label).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    app.revoke_device(id, crate::storage::Actor::Master).await?;
    Ok(StatusCode::NO_CONTENT)
}
