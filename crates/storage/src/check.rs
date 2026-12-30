//! Offline diagnostics. Never call Db::open here, as that would apply upgrades.
use crate::{digest, migrations};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

pub struct Check {
    pub version: usize,
    pub pending: Vec<&'static str>,
    pub share_bodies: u64,
    pub blobs: u64,
}

/// Validate one consistent snapshot without starting listeners, migrating or cleaning it.
pub fn check(path: &Path) -> Result<Check> {
    let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Cannot open existing database at {}", path.display()))?;
    let tx = conn.transaction()?;
    let (version, pending) = migrations::pending(&tx)?;
    ensure!(version > 0, "Uninitialized Ash Cloud database");
    let healthy: String = tx.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    ensure!(healthy == "ok", "SQLite integrity check failed");
    ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Dangling storage reference"
    );
    for table in [
        "files",
        "sites",
        "releases",
        "assets",
        "retired_ports",
        "shares",
    ] {
        ensure!(
            tx.table_exists(None, table)?,
            "Required table missing: {table}"
        );
    }
    if version == 2 {
        ensure!(
            tx.table_exists(None, "paired_devices")?,
            "Missing paired devices"
        );
    }
    if version >= 3 {
        ensure!(tx.table_exists(None, "devices")?, "Missing devices");
    }
    let share_bodies = if version < 4 {
        verify_legacy_snapshots(&tx)?
    } else {
        verify_hashes(&tx, "SELECT version,bytes FROM share_bodies")
            .context("Share body integrity check failed")?
    };
    let blobs = verify_hashes(&tx, "SELECT hash,bytes FROM blobs")
        .context("File or site integrity check failed")?;
    tx.commit()?;
    Ok(Check {
        version,
        pending,
        share_bodies,
        blobs,
    })
}

pub(super) fn verify_legacy_snapshots(conn: &Connection) -> Result<u64> {
    verify_hashes(
        conn,
        "SELECT version,content FROM shares WHERE content IS NOT NULL OR version IS NOT NULL",
    )
    .context("Snapshot integrity check failed, original shares preserved")
}

// Borrow just the current SQLite row, including for large deployments.
fn verify_hashes(conn: &Connection, sql: &str) -> Result<u64> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query([])?;
    let mut verified = 0;
    while let Some(row) = rows.next()? {
        let hash = row.get_ref(0)?.as_str()?;
        let bytes = row.get_ref(1)?.as_blob()?;
        ensure!(
            digest(bytes) == hash,
            "Stored bytes differ from their digest"
        );
        verified += 1;
    }
    Ok(verified)
}
