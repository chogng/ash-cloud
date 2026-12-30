//! The lock and instance ID are shared with the CLI. Never signal a PID from disk.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::sleep;
use uuid::Uuid;

const STATE: &str = "running.json";

pub fn prepare(dir: &Path) -> Result<()> {
    anyhow::ensure!(
        !dir.join(crate::backup::MANIFEST).try_exists()?,
        "Restore this backup into a new data directory before starting"
    );
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct Instance {
    pub id: String,
    pub pid: u32,
    pub port: u16,
    pub lan: Option<Ipv4Addr>,
}

impl Instance {
    pub fn read(dir: &Path) -> Result<Self> {
        let bytes = fs::read(dir.join(STATE))
            .context("No running Ash Cloud instance in this data directory")?;
        let instance: Self = serde_json::from_slice(&bytes)?;
        Uuid::parse_str(&instance.id).context("Invalid instance identifier")?;
        Ok(instance)
    }

    pub fn stop_path(&self, dir: &Path) -> PathBuf {
        dir.join(format!("stop-{}", self.id))
    }
}

pub(crate) struct Running<'a> {
    dir: &'a Path,
    stop: PathBuf,
}

impl<'a> Running<'a> {
    // The caller holds cloud.lock for the entire lifetime of this guard.
    pub(crate) fn register(dir: &'a Path, port: u16, lan: Option<Ipv4Addr>) -> Result<Self> {
        let instance = Instance {
            id: Uuid::new_v4().to_string(),
            pid: std::process::id(),
            port,
            lan,
        };
        let temp = dir.join("running.json.tmp");
        fs::write(&temp, serde_json::to_vec(&instance)?)?;
        fs::rename(temp, dir.join(STATE))?;
        Ok(Self {
            dir,
            stop: instance.stop_path(dir),
        })
    }

    pub(crate) async fn wait_for_stop(&self) {
        loop {
            sleep(Duration::from_millis(500)).await;
            if self.stop.is_file() {
                return;
            }
        }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.dir.join(STATE));
        let _ = fs::remove_file(&self.stop);
    }
}

pub fn locked(dir: &Path) -> Result<bool> {
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("cloud.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(error)) => Err(error.into()),
    }
}
