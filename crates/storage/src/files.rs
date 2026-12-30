use crate::{Result, Tx, require_changed};
use rusqlite::params;

pub struct File {
    pub id: String,
    pub name: String,
    pub bytes: i64,
    pub created: i64,
    pub link: Option<String>,
    pub expires: Option<i64>,
    pub hash: String,
}

impl Tx<'_> {
    pub fn add_file(&self, id: &str, name: &str, data: &[u8], created: i64) -> Result<String> {
        let (hash, _) = self.put_blob(data)?;
        self.conn.execute(
            "INSERT INTO files(id,name,hash,created) VALUES(?1,?2,?3,?4)",
            params![id, name, hash, created],
        )?;
        Ok(hash)
    }

    pub fn files(&self) -> Result<Vec<File>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,length(bytes),created,link,expires,hash
             FROM files JOIN blobs USING(hash) ORDER BY created DESC",
        )?;
        Ok(stmt
            .query_map([], |r| {
                Ok(File {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    bytes: r.get(2)?,
                    created: r.get(3)?,
                    link: r.get(4)?,
                    expires: r.get(5)?,
                    hash: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn file_by_id(&self, id: &str) -> Result<(String, Vec<u8>)> {
        Ok(self.conn.query_row(
            "SELECT name,bytes FROM files JOIN blobs USING(hash) WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn file_by_link(&self, key: &str, time: i64) -> Result<(String, Vec<u8>)> {
        Ok(self.conn.query_row(
            "SELECT name,bytes FROM files JOIN blobs USING(hash)
            WHERE link=?1 AND (expires IS NULL OR expires>?2)",
            params![key, time],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn set_file_link(&self, id: &str, key: Option<&str>, expires: Option<i64>) -> Result<()> {
        require_changed(self.conn.execute(
            "UPDATE files SET link=?1,expires=?2 WHERE id=?3",
            params![key, expires, id],
        )?)
    }

    pub fn delete_file(&self, id: &str) -> Result<()> {
        require_changed(self.conn.execute("DELETE FROM files WHERE id=?1", [id])?)?;
        self.collect_blobs()
    }

    pub(super) fn expire_file_links(&self, time: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET link=NULL,expires=NULL WHERE expires<=?1",
            [time],
        )?;
        Ok(())
    }
}
