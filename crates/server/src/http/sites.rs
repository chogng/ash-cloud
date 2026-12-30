use crate::{ApiError, App, Db, Result, http::common_headers, runtime};
use ash_cloud_sites::{self as sites, Deployment, Error, Host, Site};
use axum::{
    Extension, Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::{Ipv4Addr, TcpListener};

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::InvalidName => {
                Self::bad("Use 1-63 lowercase letters, digits or internal hyphens")
            }
            Error::InvalidPath => Self::bad("Invalid site path"),
            Error::Duplicate => Self::bad("Duplicate path"),
            Error::MissingIndex => Self::bad("A non-empty index.html is required"),
            Error::TooLarge => Self::large(),
            Error::Conflict => Self::conflict(),
            Error::PortUnavailable => Self(StatusCode::CONFLICT, "Site port unavailable"),
            Error::NoPorts => Self(StatusCode::SERVICE_UNAVAILABLE, "No site port available"),
            Error::Storage(e) => e.into(),
            Error::Restore { .. } => Self::internal(),
        }
    }
}

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/sites", get(list))
        .route(
            "/v1/sites/{name}",
            get(versions).put(publish).delete(remove),
        )
        .route(
            "/v1/sites/{name}/versions/{version}",
            axum::routing::delete(delete_release),
        )
        .route("/v1/sites/{name}/rollback/{version}", post(rollback))
        .route("/v1/sites/{name}/unpublish", post(unpublish))
}

#[derive(Deserialize)]
struct Options {
    #[serde(default)]
    spa: bool,
}

async fn publish(
    State(app): State<App>,
    Extension(db): Extension<crate::Db>,
    Path(name): Path<String>,
    Query(options): Query<Options>,
    headers: HeaderMap,
    mut body: Multipart,
) -> Result<impl IntoResponse> {
    let mut bundle = Deployment::new(name, options.spa)?;
    while let Some(field) = body.next_field().await? {
        let path = field.name().ok_or(Error::InvalidPath)?.to_owned();
        bundle.add(path, field.bytes().await?)?;
    }
    let expected = headers
        .get(header::IF_MATCH)
        .map(|v| v.to_str().unwrap_or_default().to_owned());
    let result = bundle.publish(&db, app.clone(), expected).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "name":result.name,"version":result.version,"url":format!("{}/",app.origin(result.port)),
            "bytes":result.bytes,"storedBytes":result.stored_bytes,"files":result.files
        })),
    ))
}

pub(super) fn describe(app: &App, site: Site) -> Value {
    let releases:Vec<_>=site.releases.into_iter().map(|r|json!({
        "version":r.version,"createdAt":r.created,"spa":r.spa,"files":r.files,"bytes":r.bytes
    })).collect();
    json!({"name":site.name,"url":format!("{}/",app.origin(site.port)), "active":site.active,
        "modifiedAt":site.modified,"versions":releases})
}

async fn list(
    State(app): State<App>,
    axum::extract::Query(page): axum::extract::Query<crate::http::ListQuery>,
) -> Result<Json<Vec<Value>>> {
    let selection = page.selection()?;
    let sites = app.db.run(move |tx| tx.select_sites(selection)).await?;
    Ok(Json(
        sites.into_iter().map(|site| describe(&app, site)).collect(),
    ))
}
async fn versions(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    let site = sites::versions(&app.db, name).await?;
    Ok(Json(describe(&app, site)))
}
async fn rollback(
    State(app): State<App>,
    Extension(db): Extension<crate::Db>,
    Path((name, version)): Path<(String, i64)>,
) -> Result<Json<Value>> {
    let site = sites::rollback(&db, app.clone(), name, version).await?;
    Ok(Json(describe(&app, site)))
}

async fn delete_release(
    Extension(db): Extension<crate::Db>,
    Path((name, version)): Path<(String, i64)>,
) -> Result<StatusCode> {
    sites::delete_release(&db, name, version).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unpublish(
    Extension(db): Extension<crate::Db>,
    Path(name): Path<String>,
) -> Result<StatusCode> {
    sites::unpublish(&db, name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(
    State(app): State<App>,
    Extension(db): Extension<crate::Db>,
    Path(name): Path<String>,
) -> Result<StatusCode> {
    sites::remove(&db, app.clone(), name).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl Host for App {
    fn ip(&self) -> Ipv4Addr {
        self.network.ip
    }
    fn serving(&self, port: u16) -> bool {
        self.network.sites.lock().unwrap().contains_key(&port)
    }
    fn stop(&self, port: u16) {
        if let Some(handle) = self.network.sites.lock().unwrap().remove(&port) {
            handle.shutdown();
        }
    }
    // Each site owns a separate browser origin and can use root-relative asset URLs.
    // No management or credential-bearing endpoint is registered on this listener.
    fn launch(&self, listener: TcpListener, port: u16, name: String) {
        let tls = self.network.tls.clone();
        let handle = axum_server::Handle::new();
        self.network
            .sites
            .lock()
            .unwrap()
            .insert(port, handle.clone());
        let router = Router::new()
            .fallback_service(get(asset).with_state((self.db.clone(), name)))
            .layer(middleware::from_fn(common_headers));
        tokio::spawn(async move {
            if let Err(e) = runtime::serve(listener, tls, router, handle).await {
                eprintln!("Site on port {port} stopped: {e}")
            }
        });
    }
}
async fn asset(
    State((db, site)): State<(Db, String)>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response> {
    if headers.contains_key("service-worker") {
        return Err(ApiError::missing());
    }
    let path = percent_decode_str(&uri.path()[1..])
        .decode_utf8()
        .map_err(|_| ApiError::missing())?
        .into_owned();
    let navigate = headers
        .get(header::ACCEPT)
        .is_some_and(|v| v.to_str().unwrap_or("").contains("text/html"));
    let favicon = path == "favicon.ico";
    let Some(sites::Asset { path, bytes }) = sites::asset(&db, site, path, navigate).await? else {
        if favicon {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        return Err(ApiError::missing());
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
}
