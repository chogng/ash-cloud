use super::*;
use std::{fs, path::Path};

fn version(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize)
}

fn legacy(v: usize, paired: bool) -> Result<Connection> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("PRAGMA foreign_keys=ON")?;
    db.execute_batch(STEPS[0].sql)?;
    db.pragma_update(None, "user_version", v as i64)?;
    if paired {
        db.execute_batch(STEPS[1].sql)?;
        db.execute("INSERT INTO paired_devices VALUES ('saved',1)", [])?;
    }
    db.execute("INSERT INTO sites VALUES ('demo',18080,NULL,1,1)", [])?;
    let bytes = b"same content".as_slice();
    db.execute(
        "INSERT INTO shares VALUES
        ('public',0,'owner',NULL,?1,1,100,20,'chat','name',?2),
        ('private',1,'owner','reader',?1,2,NULL,20,'chat','secret',?2),
        ('revoked',0,'owner',NULL,NULL,3,NULL,20,NULL,NULL,NULL)",
        params![digest(bytes), bytes],
    )?;
    Ok(db)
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
fn preserves_both_v1_layouts_and_v2_on_repeat_upgrades() -> Result<()> {
    for (v, paired) in [(1, false), (1, true), (2, true)] {
        let mut db = legacy(v, paired)?;
        apply(&mut db)?;
        apply(&mut db)?;
        assert_eq!(version(&db)?, SCHEMA_VERSION);
        let tx = Tx {
            conn: &db,
            committed: Default::default(),
        };
        let history = tx.migration_history()?;
        assert_eq!(history.len(), SCHEMA_VERSION);
        assert!(history[..v].iter().all(|m| m.applied_at.is_none()));
        assert!(history[v..].iter().all(|m| m.applied_at.is_some()));
        assert_eq!(tx.site("demo")?.port, 18080);
        assert_eq!(tx.device_authorized("saved", 10)?, paired);
        let bytes = b"same content";
        assert_eq!(tx.public_snapshot("public", 99)?.1, bytes);
        assert!(tx.public_snapshot("public", 100).is_err());
        assert_eq!(tx.private_snapshot("private", "reader", 100)?, bytes);
        assert!(tx.private_snapshot("private", "wrong", 100).is_err());
        assert!(tx.public_snapshot("private", 10).is_err());
        assert_eq!(tx.public_shares(2)?.len(), 1);
        assert_eq!(tx.usage(10)?.stored_share_bytes, bytes.len() as i64);
        let public = tx.share("public")?.unwrap();
        assert_eq!(public.version, Some(digest(bytes)));
        assert_eq!(public.owner, "owner");
        assert_eq!(public.expires, Some(100));
        assert!(tx.share("revoked")?.unwrap().version.is_none());
    }
    Ok(())
}

#[test]
fn failed_content_validation_or_sql_restores_entire_old_layout() -> Result<()> {
    for damage in [
        "UPDATE shares SET content=x'FF' WHERE id='public'",
        "UPDATE shares SET reader=NULL WHERE id='private'",
    ] {
        let mut db = legacy(2, true)?;
        db.execute_batch(damage)?;
        assert!(apply(&mut db).is_err());
        assert_eq!(version(&db)?, 2);
        assert!(db.table_exists(None, "paired_devices")?);
        assert!(!db.table_exists(None, "devices")?);
        assert!(!db.table_exists(None, "share_bodies")?);
        assert!(!db.table_exists(None, "schema_migrations")?);
        assert_eq!(
            db.query_row("SELECT hash FROM paired_devices", [], |r| r
                .get::<_, String>(0))?,
            "saved"
        );
        assert_eq!(
            db.query_row("SELECT count(content) FROM shares", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
    }
    Ok(())
}

#[test]
fn refuses_unknown_version_or_drift_instead_of_replaying_sql() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch("PRAGMA user_version=9999")?;
    assert!(apply(&mut db).is_err());
    assert_eq!(version(&db)?, 9999);
    for damage in [
        "DELETE FROM schema_migrations WHERE version=1",
        "UPDATE schema_migrations SET checksum='drift' WHERE version=2",
        "DROP TABLE schema_migrations",
    ] {
        let mut db = Connection::open_in_memory()?;
        apply(&mut db)?;
        db.execute_batch(damage)?;
        assert!(apply(&mut db).is_err());
        assert_eq!(version(&db)?, SCHEMA_VERSION);
    }
    Ok(())
}

#[test]
fn inspection_never_creates_or_upgrades_the_file_and_rejects_damaged_bodies() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    assert!(crate::check(&path).is_err());
    assert!(!path.exists());
    legacy(2, true)?.execute("VACUUM INTO ?1", [path.to_str().unwrap()])?;
    let before = fs::read(&path)?;
    let report = crate::check(&path)?;
    assert_eq!(report.version, 2);
    assert_eq!(report.pending[0], "003_device_management");
    assert_eq!(report.share_bodies, 2);
    assert_eq!(before, fs::read(&path)?);
    let mut db = Connection::open(&path)?;
    apply(&mut db)?;
    assert_eq!(crate::check(&path)?.share_bodies, 1);
    db.execute("INSERT INTO blobs VALUES('wrong',x'FF')", [])?;
    assert!(crate::check(&path).is_err());
    db.execute("DELETE FROM blobs", [])?;
    db.execute("UPDATE share_bodies SET bytes=x'12'", [])?;
    assert!(crate::check(&path).is_err());
    Ok(())
}
