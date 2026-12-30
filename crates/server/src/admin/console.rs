use crate::App;
use axum::{
    Router,
    http::header,
    response::{Html, IntoResponse},
    routing::get,
};

async fn index() -> impl IntoResponse {
    (
        [(
            "content-security-policy",
            "default-src 'self'; img-src 'self' data:; object-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'",
        )],
        Html(include_str!("../../../../admin/index.html")),
    )
}
// Compile a fixed list of assets into the binary. No filesystem fallback.
macro_rules! script {
    ($name:literal) => {
        get(|| async {
            (
                [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                include_str!(concat!("../../../../admin/", $name)),
            )
        })
    };
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/", get(index))
        .route("/app.js", script!("app.js"))
        .route("/api.js", script!("api.js"))
        .route("/ui.js", script!("ui.js"))
        .route("/content.js", script!("content.js"))
        .route("/devices.js", script!("devices.js"))
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../../../../admin/style.css"),
                )
            }),
        )
}
