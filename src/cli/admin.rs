//! Check the local database read-only. All online changes go through the running server.
use super::Local;
use anyhow::{Result, ensure};

use reqwest::Method;
use serde_json::{Value, json};
use std::path::Path;

#[derive(clap::Subcommand)]
pub enum Admin {
    /// Check data integrity and pending migrations without modifying the database.
    Check,
    /// Show schema history, storage use and object counts.
    Status,
    /// List device IDs, labels, pairing and last access times.
    Devices,
    /// Give a paired device a name using its full ID.
    Rename { id: String, label: String },
    /// Invalidate a single device credential using its full ID.
    Revoke { id: String },
}

fn device(id: &str) -> Result<String> {
    ensure!(
        id.len() == 32
            && id
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "Use a full ID from ash-cloud admin devices"
    );
    Ok(format!("devices/{id}"))
}

impl Admin {
    pub async fn execute(self, dir: &Path) -> Result<Value> {
        let client = async || -> Result<Local> {
            let server = super::control::running(dir).await?;
            Local::new(dir, server.port)
        };
        match self {
            Self::Check => check(dir).await,
            Self::Status => client().await?.admin(Method::GET, "status", None).await,
            Self::Devices => client().await?.admin(Method::GET, "devices", None).await,
            Self::Rename { id, label } => {
                client()
                    .await?
                    .admin(Method::PATCH, &device(&id)?, Some(json!({"label":label})))
                    .await
            }
            Self::Revoke { id } => {
                client()
                    .await?
                    .admin(Method::DELETE, &device(&id)?, None)
                    .await
            }
        }
    }
}

async fn check(dir: &Path) -> Result<Value> {
    let path = dir.join(ash_cloud_storage::DATABASE_FILE);
    let report = tokio::task::spawn_blocking(move || ash_cloud_storage::check(&path)).await??;
    Ok(json!({
        "ok":true,"schemaVersion":report.version,"targetVersion":ash_cloud_storage::SCHEMA_VERSION,
        "pending":report.pending,"verifiedShareBodies":report.share_bodies,"verifiedBlobs":report.blobs,
    }))
}
