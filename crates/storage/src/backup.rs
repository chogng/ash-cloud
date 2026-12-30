//! Copy a pinned SQLite read snapshot, including committed WAL pages.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, MAIN_DB, OpenFlags, backup::NO_PROGRESS};
use std::{fs, path::Path};

pub fn snapshot(source: &Path, dest: &Path) -> Result<()> {
    let mut db = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction()?;
    let (version, _) = crate::migrations::pending(&tx)?;
    ensure!(version > 0, "Cannot back up an uninitialized database");
    let reserve: i64 = if version >= 3 {
        tx.query_row(
            "SELECT reserve_mib*1048576 FROM storage_policy WHERE id=1",
            [],
            |r| r.get(0),
        )?
    } else {
        0
    };
    copy_database(tx, dest, reserve)
}

/// Collaboration uses the Ash migration ledger, independent of cloud.sqlite3.
pub fn collaboration_snapshot(source: &Path, dest: &Path) -> Result<()> {
    let mut db = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction()?;
    verify_collaboration_schema(&tx)?;
    copy_database(tx, dest, 0)
}

fn verify_collaboration_schema(db: &Connection) -> Result<()> {
    db.prepare("SELECT room_id FROM document_collaboration_rooms LIMIT 0")
        .context("Missing collaboration rooms")?;
    db.prepare("SELECT id FROM collaboration_spaces LIMIT 0")
        .context("Missing collaboration spaces")?;
    Ok(())
}

pub fn check_collaboration(path: &Path) -> Result<()> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction()?;
    verify_collaboration_schema(&tx)?;
    let healthy: String = tx.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(healthy == "ok", "Collaboration integrity check failed");
    ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Dangling collaboration reference"
    );
    tx.commit()?;
    Ok(())
}

fn copy_database(tx: rusqlite::Transaction<'_>, dest: &Path, reserve: i64) -> Result<()> {
    let bytes: i64 = tx.query_row(
        "SELECT page_count * page_size FROM pragma_page_count,pragma_page_size",
        [],
        |r| r.get(0),
    )?;
    ensure!(
        fs2::available_space(dest.parent().context("Missing backup parent")?)?
            >= (bytes + reserve) as u64,
        "Insufficient backup disk space"
    );
    fs::File::create_new(dest)?;
    tx.backup(MAIN_DB, dest, NO_PROGRESS)?;
    tx.commit()?;
    // A backup must be a single, self-contained database with no sidecars.
    let copy = Connection::open(dest)?;
    let mode: String = copy.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    ensure!(mode == "delete", "Could not finalize backup");
    Ok(())
}

pub fn vacuum(path: &Path) -> Result<()> {
    crate::check(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.execute_batch("VACUUM;")?;
    drop(db);
    crate::check(path)?;
    Ok(())
}

pub fn file_digest(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}
