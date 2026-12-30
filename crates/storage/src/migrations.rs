use crate::{Tx, digest, now};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};

struct Step {
    name: &'static str,
    sql: &'static str,
    verify: Option<fn(&Connection) -> Result<()>>,
}

macro_rules! migration {
    ($name:literal $(, $verify:ident)?) => {
        Step {
            name: $name,
            verify: migration!(@verify $($verify)?),
            sql: include_str!(concat!("../../../migrations/", $name, ".sql")),
        }
    };
    (@verify) => {None};
    (@verify $verify:ident) => {Some($verify)};
}

const STEPS: &[Step] = &[
    migration!("001_initial"),
    migration!("002_paired_devices"),
    migration!("003_device_management"),
    migration!("004_share_bodies", verify_snapshots),
];

pub const SCHEMA_VERSION: usize = STEPS.len();
const LEGACY_VERSION: usize = 2;

pub struct Migration {
    pub version: u32,
    pub name: String,
    pub applied_at: Option<i64>,
}

impl Tx<'_> {
    pub fn migration_history(&self) -> crate::Result<Vec<Migration>> {
        let mut stmt = self
            .conn
            .prepare("SELECT version,name,applied_at FROM schema_migrations ORDER BY version")?;
        Ok(stmt
            .query_map([], |r| {
                Ok(Migration {
                    version: r.get(0)?,
                    name: r.get(1)?,
                    applied_at: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

struct History {
    current: usize,
    tracked: bool,
}

fn checksum(step: &Step) -> String {
    // An identical checkout can have CRLF endings on Windows.
    digest(step.sql.replace("\r\n", "\n"))
}

// Both the read-only checker and startup verify the exact same history.
fn inspect(conn: &Connection) -> Result<History> {
    let current = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize;
    ensure!(
        current <= SCHEMA_VERSION,
        "Database is newer than this server"
    );
    let tracked = conn.table_exists(None, "schema_migrations")?;
    ensure!(
        tracked || current <= LEGACY_VERSION,
        "Migration history is missing"
    );
    if tracked {
        let count: i64 =
            conn.query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))?;
        ensure!(
            count == current as i64,
            "Migration history and database version disagree"
        );
    }
    for (index, step) in STEPS.iter().enumerate() {
        let version = (index + 1) as i64;
        ensure!(
            step.name.starts_with(&format!("{version:03}_")),
            "Migrations out of order"
        );
        if tracked && index < current {
            let valid:bool=conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version=?1 AND name=?2 AND checksum=?3)",
                params![version,step.name,checksum(step)], |r| r.get(0))?;
            ensure!(valid, "Applied migration changed: {}", step.name);
        }
    }
    Ok(History { current, tracked })
}

pub(super) fn pending(conn: &Connection) -> Result<(usize, Vec<&'static str>)> {
    let current = inspect(conn)?.current;
    let names = STEPS[current..].iter().map(|s| s.name).collect();
    Ok((current, names))
}

pub(super) fn apply(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let History { current, tracked } = inspect(&tx)?;
    if !tracked {
        tx.execute_batch(
            "CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
                checksum TEXT NOT NULL, applied_at INTEGER
            ) STRICT;",
        )?;
    }
    let start = if tracked { current } else { 0 };
    for (index, step) in STEPS.iter().enumerate().skip(start) {
        let version = (index + 1) as i64;
        let applied = if index < current {
            // Historical v1/v2 installations recorded no timestamp.
            None
        } else {
            if let Some(verify) = step.verify {
                verify(&tx).with_context(|| format!("Preflight for {} failed", step.name))?;
            }
            tx.execute_batch(step.sql)
                .with_context(|| format!("Migration {} failed", step.name))?;
            Some(now())
        };
        tx.execute(
            "INSERT INTO schema_migrations(version,name,checksum,applied_at) VALUES(?1,?2,?3,?4)",
            params![version, step.name, checksum(step), applied],
        )?;
    }
    if current != SCHEMA_VERSION {
        ensure!(
            !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
            "Migration left dangling references"
        );
        tx.pragma_update(None, "user_version", SCHEMA_VERSION as i64)?;
    }
    tx.commit()?;
    Ok(())
}

// Never collapse old rows until every non-null content digest has been checked.
// Process one body at a time so the migration has bounded memory use.
fn verify_snapshots(conn: &Connection) -> Result<()> {
    crate::check::verify_legacy_snapshots(conn)?;
    Ok(())
}

#[cfg(test)]
mod tests;
