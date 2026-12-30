use crate::{Result, Tx, require_changed};
use rusqlite::{OptionalExtension, params};

pub struct Device {
    pub id: String,
    pub label: String,
    pub created: i64,
    pub last_seen: Option<i64>,
}

impl Tx<'_> {
    pub fn pair_device(&self, verifier: &str, time: i64) -> Result<String> {
        let id: String = self.conn.query_row(
            "INSERT INTO devices(hash,created) VALUES(?1,?2) RETURNING id",
            params![verifier, time],
            |row| row.get(0),
        )?;
        self.audit_as(&crate::Actor::Pairing, "device.pair", Some(&id), None)?;
        Ok(id)
    }

    pub fn device_authorized(&self, verifier: &str, time: i64) -> Result<Option<String>> {
        let id = self
            .conn
            .query_row("SELECT id FROM devices WHERE hash=?1", [verifier], |row| {
                row.get(0)
            })
            .optional()?;
        if id.is_some() {
            // Avoid a database write for every authenticated request.
            self.conn.execute(
                "UPDATE devices SET last_seen=?1 WHERE hash=?2
                AND (last_seen IS NULL OR last_seen <= ?1 - 60000)",
                params![time, verifier],
            )?;
        }
        Ok(id)
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        self.select_devices(crate::Selection::All)
    }

    pub fn select_devices(&self, selection: crate::Selection<'_>) -> Result<Vec<Device>> {
        let (sql, args) = selection.query(
            "SELECT id,label,created,last_seen FROM devices WHERE 1",
            "id",
            "created DESC,id",
            vec![],
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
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
        )?)?;
        self.audit("device.rename", Some(id), None)
    }

    pub fn revoke_device(&self, id: &str) -> Result<()> {
        require_changed(self.conn.execute("DELETE FROM devices WHERE id=?1", [id])?)?;
        self.audit("device.revoke", Some(id), None)
    }
}
