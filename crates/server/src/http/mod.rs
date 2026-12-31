mod credentials;
mod error;
pub(crate) mod execution;
pub(crate) mod files;
pub(crate) mod mobile;
mod pairing;
pub(crate) mod share;
pub(crate) mod sites;
pub(crate) mod sync;
use crate::{App, admin};
use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    routing::get,
};
pub(crate) use error::{ApiError, Result};
use std::time::Duration;
use tower_http::timeout::TimeoutLayer;

pub(crate) async fn common_headers(req: Request, next: Next) -> Response {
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

pub(crate) fn router(app: App, private: bool, loopback: bool) -> Router {
    let mut router = share::routes(private);
    if !private && !loopback {
        router = router.merge(execution::routes());
    }
    if !private {
        router = router
            .merge(admin::routes(&app, loopback))
            .merge(app.collaboration.routes())
            .merge(pairing::routes(loopback))
            .route("/f/{key}", get(files::download_link));
    }
    http_layers(router.with_state(app))
}

// This listener is behind a local reverse proxy. Never merge loopback admin,
// pairing, site, file or share routes, even when the proxy is on this host.
pub(crate) fn collaboration_proxy(app: &App) -> Router {
    http_layers(app.collaboration.routes())
}

fn http_layers(router: Router) -> Router {
    router
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(120),
        ))
        .layer(middleware::from_fn(common_headers))
}

#[derive(serde::Deserialize)]
pub(crate) struct ListQuery {
    limit: Option<u32>,
    offset: Option<u32>,
}

pub(crate) fn page_limit(value: Option<u32>) -> Result<u32> {
    let limit = value.unwrap_or(100);
    if !(1..=ash_cloud_sync::MAX_PAGE_SIZE).contains(&limit) {
        return Err(ApiError::bad("Limit must be 1 to 200"));
    }
    Ok(limit)
}

impl ListQuery {
    pub(crate) fn selection(self) -> Result<crate::storage::Selection<'static>> {
        if self.limit.is_none() && self.offset.is_none() {
            return Ok(crate::storage::Selection::All);
        }
        Ok(crate::storage::Selection::Page {
            limit: page_limit(self.limit)?,
            offset: self.offset.unwrap_or(0),
        })
    }
}
