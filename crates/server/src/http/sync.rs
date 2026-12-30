use super::{files, share, sites};
use crate::{ApiError, App, Result};
use ash_cloud_sync::Catalog;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

// Always run content authorization before comparing revisions.
pub(crate) async fn pull(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    let snapshot = Catalog::load(&app.db)
        .await?
        .encode(|catalog| {
            let shares: Vec<_> = catalog
                .shares
                .into_iter()
                .map(|s| share::describe(&app, s))
                .collect();
            let sites: Vec<_> = catalog
                .sites
                .into_iter()
                .map(|s| sites::describe(&app, s))
                .collect();
            let files: Vec<_> = catalog
                .files
                .into_iter()
                .map(|f| files::describe(&app, f))
                .collect();
            json!({"shares":shares,"sites":sites,"files":files})
        })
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
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response());
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (header::ETAG, tag),
        ],
        snapshot.json,
    )
        .into_response())
}
