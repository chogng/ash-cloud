use super::*;
use std::{fs, path::Path};

fn version(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize)
}

#[test]
fn every_sql_file_is_registered_in_order() -> Result<()> {
    let mut names = fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations"))?
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".sql"))
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        STEPS
            .iter()
            .map(|s| format!("{}.sql", s.name))
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn baseline_is_repeatable_and_history_is_required() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    apply(&mut db)?;
    db.execute("INSERT INTO devices(hash,created) VALUES ('saved',1)", [])?;
    apply(&mut db)?;
    assert_eq!(version(&db)?, SCHEMA_VERSION);
    assert_eq!(
        db.query_row("SELECT hash FROM devices", [], |r| r.get::<_, String>(0))?,
        "saved"
    );
    for damage in [
        "UPDATE schema_migrations SET checksum='changed'",
        "DELETE FROM schema_migrations",
        "DROP TABLE schema_migrations",
    ] {
        db.execute_batch(damage)?;
        assert!(apply(&mut db).is_err());
    }
    Ok(())
}

#[test]
fn rejects_untracked_and_future_databases_without_adopting_them() -> Result<()> {
    for v in [0, 1, 9999] {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE unrelated(id INTEGER)")?;
        db.pragma_update(None, "user_version", v)?;
        assert!(apply(&mut db).is_err());
        assert_eq!(version(&db)?, v as usize);
        assert!(!db.table_exists(None, "schema_migrations")?);
    }
    Ok(())
}

#[test]
fn failed_initialization_leaves_no_partial_schema() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch("PRAGMA query_only=ON")?;
    assert!(apply(&mut db).is_err());
    assert_eq!(version(&db)?, 0);
    assert!(!db.table_exists(None, "devices")?);
    Ok(())
}

#[test]
fn offline_check_detects_corrupt_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    assert!(crate::check(&path).is_err() && !path.exists());
    let mut db = Connection::open(&path)?;
    apply(&mut db)?;
    let report = crate::check(&path)?;
    assert_eq!(report.version, SCHEMA_VERSION);
    assert!(report.pending.is_empty());
    for (table, key) in [("blobs", "hash"), ("share_bodies", "version")] {
        db.execute_batch(&format!(
            "INSERT INTO {table}({key},bytes) VALUES ('wrong',x'ff')"
        ))?;
        assert!(crate::check(&path).is_err());
        db.execute_batch(&format!("DELETE FROM {table}"))?;
    }
    Ok(())
}
