//! Pull the management catalog from one committed database snapshot.
//! This is a read model. It never copies bodies, device records or private shares.
mod pages;
use ash_cloud_files as files;
use ash_cloud_share as share;
use ash_cloud_sites as sites;
use ash_cloud_storage::{Db, Result, Tx, digest, now};
pub use pages::{Cursor, Page};
use serde_json::Value;

pub const MAX_PAGE_SIZE: u32 = 200;

pub struct Catalog {
    pub shares: Vec<share::Summary>,
    pub sites: Vec<sites::Site>,
    pub files: Vec<files::File>,
}

impl Catalog {
    fn read(tx: &Tx<'_>, time: i64) -> Result<Self> {
        Ok(Self {
            shares: share::catalog(tx, time)?,
            sites: sites::catalog(tx)?,
            files: files::catalog(tx, time)?,
        })
    }

    pub async fn load(db: &Db) -> Result<Self> {
        db.run(|tx| Self::read(tx, now())).await
    }

    /// Use the exact client representation, including the origin in links.
    /// Compute the revision after the transaction has released the database.
    pub fn encode(self, project: impl FnOnce(Self) -> Value) -> serde_json::Result<Snapshot> {
        let json = serde_json::to_vec(&project(self))?;
        Ok(Snapshot {
            revision: digest(&json),
            json,
        })
    }
}

pub struct Snapshot {
    pub revision: String,
    pub json: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash_cloud_storage::shares::Snapshot as Body;
    use serde_json::json;

    #[tokio::test]
    async fn public_catalog_honors_expiry_without_a_cleanup_pass() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cloud.sqlite3")).unwrap();
        db.run(|tx| {
            for (id, private) in [("public", false), ("private", true)] {
                tx.put_share(Body {
                    id,
                    private,
                    owner: "owner",
                    reader: private.then_some("reader"),
                    created: 1,
                    expires: Some(10),
                    deadline: 20,
                    kind: "chat",
                    title: id,
                    bytes: b"chat",
                })?;
            }
            tx.add_file("file", "report", b"report", 1)?;
            tx.set_file_link("file", Some("key"), Some(10))?;
            let before = Catalog::read(tx, 9)?;
            assert_eq!(before.shares.len(), 1);
            assert_eq!(before.shares[0].id, "public");
            assert_eq!(before.files[0].link.as_deref(), Some("key"));
            let after = Catalog::read(tx, 10)?;
            assert!(after.shares.is_empty() && after.files[0].link.is_none());
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn revisions_follow_the_rendered_representation() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cloud.sqlite3")).unwrap();
        let encode = async |host: &str| {
            Catalog::load(&db)
                .await
                .unwrap()
                .encode(|c| json!({"host":host,"count":c.files.len()}))
                .unwrap()
                .revision
        };
        assert_eq!(encode("a").await, encode("a").await);
        assert_ne!(encode("a").await, encode("b").await);
    }
}
