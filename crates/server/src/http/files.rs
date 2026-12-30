use crate::{ApiError, App, Lifetime, Result};
use ash_cloud_files::{self as files, Error, File, Filename};
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        match error {
            Error::InvalidName => Self::bad("Invalid filename"),
            Error::TooLarge => Self::large(),
            Error::Lifetime(e) => e.into(),
            Error::Storage(e) => e.into(),
        }
    }
}

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/files", get(list).post(upload))
        .route("/v1/files/{id}", get(download).delete(remove))
        .route(
            "/v1/files/{id}/link",
            axum::routing::post(link).delete(revoke),
        )
}
async fn upload(State(app): State<App>, mut data: Multipart) -> Result<impl IntoResponse> {
    let field = data
        .next_field()
        .await?
        .ok_or(ApiError::bad("Missing file"))?;
    let name = Filename::parse(field.file_name().unwrap_or_default())?;
    let bytes = field.bytes().await?;
    if data.next_field().await?.is_some() {
        return Err(ApiError::bad("Expected one file"));
    }
    let file = files::upload(&app.db, name, bytes).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
          "id":file.id, "name":file.name,"bytes":file.bytes,"createdAt":file.created,"sha256":file.hash
        })),
    ))
}

pub(super) fn describe(app: &App, file: File) -> Value {
    let url = file.link.map(|key| app.url(&format!("/f/{key}")));
    json!({"id":file.id,"name":file.name,"bytes":file.bytes,"createdAt":file.created,
        "url":url,"expiresAt":file.expires,"sha256":file.hash})
}

async fn list(State(app): State<App>) -> Result<Json<Vec<Value>>> {
    let rows = files::list(&app.db).await?;
    Ok(Json(rows.into_iter().map(|f| describe(&app, f)).collect()))
}

fn file((name, bytes): (String, Vec<u8>)) -> Result<Response> {
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        utf8_percent_encode(&name, NON_ALPHANUMERIC)
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::CONTENT_SECURITY_POLICY,
                "sandbox; default-src 'none'".to_string(),
            ),
        ],
        bytes,
    )
        .into_response())
}
async fn download(State(app): State<App>, Path(id): Path<String>) -> Result<Response> {
    file(files::download(&app.db, id).await?)
}

pub(crate) async fn download_link(
    State(app): State<App>,
    Path(key): Path<String>,
) -> Result<Response> {
    file(files::download_link(&app.db, key).await?)
}

async fn link(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(ttl): Query<Lifetime>,
) -> Result<Json<Value>> {
    let link = files::link(&app.db, id, ttl.ttl).await?;
    Ok(Json(
        json!({"url":app.url(&format!("/f/{}",link.key)),"expiresAt":link.expires}),
    ))
}
async fn revoke(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    files::revoke(&app.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn remove(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    files::remove(&app.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
