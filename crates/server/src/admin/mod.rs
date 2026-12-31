//! Content administration is shared with paired clients. Installation
//! management is exclusively available to the master over loopback.
mod audit;
mod console;
mod devices;
mod invite;
pub(crate) mod maintenance;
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
    mut req: Request,
    next: Next,
) -> Result<Response> {
    let actor = app
        .content_actor(req.headers())
        .await?
        .ok_or(ApiError(StatusCode::UNAUTHORIZED, "Admin token required"))?;
    req.extensions_mut().insert(app.db.as_actor(actor));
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
        "collaboration":{"protocol":1,"calls":app.collaboration.calls_enabled()},
        "protocol":1,"capabilities":["share","sites","files"],"syncPageLimit":ash_cloud_sync::MAX_PAGE_SIZE,"localAdmin":loopback && app.master(&headers),
    }))
}

fn describe_policy(p: crate::storage::Policy) -> Value {
    json!({"limitMiB":p.limit_mib,"reserveMiB":p.reserve_mib,
           "keepVersions":p.keep_versions,"maxAgeDays":p.max_age_days})
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PolicyUpdate {
    #[serde(rename = "limitMiB")]
    limit_mib: Option<u32>,
    #[serde(rename = "reserveMiB")]
    reserve_mib: Option<u32>,
    keep_versions: Option<u32>,
    max_age_days: Option<u32>,
}

async fn update_policy(
    State(app): State<App>,
    Json(input): Json<PolicyUpdate>,
) -> Result<Json<Value>> {
    let policy = app
        .db
        .as_actor(crate::storage::Actor::Master)
        .transaction(move |tx| -> Result<_> {
            let current = tx.policy()?;
            let policy = crate::storage::Policy {
                limit_mib: input.limit_mib.unwrap_or(current.limit_mib),
                reserve_mib: input.reserve_mib.unwrap_or(current.reserve_mib),
                keep_versions: input.keep_versions.unwrap_or(current.keep_versions),
                max_age_days: input.max_age_days.unwrap_or(current.max_age_days),
            };
            if !policy.valid() {
                return Err(ApiError::bad("Invalid storage policy"));
            }
            if policy != current {
                tx.set_policy(policy)?;
            }
            Ok(policy)
        })
        .await?;
    Ok(Json(describe_policy(policy)))
}

async fn status(State(app): State<App>) -> Result<Json<Value>> {
    let (usage, history, policy) = app
        .db
        .run(|tx| Ok((tx.usage(now())?, tx.migration_history()?, tx.policy()?)))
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
        "policy":describe_policy(policy),
        "collaboration":{
            "origin":app.url(""), "proxyOrigin":app.collaboration.proxy().map(|p| &p.origin),
            "media":app.collaboration.media_mode(),"mediaRunning":app.collaboration.managed_media_running()
        },
        "usage":{
            "availableBytes":usage.available_bytes,"storedBytes":usage.stored_share_bytes+usage.blob_bytes,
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
                .expose_headers([header::ETAG, sync::CURSOR]),
        );

    let mut routes = admin.merge(console::routes());
    if loopback {
        let local = devices::routes()
            .merge(app.collaboration.admin_routes())
            .route("/v1/admin/audit", get(audit::list))
            .route(
                "/v1/admin/maintenance",
                get(maintenance::status).post(maintenance::start),
            )
            .route(
                "/v1/admin/invite",
                get(invite::status)
                    .post(invite::issue)
                    .delete(invite::cancel),
            )
            .route("/v1/admin/policy", axum::routing::patch(update_policy))
            .route("/v1/admin/status", get(status))
            .layer(DefaultBodyLimit::max(4096))
            .route_layer(middleware::from_fn_with_state(app.clone(), require_master));
        routes = routes.merge(local);
    }
    routes
}
