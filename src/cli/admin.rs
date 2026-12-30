//! Installation backups and offline checks run locally. Policy and device edits go through the server.
use super::Local;
use anyhow::{Result, ensure};

use ash_cloud_server::backup;
use reqwest::Method;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
pub enum Admin {
    /// Check data integrity and pending migrations without modifying the database.
    Check,
    /// Copy a stopped ash-collab-server database before the first Cloud start.
    ImportCollaboration { source: PathBuf },
    /// Create and verify a private installation snapshot in a new directory.
    Backup { destination: PathBuf },
    /// Verify credentials, file checksums, schema and SQLite integrity.
    VerifyBackup { source: PathBuf },
    /// Restore into a new --data-dir. Never overwrite a live installation.
    Restore { source: PathBuf },
    /// Compact and recheck the existing database while the service is stopped.
    Vacuum,
    /// Show schema history, storage use and object counts.
    Status,
    /// Change storage limits. Retention can permanently remove inactive releases.
    Policy {
        /// Global deduplicated payload budget in MiB.
        #[arg(long)]
        limit_mib: Option<u32>,
        /// Minimum disk space to keep free in MiB.
        #[arg(long)]
        reserve_mib: Option<u32>,
        /// Newest versions to retain per site plus the active version (0 disables).
        #[arg(long)]
        keep_versions: Option<u32>,
        /// Maximum age of older inactive versions in days (0 disables).
        #[arg(long)]
        max_age_days: Option<u32>,
    },
    /// List recent committed actions. Use nextBefore to read the following page.
    Audit {
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=200))]
        limit: u32,
        #[arg(long, value_parser = clap::value_parser!(i64).range(1..))]
        before: Option<i64>,
        /// Include actions by or about this public device ID.
        #[arg(long)]
        device: Option<String>,
    },
    /// List device IDs, labels, pairing and last access times.
    Devices,
    /// Give a paired device a name using its full ID.
    Rename { id: String, label: String },
    /// Invalidate a single device credential using its full ID.
    Revoke { id: String },
}

fn device_id(id: &str) -> Result<&str> {
    ensure!(
        id.len() == 32
            && id
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "Use a full ID from ash-cloud admin devices"
    );
    Ok(id)
}

impl Admin {
    pub async fn execute(self, dir: &Path) -> Result<Value> {
        let client = async || -> Result<Local> {
            let server = super::control::running(dir).await?;
            Local::new(dir, server.port)
        };
        match self {
            Self::Backup { destination } => {
                backup::backup(dir, &destination)?;
                Ok(json!({"ok":true,"backup":destination}))
            }
            Self::VerifyBackup { source } => {
                backup::verify(&source)?;
                Ok(json!({"ok":true,"verified":source}))
            }
            Self::Restore { source } => {
                backup::restore(&source, dir)?;
                Ok(json!({"ok":true,"restored":dir}))
            }
            Self::Vacuum => {
                backup::vacuum(dir)?;
                Ok(json!({"ok":true,"compacted":true}))
            }
            Self::ImportCollaboration { source } => {
                backup::import_collaboration(&source, dir)?;
                Ok(json!({"ok":true,"imported":source}))
            }
            Self::Check => check(dir).await,
            Self::Policy {
                limit_mib,
                reserve_mib,
                keep_versions,
                max_age_days,
            } => {
                let patch = json!({"limitMiB":limit_mib,"reserveMiB":reserve_mib,
                    "keepVersions":keep_versions,"maxAgeDays":max_age_days});
                client()
                    .await?
                    .admin(Method::PATCH, "policy", Some(patch))
                    .await
            }
            Self::Status => client().await?.admin(Method::GET, "status", None).await,
            Self::Audit {
                limit,
                before,
                device: filter,
            } => {
                let mut path = format!("audit?limit={limit}");
                if let Some(id) = before {
                    path.push_str(&format!("&before={id}"));
                }
                if let Some(id) = filter {
                    path.push_str(&format!("&device={}", device_id(&id)?));
                }
                client().await?.admin(Method::GET, &path, None).await
            }
            Self::Devices => client().await?.admin(Method::GET, "devices", None).await,
            Self::Rename { id, label } => {
                client()
                    .await?
                    .admin(
                        Method::PATCH,
                        &format!("devices/{}", device_id(&id)?),
                        Some(json!({"label":label})),
                    )
                    .await
            }
            Self::Revoke { id } => {
                client()
                    .await?
                    .admin(
                        Method::DELETE,
                        &format!("devices/{}", device_id(&id)?),
                        None,
                    )
                    .await
            }
        }
    }
}

async fn check(dir: &Path) -> Result<Value> {
    let path = dir.to_owned();
    let report = tokio::task::spawn_blocking(move || backup::check(&path)).await??;
    Ok(json!({
        "ok":true,"schemaVersion":report.version,"targetVersion":ash_cloud_storage::SCHEMA_VERSION,
        "pending":report.pending,"verifiedShareBodies":report.share_bodies,"verifiedBlobs":report.blobs,
    }))
}
