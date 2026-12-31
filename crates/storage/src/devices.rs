use crate::{Result, Tx, require_changed};
use rusqlite::{OptionalExtension, params};

pub struct Device {
    pub id: String,
    pub label: String,
    pub account: Option<String>,
    pub device_name: Option<String>,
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
            "SELECT id,label,created,last_seen,account,name FROM devices LEFT JOIN device_accounts ON device_id=id WHERE 1",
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
                    account: r.get(4)?,
                    device_name: r.get(5)?,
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

impl Tx<'_> {
    pub fn enroll_device(&self, id: &str, account: &str, name: &str) -> Result<()> {
        let inserted = self.conn.execute(
            "INSERT INTO device_accounts(device_id,account,name) VALUES(?1,?2,?3)
             ON CONFLICT(account,name) DO NOTHING",
            params![id, account, name],
        )?;
        if inserted == 0 {
            return Err(crate::Error::DeviceNameTaken);
        }
        self.conn.execute(
            "UPDATE devices SET label=?1 WHERE id=?2",
            params![format!("{account}/{name}"), id],
        )?;
        Ok(())
    }

    pub fn device_account(&self, id: &str) -> Result<(String, String)> {
        Ok(self.conn.query_row(
            "SELECT account,name FROM device_accounts WHERE device_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn account_devices(&self, account: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT device_id,name FROM device_accounts WHERE account=?1 ORDER BY name")?;
        Ok(stmt
            .query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
}
