use crate::{Tx, digest, now};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};

struct Step {
    name: &'static str,
    sql: &'static str,
}

const STEPS: &[Step] = &[
    Step {
        name: "001_initial",
        sql: include_str!("../../../migrations/001_initial.sql"),
    },
    Step {
        name: "002_integrity",
        sql: include_str!("../../../migrations/002_integrity.sql"),
    },
    Step {
        name: "003_storage",
        sql: include_str!("../../../migrations/003_storage.sql"),
    },
    Step {
        name: "004_audit",
        sql: include_str!("../../../migrations/004_audit.sql"),
    },
    Step {
        name: "005_sync",
        sql: include_str!("../../../migrations/005_sync.sql"),
    },
    Step {
        name: "006_device_accounts",
        sql: include_str!("../../../migrations/006_device_accounts.sql"),
    },
];

pub const SCHEMA_VERSION: usize = STEPS.len();

pub struct Migration {
    pub version: u32,
    pub name: String,
    pub applied_at: i64,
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

fn checksum(step: &Step) -> String {
    // An identical checkout can have CRLF endings on Windows.
    digest(step.sql.replace("\r\n", "\n"))
}

// Both the read-only checker and startup verify the exact same history.
fn inspect(conn: &Connection) -> Result<usize> {
    let current = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize;
    ensure!(
        current <= SCHEMA_VERSION,
        "Unsupported database version. Use a new --data-dir for a fresh installation"
    );
    if current == 0 {
        ensure!(
            !conn
                .prepare("SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*'")?
                .exists([])?,
            "Cannot initialize a nonempty database. Use a new --data-dir"
        );
    } else {
        ensure!(
            conn.table_exists(None, "schema_migrations")?,
            "Missing migration history. Use a new --data-dir"
        );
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
        if index < current {
            let valid: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations
                 WHERE version=?1 AND name=?2 AND checksum=?3)",
                params![version, step.name, checksum(step)],
                |r| r.get(0),
            )?;
            ensure!(valid, "Applied migration changed: {}", step.name);
        }
    }
    if current > 0 {
        verify_schema(conn, current)?;
    }
    Ok(current)
}

// Replay applied steps to check the live schema against the ledger, including
// when inspecting a pre-upgrade database offline.
fn verify_schema(conn: &Connection, version: usize) -> Result<()> {
    let expected = Connection::open_in_memory()?;
    expected.execute_batch("PRAGMA foreign_keys=ON")?;
    for step in &STEPS[..version] {
        expected.execute_batch(step.sql)?;
    }
    let objects = |db: &Connection| -> Result<std::collections::BTreeMap<String, String>> {
        let mut stmt = db.prepare(
            "SELECT type || ' ' || name,sql FROM sqlite_schema
            WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*'",
        )?;
        Ok(stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get::<_, String>(1)?.replace("\r\n", "\n")))
            })?
            .collect::<rusqlite::Result<_>>()?)
    };
    let actual = objects(conn)?;
    let required = objects(&expected)?;
    for (name, sql) in &required {
        ensure!(
            actual.get(name) == Some(sql),
            "Missing or changed schema object: {name}"
        );
    }
    ensure!(actual.len() == required.len(), "Unexpected schema objects");
    Ok(())
}

pub(super) fn pending(conn: &Connection) -> Result<(usize, Vec<&'static str>)> {
    let current = inspect(conn)?;
    let names = STEPS[current..].iter().map(|s| s.name).collect();
    Ok((current, names))
}

pub(super) fn apply(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = inspect(&tx)?;
    if current > 0 && current < SCHEMA_VERSION {
        crate::check::business(&tx, current)?;
    }
    for (index, step) in STEPS.iter().enumerate().skip(current) {
        let version = (index + 1) as i64;
        tx.execute_batch(step.sql)
            .with_context(|| format!("Migration {} failed", step.name))?;
        tx.execute(
            "INSERT INTO schema_migrations(version,name,checksum,applied_at) VALUES(?1,?2,?3,?4)",
            params![version, step.name, checksum(step), now()],
        )?;
    }
    if current != SCHEMA_VERSION {
        ensure!(
            !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
            "Migration left dangling references"
        );
        verify_schema(&tx, SCHEMA_VERSION)?;
        crate::check::business(&tx, SCHEMA_VERSION)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION as i64)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests;
