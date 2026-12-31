//! Storage boundary. No HTTP types, network addresses, bearer secrets or UI state.
pub mod audit;
pub mod backup;
mod blobs;
pub mod catalog;
pub use catalog::Selection;
mod check;
pub mod devices;
pub mod files;
mod maintenance;
mod migrations;
pub mod shares;
pub mod sites;

pub use check::{Check, check};
pub use maintenance::{Policy, Usage};
pub const DATABASE_FILE: &str = "cloud.sqlite3";
pub use audit::Actor;
pub use migrations::{Migration, SCHEMA_VERSION};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before Unix epoch")
        .as_millis() as i64
}

pub fn digest(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data))
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Device name already in use in this account")]
    DeviceNameTaken,
    #[error("Storage quota or disk reserve reached")]
    Full,
    #[error("Cannot read available disk space: {0}")]
    Disk(#[source] std::io::Error),
    #[error("Cannot delete the active release")]
    ActiveRelease,
    #[error("Record not found")]
    Missing,
    #[error("Storage worker unavailable")]
    Unavailable,
    #[error("SQLite error: {0}")]
    Sql(#[source] rusqlite::Error),
}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        if err.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) {
            return Self::Full;
        }
        match err {
            rusqlite::Error::QueryReturnedNoRows => Self::Missing,
            _ => Self::Sql(err),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    directory: Arc<PathBuf>,
    actor: Actor,
}

/// A single transaction. Feature code only sees the typed operations below.
pub struct Tx<'a> {
    conn: &'a Connection,
    actor: &'a Actor,
    directory: &'a Path,
    committed: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Tx<'_> {
    /// Run short, infallible side effects only after the commit, in commit order.
    /// Dropping the callbacks on failure also drops any reserved sockets.
    pub fn on_commit(&self, effect: impl FnOnce() + 'static) {
        self.committed.borrow_mut().push(Box::new(effect));
    }
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;")?;
        migrations::apply(&mut conn)?;
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
        let directory = if path == Path::new(":memory:") {
            std::env::current_dir()?
        } else {
            let mut file = path.canonicalize()?;
            file.pop();
            file
        };
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            directory: Arc::new(directory),
            actor: Actor::System,
        })
    }

    /// A request-scoped handle. The shared connection never holds actor state.
    pub fn as_actor(&self, actor: Actor) -> Self {
        Self {
            actor,
            ..self.clone()
        }
    }

    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Tx<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.transaction(f).await
    }

    /// Allow domain policy to reject an operation and roll back the entire transaction.
    pub async fn transaction<T, E>(
        &self,
        f: impl FnOnce(&Tx<'_>) -> std::result::Result<T, E> + Send + 'static,
    ) -> std::result::Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let Self {
            conn,
            directory,
            actor,
        } = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().map_err(|_| Error::Unavailable)?;
            let sql = guard.transaction().map_err(Error::from)?;
            let tx = Tx {
                conn: &sql,
                actor: &actor,
                directory: &directory,
                committed: RefCell::default(),
            };
            let result = f(&tx)?;
            let effects = tx.committed.into_inner();
            sql.commit().map_err(Error::from)?;
            for effect in effects {
                effect();
            }
            Ok(result)
        })
        .await
        .map_err(|_| Error::Unavailable)?
    }
}

fn require_changed(changed: usize) -> Result<()> {
    if changed == 0 {
        return Err(Error::Missing);
    }
    Ok(())
}
