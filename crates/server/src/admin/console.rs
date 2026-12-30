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
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/", get(index))
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../../../../admin/dist/app.js"),
                )
            }),
        )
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
