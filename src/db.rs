use crate::{ApiError, Result};
use rusqlite::{Connection, Transaction, params};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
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

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let conn = Connection::open(path)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        anyhow::ensure!(version <= 1, "Database is newer than this server");
        conn.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;",
        )?;
        conn.execute_batch(include_str!("schema.sql"))?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    // Never hold a SQLite lock across an await or perform blocking IO on the reactor.
    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let conn = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().map_err(|_| ApiError::internal())?;
            let tx = guard.transaction()?;
            let result = f(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await
        .map_err(|_| ApiError::internal())?
    }

    pub async fn clean(&self) -> Result<()> {
        self.run(|tx| {
            let time=now();
            tx.execute("UPDATE shares SET version=NULL,content=NULL,title=NULL,kind=NULL,reader=NULL,expires=NULL
             WHERE expires<=?1",[time])?;
            tx.execute("DELETE FROM shares WHERE version IS NULL AND deadline<=?1",[time])?;
            tx.execute("UPDATE files SET link=NULL,expires=NULL WHERE expires<=?1",[time])?;
            Ok(())
        }).await
    }
}

pub fn store(tx: &Transaction<'_>, hash: &str, data: &[u8]) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO blobs(hash,bytes) VALUES(?1,?2)",
        params![hash, data],
    )?;
    Ok(())
}

pub fn collect(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "DELETE FROM blobs
             WHERE NOT EXISTS (SELECT 1 FROM files WHERE files.hash=blobs.hash)
             AND NOT EXISTS (SELECT 1 FROM assets WHERE assets.hash=blobs.hash)",
        [],
    )?;
    Ok(())
}
