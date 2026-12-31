//! Combine durable call metadata with an optional, live media observation.
//! Never serialize a CallSnapshot, device identifier, participant or room key.
use ash_cloud_collaboration_api::Page;
use serde_json::{Value, json};
use sqlx::{Row, SqliteConnection};
use std::collections::HashMap;

pub struct RoomUsage {
    pub connected: u32,
    pub created: i64,
}

pub async fn list(
    db: &mut SqliteConnection,
    p: &Page,
    usage: Option<&HashMap<String, RoomUsage>>,
) -> anyhow::Result<Value> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='media_calls')",
    )
    .fetch_one(&mut *db)
    .await?;
    if !exists {
        return Ok(p.result(0, json!({"calls":0,"open":0,"devices":0}), vec![]));
    }
    let (total,open,devices):(i64,i64,i64)=sqlx::query_as("SELECT count(*),
        count(*) FILTER(WHERE json_extract(snapshot,'$.mediaState.state')!='closed'),
        (SELECT count(*) FROM media_devices d JOIN media_calls c ON d.call_id=c.id WHERE json_extract(c.snapshot,'$.mediaState.state')!='closed')
        FROM media_calls").fetch_one(&mut *db).await?;
    let rows=sqlx::query("SELECT c.rowid,json_extract(snapshot,'$.mediaState.state') AS state,
        json_extract(snapshot,'$.channelId') IS NOT NULL,json_array_length(snapshot,'$.members'),
        (SELECT count(*) FROM media_devices WHERE call_id=c.id),json_extract(snapshot,'$.mediaRoom'),
        json_extract(snapshot,'$.revision'),json_extract(snapshot,'$.mediaEpoch')
        FROM media_calls c WHERE (?='' OR (state='closed')=(?='closed')) ORDER BY (state='closed'), c.rowid DESC LIMIT ? OFFSET ?")
        .bind(&p.filter).bind(&p.filter).bind(Page::SIZE).bind(p.offset()).fetch_all(db).await?;
    let mut items = vec![];
    for r in rows {
        let state: String = r.try_get(1)?;
        let name: String = r.try_get(5)?;
        let observation = usage.and_then(|u| u.get(&name));
        items.push(json!({"number":r.try_get::<i64,_>(0)?,"state":state,"channel":r.try_get::<bool,_>(2)?,
            "members":r.try_get::<i64,_>(3)?,"devices":r.try_get::<i64,_>(4)?,
            "online":usage.map(|_|observation.map_or(0,|v|v.connected)),
            "created":observation.map(|v|v.created),"revision":r.try_get::<i64,_>(6)?,"epoch":r.try_get::<i64,_>(7)?}));
    }
    let count = match p.filter.as_str() {
        "open" => open,
        "closed" => total - open,
        _ => total,
    };
    Ok(p.result(
        count,
        json!({"calls":total,"open":open,"devices":devices}),
        items,
    ))
}

/// Bind a console row to a separately supplied call owner key. The normal
/// durable end operation still checks membership, role and revision.
pub async fn end(
    runtime: &super::CallRuntime,
    events: &dyn super::CallEvents,
    db: &mut SqliteConnection,
    number: i64,
    input: &super::Input<'_>,
) -> anyhow::Result<axum::http::StatusCode> {
    use super::CallAccess;
    use axum::http::StatusCode;
    let Some(id): Option<String> = sqlx::query_scalar("SELECT id FROM media_calls WHERE rowid=?")
        .bind(number)
        .fetch_optional(db)
        .await?
    else {
        return Ok(StatusCode::NOT_FOUND);
    };
    if !runtime.read(input.token).await.is_ok_and(|c| c.id == id) {
        return Ok(StatusCode::FORBIDDEN);
    }
    let response = super::handle(Some(runtime), events, input).await;
    Ok(if response.status().is_success() {
        StatusCode::NO_CONTENT
    } else {
        response.status()
    })
}
