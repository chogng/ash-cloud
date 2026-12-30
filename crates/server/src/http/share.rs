use super::credentials::bearer;
use crate::{ApiError, App, Lifetime, Result};
use ash_cloud_auth::valid_token;
use ash_cloud_share::{self as share, Action, Change, Error, Outcome, ShareId, Summary};
use ash_cloud_storage::digest;
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use std::net::SocketAddr;

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::RateLimit => Self(StatusCode::TOO_MANY_REQUESTS, "Share write rate exceeded"),
            Error::TooLarge => Self::large(),
            Error::Corrupt | Error::Unavailable => Self::internal(),
            Error::InvalidReader => Self::bad("Invalid read credential"),
            Error::InvalidSnapshot => Self::bad("Invalid Ash snapshot"),
            Error::Unsupported => Self(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Unsupported share format",
            ),
            Error::Missing => Self::missing(),
            Error::Conflict => Self::conflict(),
            Error::Forbidden => Self(StatusCode::FORBIDDEN, "Not the owner"),
            Error::Gone => Self(StatusCode::GONE, "Share no longer available"),
            Error::Full => Self(StatusCode::INSUFFICIENT_STORAGE, "Share storage full"),
            Error::MissingLifetime => Self::bad("Missing ttl"),
            Error::InvalidLifetime(err) => err.into(),
            Error::Storage(err) => err.into(),
        }
    }
}

pub(crate) fn routes(private: bool) -> Router<App> {
    let mut api = Router::new()
        .route("/health", get(|| async { StatusCode::NO_CONTENT }))
        .route(
            "/v1/shares/{id}",
            get(manage)
                .put(manage)
                .patch(manage)
                .delete(manage)
                .options(preflight),
        );
    if private {
        api = api.route("/v1/read/{id}", get(read).options(preflight))
    }
    let api = api
        .layer(DefaultBodyLimit::max(share::MAX_SNAPSHOT))
        .layer(middleware::from_fn(protocol))
        .layer(Extension(private));
    if private {
        api
    } else {
        api.route("/s/{id}/", get(home))
            .route("/s/{id}/{slug}/", get(subpage))
    }
}

async fn preflight() -> StatusCode {
    StatusCode::NO_CONTENT
}
async fn protocol(Extension(private): Extension<bool>, req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    for (name, value) in [
        ("x-ash-share-protocol", "1"),
        ("x-ash-cloud-protocol", "1"),
        ("access-control-allow-origin", "*"),
        ("access-control-allow-methods", "GET, PUT, PATCH, DELETE"),
        (
            "access-control-allow-headers",
            "Authorization, Content-Type, If-Match, X-Ash-Share-Reader",
        ),
        (
            "access-control-expose-headers",
            "X-Ash-Share-Protocol, X-Ash-Share-Mode, X-Ash-Cloud-Protocol",
        ),
    ] {
        h.insert(name, value.parse().unwrap());
    }
    if private {
        h.insert("x-ash-share-mode", "private".parse().unwrap());
    }
    response
}

async fn manage(
    State(app): State<App>,
    Extension(private): Extension<bool>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(ttl): Query<Lifetime>,
    request: Request,
) -> Result<Response> {
    let id = ShareId::parse(id)?;
    let ttl = ttl.ttl;
    let headers = request.headers();
    let method = if request.method() == Method::HEAD {
        Method::GET
    } else {
        request.method().clone()
    };
    let owner = bearer(headers)?;
    let actor = app.content_actor(headers).await?;
    let admin = actor.is_some();
    if method != Method::GET && !admin {
        app.limits.check(peer.ip())?;
    }
    let reader = if method == Method::PUT {
        match (private, headers.get("x-ash-share-reader")) {
            (false, None) => None,
            (true, Some(v)) if v.to_str().is_ok_and(|v| valid_token(v) && v != owner) => {
                Some(digest(v.as_bytes()))
            }
            _ => return Err(ApiError::bad("Invalid read credential")),
        }
    } else {
        None
    };
    let matched = headers
        .get(header::IF_MATCH)
        .map(|v| v.to_str().unwrap_or("").to_owned());
    let owner = digest(owner);
    let action = match method {
        Method::GET => Action::Inspect,
        Method::DELETE => Action::Revoke,
        Method::PATCH => Action::Renew { matched, ttl },
        Method::PUT => {
            let media = headers
                .get(header::CONTENT_TYPE)
                .and_then(|h| h.to_str().ok())
                .and_then(|h| h.split(';').next())
                .unwrap_or_default()
                .trim()
                .to_owned();
            let body = Bytes::from_request(request, &app)
                .await
                .map_err(|e| ApiError(e.status(), "Cannot read snapshot"))?;
            let snapshot =
                tokio::task::spawn_blocking(move || share::parse(&media, &body, private))
                    .await
                    .map_err(|_| ApiError::internal())??;
            Action::Publish {
                matched,
                reader,
                ttl,
                snapshot,
            }
        }
        _ => return Err(ApiError::missing()),
    };
    let change = Change {
        id,
        private,
        owner,
        admin,
        action,
    };
    let outcome = change
        .execute(
            &app.db
                .as_actor(actor.unwrap_or(crate::storage::Actor::Owner)),
        )
        .await?;
    let (status, meta) = match outcome {
        Outcome::Deleted => return Ok(StatusCode::NO_CONTENT.into_response()),
        Outcome::Current(meta) => (StatusCode::OK, meta),
        Outcome::Created(meta) => (StatusCode::CREATED, meta),
    };
    let mut value =
        json!({"version":meta.version,"sharedAt":meta.created,"publicOrigin":app.url("")});
    if let Some(ts) = meta.expires {
        value["expiresAt"] = json!(ts);
    }
    Ok((status, Json(value)).into_response())
}

async fn read(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let reader = digest(bearer(&headers)?);
    let bytes = share::private_snapshot(&app.db, id, reader).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

async fn home(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    serve_page(app, id, "index.html".into(), headers).await
}
async fn subpage(
    State(app): State<App>,
    Path((id, slug)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response> {
    serve_page(app, id, format!("{slug}/index.html"), headers).await
}
async fn serve_page(app: App, id: String, path: String, headers: HeaderMap) -> Result<Response> {
    let (kind, bytes) = share::public_snapshot(&app.db, id).await?;
    let chinese = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| s.to_lowercase().starts_with("zh"));
    let html = tokio::task::spawn_blocking(move || share::page(&kind, &bytes, &path, chinese))
        .await
        .map_err(|_| ApiError::internal())??;
    let policy = "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; frame-ancestors 'none'; form-action 'none'; base-uri 'none'";
    Ok(([(header::CONTENT_SECURITY_POLICY, policy)], Html(html)).into_response())
}

pub(super) fn describe(app: &App, s: Summary) -> Value {
    json!({"id":s.id,"url":app.url(&format!("/s/{}/",s.id)),"title":s.title,
        "kind":s.kind,"sharedAt":s.created,"expiresAt":s.expires,"version":s.version})
}

pub(crate) async fn list(
    State(app): State<App>,
    axum::extract::Query(page): axum::extract::Query<crate::http::ListQuery>,
) -> Result<Json<Vec<Value>>> {
    let selection = page.selection()?;
    let rows = app
        .db
        .run(move |tx| tx.select_shares(crate::storage::now(), selection))
        .await?;
    Ok(Json(rows.into_iter().map(|s| describe(&app, s)).collect()))
}
