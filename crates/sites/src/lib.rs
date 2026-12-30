//! Static releases, asset resolution and stable per-site ports.
mod hosting;
use ash_cloud_protocol::{MAX_SITE_FILES, MAX_UPLOAD};
pub use ash_cloud_storage::sites::Site;
use ash_cloud_storage::{self as storage, Db, Tx, now};
use bytes::Bytes;
pub use hosting::{Host, resume};
use hosting::{activate, reserve};
use std::collections::BTreeMap;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Use 1-63 lowercase letters, digits or internal hyphens")]
    InvalidName,
    #[error("Invalid site path")]
    InvalidPath,
    #[error("Duplicate path")]
    Duplicate,
    #[error("A non-empty index.html is required")]
    MissingIndex,
    #[error("Upload too large")]
    TooLarge,
    #[error("Version conflict")]
    Conflict,
    #[error("Site port unavailable")]
    PortUnavailable,
    #[error("No site port available")]
    NoPorts,
    #[error("Site {site} requires port {port}: {source}")]
    Restore {
        site: String,
        port: u16,
        source: std::io::Error,
    },
    #[error(transparent)]
    Storage(#[from] storage::Error),
}

type Result<T> = std::result::Result<T, Error>;

fn check_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.contains(['\\', ':', '?', '#'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|p| !p.is_empty() && p.len() <= 255 && !p.starts_with('.'))
}

pub struct Deployment {
    name: String,
    spa: bool,
    files: BTreeMap<String, Bytes>,
    bytes: usize,
}

pub struct Published {
    pub name: String,
    pub version: i64,
    pub port: u16,
    pub bytes: usize,
    pub stored_bytes: usize,
    pub files: usize,
}

impl Deployment {
    pub fn new(name: String, spa: bool) -> Result<Self> {
        if name.is_empty()
            || name.len() > 63
            || name.starts_with('-')
            || name.ends_with('-')
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(Error::InvalidName);
        }
        Ok(Self {
            name,
            spa,
            files: BTreeMap::new(),
            bytes: 0,
        })
    }

    pub fn add(&mut self, path: String, data: Bytes) -> Result<()> {
        if !check_path(&path) {
            return Err(Error::InvalidPath);
        }
        if self.files.len() >= MAX_SITE_FILES || data.len() > MAX_UPLOAD - self.bytes {
            return Err(Error::TooLarge);
        }
        if self.files.contains_key(&path) {
            return Err(Error::Duplicate);
        }
        self.bytes += data.len();
        self.files.insert(path, data);
        Ok(())
    }

    pub async fn publish(
        self,
        db: &Db,
        host: impl Host,
        expected: Option<String>,
    ) -> Result<Published> {
        if self.files.get("index.html").is_none_or(|b| b.is_empty()) {
            return Err(Error::MissingIndex);
        }
        db.transaction(move |tx| {
            let Self {
                name,
                spa,
                files,
                bytes,
            } = self;
            let existing = tx.site_head(&name)?;
            let active = existing.and_then(|(_, version)| version).unwrap_or(0);
            if expected.is_some_and(|v| v != active.to_string()) {
                return Err(Error::Conflict);
            }
            let created = now();
            let (port, socket) = if let Some((port, _)) = existing {
                (port, None)
            } else {
                let (port, listener) = reserve(tx, host.ip())?;
                tx.create_site(&name, port, created)?;
                (port, Some(listener))
            };
            let (version, stored_bytes) = tx.publish_site(
                &name,
                created,
                spa,
                files
                    .iter()
                    .map(|(path, data)| (path.as_str(), data.as_ref())),
            )?;
            activate(tx, host, port, &name, socket)?;
            Ok(Published {
                name,
                port,
                version,
                bytes,
                stored_bytes,
                files: files.len(),
            })
        })
        .await
    }
}

pub fn catalog(tx: &Tx<'_>) -> storage::Result<Vec<Site>> {
    tx.sites()
}
pub async fn list(db: &Db) -> storage::Result<Vec<Site>> {
    db.run(catalog).await
}
pub async fn versions(db: &Db, name: String) -> storage::Result<Site> {
    db.run(move |tx| tx.site(&name)).await
}

pub async fn rollback(db: &Db, host: impl Host, name: String, version: i64) -> Result<Site> {
    db.transaction(move |tx| {
        let port = tx.activate_site(&name, Some(version), now())?;
        activate(tx, host, port, &name, None)?;
        Ok(tx.site(&name)?)
    })
    .await
}
pub async fn unpublish(db: &Db, name: String) -> storage::Result<()> {
    db.run(move |tx| tx.activate_site(&name, None, now()).map(|_| ()))
        .await
}
pub async fn delete_release(db: &Db, name: String, version: i64) -> storage::Result<()> {
    db.run(move |tx| tx.delete_release(&name, version, now()))
        .await
}

pub async fn remove(db: &Db, host: impl Host, name: String) -> storage::Result<()> {
    db.run(move |tx| {
        let port = tx.delete_site(&name)?;
        tx.on_commit(move || host.stop(port));
        Ok(())
    })
    .await
}

pub struct Asset {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The requested path has already been percent-decoded once by the transport.
pub async fn asset(
    db: &Db,
    site: String,
    mut path: String,
    navigate: bool,
) -> storage::Result<Option<Asset>> {
    if path.is_empty() || path.ends_with('/') {
        path.push_str("index.html");
    }
    if !check_path(&path) {
        return Err(storage::Error::Missing);
    }
    db.run(move |tx| {
        let (version, spa) = tx.active_release(&site)?;
        let bytes = match tx.asset(&site, version, &path)? {
            None if path != "favicon.ico" && spa && navigate => {
                path = "index.html".into();
                tx.asset(&site, version, &path)?
            }
            other => other,
        };
        Ok(bytes.map(|bytes| Asset { path, bytes }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deployment_rejects_ambiguous_and_hidden_paths() {
        assert!(Deployment::new("-demo".into(), false).is_err());
        let mut bundle = Deployment::new("demo".into(), false).unwrap();
        for bad in [
            "../bad",
            "assets/.env",
            "/absolute",
            "foo//bar",
            "a\\b",
            "a:b",
            "a?b",
            "a#b",
        ] {
            assert!(matches!(
                bundle.add(bad.into(), Bytes::new()),
                Err(Error::InvalidPath)
            ));
        }
        bundle
            .add("index.html".into(), Bytes::from_static(b"first"))
            .unwrap();
        assert!(matches!(
            bundle.add("index.html".into(), Bytes::new()),
            Err(Error::Duplicate)
        ));
        assert_eq!(bundle.bytes, 5);
    }

    #[tokio::test]
    async fn navigation_falls_back_only_for_an_active_spa() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("test.sqlite3")).unwrap();
        db.run(|tx| {
            tx.create_site("demo", 18080, 1)?;
            tx.publish_site(
                "demo",
                1,
                true,
                [("index.html", b"page".as_slice())].into_iter(),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let lookup = |path: &str, nav| asset(&db, "demo".into(), path.into(), nav);
        assert_eq!(lookup("other", true).await.unwrap().unwrap().bytes, b"page");
        assert!(lookup("style.css", false).await.unwrap().is_none());
        assert!(lookup("favicon.ico", true).await.unwrap().is_none());
        assert!(lookup("../private", true).await.is_err());
        unpublish(&db, "demo".into()).await.unwrap();
        assert!(lookup("", true).await.is_err());
    }
}
