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
    let healthy: String = tx.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(healthy == "ok", "SQLite integrity check failed");
    ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Dangling storage reference"
    );
    business(&tx, version)?;
    let share_bodies = verify_hashes(&tx, "SELECT version,bytes FROM share_bodies")
        .context("Share body integrity check failed")?;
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

pub(super) fn business(conn: &Connection, version: usize) -> Result<()> {
    let reject = |reason: &str, query: &str| -> Result<()> {
        ensure!(!conn.prepare(query)?.exists([])?, "{reason}");
        Ok(())
    };
    reject(
        "Unreferenced file or site blob",
        "SELECT 1 FROM blobs b WHERE NOT EXISTS (SELECT 1 FROM files WHERE hash=b.hash)
            AND NOT EXISTS (SELECT 1 FROM assets WHERE hash=b.hash)",
    )?;
    reject(
        "Unreferenced share body",
        "SELECT 1 FROM share_bodies b WHERE NOT EXISTS (SELECT 1 FROM shares WHERE version=b.version)",
    )?;
    reject("Invalid site or retired port",
        "SELECT 1 FROM sites WHERE port NOT BETWEEN 18080 AND 28079 OR port IN (SELECT port FROM retired_ports)
        UNION ALL SELECT 1 FROM retired_ports WHERE port NOT BETWEEN 18080 AND 28079")?;
    reject("Invalid release or missing non-empty index.html",
        "SELECT 1 FROM releases r WHERE r.version<=0 OR r.spa NOT IN (0,1)
        OR NOT EXISTS (SELECT 1 FROM assets a JOIN blobs b USING(hash)
            WHERE a.site=r.site AND a.version=r.version AND path='index.html' AND length(b.bytes)>0)")?;
    reject(
        "File expiration without a link",
        "SELECT 1 FROM files WHERE link IS NULL AND expires IS NOT NULL",
    )?;
    reject(
        "Invalid share type or reader",
        "SELECT 1 FROM shares WHERE kind NOT IN ('pages','note','chat')
        OR (private=1 AND (kind<>'chat' OR reader=owner))",
    )?;
    reject(
        "Invalid device metadata",
        "SELECT 1 FROM devices WHERE length(id)<>32 OR id GLOB '*[^0-9a-f]*' OR length(label)>64",
    )?;
    if version >= 3 {
        reject("Missing policy or inconsistent storage totals",
            "SELECT 1 WHERE NOT EXISTS (SELECT 1 FROM storage_policy WHERE id=1)
            OR NOT EXISTS (SELECT 1 FROM storage_usage WHERE id=1
            AND blob_bytes=(SELECT coalesce(sum(length(bytes)),0) FROM blobs)
            AND body_bytes=(SELECT coalesce(sum(length(bytes)),0) FROM share_bodies)
            AND link_bytes=(SELECT coalesce(sum(length(bytes)),0) FROM shares JOIN share_bodies USING(version)))")?;
        reject(
            "Invalid release sequence",
            "SELECT 1 FROM sites s WHERE last_version < (SELECT max(version) FROM releases WHERE site=s.name)",
        )?;
        reject(
            "Inconsistent release totals",
            "SELECT 1 FROM releases r WHERE (file_count,byte_count) <>
            (SELECT count(*),coalesce(sum(length(bytes)),0) FROM assets a JOIN blobs USING(hash)
            WHERE a.site=r.site AND a.version=r.version)",
        )?;
    }
    if version >= 5 {
        reject("Inconsistent sync history",
            "SELECT 1 WHERE NOT EXISTS (SELECT 1 FROM change_log)
             OR (SELECT max(seq)-min(seq)+1 FROM change_log)<>(SELECT count(*) FROM change_log)
             OR (SELECT max(seq) FROM change_log) IS NOT (SELECT seq FROM sqlite_sequence WHERE name='change_log')")?;
    }
    Ok(())
}
