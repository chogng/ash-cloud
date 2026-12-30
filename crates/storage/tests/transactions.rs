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
