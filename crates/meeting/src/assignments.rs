//! Authorize the shared claim. Private execution targets, prompts and replies stay in Ash.
use super::{
    Context, DENIED, INVALID, Input, Meeting, STALE, channel_grant, digest, identity, minutes,
    reject, require,
};
use anyhow::Result;
use ash_cloud_collaboration_api::ChannelRole;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Connection, Row, SqliteConnection};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assignment {
    space_id: String,
    channel_id: String,
    meeting_id: String,
    member_id: String,
    version: u32,
    item_index: usize,
    change: Change,
    claim_id: String,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Change {
    Claim,
    Release,
    Start,
}

// The same action can move to another position when the host regenerates minutes.
fn item_key(note: &Value) -> Option<String> {
    if note["kind"] != "action" {
        return None;
    }
    let mut sources = note["sources"]
        .as_array()?
        .iter()
        .map(Value::as_u64)
        .collect::<Option<Vec<_>>>()?;
    sources.sort_unstable();
    sources.dedup();
    Some(digest(
        &json!([note["text"].as_str()?.trim(), sources]).to_string(),
    ))
}

pub(super) async fn list(
    db: &mut SqliteConnection,
    meeting: &str,
    output: &Value,
) -> Result<Value> {
    let mut claims = BTreeMap::new();
    for row in sqlx::query(
        "SELECT item_key, member, claim_id, run_id IS NOT NULL AS started
        FROM meeting_assignments WHERE meeting_id=? AND released=0",
    )
    .bind(meeting)
    .fetch_all(db)
    .await?
    {
        claims.insert(row.try_get::<String, _>("item_key")?, row);
    }
    let mut items = vec![];
    if let Some(notes) = output["items"].as_array() {
        for (index, note) in notes.iter().enumerate() {
            let Some(key) = item_key(note) else { continue };
            if let Some(row) = claims.get(&key) {
                items.push(json!({
                    "version": output["version"], "itemIndex": index,
                    "memberId": row.try_get::<String,_>("member")?,
                    "claimId": row.try_get::<String,_>("claim_id")?,
                    "started": row.try_get::<bool,_>("started")?
                }));
            }
        }
    }
    Ok(Value::Array(items))
}

pub(super) async fn change(host: &Context<'_>, request: &Input<'_>) -> Result<Value> {
    require(request.body.len() <= 8192, INVALID)?;
    let p: Assignment = request.decode().ok_or_else(|| reject(INVALID))?;
    require(
        uuid::Uuid::parse_str(&p.claim_id).is_ok()
            && uuid::Uuid::parse_str(&p.operation_id).is_ok(),
        INVALID,
    )?;
    let grant = channel_grant(host, request.token, p.space_id, p.channel_id).await?;
    let mut db = host.meetings.0.lock().await;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let (call, actor) = identity(host, &mut tx, &grant).await?;
    require(
        actor.id == p.member_id && actor.role != ChannelRole::Viewer,
        DENIED,
    )?;
    let row = sqlx::query("SELECT data FROM meetings WHERE id=? AND call_id=?")
        .bind(&p.meeting_id)
        .bind(call)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| reject(DENIED))?;
    let m = Meeting::from_row(&row)?;
    require(m.readers.contains(&actor.id), DENIED)?;
    let output = minutes::latest(&mut tx, &m.id)
        .await?
        .ok_or_else(|| reject(STALE))?;
    require(m.ended > 0 && output["version"] == p.version, STALE)?;
    let key = item_key(&output["items"][p.item_index]).ok_or_else(|| reject(INVALID))?;
    match p.change {
        Change::Claim => {
            // Retain released IDs so an old packet cannot reclaim a task.
            sqlx::query("INSERT OR IGNORE INTO meeting_assignments(meeting_id,item_key,member,claim_id) VALUES(?,?,?,?)")
                .bind(&m.id).bind(&key).bind(&actor.id).bind(&p.claim_id).execute(&mut *tx).await?;
            let owned = sqlx::query("SELECT 1 FROM meeting_assignments WHERE meeting_id=? AND item_key=? AND member=? AND claim_id=? AND released=0")
                .bind(&m.id).bind(&key).bind(&actor.id).bind(&p.claim_id).fetch_optional(&mut *tx).await?;
            require(owned.is_some(), STALE)?;
        }
        Change::Release => {
            let changed = sqlx::query(
                "UPDATE meeting_assignments SET released=1
                WHERE meeting_id=? AND item_key=? AND member=? AND claim_id=? AND run_id IS NULL",
            )
            .bind(&m.id)
            .bind(&key)
            .bind(&actor.id)
            .bind(&p.claim_id)
            .execute(&mut *tx)
            .await?;
            require(changed.rows_affected() == 1, STALE)?;
        }
        Change::Start => {
            // A retry has to present the same private creation/command ID.
            let changed = sqlx::query(
                "UPDATE meeting_assignments SET run_id=?
                WHERE meeting_id=? AND item_key=? AND member=? AND claim_id=? AND released=0
                AND (run_id IS NULL OR run_id=?)",
            )
            .bind(&p.operation_id)
            .bind(&m.id)
            .bind(&key)
            .bind(&actor.id)
            .bind(&p.claim_id)
            .bind(&p.operation_id)
            .execute(&mut *tx)
            .await?;
            require(changed.rows_affected() == 1, STALE)?;
        }
    }
    let assignments = list(&mut tx, &m.id, &output).await?;
    tx.commit().await?;
    Ok(json!({"assignments":assignments}))
}
