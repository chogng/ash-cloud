//! Snapshot persistence. Metadata, the body and deletion markers commit together.
use crate::{Result, Tx, digest, require_changed};
use rusqlite::{OptionalExtension, params};

pub struct Record {
    pub private: bool,
    pub owner: String,
    pub reader: Option<String>,
    pub version: Option<String>,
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

impl Tx<'_> {
    pub fn share(&self, id: &str) -> Result<Option<Record>> {
        Ok(self
            .conn
            .query_row(
                "SELECT private,owner,reader,version,kind,created,expires FROM shares WHERE id=?1",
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
                    })
                },
            )
            .optional()?)
    }

    pub fn public_shares(&self, time: i64) -> Result<Vec<Summary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,title,kind,created,expires,version FROM shares
            WHERE private=0 AND version IS NOT NULL AND (expires IS NULL OR expires>?1)
            ORDER BY created DESC",
        )?;
        Ok(stmt
            .query_map([time], |r| {
                Ok(Summary {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    kind: r.get(2)?,
                    created: r.get(3)?,
                    expires: r.get(4)?,
                    version: r.get(5)?,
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

    pub fn set_share_expiry(&self, id: &str, expires: Option<i64>) -> Result<()> {
        require_changed(self.conn.execute(
            "UPDATE shares SET expires=?1 WHERE id=?2 AND version IS NOT NULL",
            params![expires, id],
        )?)
    }

    pub fn revoke_share(
        &self,
        id: &str,
        private: bool,
        owner: &str,
        time: i64,
        deadline: i64,
    ) -> Result<()> {
        self.conn.execute("INSERT INTO shares(id,private,owner,created,deadline) VALUES(?1,?2,?3,?4,?5)
            ON CONFLICT(id) DO UPDATE SET reader=NULL,version=NULL,kind=NULL,title=NULL,expires=NULL",
            params![id,private,owner,time,deadline])?;
        Ok(())
    }

    // Count every live link, including duplicates. Replacements do not pay twice.
    pub fn other_share_bytes(&self, id: &str, time: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT coalesce(sum(length(bytes)),0) FROM shares JOIN share_bodies USING(version)
            WHERE id<>?1 AND (expires IS NULL OR expires>?2)",
            params![id, time],
            |r| r.get(0),
        )?)
    }

    pub fn put_share(&self, s: Snapshot<'_>) -> Result<String> {
        let version = digest(s.bytes);
        self.conn.execute(
            "INSERT INTO share_bodies(version,bytes) VALUES(?1,?2) ON CONFLICT(version) DO NOTHING",
            params![version, s.bytes],
        )?;
        self.conn.execute("INSERT INTO shares(id,private,owner,reader,version,created,expires,deadline,kind,title)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
            ON CONFLICT(id) DO UPDATE SET version=excluded.version,title=excluded.title",
            params![s.id,s.private,s.owner,s.reader,version,s.created,s.expires,s.deadline,s.kind,s.title])?;
        Ok(version)
    }

    pub(super) fn expire_shares(&self, time: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE shares SET version=NULL,title=NULL,kind=NULL,reader=NULL,expires=NULL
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
