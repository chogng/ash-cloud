//! Sites and Files share physical bytes. Snapshot bodies have separate accounting.
use crate::{Result, Tx, digest};
use rusqlite::params;

impl Tx<'_> {
    pub(super) fn put_blob(&self, data: &[u8]) -> Result<(String, usize)> {
        let hash = digest(data);
        let inserted = self.conn.execute(
            "INSERT INTO blobs(hash,bytes) VALUES(?1,?2) ON CONFLICT(hash) DO NOTHING",
            params![hash, data],
        )?;
        Ok((hash, inserted * data.len()))
    }
}
