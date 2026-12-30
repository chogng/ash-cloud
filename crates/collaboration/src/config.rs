//! Per-installation settings stay outside the portable SQLite snapshot.
//! File-based media settings and an environment-based deployment are exclusive.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
use url::Url;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Config {
    pub proxy: Option<Proxy>,
    pub livekit: Option<LiveKit>,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Proxy {
    pub port: u16,
    pub origin: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct LiveKit {
    pub mode: Option<String>,
    pub server_url: String,
    pub api_url: String,
    pub api_key: String,
    pub secret_file: PathBuf,
    pub server_path: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

impl Config {
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("collaboration.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let config: Self =
            serde_json::from_slice(&fs::read(path)?).context("Invalid collaboration.json")?;
        if let Some(proxy) = &config.proxy {
            let origin = Url::parse(&proxy.origin)?;
            ensure!(
                proxy.port >= 1024
                    && origin.scheme() == "https"
                    && origin.origin().ascii_serialization() == proxy.origin,
                "Expected a loopback proxy port and canonical HTTPS collaboration origin"
            );
        }
        Ok(config)
    }
}
