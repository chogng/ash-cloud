pub mod control;
mod db;
mod discovery;
mod files;
pub mod server;
mod share;
mod sites;
mod view;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use axum_server::tls_rustls::RustlsConfig;
use db::Db;
use serde::Deserialize;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tower_http::timeout::TimeoutLayer;

const MIB: usize = 1024 * 1024;
const MAX_UPLOAD: usize = 64 * MIB;
type Result<T> = std::result::Result<T, ApiError>;

#[derive(Debug)]
pub struct ApiError(StatusCode, &'static str);
impl ApiError {
    fn bad(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }
    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "Not found")
    }
    fn conflict() -> Self {
        Self(StatusCode::CONFLICT, "Version conflict")
    }
    fn large() -> Self {
        Self(StatusCode::PAYLOAD_TOO_LARGE, "Upload too large")
    }
    fn internal() -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Storage error")
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        if matches!(error, rusqlite::Error::QueryReturnedNoRows) {
            return Self::missing();
        }
        eprintln!("SQLite error: {error}");
        Self::internal()
    }
}
impl From<axum::extract::multipart::MultipartError> for ApiError {
    fn from(error: axum::extract::multipart::MultipartError) -> Self {
        Self(error.status(), "Invalid multipart upload")
    }
}

#[derive(Clone)]
struct App {
    db: Db,
    network: Arc<server::Network>,
    token: Arc<str>,
    limits: Arc<share::WriteLimits>,
    uploads: Arc<tokio::sync::Semaphore>,
}

impl App {
    fn origin(&self, port: u16) -> String {
        let scheme = if self.network.tls.is_some() {
            "https"
        } else {
            "http"
        };
        format!("{scheme}://{}:{port}", self.network.ip)
    }
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin(self.network.port))
    }
    fn admin(&self, headers: &HeaderMap) -> bool {
        bearer(headers).is_ok_and(|s| bool::from(self.token.as_bytes().ct_eq(s.as_bytes())))
    }
}

fn bearer(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| valid_token(s))
        .ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "Bearer credential required",
        ))
}
fn valid_token(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
#[derive(Deserialize)]
struct Lifetime {
    ttl: Option<i64>,
}
impl Lifetime {
    fn deadline(&self, now: i64) -> Result<Option<i64>> {
        match self.ttl.unwrap_or(604800) {
            0 => Ok(None),
            secs @ 1..=31536000 => Ok(Some(now + secs * 1000)),
            _ => Err(ApiError::bad("ttl must be 0 to 31536000 seconds")),
        }
    }
}
async fn require_admin(State(app): State<App>, req: Request, next: Next) -> Result<Response> {
    if !app.admin(req.headers()) {
        return Err(ApiError(StatusCode::UNAUTHORIZED, "Admin token required"));
    }
    let _permit =
        if req.method() == axum::http::Method::PUT || req.method() == axum::http::Method::POST {
            Some(
                app.uploads
                    .try_acquire()
                    .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "Server busy"))?,
            )
        } else {
            None
        };
    Ok(next.run(req).await)
}

async fn common_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    for (key, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-robots-tag", "noindex, nofollow"),
        ("x-frame-options", "DENY"),
    ] {
        res.headers_mut().insert(key, value.parse().unwrap());
    }
    res
}

async fn index() -> impl IntoResponse {
    (
        [(
            "content-security-policy",
            "default-src 'self'; img-src 'self' data:; object-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'",
        )],
        Html(include_str!("../web/index.html")),
    )
}
async fn info(State(app): State<App>) -> Json<serde_json::Value> {
    Json(
        json!({"origin":app.url(""),"privateOrigin":app.origin(app.network.port+1),"maxBytes":MAX_UPLOAD,"protocol":1,"capabilities":["share","sites","files"]}),
    )
}
fn router(app: App, private: bool) -> Router {
    let mut router = share::routes(private);
    if !private {
        let admin = files::routes()
            .merge(sites::routes())
            .route("/v1/info", get(info))
            .route("/v1/shares", get(share::list))
            .route_layer(middleware::from_fn_with_state(app.clone(), require_admin))
            .layer(DefaultBodyLimit::max(MAX_UPLOAD + 2 * MIB))
            .layer(
                tower_http::cors::CorsLayer::new()
                    .allow_origin(tower_http::cors::Any)
                    .allow_methods([
                        axum::http::Method::GET,
                        axum::http::Method::PUT,
                        axum::http::Method::POST,
                        axum::http::Method::DELETE,
                    ])
                    .allow_headers([
                        header::AUTHORIZATION,
                        header::CONTENT_TYPE,
                        header::IF_MATCH,
                    ]),
            );
        router = router
            .merge(admin)
            .route("/", get(index))
            .route(
                "/app.js",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                        include_str!("../web/app.js"),
                    )
                }),
            )
            .route(
                "/style.css",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/css")],
                        include_str!("../web/style.css"),
                    )
                }),
            )
            .route("/f/{key}", get(files::download_link));
    }
    router
        .with_state(app)
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(120),
        ))
        .layer(middleware::from_fn(common_headers))
}
