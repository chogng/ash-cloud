mod credentials;
mod error;
pub(crate) mod files;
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
    if !private {
        router = router
            .merge(admin::routes(&app, loopback))
            .merge(pairing::routes(loopback))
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
