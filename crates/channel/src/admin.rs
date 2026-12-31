//! Installation-wide counts never grant space membership or disclose conversations.
use super::*;
use ash_cloud_collaboration_api::Page;
use sqlx::Row;

pub async fn list(db: &mut SqliteConnection, p: &Page) -> anyhow::Result<Value> {
    let (spaces, channels, members): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),coalesce(sum(json_array_length(data,'$.channels')),0),
        coalesce(sum(json_array_length(data,'$.members')),0) FROM collaboration_spaces",
    )
    .fetch_one(&mut *db)
    .await?;
    let rows=sqlx::query("SELECT rowid,json_array_length(data,'$.channels'),json_array_length(data,'$.members'),
        json_extract(data,'$.revision') FROM collaboration_spaces ORDER BY rowid DESC LIMIT ? OFFSET ?")
        .bind(Page::SIZE).bind(p.offset()).fetch_all(db).await?;
    let mut items = vec![];
    for r in rows {
        items.push(
            json!({"number":r.try_get::<i64,_>(0)?,"channels":r.try_get::<i64,_>(1)?,
            "members":r.try_get::<i64,_>(2)?,"revision":r.try_get::<i64,_>(3)?}),
        );
    }
    Ok(p.result(
        spaces,
        json!({"spaces":spaces,"channels":channels,"members":members}),
        items,
    ))
}

/// Use exactly the same owner checks, expected revision and visibility as Ash.
pub async fn manage(channels: &Channels, request: &Input<'_>) -> Response {
    match dispatch(channels, None, request, request.uri.path()).await {
        Ok(mut snapshot) => {
            if let Some(entries) = snapshot["channels"].as_array_mut() {
                for channel in entries {
                    if let Some(fields) = channel.as_object_mut() {
                        fields.remove("latest");
                    }
                }
            }
            Json(snapshot).into_response()
        }
        Err(err) => failure(err),
    }
}
