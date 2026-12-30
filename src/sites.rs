use crate::{
    ApiError, App, Db, MAX_UPLOAD, Result, common_headers,
    db::{collect, digest, now, store},
    server,
};
use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use percent_encoding::percent_decode_str;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::TcpListener};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/sites", get(list))
        .route(
            "/v1/sites/{name}",
            get(versions).put(publish).delete(remove),
        )
        .route("/v1/sites/{name}/rollback/{version}", post(rollback))
        .route("/v1/sites/{name}/unpublish", post(unpublish))
}

fn check_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.contains(['\\', ':', '?', '#'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|p| !p.is_empty() && p.len() <= 255 && !p.starts_with('.'))
}

fn reserve(tx: &Transaction<'_>, app: &App) -> Result<TcpListener> {
    let mut check = tx.prepare(
        "SELECT 1 FROM sites WHERE port=?1 UNION ALL SELECT 1 FROM retired_ports WHERE port=?1",
    )?;
    for port in 18080u16..28080 {
        if check.exists([port])? {
            continue;
        }
        if let Ok(listener) = TcpListener::bind((app.network.ip, port)) {
            return Ok(listener);
        }
    }
    Err(ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "No site port available",
    ))
}

// Each site owns a separate browser origin and can use root-relative asset URLs.
// No management or credential-bearing endpoint is registered on this listener.
fn launch(app: &App, listener: TcpListener, port: u16, name: String) {
    let tls = app.network.tls.clone();
    let handle = axum_server::Handle::new();
    app.network
        .sites
        .lock()
        .unwrap()
        .insert(port, handle.clone());
    let router = Router::new()
        .fallback_service(get(asset).with_state((app.db.clone(), name)))
        .layer(middleware::from_fn(common_headers));
    tokio::spawn(async move {
        if let Err(e) = server::serve(listener, tls, router, handle).await {
            eprintln!("Site on port {port} stopped: {e}")
        }
    });
}

pub(super) async fn resume(app: &App) -> anyhow::Result<()> {
    let rows = app
        .db
        .run(|tx| {
            let mut statement =
                tx.prepare("SELECT name,port FROM sites WHERE active IS NOT NULL")?;
            let rows =
                statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u16>(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .await
        .map_err(|_| anyhow::anyhow!("Cannot read site catalog"))?;
    for (name, port) in rows {
        let listener = TcpListener::bind((app.network.ip, port))
            .map_err(|e| anyhow::anyhow!("Site {name} requires port {port}: {e}"))?;
        launch(app, listener, port, name)
    }
    Ok(())
}
fn activate(app: &App, port: u16, name: &str, reserved: Option<TcpListener>) -> Result<()> {
    if app.network.sites.lock().unwrap().contains_key(&port) {
        return Ok(());
    }
    let listener = match reserved {
        Some(socket) => socket,
        None => TcpListener::bind((app.network.ip, port))
            .map_err(|_| ApiError(StatusCode::CONFLICT, "Site port unavailable"))?,
    };
    launch(app, listener, port, name.to_owned());
    Ok(())
}

#[derive(Deserialize)]
struct Options {
    #[serde(default)]
    spa: bool,
}

async fn publish(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(options): Query<Options>,
    headers: HeaderMap,
    mut body: Multipart,
) -> Result<impl IntoResponse> {
    if name.is_empty()
        || name.len() > 63
        || name.starts_with('-')
        || name.ends_with('-')
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(ApiError::bad(
            "Use 1-63 lowercase letters, digits or internal hyphens",
        ));
    }
    let mut files = BTreeMap::new();
    let mut size = 0;
    while let Some(field) = body.next_field().await? {
        let path = field
            .name()
            .filter(|s| check_path(s))
            .ok_or(ApiError::bad("Invalid site path"))?
            .to_string();
        let bytes = field.bytes().await?;
        size += bytes.len();
        if size > MAX_UPLOAD || files.len() >= 2048 {
            return Err(ApiError::large());
        }
        if files.insert(path, bytes).is_some() {
            return Err(ApiError::bad("Duplicate path"));
        }
    }
    if files.get("index.html").is_none_or(|v| v.is_empty()) {
        return Err(ApiError::bad("A non-empty index.html is required"));
    }
    let db = app.db.clone();
    db.run(move |tx| {
        let existing: Option<(u16, Option<i64>)> = tx
            .query_row(
                "SELECT port,active FROM sites WHERE name=?1",
                [&name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let active = existing.and_then(|(_, v)| v).unwrap_or(0);
        if let Some(expected) = headers.get(header::IF_MATCH)
            && expected != active.to_string().as_str()
        {
            return Err(ApiError::conflict());
        }
        let created = now();
        let (port, socket) = if let Some((p, _)) = existing {
            (p, None)
        } else {
            let socket = reserve(tx, &app)?;
            let p = socket
                .local_addr()
                .map_err(|_| ApiError::internal())?
                .port();
            tx.execute(
                "INSERT INTO sites(name,port,created,modified) VALUES(?1,?2,?3,?3)",
                params![name, p, created],
            )?;
            (p, Some(socket))
        };
        let version: i64 = tx.query_row(
            "SELECT COALESCE(MAX(version),0)+1 FROM releases WHERE site=?1",
            [&name],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO releases(site,version,created,spa) VALUES(?1,?2,?3,?4)",
            params![name, version, created, options.spa],
        )?;
        let mut added = 0;
        for (path, data) in &files {
            let hash = digest(data);
            store(tx, &hash, data)?;
            if tx.changes() > 0 {
                added += data.len()
            }
            tx.execute(
                "INSERT INTO assets(site,version,path,hash) VALUES(?1,?2,?3,?4)",
                params![name, version, path, hash],
            )?;
        }
        tx.execute(
            "UPDATE sites SET active=?1,modified=?2 WHERE name=?3",
            params![version, created, name],
        )?;
        activate(&app, port, &name, socket)?;
        let result = json!({
            "name":name, "version":version, "url":format!("{}/",app.origin(port)),
            "bytes":size, "storedBytes":added, "files":files.len()
        });
        Ok((StatusCode::CREATED, Json(result)))
    })
    .await
}

fn describe(tx: &Transaction<'_>, app: &App, name: &str) -> Result<Value> {
    let (port, active, modified): (u16, Option<i64>, i64) = tx.query_row(
        "SELECT port,active,modified FROM sites WHERE name=?1",
        [name],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut q = tx.prepare(
        "SELECT r.version,r.created,r.spa,count(*),sum(length(b.bytes))
         FROM releases r JOIN assets a USING(site,version) JOIN blobs b USING(hash)
         WHERE r.site=?1 GROUP BY r.version ORDER BY r.version DESC",
    )?;
    let releases = q
        .query_map([name], |r| {
            Ok(json!({
                "version":r.get::<_,i64>(0)?, "createdAt":r.get::<_,i64>(1)?,
                "spa":r.get::<_,bool>(2)?, "files":r.get::<_,i64>(3)?, "bytes":r.get::<_,i64>(4)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({
        "name":name, "url":format!("{}/",app.origin(port)), "active":active,
        "modifiedAt":modified, "versions":releases
    }))
}

async fn list(State(app): State<App>) -> Result<Json<Vec<Value>>> {
    app.db
        .clone()
        .run(move |tx| {
            let mut st = tx.prepare("SELECT name FROM sites ORDER BY modified DESC")?;
            let names = st.query_map([], |r| r.get::<_, String>(0))?;
            let mut result = vec![];
            for name in names {
                result.push(describe(tx, &app, &name?)?)
            }
            Ok(Json(result))
        })
        .await
}
async fn versions(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    app.db
        .clone()
        .run(move |tx| describe(tx, &app, &name).map(Json))
        .await
}
async fn rollback(
    State(app): State<App>,
    Path((name, version)): Path<(String, i64)>,
) -> Result<Json<Value>> {
    app.db
        .clone()
        .run(move |tx| {
            let port = tx.query_row(
                "SELECT port FROM sites JOIN releases ON site=name WHERE name=?1 AND version=?2",
                params![name, version],
                |r| r.get::<_, u16>(0),
            )?;
            tx.execute(
                "UPDATE sites SET active=?1,modified=?2 WHERE name=?3",
                params![version, now(), name],
            )?;
            activate(&app, port, &name, None)?;
            describe(tx, &app, &name).map(Json)
        })
        .await
}
async fn unpublish(State(app): State<App>, Path(name): Path<String>) -> Result<StatusCode> {
    app.db
        .run(move |tx| {
            if tx.execute(
                "UPDATE sites SET active=NULL,modified=?1 WHERE name=?2",
                params![now(), name],
            )? == 0
            {
                return Err(ApiError::missing());
            }
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
async fn remove(State(app): State<App>, Path(name): Path<String>) -> Result<StatusCode> {
    let port = app
        .db
        .run(move |tx| {
            let port = tx.query_row(
                "DELETE FROM sites WHERE name=?1 RETURNING port",
                [name],
                |r| r.get::<_, u16>(0),
            )?;
            tx.execute("INSERT INTO retired_ports VALUES(?1)", [port])?;
            collect(tx)?;
            Ok(port)
        })
        .await?;
    if let Some(handle) = app.network.sites.lock().unwrap().remove(&port) {
        handle.shutdown()
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn asset(
    State((db, site)): State<(Db, String)>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response> {
    if headers.contains_key("service-worker") {
        return Err(ApiError::missing());
    }
    let mut path = percent_decode_str(&uri.path()[1..])
        .decode_utf8()
        .map_err(|_| ApiError::missing())?
        .into_owned();
    if path.is_empty() || path.ends_with('/') {
        path.push_str("index.html")
    }
    if !check_path(&path) {
        return Err(ApiError::missing());
    }
    let navigate = headers
        .get(header::ACCEPT)
        .is_some_and(|v| v.to_str().unwrap_or("").contains("text/html"));
    db.run(move |tx| {
        let (version, spa): (i64, bool) = tx.query_row(
            "SELECT active,spa FROM sites JOIN releases ON name=site AND active=version
             WHERE name=?1",
            [&site],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let load = |p: &str| {
            tx.query_row(
                "SELECT bytes FROM assets JOIN blobs USING(hash)
             WHERE site=?1 AND version=?2 AND path=?3",
                params![site, version, p],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()
        };
        let bytes = match load(&path)? {
            Some(data) => data,
            None if path == "favicon.ico" => return Ok(StatusCode::NO_CONTENT.into_response()),
            None if spa && navigate => {
                path = "index.html".into();
                load(&path)?.ok_or(ApiError::missing())?
            }
            None => return Err(ApiError::missing()),
        };
        let mime = mime_guess::from_path(&path)
            .first_raw()
            .unwrap_or("application/octet-stream");
        let mime = if mime == "text/html" {
            "text/html; charset=utf-8"
        } else {
            mime
        };
        let policy = "frame-ancestors 'none'; object-src 'none'; worker-src 'none'";
        let headers = [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_SECURITY_POLICY, policy),
        ];
        Ok((headers, bytes).into_response())
    })
    .await
}
