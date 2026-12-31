//! Per-installation settings stay outside the portable SQLite snapshot.
//! File-based media settings and an environment-based deployment are exclusive.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{fs, path::Path};
use url::Url;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Config {
    pub proxy: Option<Proxy>,
    pub livekit: Option<ash_cloud_media::LiveKit>,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Proxy {
    pub port: u16,
    pub origin: String,
}

// Keep host-only credentials out of all serialized responses. Refuse to
// overwrite externally edited settings and replace the file atomically.
pub(super) struct HostFile {
    path: std::path::PathBuf,
    original: Option<Vec<u8>>,
    pub origins: Vec<String>,
    pub managed: bool,
}

impl HostFile {
    pub(super) fn load(dir: &Path) -> Result<(Config, Self)> {
        let path = dir.join("collaboration.json");
        let original = path.try_exists()?.then(|| fs::read(&path)).transpose()?;
        let config: Config = serde_json::from_slice(original.as_deref().unwrap_or(b"{}"))
            .context("Invalid collaboration.json")?;
        if let Some(proxy) = &config.proxy {
            let origin = Url::parse(&proxy.origin)?;
            ensure!(
                proxy.port >= 1024
                    && origin.scheme() == "https"
                    && origin.origin().ascii_serialization() == proxy.origin,
                "Expected a loopback proxy port and canonical HTTPS collaboration origin"
            );
        }
        let file = Self {
            path,
            original,
            origins: config.allowed_origins.clone(),
            managed: config
                .livekit
                .as_ref()
                .is_some_and(|l| l.server_path.is_some()),
        };
        Ok((config, file))
    }
    pub fn save(&mut self, edit: impl FnOnce(&mut serde_json::Value)) -> Result<()> {
        let mut data: serde_json::Value =
            serde_json::from_slice(self.original.as_deref().unwrap_or(b"{}"))?;
        edit(&mut data);
        let mut bytes = serde_json::to_vec_pretty(&data)?;
        bytes.push(b'\n');
        let mut temp = tempfile::NamedTempFile::new_in(
            self.path.parent().context("Missing settings directory")?,
        )?;
        use std::io::Write;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        if let Some(before) = &self.original {
            ensure!(
                fs::symlink_metadata(&self.path)?.is_file() && fs::read(&self.path)? == *before,
                "Settings changed"
            );
            temp.persist(&self.path)?;
        } else {
            temp.persist_noclobber(&self.path)?;
        }
        self.original = Some(bytes);
        Ok(())
    }
}
