//! Meeting operational metadata. Access to actual minutes and claims stays member-scoped.
use super::*;
use ash_cloud_collaboration_api::Page;

async fn days(db: &mut SqliteConnection) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT days FROM meeting_policy WHERE singleton=1")
            .fetch_optional(db)
            .await?
            .unwrap_or(0),
    )
}

pub async fn list(db: &mut SqliteConnection, p: &Page) -> Result<Value> {
    let (total, active, minutes): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),count(*) FILTER(WHERE ended=0),
        (SELECT count(DISTINCT meeting_id) FROM meeting_outputs) FROM meetings",
    )
    .fetch_one(&mut *db)
    .await?;
    let rows=sqlx::query("SELECT ordinal,data,
        (SELECT count(*) FROM meeting_segments WHERE meeting_id=m.id),
        (SELECT count(*) FROM meeting_outputs WHERE meeting_id=m.id)
        FROM meetings m WHERE (?='' OR (ended=0)=(?='active')) ORDER BY (ended=0) DESC, ordinal DESC LIMIT ? OFFSET ?")
        .bind(&p.filter).bind(&p.filter).bind(Page::SIZE).bind(p.offset()).fetch_all(&mut *db).await?;
    let mut items = vec![];
    for r in rows {
        let m = Meeting::from_row(&r)?;
        let mut actions = 0;
        let mut claims = 0;
        if let Some(output) = minutes::latest(db, &m.id).await? {
            actions = output["items"].as_array().map_or(0, |a| {
                a.iter().filter(|item| item["kind"] == "action").count()
            });
            claims = assignments::list(db, &m.id, &output)
                .await?
                .as_array()
                .map_or(0, Vec::len);
        }
        items.push(
            json!({"number":r.try_get::<i64,_>(0)?,"started":m.started,"ended":m.ended,
            "state":m.state(),"pending":m.pending,"segments":r.try_get::<i64,_>(2)?,
            "versions":r.try_get::<i64,_>(3)?,"actions":actions,"claims":claims}),
        );
    }
    let count = match p.filter.as_str() {
        "active" => active,
        "ended" => total - active,
        _ => total,
    };
    Ok(p.result(
        count,
        json!({"meetings":total,"active":active,"minutes":minutes,"days":days(db).await?}),
        items,
    ))
}

impl Meetings {
    pub async fn set_retention(&self, keep: u32, previous: u32) -> Result<bool> {
        anyhow::ensure!(keep <= 3650, "Invalid meeting retention");
        let mut db = self.0.lock().await;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        if days(&mut tx).await? != i64::from(previous) {
            return Ok(false);
        }
        sqlx::query("INSERT OR REPLACE INTO meeting_policy(singleton,days) VALUES(1,?)")
            .bind(i64::from(keep))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn clean(&self) -> Result<()> {
        let mut db = self.0.lock().await;
        if days(&mut db).await? == 0 {
            return Ok(());
        }
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let retention = days(&mut tx).await?;
        if retention == 0 {
            return Ok(());
        }
        let cutoff = now() as i64 - retention * 86_400_000;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM meetings WHERE ended>0 AND ended<=? ORDER BY ended LIMIT 100",
        )
        .bind(cutoff)
        .fetch_all(&mut *tx)
        .await?;
        for id in ids {
            for query in [
                "DELETE FROM meeting_segments WHERE meeting_id=?",
                "DELETE FROM meeting_outputs WHERE meeting_id=?",
                "DELETE FROM meeting_assignments WHERE meeting_id=?",
                "DELETE FROM meetings WHERE id=?",
            ] {
                sqlx::query(query).bind(&id).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cleanup_is_opt_in_and_never_removes_an_active_or_recent_meeting() {
        let meetings = Meetings::open(Path::new(":memory:")).await.unwrap();
        {
            let mut db = meetings.0.lock().await;
            for (id, ended) in [("active", 0), ("recent", now() as i64), ("expired", 1)] {
                sqlx::query("INSERT INTO meetings(id,call_id,creator,operation,ended,data) VALUES(?,?,'a','start',?,'{}')")
                .bind(id).bind(id).bind(ended).execute(&mut *db).await.unwrap();
                sqlx::query("INSERT INTO meeting_outputs VALUES(?,1,'a','op','{}')")
                    .bind(id)
                    .execute(&mut *db)
                    .await
                    .unwrap();
            }
        }
        meetings.clean().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM meetings")
                .fetch_one(&mut *meetings.0.lock().await)
                .await
                .unwrap(),
            3
        );
        assert!(meetings.set_retention(30, 0).await.unwrap());
        meetings.clean().await.unwrap();
        let mut db = meetings.0.lock().await;
        for query in [
            "SELECT id FROM meetings ORDER BY id",
            "SELECT meeting_id FROM meeting_outputs ORDER BY meeting_id",
        ] {
            let ids: Vec<String> = sqlx::query_scalar(query).fetch_all(&mut *db).await.unwrap();
            assert_eq!(ids, ["active", "recent"]);
        }
    }
}
