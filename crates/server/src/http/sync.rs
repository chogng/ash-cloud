use super::{files, share, sites};
use crate::{ApiError, App, Result};
use ash_cloud_sync::{Catalog, Cursor, Page};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub(crate) const CURSOR: HeaderName = HeaderName::from_static("x-ash-sync-cursor");

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options {
    limit: Option<u32>,
    since: Option<String>,
}

fn describe(app: &App, catalog: Catalog) -> Value {
    let shares: Vec<_> = catalog
        .shares
        .into_iter()
        .map(|s| share::describe(app, s))
        .collect();
    let sites: Vec<_> = catalog
        .sites
        .into_iter()
        .map(|s| sites::describe(app, s))
        .collect();
    let files: Vec<_> = catalog
        .files
        .into_iter()
        .map(|f| files::describe(app, f))
        .collect();
    json!({"shares":shares,"sites":sites,"files":files})
}

// Authorization runs before either cursor validation or ETag comparison.
pub(crate) async fn pull(
    State(app): State<App>,
    headers: HeaderMap,
    Query(options): Query<Options>,
) -> Result<Response> {
    let origin = app.url("");
    if options.since.is_some() || options.limit.is_some() {
        let limit = super::page_limit(options.limit)?;
        let since = options
            .since
            .map(|raw| Cursor::parse(&raw).ok_or(ApiError::bad("Invalid cursor")))
            .transpose()?;
        let page = Page::load(&app.db, origin, since, limit)
            .await?
            .ok_or(ApiError(
                StatusCode::GONE,
                "Sync cursor expired. Reload the catalog",
            ))?;
        let mut body = describe(&app, page.catalog);
        let deleted = page.deleted;
        body["deleted"] =
            json!({"shares":deleted.shares,"sites":deleted.sites,"files":deleted.files});
        body["more"] = json!(page.more);
        body["cursor"] = json!(page.cursor);
        return Ok(Json(body).into_response());
    }
    let (catalog, cursor) = Catalog::full_with_cursor(&app.db, origin).await?;
    let snapshot = catalog
        .encode(|catalog| describe(&app, catalog))
        .map_err(|_| ApiError::internal())?;
    let tag = format!("\"{}\"", snapshot.revision);
    let matches = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .any(|value| value == "*" || value.strip_prefix("W/").unwrap_or(value) == tag);
    if matches {
        return Ok((
            StatusCode::NOT_MODIFIED,
            [(header::ETAG, tag), (CURSOR, cursor)],
        )
            .into_response());
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (header::ETAG, tag),
            (CURSOR, cursor),
        ],
        snapshot.json,
    )
        .into_response())
}
