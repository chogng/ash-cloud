use crate::{
    ApiError, App, Lifetime, MAX_UPLOAD, Result,
    db::{collect, digest, now, store},
};
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rusqlite::{Transaction, params};
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) fn routes() -> Router<App> {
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
    let name = field
        .file_name()
        .filter(|n| {
            !n.trim().is_empty()
                && n.len() <= 255
                && !n.contains(['/', '\\'])
                && !n.chars().any(char::is_control)
        })
        .ok_or(ApiError::bad("Invalid filename"))?
        .to_string();
    let bytes = field.bytes().await?;
    if bytes.len() > MAX_UPLOAD {
        return Err(ApiError::large());
    }
    if data.next_field().await?.is_some() {
        return Err(ApiError::bad("Expected one file"));
    }
    let id = Uuid::new_v4().to_string();
    let item = app
        .db
        .run(move |tx| {
            let hash = digest(&bytes);
            store(tx, &hash, &bytes)?;
            let created = now();
            tx.execute(
                "INSERT INTO files(id,name,hash,created) VALUES(?1,?2,?3,?4)",
                params![id, name, hash, created],
            )?;
            Ok(json!({"id":id,"name":name,"bytes":bytes.len(),"createdAt":created,"sha256":hash}))
        })
        .await?;
    Ok((StatusCode::CREATED, Json(item)))
}

async fn list(State(app): State<App>) -> Result<Json<Vec<Value>>> {
    let base = app.url("/f/");
    app.db
        .run(move |tx| {
            let mut statement = tx.prepare(
                "SELECT id,name,length(bytes),created,link,expires,files.hash
             FROM files JOIN blobs USING(hash) ORDER BY created DESC",
            )?;
            let rows = statement.query_map([], |r| {
                let key: Option<String> = r.get(4)?;
                let expires: Option<i64> = r.get(5)?;
                let url = key
                    .filter(|_| expires.is_none_or(|t| t > now()))
                    .map(|k| format!("{base}{k}"));
                Ok(json!({
                    "id":r.get::<_,String>(0)?, "name":r.get::<_,String>(1)?,
                    "bytes":r.get::<_,i64>(2)?, "createdAt":r.get::<_,i64>(3)?,
                    "url":url, "expiresAt":expires, "sha256":r.get::<_,String>(6)?
                }))
            })?;
            Ok(Json(rows.collect::<rusqlite::Result<_>>()?))
        })
        .await
}

fn file(tx: &Transaction<'_>, key: &str, by_link: bool) -> Result<Response> {
    let query = if by_link {
        "SELECT name,bytes FROM files JOIN blobs USING(hash) WHERE link=?1 AND (expires IS NULL OR expires>?2)"
    } else {
        "SELECT name,bytes FROM files JOIN blobs USING(hash) WHERE id=?1"
    };
    let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
    let (name, bytes): (String, Vec<u8>) = if by_link {
        tx.query_row(query, params![key, now()], row)?
    } else {
        tx.query_row(query, [key], row)?
    };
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
    app.db.run(move |tx| file(tx, &id, false)).await
}
pub(super) async fn download_link(
    State(app): State<App>,
    Path(key): Path<String>,
) -> Result<Response> {
    app.db.run(move |tx| file(tx, &key, true)).await
}

async fn link(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(ttl): Query<Lifetime>,
) -> Result<Json<Value>> {
    let expires = ttl.deadline(now())?;
    let key = Uuid::new_v4().simple().to_string();
    let url = app.url(&format!("/f/{key}"));
    app.db
        .run(move |tx| {
            if tx.execute(
                "UPDATE files SET link=?1,expires=?2 WHERE id=?3",
                params![key, expires, id],
            )? == 0
            {
                return Err(ApiError::missing());
            }
            Ok(Json(json!({"url":url,"expiresAt":expires})))
        })
        .await
}
async fn revoke(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    app.db
        .run(move |tx| {
            if tx.execute("UPDATE files SET link=NULL,expires=NULL WHERE id=?1", [id])? == 0 {
                return Err(ApiError::missing());
            }
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
async fn remove(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    app.db
        .run(move |tx| {
            if tx.execute("DELETE FROM files WHERE id=?1", [id])? == 0 {
                return Err(ApiError::missing());
            }
            collect(tx)?;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
