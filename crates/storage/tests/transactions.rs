use ash_cloud_storage::{Db, Error, shares::Snapshot};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn snapshot<'a>(id: &'a str, bytes: &'a [u8]) -> Snapshot<'a> {
    Snapshot {
        id,
        private: false,
        owner: "owner",
        reader: None,
        created: 1,
        expires: None,
        deadline: 100,
        kind: "pages",
        title: "Example",
        bytes,
    }
}

#[tokio::test]
async fn quota_counts_links_while_collection_follows_references() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(&dir.path().join("cloud.sqlite3"))?;
    db.run(|tx| {
        tx.put_share(snapshot("a", b"first"))?;
        tx.put_share(snapshot("b", b"first"))?;
        let usage = tx.usage(1)?;
        assert_eq!(
            (usage.logical_share_bytes, usage.stored_share_bytes),
            (10, 5)
        );
        assert_eq!(tx.other_share_bytes("a", 1)?, 5);
        tx.put_share(snapshot("a", b"second"))?;
        assert_eq!(tx.usage(1)?.stored_share_bytes, 11);
        tx.put_share(snapshot("b", b"second"))?;
        assert_eq!(tx.usage(1)?.stored_share_bytes, 6);
        tx.revoke_share("a", false, "owner", 2, 100)?;
        assert_eq!(tx.public_snapshot("b", 2)?.1, b"second");
        tx.set_share_expiry("b", Some(5))?;
        assert_eq!(tx.other_share_bytes("a", 5)?, 0);
        assert!(matches!(tx.public_snapshot("b", 5), Err(Error::Missing)));
        tx.expire(5)?;
        assert_eq!(tx.usage(5)?.stored_share_bytes, 0);
        assert!(tx.share("b")?.unwrap().version.is_none());
        tx.expire(100)?;
        assert!(tx.share("a")?.is_none() && tx.share("b")?.is_none());
        Ok(())
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn site_and_file_share_bytes_but_never_reveal_a_private_snapshot() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(&dir.path().join("cloud.sqlite3"))?;
    db.run(|tx| {
        let bytes = b"same".as_slice();
        tx.put_share(Snapshot {
            private: true,
            reader: Some("reader"),
            kind: "chat",
            ..snapshot("p", bytes)
        })?;
        tx.create_site("site", 18100, 1)?;
        let (_, added) = tx.publish_site("site", 1, false, [("index.html", bytes)].into_iter())?;
        assert_eq!(added, bytes.len());
        tx.add_file("file", "file.txt", bytes, 2)?;
        tx.set_file_link("file", Some("key"), Some(3))?;
        tx.expire(3)?;
        assert_eq!(tx.usage(3)?.blob_bytes, 4);
        assert!(tx.file_by_link("key", 3).is_err());
        tx.delete_site("site")?;
        assert_eq!(tx.file_by_id("file")?.1, bytes);
        tx.delete_file("file")?;
        assert_eq!(tx.usage(3)?.blob_bytes, 0);
        assert_eq!(tx.private_snapshot("p", "reader", 3)?, bytes);
        Ok(())
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn committed_effects_never_run_on_rollback() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(&dir.path().join("cloud.sqlite3"))?;
    let count = Arc::new(AtomicUsize::new(0));
    for fail in [true, false] {
        let calls = count.clone();
        let result = db
            .run(move |tx| {
                tx.create_site("example", 18080, 1)?;
                tx.on_commit(move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                });
                if fail {
                    return Err(Error::Missing);
                }
                Ok(())
            })
            .await;
        assert_eq!(result.is_err(), fail);
        assert_eq!(count.load(Ordering::SeqCst), usize::from(!fail));
    }
    Ok(())
}

#[tokio::test]
async fn retention_preserves_active_and_latest_and_never_reuses_numbers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cloud.sqlite3");
    let db = Db::open(&path)?;
    db.run(|tx| {
        tx.create_site("demo", 18080, 1)?;
        tx.add_file("file", "hello", b"two", 1)?;
        for (n, bytes) in [b"one".as_slice(), b"two", b"three", b"four"]
            .into_iter()
            .enumerate()
        {
            tx.publish_site(
                "demo",
                n as i64 + 1,
                false,
                [("index.html", bytes)].into_iter(),
            )?;
        }
        tx.activate_site("demo", Some(1), 5)?;
        let versions = || -> ash_cloud_storage::Result<Vec<i64>> {
            Ok(tx
                .site("demo")?
                .releases
                .into_iter()
                .map(|r| r.version)
                .collect())
        };
        assert_eq!(versions()?, [4, 3, 2, 1]);
        tx.set_policy(ash_cloud_storage::Policy {
            keep_versions: 2,
            ..tx.policy()?
        })?;
        let before = tx.latest_position()?.seq;
        tx.expire(10)?;
        let changes = tx.changes_after(before, 10)?;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].key, "demo");
        assert_eq!(versions()?, [4, 3, 1]);
        assert_eq!(tx.file_by_id("file")?.1, b"two");
        tx.set_policy(ash_cloud_storage::Policy {
            keep_versions: 0,
            max_age_days: 1,
            ..tx.policy()?
        })?;
        tx.expire(86_400_003)?;
        assert_eq!(versions()?, [4, 1]);
        assert!(matches!(
            tx.delete_release("demo", 1, 6),
            Err(Error::ActiveRelease)
        ));
        tx.delete_release("demo", 4, 6)?;
        assert_eq!(
            tx.publish_site(
                "demo",
                7,
                false,
                [("index.html", b"five".as_slice())].into_iter()
            )?
            .0,
            5
        );
        tx.activate_site("demo", None, 8)?;
        tx.expire(200_000_000)?;
        assert_eq!(versions()?, [5]);
        assert_eq!(tx.usage(10)?.blob_bytes, 7);
        tx.set_policy(ash_cloud_storage::Policy {
            keep_versions: 1,
            ..tx.policy()?
        })?;
        tx.publish_site(
            "demo",
            9,
            false,
            [("index.html", b"six".as_slice())].into_iter(),
        )?;
        assert_eq!(versions()?, [6]);
        assert_eq!(tx.usage(10)?.blob_bytes, 6);
        Ok(())
    })
    .await?;
    ash_cloud_storage::check(&path)?;
    Ok(())
}

#[tokio::test]
async fn quota_is_shared_deduplicated_and_atomic() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cloud.sqlite3");
    let db = Db::open(&path)?;
    db.run(|tx| {
        tx.set_policy(ash_cloud_storage::Policy {
            limit_mib: 1,
            ..tx.policy()?
        })?;
        let large = vec![5; 1024 * 1024];
        tx.add_file("one", "one", &large, 1)?;
        tx.add_file("two", "two", &large, 2)?;
        tx.create_site("demo", 18080, 1)?;
        tx.publish_site(
            "demo",
            1,
            false,
            [("index.html", large.as_slice())].into_iter(),
        )?;
        Ok(())
    })
    .await?;
    assert!(matches!(
        db.run(|tx| tx.put_share(snapshot("new", b"hi"))).await,
        Err(Error::Full)
    ));
    assert!(matches!(
        db.run(|tx| tx.add_file("three", "three", b"no", 1)).await,
        Err(Error::Full)
    ));
    assert!(matches!(
        db.run(|tx| tx.publish_site(
            "demo",
            2,
            false,
            [("index.html", b"no".as_slice())].into_iter()
        ))
        .await,
        Err(Error::Full)
    ));
    db.run(|tx| {
        assert_eq!(tx.site("demo")?.active, Some(1));
        assert_eq!(tx.site("demo")?.releases.len(), 1);
        assert_eq!(tx.usage(1)?.blob_bytes, 1024 * 1024);
        assert!(tx.share("new")?.is_none());
        let before = tx.latest_position()?.seq;
        let latest = tx.audit_entries(None, None, 1)?[0].id;
        assert!(matches!(
            tx.add_file("rejected", "ignored", b"no", 1),
            Err(Error::Full)
        ));
        assert_eq!(tx.files()?.len(), 2);
        assert_eq!(tx.latest_position()?.seq, before);
        assert_eq!(tx.audit_entries(None, None, 1)?[0].id, latest);
        tx.set_policy(ash_cloud_storage::Policy {
            reserve_mib: i32::MAX as u32,
            ..tx.policy()?
        })?;
        tx.delete_file("one")?;
        tx.delete_file("two")?;
        tx.delete_site("demo")?;
        assert_eq!(tx.usage(1)?.blob_bytes, 0);
        Ok(())
    })
    .await?;
    assert!(matches!(
        db.run(|tx| tx.add_file("x", "x", b"no", 2)).await,
        Err(Error::Full)
    ));
    ash_cloud_storage::check(&path)?;
    Ok(())
}
