//! Room health only. Document bodies, selections and access keys never enter the list.
use ash_cloud_collaboration_api::Page;
use serde_json::{Value, json};
use sqlx::{Row, SqliteConnection};

pub async fn list(db: &mut SqliteConnection, p: &Page) -> anyhow::Result<Value> {
    // Keep this window in step with ash-collab's presence expiry.
    let cutoff = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64
        - 60_000;
    let (total,notes,online):(i64,i64,i64)=sqlx::query_as(
        "SELECT count(*),count(*) FILTER(WHERE room_id LIKE 'channel-notes-%'),
        (SELECT count(*) FROM document_collaboration_presence WHERE updated_at_ms>=?) FROM document_collaboration_rooms")
        .bind(cutoff).fetch_one(&mut *db).await?;
    let rows=sqlx::query("SELECT r.room_id,version,checkpoint_version,
        (SELECT count(*) FROM document_collaboration_presence WHERE room_id=r.room_id AND updated_at_ms>=?) AS online,
        (SELECT count(*) FROM document_collaboration_room_members WHERE room_id=r.room_id AND revoked_at_ms IS NULL)
        FROM document_collaboration_rooms r
        WHERE (?='' OR (room_id LIKE 'channel-notes-%')=(?='notes')) ORDER BY online DESC,r.rowid DESC LIMIT ? OFFSET ?")
        .bind(cutoff).bind(&p.filter).bind(&p.filter).bind(Page::SIZE).bind(p.offset()).fetch_all(db).await?;
    let mut items = vec![];
    for r in rows {
        let id: String = r.try_get(0)?;
        items.push(json!({"id":id,"notes":id.starts_with("channel-notes-"),"version":r.try_get::<i64,_>(1)?,
            "checkpoint":r.try_get::<i64,_>(2)?,"online":r.try_get::<i64,_>(3)?,"members":r.try_get::<i64,_>(4)?}));
    }
    let count = match p.filter.as_str() {
        "notes" => notes,
        "standalone" => total - notes,
        _ => total,
    };
    Ok(p.result(
        count,
        json!({"rooms":total,"notes":notes,"online":online}),
        items,
    ))
}
