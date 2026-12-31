//! A single launch lock serializes startup, supervision and authorized calls.
//! External servers never enter the local process lifecycle.
use super::{config::LiveKit, setting};
use anyhow::{Context, Result, ensure};
use ash_secrets::SecretValue;
use livekit_api::{MediaService, ServiceError};
use std::{
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    net::TcpStream,
    process::{Child, Command},
    sync::Mutex,
    time::{Instant, sleep, timeout},
};
use url::Url;

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaMode {
    Disabled,
    External,
    OnDemand,
    Always,
}

pub(super) struct Media {
    service: MediaService,
    pub(super) rooms: livekit_sdk_api::services::room::RoomClient,
    local: Option<Launch>,
}

struct Launch {
    always: bool,
    binary: PathBuf,
    config: PathBuf,
    api: SocketAddr,
    child: Mutex<Option<Child>>,
}

impl Media {
    pub(super) fn configured(dir: &Path, file: Option<LiveKit>) -> Result<Option<Self>> {
        let server = setting("ASH_LIVEKIT_SERVER_URL")?;
        let api = setting("ASH_LIVEKIT_API_URL")?;
        let key = setting("ASH_LIVEKIT_API_KEY")?;
        let secret = setting("ASH_LIVEKIT_API_SECRET")?;
        let binary = env::var_os("ASH_LIVEKIT_SERVER_PATH");
        let config = env::var_os("ASH_LIVEKIT_CONFIG");
        let mode = setting("ASH_LIVEKIT_MODE")?;
        let from_env = server.is_some()
            || api.is_some()
            || key.is_some()
            || secret.is_some()
            || binary.is_some()
            || config.is_some()
            || mode.is_some();
        let (server, api, key, secret, binary, config, mode) = if let Some(file) = file {
            ensure!(
                !from_env,
                "Use either collaboration.json or ASH_LIVEKIT_* settings"
            );
            let base = dir.canonicalize()?;
            let secret = fs::read_to_string(base.join(file.secret_file))
                .context("Reading LiveKit secret file")?;
            (
                file.server_url,
                file.api_url,
                file.api_key,
                secret.trim().to_owned(),
                file.server_path.map(|p| base.join(p)),
                file.config.map(|p| base.join(p)),
                file.mode,
            )
        } else if from_env {
            (
                server.context("Missing ASH_LIVEKIT_SERVER_URL")?,
                api.context("Missing ASH_LIVEKIT_API_URL")?,
                key.context("Missing ASH_LIVEKIT_API_KEY")?,
                secret.context("Missing ASH_LIVEKIT_API_SECRET")?,
                binary.map(PathBuf::from),
                config.map(PathBuf::from),
                mode,
            )
        } else {
            return Ok(None);
        };
        let rooms = livekit_sdk_api::services::room::RoomClient::with_api_key(&api, &key, &secret)
            .with_failover(false)
            .with_request_timeout(Duration::from_secs(4));
        let service = MediaService::new(&server, &api, key, SecretValue::new(secret.into_bytes()))?;
        let local = match (binary, config) {
            (None, None) => {
                ensure!(
                    mode.is_none(),
                    "LiveKit mode requires a managed executable and configuration"
                );
                None
            }
            (Some(binary), Some(config)) => {
                let always = match mode.as_deref() {
                    None | Some("onDemand") => false,
                    Some("always") => true,
                    _ => anyhow::bail!("Expected LiveKit mode onDemand or always"),
                };
                ensure!(
                    binary.is_absolute() && binary.is_file(),
                    "Expected absolute ASH_LIVEKIT_SERVER_PATH"
                );
                ensure!(
                    config.is_absolute() && config.is_file(),
                    "Expected absolute ASH_LIVEKIT_CONFIG"
                );
                let url = Url::parse(&api)?;
                ensure!(
                    url.scheme() == "http"
                        && url.host_str() == Some("127.0.0.1")
                        && url.path() == "/",
                    "Managed LiveKit requires a loopback http://127.0.0.1:PORT API"
                );
                let port = url.port().context("Specify a dedicated LiveKit API port")?;
                ensure!(port >= 1024, "Invalid LiveKit API port");
                Some(Launch {
                    always,
                    binary,
                    config,
                    api: ([127, 0, 0, 1], port).into(),
                    child: Mutex::default(),
                })
            }
            _ => anyhow::bail!(
                "Set both ASH_LIVEKIT_SERVER_PATH and ASH_LIVEKIT_CONFIG for managed LiveKit"
            ),
        };
        Ok(Some(Self {
            service,
            rooms,
            local,
        }))
    }

    pub(super) fn mode(&self) -> MediaMode {
        match &self.local {
            Some(local) if local.always => MediaMode::Always,
            Some(_) => MediaMode::OnDemand,
            None => MediaMode::External,
        }
    }

    // Media can be temporarily unavailable while a network interface comes up.
    // Keep the other Cloud services available and retry independently of calls.
    pub(super) async fn ensure_running(&self) -> Result<()> {
        if let Some(local) = &self.local
            && local.always
        {
            local.start().await?;
        }
        Ok(())
    }

    pub(super) fn running(&self) -> Option<bool> {
        let mut child = self.local.as_ref()?.child.try_lock().ok()?;
        match child.as_mut() {
            Some(process) => Some(process.try_wait().ok()?.is_none()),
            None => Some(false),
        }
    }

    pub(super) async fn ready(&self) -> Result<&MediaService, ServiceError> {
        if let Some(local) = &self.local {
            local.start().await.map_err(|_| ServiceError::Request)?;
        }
        Ok(&self.service)
    }

    pub(super) async fn shutdown(&self) {
        if let Some(local) = &self.local
            && let Some(mut child) = local.child.lock().await.take()
        {
            let _ = child.kill().await;
        }
    }
}

impl Launch {
    async fn listening(&self) -> bool {
        matches!(
            timeout(Duration::from_millis(200), TcpStream::connect(self.api)).await,
            Ok(Ok(_))
        )
    }

    async fn start(&self) -> Result<()> {
        let mut slot = self.child.lock().await;
        if let Some(child) = slot.as_mut()
            && child.try_wait()?.is_none()
        {
            return Ok(());
        }
        // Never attach to an unrelated process using the configured port.
        ensure!(!self.listening().await, "LiveKit API port already in use");
        let mut cmd = Command::new(&self.binary);
        cmd.env_clear()
            .arg("--config")
            .arg(&self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for key in ["SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TMPDIR", "HOME"] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let mut child = cmd.spawn()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            ensure!(child.try_wait()?.is_none(), "LiveKit exited during startup");
            if self.listening().await {
                *slot = Some(child);
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "LiveKit startup timed out");
            sleep(Duration::from_millis(40)).await;
        }
    }
}
