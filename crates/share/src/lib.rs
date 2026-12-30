//! Share v1 rules and rendering. HTTP headers and status codes belong to the server.
mod limits;
mod service;
mod snapshot;
mod view;

pub use ash_cloud_storage::shares::Summary;
use ash_cloud_storage::{self as storage, Db, Tx, now};
pub use limits::WriteLimits;
pub use service::{Action, Change, Metadata, Outcome, SHARE_LIMIT, ShareId};
pub use snapshot::{Snapshot, parse};
pub use view::page;

pub const MAX_SNAPSHOT: usize = 4 * ash_cloud_protocol::MIB;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Share not found")]
    Missing,
    #[error("Not the owner")]
    Forbidden,
    #[error("Share no longer available")]
    Gone,
    #[error("Version conflict")]
    Conflict,
    #[error("Share storage full")]
    Full,
    #[error("Missing ttl")]
    MissingLifetime,
    #[error("Share write rate exceeded")]
    RateLimit,
    #[error("Upload too large")]
    TooLarge,
    #[error("Invalid read credential")]
    InvalidReader,
    #[error("Invalid Ash snapshot")]
    InvalidSnapshot,
    #[error("Unsupported share format")]
    Unsupported,
    #[error("Malformed stored snapshot")]
    Corrupt,
    #[error("Write limiter unavailable")]
    Unavailable,
    #[error(transparent)]
    InvalidLifetime(#[from] ash_cloud_protocol::InvalidLifetime),
    #[error(transparent)]
    Storage(#[from] storage::Error),
}
type Result<T> = std::result::Result<T, Error>;

pub fn catalog(tx: &Tx<'_>, time: i64) -> storage::Result<Vec<Summary>> {
    tx.public_shares(time)
}

pub async fn list(db: &Db) -> storage::Result<Vec<Summary>> {
    db.run(|tx| catalog(tx, now())).await
}

pub async fn private_snapshot(db: &Db, id: String, reader: String) -> storage::Result<Vec<u8>> {
    db.run(move |tx| tx.private_snapshot(&id, &reader, now()))
        .await
}

pub async fn public_snapshot(db: &Db, id: String) -> storage::Result<(String, Vec<u8>)> {
    db.run(move |tx| tx.public_snapshot(&id, now())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn the_owner_cannot_be_the_private_reader() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("private.sqlite3")).unwrap();
        let id = ShareId::parse(format!("{}-12345678-abcd-4000-9000-0123456789ab", now())).unwrap();
        let snapshot = parse(
            "application/vnd.ash.chat+json",
            br#"{"version":1,"title":"Test","messages":[{"role":"user","text":"private"}]}"#,
            true,
        )
        .unwrap();
        let change = Change {
            id,
            private: true,
            owner: "same".into(),
            admin: true,
            action: Action::Publish {
                matched: None,
                reader: Some("same".into()),
                ttl: None,
                snapshot,
            },
        };
        assert!(matches!(
            change.execute(&db).await,
            Err(Error::InvalidReader)
        ));
        assert_eq!(
            db.run(|tx| tx.usage(now()))
                .await
                .unwrap()
                .stored_share_bytes,
            0
        );
    }

    #[test]
    fn validates_public_pages_before_rendering() {
        let media = "application/json";
        let data=br#"[{"path":"index.html","contentType":"text/html","content":"<!doctype html><svg></svg>"}]"#;
        let snapshot = parse(media, data, false).unwrap();
        assert!(
            page(snapshot.kind, &snapshot.bytes, "index.html", false)
                .unwrap()
                .contains("<svg>")
        );
        assert!(matches!(parse(media, data, true), Err(Error::Unsupported)));
        assert!(matches!(
            page(snapshot.kind, &snapshot.bytes, "other/index.html", false),
            Err(Error::Missing)
        ));
    }

    #[test]
    fn non_admin_limit_is_per_address_and_minute() {
        let limits = WriteLimits::default();
        let ip = "127.0.0.1".parse().unwrap();
        for _ in 0..60 {
            limits.check_at(ip, 1).unwrap();
        }
        assert!(matches!(limits.check_at(ip, 1), Err(Error::RateLimit)));
        assert!(limits.check_at("127.0.0.2".parse().unwrap(), 1).is_ok());
        assert!(limits.check_at(ip, 60_001).is_ok());
    }
}
