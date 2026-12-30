use crate::{Db, Error, Result, Tx, now};
use rusqlite::params;

const MIB: i64 = 1024 * 1024;

pub struct Usage {
    pub logical_share_bytes: i64,
    pub stored_share_bytes: i64,
    pub blob_bytes: i64,
    pub sites: i64,
    pub files: i64,
    pub devices: i64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub limit_mib: u32,
    pub reserve_mib: u32,
    pub keep_versions: u32,
    pub max_age_days: u32,
}

impl Policy {
    pub fn valid(&self) -> bool {
        (1..=i32::MAX as u32).contains(&self.limit_mib)
            && self.reserve_mib <= i32::MAX as u32
            && self.keep_versions <= 1_000_000
            && self.max_age_days <= 36500
    }
}

impl Tx<'_> {
    pub fn policy(&self) -> Result<Policy> {
        Ok(self.conn.query_row(
            "SELECT limit_mib,reserve_mib,keep_versions,max_age_days
            FROM storage_policy WHERE id=1",
            [],
            |r| {
                Ok(Policy {
                    limit_mib: r.get(0)?,
                    reserve_mib: r.get(1)?,
                    keep_versions: r.get(2)?,
                    max_age_days: r.get(3)?,
                })
            },
        )?)
    }

    pub fn set_policy(&self, policy: Policy) -> Result<()> {
        crate::require_changed(self.conn.execute(
            "UPDATE storage_policy SET limit_mib=?1,reserve_mib=?2,
                keep_versions=?3,max_age_days=?4 WHERE id=1",
            params![
                policy.limit_mib,
                policy.reserve_mib,
                policy.keep_versions,
                policy.max_age_days
            ],
        )?)?;
        self.audit("policy.update", None, None)
    }

    fn available(&self) -> Result<u64> {
        fs2::available_space(self.directory).map_err(Error::Disk)
    }

    fn stored(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT blob_bytes+body_bytes FROM storage_usage WHERE id=1",
            [],
            |r| r.get(0),
        )?)
    }

    // Check the disk before staging the upload. Enforce the payload budget
    // against the final transaction state after deduplication and collection.
    pub(super) fn write_payload<T>(
        &self,
        bytes: usize,
        write: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let policy = self.policy()?;
        if self.available()? < u64::from(policy.reserve_mib) * MIB as u64 + bytes as u64 {
            return Err(Error::Full);
        }
        let before = self.stored()?;
        // The caller may handle an upload error and continue the transaction.
        // Keep a rejected payload and its collection side effects out of it.
        self.conn.execute_batch("SAVEPOINT payload")?;
        let result = write().and_then(|value| {
            if self.stored()? > before.max(i64::from(policy.limit_mib) * MIB) {
                return Err(Error::Full);
            }
            Ok(value)
        });
        if result.is_err() {
            if self.conn.is_autocommit() {
                // SQLite already rolled back the whole transaction.
                return result;
            }
            self.conn.execute_batch("ROLLBACK TO payload")?;
        }
        self.conn.execute_batch("RELEASE payload")?;
        result
    }

    pub fn usage(&self, time: i64) -> Result<Usage> {
        let available_bytes = self.available()?;
        let logical_share_bytes = self.live_share_bytes(time)?;
        Ok(self.conn.query_row(
            "SELECT body_bytes,blob_bytes,(SELECT count(*) FROM sites),
            (SELECT count(*) FROM files),(SELECT count(*) FROM devices) FROM storage_usage WHERE id=1",
            [],
            |r| Ok(Usage {
                logical_share_bytes,
                stored_share_bytes: r.get(0)?,
                blob_bytes: r.get(1)?,
                sites: r.get(2)?,
                files: r.get(3)?,
                devices: r.get(4)?,
                available_bytes,
            }),
        )?)
    }

    pub fn expire(&self, time: i64) -> Result<()> {
        self.expire_shares(time)?;
        self.expire_file_links(time)?;
        self.prune_releases(None, time)
    }
}

impl Db {
    pub async fn clean(&self) -> Result<()> {
        self.run(|tx| tx.expire(now())).await
    }
}
