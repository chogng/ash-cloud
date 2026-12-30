//! Snapshot persistence. Metadata, the body and deletion markers commit together.
use crate::{Result, Tx, digest, now};
use rusqlite::{OptionalExtension, params};

pub struct Record {
    pub private: bool,
    pub owner: String,
    pub reader: Option<String>,
    pub version: Option<String>,
    pub revision: i64,
    pub kind: Option<String>,
    pub created: i64,
    pub expires: Option<i64>,
}

pub struct Summary {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub version: String,
    pub created: i64,
    pub expires: Option<i64>,
}

pub struct Snapshot<'a> {
    pub id: &'a str,
    pub private: bool,
    pub owner: &'a str,
    pub reader: Option<&'a str>,
    pub created: i64,
    pub expires: Option<i64>,
    pub deadline: i64,
    pub kind: &'a str,
    pub title: &'a str,
    pub bytes: &'a [u8],
}

// Existing v1 clients already store and echo a 64-character opaque version.
// Keep their initial validator across migration, then advance even on TTL edits.
fn validator(body: String, revision: i64) -> String {
    if revision == 1 {
        body
    } else {
        digest(format!("ash-share-revision/{revision}/{body}"))
    }
}

impl Record {
    pub fn validator(&self) -> Option<String> {
        self.version
            .clone()
            .map(|body| validator(body, self.revision))
    }
}

impl Tx<'_> {
    pub fn share(&self, id: &str) -> Result<Option<Record>> {
        Ok(self
            .conn
            .query_row(
                "SELECT private,owner,reader,version,kind,created,expires,revision FROM shares WHERE id=?1",
                [id],
                |r| {
                    Ok(Record {
                        private: r.get(0)?,
                        owner: r.get(1)?,
                        reader: r.get(2)?,
                        version: r.get(3)?,
                        kind: r.get(4)?,
                        created: r.get(5)?,
                        expires: r.get(6)?,
                        revision: r.get(7)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn public_shares(&self, time: i64) -> Result<Vec<Summary>> {
        self.select_shares(time, crate::Selection::All)
    }

    pub fn select_shares(
        &self,
        time: i64,
        selection: crate::Selection<'_>,
    ) -> Result<Vec<Summary>> {
        let (sql, args) = selection.query(
            "SELECT id,title,kind,created,expires,version,revision FROM shares
            WHERE private=0 AND version IS NOT NULL AND (expires IS NULL OR expires>?)",
            "id",
            "created DESC,id",
            vec![time.into()],
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(Summary {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    kind: r.get(2)?,
                    created: r.get(3)?,
                    expires: r.get(4)?,
                    version: validator(r.get(5)?, r.get(6)?),
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn public_snapshot(&self, id: &str, time: i64) -> Result<(String, Vec<u8>)> {
        Ok(self.conn.query_row(
            "SELECT kind,bytes FROM shares JOIN share_bodies USING(version)
            WHERE id=?1 AND private=0 AND (expires IS NULL OR expires>?2)",
            params![id, time],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn private_snapshot(&self, id: &str, reader: &str, time: i64) -> Result<Vec<u8>> {
        Ok(self.conn.query_row(
            "SELECT bytes FROM shares JOIN share_bodies USING(version)
            WHERE id=?1 AND reader=?2 AND private=1 AND (expires IS NULL OR expires>?3)",
            params![id, reader, time],
            |r| r.get(0),
        )?)
    }

    pub fn set_share_expiry(&self, id: &str, expires: Option<i64>) -> Result<String> {
        let (version, private) = self.conn.query_row(
            "UPDATE shares SET expires=?1,revision=revision+1,updated_at=?3
             WHERE id=?2 AND version IS NOT NULL RETURNING version,revision,private",
            params![expires, id, now()],
            |r| Ok((validator(r.get(0)?, r.get(1)?), r.get::<_, bool>(2)?)),
        )?;
        self.audit("share.renew", (!private).then_some(id), None)?;
        Ok(version)
    }

    pub fn revoke_share(
        &self,
        id: &str,
        private: bool,
        owner: &str,
        time: i64,
        deadline: i64,
    ) -> Result<()> {
        let changed = self.conn.execute(
            "INSERT INTO shares(id,private,owner,created,deadline,updated_at)
             VALUES(?1,?2,?3,?4,?5,?4) ON CONFLICT(id) DO UPDATE SET
             revision=revision+1,updated_at=?4,reader=NULL,version=NULL,
             kind=NULL,title=NULL,expires=NULL WHERE shares.version IS NOT NULL",
            params![id, private, owner, time, deadline],
        )?;
        if changed > 0 {
            self.audit("share.revoke", (!private).then_some(id), None)?;
        }
        Ok(())
    }

    pub(super) fn live_share_bytes(&self, time: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT link_bytes - (SELECT coalesce(sum(length(bytes)),0)
                FROM shares JOIN share_bodies USING(version) WHERE expires<=?1)
            FROM storage_usage WHERE id=1",
            [time],
            |r| r.get(0),
        )?)
    }

    pub fn other_share_bytes(&self, id: &str, time: i64) -> Result<i64> {
        let previous: Option<i64> = self
            .conn
            .query_row(
                "SELECT length(bytes) FROM shares JOIN share_bodies USING(version)
                WHERE id=?1 AND (expires IS NULL OR expires>?2)",
                params![id, time],
                |r| r.get(0),
            )
            .optional()?;
        Ok(self.live_share_bytes(time)? - previous.unwrap_or(0))
    }

    pub fn put_share(&self, s: Snapshot<'_>) -> Result<String> {
        self.write_payload(s.bytes.len(), || {
            let version = digest(s.bytes);
            self.conn.execute(
                "INSERT INTO share_bodies(version,bytes) VALUES(?1,?2) ON CONFLICT(version) DO NOTHING",
                params![version, s.bytes],
            )?;
            let revision = self.conn.query_row(
                "INSERT INTO shares(id,private,owner,reader,version,created,expires,deadline,kind,title,updated_at)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                ON CONFLICT(id) DO UPDATE SET version=excluded.version,title=excluded.title,
                    revision=revision+1,updated_at=excluded.updated_at RETURNING revision",
                params![
                    s.id, s.private, s.owner, s.reader, version, s.created, s.expires,
                    s.deadline, s.kind, s.title, now()
                ],
                |r| r.get(0),
            )?;
            let action = if revision == 1 { "share.create" } else { "share.replace" };
            self.audit(action, (!s.private).then_some(s.id), None)?;
            Ok(validator(version, revision))
        })
    }

    pub(super) fn expire_shares(&self, time: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO audit_logs(created,actor,action,target)
             SELECT ?1,'system','share.expire',CASE WHEN private=0 THEN id END FROM shares WHERE expires<=?1",
            [time])?;
        self.conn.execute(
            "UPDATE shares SET revision=revision+1,updated_at=?1,
            version=NULL,title=NULL,kind=NULL,reader=NULL,expires=NULL
            WHERE expires<=?1",
            [time],
        )?;
        self.conn.execute(
            "DELETE FROM shares WHERE version IS NULL AND deadline<=?1",
            [time],
        )?;
        Ok(())
    }
}
