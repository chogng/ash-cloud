//! Versioned, cited minutes share the transcript's authorization boundary.
use super::{
    Context, DENIED, INVALID, Input, Meeting, STALE, channel_grant, identity, now, reject, require,
};
use anyhow::Result;
use ash_cloud_collaboration_api::ChannelRole;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Connection, Row, SqliteConnection};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Save {
    space_id: String,
    channel_id: String,
    meeting_id: String,
    operation_id: String,
    expected_version: u32,
    from_sequence: i64,
    through_sequence: i64,
    items: Vec<Note>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Note {
    kind: Kind,
    text: String,
    sources: Vec<i64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Summary,
    Decision,
    Action,
}

pub(super) async fn latest(db: &mut SqliteConnection, meeting: &str) -> Result<Option<Value>> {
    let row = sqlx::query(
        "SELECT data FROM meeting_outputs WHERE meeting_id=? ORDER BY version DESC LIMIT 1",
    )
    .bind(meeting)
    .fetch_optional(db)
    .await?;
    row.map(|r| Ok(serde_json::from_str(&r.try_get::<String, _>(0)?)?))
        .transpose()
}

pub(super) async fn save(host: &Context<'_>, request: &Input<'_>) -> Result<Value> {
    require(request.body.len() <= 256 * 1024, INVALID)?;
    let p: Save = request.decode().ok_or_else(|| reject(INVALID))?;
    require(
        (1..=96).contains(&p.operation_id.len())
            && p.from_sequence > 0
            && p.through_sequence >= p.from_sequence
            && (1..=240).contains(&p.items.len())
            && p.items.iter().any(|n| matches!(n.kind, Kind::Summary)),
        INVALID,
    )?;

    let grant = channel_grant(host, request.token, p.space_id, p.channel_id).await?;
    let mut db = host.meetings.0.lock().await;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let (call, actor) = identity(host, &mut tx, &grant).await?;
    let row = sqlx::query("SELECT data FROM meetings WHERE call_id=? AND id=?")
        .bind(&call)
        .bind(&p.meeting_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| reject(DENIED))?;
    let m = Meeting::from_row(&row)?;
    require(
        actor.role == ChannelRole::Owner && m.readers.contains(&actor.id),
        DENIED,
    )?;
    require(m.ended > 0, STALE)?;

    let previous = sqlx::query(
        "SELECT data FROM meeting_outputs WHERE meeting_id=? AND author=? AND operation=?",
    )
    .bind(&m.id)
    .bind(&actor.id)
    .bind(&p.operation_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = previous {
        let saved: Value = serde_json::from_str(&row.try_get::<String, _>(0)?)?;
        require(
            saved["fromSequence"] == p.from_sequence
                && saved["throughSequence"] == p.through_sequence
                && saved["items"] == json!(p.items),
            STALE,
        )?;
        return Ok(saved);
    }
    let current = latest(&mut tx, &m.id)
        .await?
        .map_or(0, |v| v["version"].as_u64().unwrap_or(0));
    require(
        current == u64::from(p.expected_version) && current < u64::from(u32::MAX),
        STALE,
    )?;

    let mut sources = BTreeSet::from([p.from_sequence, p.through_sequence]);
    for item in &p.items {
        require(
            !item.text.trim().is_empty()
                && item.text.len() <= 1200
                && (1..=8).contains(&item.sources.len()),
            INVALID,
        )?;
        for &seq in &item.sources {
            require(
                (p.from_sequence..=p.through_sequence).contains(&seq),
                INVALID,
            )?;
            sources.insert(seq);
        }
    }
    // Sequence numbers are global. An interval alone cannot establish meeting ownership.
    let count = sqlx::query(
        "SELECT count(*) FROM meeting_segments WHERE meeting_id=?
            AND seq IN (SELECT value FROM json_each(?))",
    )
    .bind(&m.id)
    .bind(serde_json::to_string(&sources)?)
    .fetch_one(&mut *tx)
    .await?
    .try_get::<i64, _>(0)?;
    require(count == sources.len() as i64, INVALID)?;
    let result = json!({
        "version": current+1, "createdAt": now(),
        "fromSequence": p.from_sequence, "throughSequence": p.through_sequence,
        "items": p.items
    });
    sqlx::query(
        "INSERT INTO meeting_outputs(meeting_id,version,author,operation,data) VALUES(?,?,?,?,?)",
    )
    .bind(&m.id)
    .bind((current + 1) as i64)
    .bind(&actor.id)
    .bind(&p.operation_id)
    .bind(serde_json::to_string(&result)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result)
}
