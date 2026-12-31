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
            "INSERT INTO {table}({key},bytes) VALUES (lower(hex(zeroblob(32))),x'ff')"
        ))?;
        if table == "blobs" {
            db.execute_batch(
                "INSERT INTO files(id,name,hash,created) SELECT 'f','file',hash,1 FROM blobs",
            )?;
        } else {
            db.execute_batch("INSERT INTO shares(id,private,owner,version,created,deadline,kind,title,updated_at)
                SELECT 's',0,'owner',version,1,2,'chat','title',1 FROM share_bodies")?;
        }
        let error = crate::check(&path).err().unwrap();
        assert!(format!("{error:#}").contains("digest"));
        db.execute_batch("DELETE FROM files; DELETE FROM shares")?;
    }
    Ok(())
}

fn v1(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA user_version=1")?;
    db.execute_batch(STEPS[0].sql)?;
    db.execute(
        "INSERT INTO schema_migrations VALUES(1,'001_initial',?1,1)",
        [checksum(&STEPS[0])],
    )?;
    Ok(db)
}

#[test]
fn upgrade_preserves_deployed_v1_and_backfills_usage() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    let mut db = v1(&path)?;
    let hash = digest(b"hello");
    db.execute_batch(&format!(
        "BEGIN;
        INSERT INTO sites VALUES('demo',18080,3,1,1);
        INSERT INTO releases VALUES('demo',3,1,1);
        INSERT INTO blobs VALUES('{hash}',x'68656c6c6f');
        INSERT INTO assets VALUES('demo',3,'index.html','{hash}');
        INSERT INTO files VALUES('f','name','{hash}',1,'key',NULL);
        INSERT INTO share_bodies VALUES('{hash}',x'68656c6c6f');
        INSERT INTO shares VALUES('s',1,'owner','reader','{hash}',1,100,2,'chat','title');
        INSERT INTO shares VALUES('gone',0,'owner',NULL,NULL,1,NULL,2,NULL,NULL);
        INSERT INTO devices(hash,created) VALUES('paired',1);
        INSERT INTO retired_ports VALUES(18181);COMMIT;"
    ))?;
    let old = crate::check(&path)?;
    assert_eq!(old.version, 1);
    assert_eq!(
        old.pending,
        [
            "002_integrity",
            "003_storage",
            "004_audit",
            "005_sync",
            "006_device_accounts"
        ]
    );
    assert_eq!(version(&db)?, 1);
    apply(&mut db)?;
    apply(&mut db)?;
    let current = crate::check(&path)?;
    assert_eq!(
        (current.version, current.blobs, current.share_bodies),
        (SCHEMA_VERSION, 1, 1)
    );
    assert!(
        db.prepare(
            "SELECT 1 FROM sites s JOIN releases r ON s.name=r.site AND s.active=r.version
        WHERE last_version=3 AND active=3 AND file_count=1 AND byte_count=5"
        )?
        .exists([])?
    );
    assert!(
        db.prepare(
            "SELECT 1 FROM storage_usage WHERE blob_bytes=5 AND body_bytes=5 AND link_bytes=5"
        )?
        .exists([])?
    );
    assert!(db.prepare("SELECT 1 FROM shares WHERE version=?1 AND revision=1 AND reader='reader' AND updated_at=1")?.exists([hash])?);
    assert!(
        db.prepare("SELECT 1 FROM files WHERE link='key'")?
            .exists([])?
    );
    assert!(
        db.prepare("SELECT 1 FROM devices WHERE hash='paired'")?
            .exists([])?
    );
    assert!(
        db.prepare("SELECT 1 FROM retired_ports WHERE port=18181")?
            .exists([])?
    );
    Ok(())
}

#[test]
fn inconsistent_v1_is_rejected_without_touching_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    let mut db = v1(&path)?;
    db.execute_batch("INSERT INTO sites VALUES('legacy',70000,NULL,1,1)")?;
    assert!(crate::check(&path).is_err());
    assert!(apply(&mut db).is_err());
    assert_eq!(version(&db)?, 1);
    assert!(
        db.prepare("SELECT 1 FROM sites WHERE port=70000")?
            .exists([])?
    );
    Ok(())
}

#[test]
fn checker_rejects_schema_drift_orphans_and_broken_business_rules() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    let mut db = Connection::open(&path)?;
    apply(&mut db)?;
    for (damage, expected) in [
        (
            "DROP TRIGGER release_share_body",
            "trigger release_share_body",
        ),
        (
            "DROP INDEX assets_by_hash; CREATE INDEX assets_by_hash ON assets(path)",
            "index assets_by_hash",
        ),
        ("UPDATE storage_usage SET blob_bytes=1", "storage totals"),
        (
            "INSERT INTO sites(name,port,created,modified) VALUES('s',18080,1,1); INSERT INTO releases(site,version,created,spa) VALUES('s',1,0,0)",
            "index.html",
        ),
        (
            "INSERT INTO sites(name,port,created,modified) VALUES('s',18080,1,1); INSERT INTO retired_ports VALUES(18080)",
            "port",
        ),
        (
            "INSERT INTO blobs VALUES(lower(hex(zeroblob(32))),x'00')",
            "Unreferenced file",
        ),
        (
            "INSERT INTO share_bodies VALUES(lower(hex(zeroblob(32))),x'00')",
            "Unreferenced share",
        ),
    ] {
        db.execute_batch(damage)?;
        let error = crate::check(&path).err().expect("damage must fail");
        assert!(error.to_string().contains(expected), "{error:#}");
        drop(db);
        fs::remove_file(&path)?;
        db = Connection::open(&path)?;
        apply(&mut db)?;
    }
    for bad in [
        "INSERT INTO sites(name,port,created,modified) VALUES('s',70000,1,1)",
        "INSERT INTO retired_ports VALUES(80)",
        "INSERT INTO releases(site,version,created,spa) VALUES('s',0,0,0)",
        "INSERT INTO releases(site,version,created,spa) VALUES('s',1,0,2)",
        "INSERT INTO files(id,name,hash,created,expires) VALUES('f','file','abc',0,1)",
        "INSERT INTO devices(id,hash,created) VALUES('x','test',1)",
        "INSERT INTO blobs VALUES('bad',x'00')",
    ] {
        assert!(db.execute_batch(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn v3_upgrade_keeps_existing_catalog_and_starts_with_empty_histories() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    let mut db = v1(&path)?;
    for (idx, step) in STEPS.iter().enumerate().take(3).skip(1) {
        db.execute_batch(step.sql)?;
        db.execute(
            "INSERT INTO schema_migrations VALUES(?1,?2,?3,1)",
            params![idx as i64 + 1, step.name, checksum(step)],
        )?;
        db.pragma_update(None, "user_version", idx as i64 + 1)?;
    }
    let hash = digest(b"data");
    db.execute("INSERT INTO blobs VALUES(?1,x'64617461')", [&hash])?;
    db.execute(
        "INSERT INTO files VALUES('old','name',?1,1,NULL,NULL)",
        [&hash],
    )?;
    assert_eq!(
        crate::check(&path)?.pending,
        ["004_audit", "005_sync", "006_device_accounts"]
    );
    apply(&mut db)?;
    assert_eq!(crate::check(&path)?.blobs, 1);
    assert!(
        db.prepare("SELECT 1 FROM files WHERE id='old'")?
            .exists([])?
    );
    assert!(!db.prepare("SELECT 1 FROM audit_logs")?.exists([])?);
    assert!(
        !db.prepare("SELECT 1 FROM change_log WHERE seq>0")?
            .exists([])?
    );
    Ok(())
}

#[test]
fn bounded_history_keeps_a_continuation_point_and_checker_detects_gaps() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(crate::DATABASE_FILE);
    let mut db = Connection::open(&path)?;
    apply(&mut db)?;
    db.execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<50002)
            INSERT INTO change_log(collection,object_key) SELECT 'files','doc' FROM n;
         WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<10002)
            INSERT INTO audit_logs(created,actor,action,target) SELECT x,'system','file.expire','doc' FROM n;"
    )?;
    assert!(db.prepare("SELECT 1 FROM (SELECT min(id) lo,count(*) total FROM audit_logs) WHERE lo=3 AND total=10000")?.exists([])?);
    assert!(db.prepare("SELECT 1 FROM (SELECT min(seq) lo,count(*) total FROM change_log) WHERE lo=2 AND total=50001")?.exists([])?);
    crate::check(&path)?;
    db.execute("DELETE FROM change_log WHERE seq=10", [])?;
    assert!(
        crate::check(&path)
            .err()
            .unwrap()
            .to_string()
            .contains("sync history")
    );
    Ok(())
}
