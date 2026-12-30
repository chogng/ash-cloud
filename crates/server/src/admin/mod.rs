//! Content administration is shared with paired clients. Installation
//! management is exclusively available to the master over loopback.
mod console;
mod devices;
use crate::{
    ApiError, App, MAX_UPLOAD, MIB, Result,
    http::{files, share, sites, sync},
    storage::{SCHEMA_VERSION, now},
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use serde_json::{Value, json};

async fn require_content_admin(
    State(app): State<App>,
    req: Request,
    next: Next,
) -> Result<Response> {
    if !app.content_admin(req.headers()).await? {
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

async fn require_master(State(app): State<App>, req: Request, next: Next) -> Result<Response> {
    if !app.master(req.headers()) {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Local administrator required",
        ));
    }
    Ok(next.run(req).await)
}

async fn info(
    State(app): State<App>,
    Extension(loopback): Extension<bool>,
    headers: HeaderMap,
) -> Json<Value> {
    Json(json!({
        "origin":app.url(""),"privateOrigin":app.origin(app.network.port+1),"maxBytes":MAX_UPLOAD,
        "protocol":1,"capabilities":["share","sites","files"],"localAdmin":loopback && app.master(&headers),
    }))
}

async fn status(State(app): State<App>) -> Result<Json<Value>> {
    let (usage, history) = app
        .db
        .run(|tx| Ok((tx.usage(now())?, tx.migration_history()?)))
        .await?;
    let migrations: Vec<_> = history
        .into_iter()
        .map(|m| {
            json!({
                "version":m.version,"name":m.name,"appliedAt":m.applied_at
            })
        })
        .collect();
    Ok(Json(json!({
        "schemaVersion":SCHEMA_VERSION,"migrations":migrations,
        "usage":{
            "logicalShareBytes":usage.logical_share_bytes, "storedShareBytes":usage.stored_share_bytes,
            "shareLimitBytes":ash_cloud_share::SHARE_LIMIT, "blobBytes":usage.blob_bytes,
            "sites":usage.sites, "files":usage.files, "devices":usage.devices,
        },
    })))
}

pub(crate) fn routes(app: &App, loopback: bool) -> Router<App> {
    let admin = files::routes()
        .merge(sites::routes())
        .route("/v1/info", get(info).layer(Extension(loopback)))
        .route("/v1/shares", get(share::list))
        .route("/v1/sync", get(sync::pull))
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            require_content_admin,
        ))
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
                    header::IF_NONE_MATCH,
                ])
                .expose_headers([header::ETAG]),
        );

    let mut routes = admin.merge(console::routes());
    if loopback {
        let local = devices::routes()
            .route("/v1/admin/status", get(status))
            .layer(DefaultBodyLimit::max(4096))
            .route_layer(middleware::from_fn_with_state(app.clone(), require_master));
        routes = routes.merge(local);
    }
    routes
}
