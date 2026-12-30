//! Private files, expiring download capabilities and rotation.
use ash_cloud_protocol::{InvalidLifetime, MAX_UPLOAD, deadline};
pub use ash_cloud_storage::files::File;
use ash_cloud_storage::{self as storage, Db, Tx, now};
use bytes::Bytes;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid filename")]
    InvalidName,
    #[error("Upload too large")]
    TooLarge,
    #[error(transparent)]
    Lifetime(#[from] InvalidLifetime),
    #[error(transparent)]
    Storage(#[from] storage::Error),
}

pub struct Link {
    pub key: String,
    pub expires: Option<i64>,
}

pub struct Filename(String);
impl Filename {
    pub fn parse(name: &str) -> Result<Self, Error> {
        if name.trim().is_empty()
            || name.len() > 255
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err(Error::InvalidName);
        }
        Ok(Self(name.to_owned()))
    }
}

pub async fn upload(db: &Db, name: Filename, bytes: Bytes) -> Result<File, Error> {
    if bytes.len() > MAX_UPLOAD {
        return Err(Error::TooLarge);
    }
    let id = Uuid::new_v4().to_string();
    let Filename(name) = name;
    Ok(db
        .run(move |tx| {
            let created = now();
            let hash = tx.add_file(&id, &name, &bytes, created)?;
            Ok(File {
                id,
                name,
                hash,
                created,
                bytes: bytes.len() as i64,
                link: None,
                expires: None,
            })
        })
        .await?)
}

/// Apply expiry on reads even if the periodic cleanup has not yet run.
pub fn catalog(tx: &Tx<'_>, time: i64) -> storage::Result<Vec<File>> {
    selected(tx, time, storage::Selection::All)
}

pub fn selected(
    tx: &Tx<'_>,
    time: i64,
    selection: storage::Selection<'_>,
) -> storage::Result<Vec<File>> {
    let mut files = tx.select_files(selection)?;
    for f in &mut files {
        if f.expires.is_some_and(|t| t <= time) {
            f.link = None;
        }
    }
    Ok(files)
}

pub async fn list(db: &Db) -> storage::Result<Vec<File>> {
    db.run(|tx| catalog(tx, now())).await
}

pub async fn download(db: &Db, id: String) -> storage::Result<(String, Vec<u8>)> {
    db.run(move |tx| tx.file_by_id(&id)).await
}

pub async fn download_link(db: &Db, key: String) -> storage::Result<(String, Vec<u8>)> {
    db.run(move |tx| tx.file_by_link(&key, now())).await
}

pub async fn link(db: &Db, id: String, ttl: Option<i64>) -> Result<Link, Error> {
    db.transaction(move |tx| {
        let expires = deadline(ttl, now())?;
        let key = Uuid::new_v4().simple().to_string();
        tx.set_file_link(&id, Some(&key), expires)?;
        Ok(Link { key, expires })
    })
    .await
}
pub async fn revoke(db: &Db, id: String) -> storage::Result<()> {
    db.run(move |tx| tx.set_file_link(&id, None, None)).await
}
pub async fn remove(db: &Db, id: String) -> storage::Result<()> {
    db.run(move |tx| tx.delete_file(&id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rotating_or_revoking_a_link_keeps_the_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cloud.sqlite3")).unwrap();
        assert!(Filename::parse("../bad").is_err());
        let data = Bytes::from_static(b"sample");
        let file = upload(&db, Filename::parse("sample.txt").unwrap(), data.clone())
            .await
            .unwrap();
        let first = link(&db, file.id.clone(), None).await.unwrap();
        let second = link(&db, file.id.clone(), Some(0)).await.unwrap();
        assert!(first.expires.is_some() && second.expires.is_none());
        assert!(download_link(&db, first.key).await.is_err());
        assert_eq!(
            download_link(&db, second.key.clone()).await.unwrap().1,
            data
        );
        revoke(&db, file.id.clone()).await.unwrap();
        assert!(download_link(&db, second.key).await.is_err());
        assert_eq!(download(&db, file.id).await.unwrap().1, data);
    }
}
