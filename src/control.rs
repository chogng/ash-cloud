//! Local lifecycle control. The private data directory, not an HTTP endpoint or
//! a reusable process ID, authorizes a stop request for one running instance.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

const STATE: &str = "running.json";

pub fn default_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let base = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .context("Set ASH_CLOUD_DATA or --data-dir")?;
        Ok(base.join("Ash Cloud"))
    }
    #[cfg(not(windows))]
    {
        let base = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
            .filter(|path| path.is_absolute())
            .context("Set ASH_CLOUD_DATA or --data-dir")?;
        Ok(base.join("ash-cloud"))
    }
}

pub(crate) fn prepare(dir: &Path) -> Result<()> {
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
struct Instance {
    id: String,
    pid: u32,
    port: u16,
    lan: Option<Ipv4Addr>,
}

impl Instance {
    fn read(dir: &Path) -> Result<Self> {
        let bytes = fs::read(dir.join(STATE))
            .context("No running Ash Cloud instance in this data directory")?;
        let instance: Self = serde_json::from_slice(&bytes)?;
        Uuid::parse_str(&instance.id).context("Invalid instance identifier")?;
        Ok(instance)
    }

    fn stop_path(&self, dir: &Path) -> PathBuf {
        dir.join(format!("stop-{}", self.id))
    }

    fn describe(&self, dir: &Path) {
        println!("Console  http://127.0.0.1:{}/", self.port);
        if let Some(ip) = self.lan {
            println!("LAN      https://{ip}:{}/", self.port);
            println!("CA       {}", dir.join("ash-cloud-ca.crt").display());
        }
        println!("Data     {}", dir.display());
    }

    async fn healthy(&self) -> Result<()> {
        let response = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()?
            .get(format!("http://127.0.0.1:{}/health", self.port))
            .send()
            .await?;
        ensure!(
            response.status() == 204
                && response
                    .headers()
                    .get("x-ash-cloud-protocol")
                    .is_some_and(|h| h == "1"),
            "Ash Cloud health check failed"
        );
        Ok(())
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

fn locked(dir: &Path) -> Result<bool> {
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

pub async fn up(dir: &Path, port: u16, lan: Option<Ipv4Addr>) -> Result<()> {
    prepare(dir)?;
    ensure!(
        !dir.join("cloud.lock").exists() || !locked(dir)?,
        "Ash Cloud already running in {}",
        dir.display()
    );
    let log_path = dir.join("service.log");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let mut command = Command::new(env::current_exe()?);
    command
        .arg("start")
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    if let Some(ip) = lan {
        ensure!(ip.is_private(), "Use a specific private LAN IPv4 address");
        command.arg("--lan").arg(ip.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        command.creation_flags(0x0000_0200 | 0x0800_0000);
    }
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        if let Some(exit) = child.try_wait()? {
            bail!("Ash Cloud exited ({exit}). Check {}", log_path.display());
        }
        if let Ok(instance) = Instance::read(dir)
            && instance.pid == child.id()
            && instance.port == port
            && instance.lan == lan
            && instance.healthy().await.is_ok()
        {
            instance.describe(dir);
            return Ok(());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Startup timed out. Check {}", log_path.display());
        }
        sleep(Duration::from_millis(100)).await;
    }
}

pub async fn status(dir: &Path) -> Result<()> {
    let instance = Instance::read(dir)?;
    ensure!(locked(dir)?, "Ash Cloud is stopped");
    instance.healthy().await?;
    instance.describe(dir);
    Ok(())
}

pub async fn down(dir: &Path) -> Result<()> {
    let instance = Instance::read(dir)?;
    ensure!(locked(dir)?, "Ash Cloud is stopped");
    fs::write(instance.stop_path(dir), [])?;
    for _ in 0..150 {
        sleep(Duration::from_millis(100)).await;
        if !locked(dir)? || Instance::read(dir).is_ok_and(|other| other.id != instance.id) {
            println!("Ash Cloud stopped");
            return Ok(());
        }
    }
    bail!(
        "Stop timed out. Check {}",
        dir.join("service.log").display()
    )
}
