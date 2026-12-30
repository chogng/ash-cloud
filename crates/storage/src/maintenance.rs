use crate::{Db, Result, Tx, now};

pub struct Usage {
    pub logical_share_bytes: i64,
    pub stored_share_bytes: i64,
    pub blob_bytes: i64,
    pub sites: i64,
    pub files: i64,
    pub devices: i64,
}

impl Tx<'_> {
    pub fn usage(&self, time: i64) -> Result<Usage> {
        Ok(self.conn.query_row(
            "SELECT
            (SELECT coalesce(sum(length(bytes)),0) FROM shares JOIN share_bodies USING(version)
                WHERE expires IS NULL OR expires>?1),
            (SELECT coalesce(sum(length(bytes)),0) FROM share_bodies),
            (SELECT coalesce(sum(length(bytes)),0) FROM blobs),
            (SELECT count(*) FROM sites),
            (SELECT count(*) FROM files),
            (SELECT count(*) FROM devices)",
            [time],
            |r| {
                Ok(Usage {
                    logical_share_bytes: r.get(0)?,
                    stored_share_bytes: r.get(1)?,
                    blob_bytes: r.get(2)?,
                    sites: r.get(3)?,
                    files: r.get(4)?,
                    devices: r.get(5)?,
                })
            },
        )?)
    }

    pub fn expire(&self, time: i64) -> Result<()> {
        self.expire_shares(time)?;
        self.expire_file_links(time)
    }
}

impl Db {
    pub async fn clean(&self) -> Result<()> {
        self.run(|tx| tx.expire(now())).await
    }
}
