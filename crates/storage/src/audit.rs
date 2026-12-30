//! Write only stable public identifiers, never arbitrary request metadata.
use crate::{Result, Tx, now};
use rusqlite::params;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actor {
    Master,
    Device(String),
    Owner,
    Pairing,
    System,
}

pub struct Entry {
    pub id: i64,
    pub created: i64,
    pub actor: String,
    pub device_id: Option<String>,
    pub action: String,
    pub target: Option<String>,
    pub version: Option<i64>,
}

impl Tx<'_> {
    pub(super) fn audit(
        &self,
        action: &'static str,
        target: Option<&str>,
        version: Option<i64>,
    ) -> Result<()> {
        self.audit_as(self.actor, action, target, version)
    }

    pub(super) fn audit_as(
        &self,
        actor: &Actor,
        action: &'static str,
        target: Option<&str>,
        version: Option<i64>,
    ) -> Result<()> {
        let (kind, id) = match actor {
            Actor::Device(id) => ("device", Some(id.as_str())),
            Actor::Master => ("master", None),
            Actor::Owner => ("owner", None),
            Actor::Pairing => ("pairing", None),
            Actor::System => ("system", None),
        };
        self.conn
            .prepare_cached(
                "INSERT INTO audit_logs(created,actor,device_id,action,target,version)
            VALUES(?1,?2,?3,?4,?5,?6)",
            )?
            .execute(params![now(), kind, id, action, target, version])?;
        Ok(())
    }

    pub fn audit_entries(
        &self,
        before: Option<i64>,
        device: Option<&str>,
        limit: u32,
    ) -> Result<Vec<Entry>> {
        self.audit_between(before, device, limit, None, None)
    }

    pub fn audit_between(
        &self,
        before: Option<i64>,
        device: Option<&str>,
        limit: u32,
        from: Option<i64>,
        until: Option<i64>,
    ) -> Result<Vec<Entry>> {
        // Keep the per-device query indexable even for a sparse history.
        let filter = if device.is_some() {
            "AND related_device=?5"
        } else {
            ""
        };
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT id,created,actor,device_id,action,target,version FROM audit_logs
             WHERE id < ?1 AND created>=?3 AND created<?4 {filter} ORDER BY id DESC LIMIT ?2"
        ))?;
        let mut args: Vec<rusqlite::types::Value> = vec![
            before.unwrap_or(i64::MAX).into(),
            limit.into(),
            from.unwrap_or(0).into(),
            until.unwrap_or(i64::MAX).into(),
        ];
        if let Some(id) = device {
            args.push(id.to_owned().into());
        }
        Ok(stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(Entry {
                    id: r.get(0)?,
                    created: r.get(1)?,
                    actor: r.get(2)?,
                    device_id: r.get(3)?,
                    action: r.get(4)?,
                    target: r.get(5)?,
                    version: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}
