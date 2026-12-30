use crate::{ApiError, App, Result, http::page_limit};
use axum::{
    Json,
    extract::{Query, State},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Options {
    before: Option<i64>,
    limit: Option<u32>,
    device: Option<String>,
    from: Option<i64>,
    until: Option<i64>,
}

pub(super) async fn list(
    State(app): State<App>,
    Query(query): Query<Options>,
) -> Result<Json<Value>> {
    let limit = page_limit(query.limit)?;
    if query.from.unwrap_or(0) < 0
        || query.from.unwrap_or(0) >= query.until.unwrap_or(i64::MAX)
        || query.before.is_some_and(|n| n <= 0)
        || query.device.as_ref().is_some_and(|s| {
            s.len() != 32
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
    {
        return Err(ApiError::bad("Invalid audit filter"));
    }
    let mut entries = app
        .db
        .run(move |tx| {
            tx.audit_between(
                query.before,
                query.device.as_deref(),
                limit + 1,
                query.from,
                query.until,
            )
        })
        .await?;
    let next = if entries.len() > limit as usize {
        entries.pop();
        entries.last().map(|e| e.id)
    } else {
        None
    };
    let items: Vec<_> = entries
        .into_iter()
        .map(|e| {
            json!({
                "id":e.id,"createdAt":e.created,"actor":e.actor,"deviceId":e.device_id,
                "action":e.action,"target":e.target,"version":e.version,
            })
        })
        .collect();
    Ok(Json(json!({"items":items,"nextBefore":next})))
}
