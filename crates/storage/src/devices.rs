use crate::{Result, Tx, require_changed};
use rusqlite::params;

pub struct Device {
    pub id: String,
    pub label: String,
    pub created: i64,
    pub last_seen: Option<i64>,
}

impl Tx<'_> {
    pub fn pair_device(&self, verifier: &str, time: i64) -> Result<String> {
        Ok(self.conn.query_row(
            "INSERT INTO devices(hash,created) VALUES(?1,?2) RETURNING id",
            params![verifier, time],
            |row| row.get(0),
        )?)
    }

    pub fn device_authorized(&self, verifier: &str, time: i64) -> Result<bool> {
        let valid = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM devices WHERE hash=?1)",
            [verifier],
            |row| row.get::<_, bool>(0),
        )?;
        if valid {
            // Avoid a database write for every authenticated request.
            self.conn.execute(
                "UPDATE devices SET last_seen=?1 WHERE hash=?2
                AND (last_seen IS NULL OR last_seen <= ?1 - 60000)",
                params![time, verifier],
            )?;
        }
        Ok(valid)
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id,label,created,last_seen FROM devices ORDER BY created DESC,id")?;
        Ok(stmt
            .query_map([], |r| {
                Ok(Device {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    created: r.get(2)?,
                    last_seen: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn label_device(&self, id: &str, label: &str) -> Result<()> {
        require_changed(self.conn.execute(
            "UPDATE devices SET label=?1 WHERE id=?2",
            params![label, id],
        )?)
    }

    pub fn revoke_device(&self, id: &str) -> Result<()> {
        require_changed(self.conn.execute("DELETE FROM devices WHERE id=?1", [id])?)
    }
}
