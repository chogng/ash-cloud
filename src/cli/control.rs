//! Local lifecycle control. The private data directory, not an HTTP endpoint or
//! a reusable process ID, authorizes a stop request for one running instance.
use anyhow::{Context, Result, bail, ensure};
use ash_cloud_server::instance::{Instance, locked, prepare};
use std::{
    env, fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::time::{Instant, sleep};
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

fn describe(instance: &Instance, dir: &Path) {
    println!("Console  http://127.0.0.1:{}/", instance.port);
    if let Some(ip) = instance.lan {
        println!("LAN      https://{ip}:{}/", instance.port);
    }
    println!("Data     {}", dir.display());
}

async fn show_pairing(instance: &Instance, dir: &Path, qr: bool) -> Result<()> {
    let ip = instance
        .lan
        .context("Pairing requires a LAN server. Run ash-cloud down and ash-cloud up")?;
    let token = fs::read_to_string(dir.join("admin.token"))?;
    let code = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?
        .post(format!("http://127.0.0.1:{}/v1/pair/code", instance.port))
        .bearer_auth(token.trim())
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    super::pairing::display(ip, instance.port, &code, qr)
}

async fn healthy(instance: &Instance) -> Result<()> {
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()?
        .get(format!("http://127.0.0.1:{}/health", instance.port))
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
pub async fn up(
    dir: &Path,
    port: u16,
    lan: Option<Ipv4Addr>,
    pairing_qr: Option<bool>,
) -> Result<()> {
    prepare(dir)?;
    ensure!(
        !dir.join("cloud.lock").exists() || !locked(dir)?,
        "Ash Cloud already running in {}. Use ash-cloud pair for a new code or ash-cloud status for connection details.",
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
            && healthy(&instance).await.is_ok()
        {
            describe(&instance, dir);
            if let (Some(_), Some(qr)) = (lan, pairing_qr) {
                show_pairing(&instance, dir, qr).await.context(
                    "Server started, but pairing code unavailable. Retry with ash-cloud pair",
                )?;
            }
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

pub(super) async fn running(dir: &Path) -> Result<Instance> {
    let instance = Instance::read(dir)?;
    ensure!(locked(dir)?, "Ash Cloud is stopped");
    healthy(&instance).await?;
    Ok(instance)
}

pub async fn pair(dir: &Path, qr: bool) -> Result<()> {
    let instance = running(dir).await?;
    describe(&instance, dir);
    show_pairing(&instance, dir, qr).await
}

pub async fn status(dir: &Path) -> Result<()> {
    let instance = running(dir).await?;
    describe(&instance, dir);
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

pub async fn pair_device(
    dir: &Path,
    enrollment: ash_cloud_protocol::execution::Enrollment,
) -> Result<()> {
    ensure!(
        enrollment.valid(),
        "Use lowercase letters, digits, dot, dash or underscore. Start with a letter or digit. Maximum 32 characters for accounts and 31 for devices."
    );
    let instance = running(dir).await?;
    let ip = instance
        .lan
        .context("Start Cloud in LAN mode to connect devices")?;
    let token = fs::read_to_string(dir.join("admin.token"))?;
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?
        .post(format!(
            "http://127.0.0.1:{}/v1/pair/device-code",
            instance.port
        ))
        .bearer_auth(token.trim())
        .json(&enrollment)
        .send()
        .await?;
    ensure!(
        response.status() != reqwest::StatusCode::CONFLICT,
        "That device name is in use. Choose another or revoke the old device."
    );
    let result = response
        .error_for_status()?
        .json::<serde_json::Value>()
        .await?;
    let code = result["code"].as_str().context("Invalid invitation")?;
    println!(
        "Cloud account: {}  Device: {}",
        enrollment.account, enrollment.name
    );
    println!(
        "On that device run: ash-cloud device connect https://{ip}:{}",
        instance.port
    );
    println!("Device code: {code}  (one use, 5 minutes)");
    println!("No access to commands until the target explicitly allows this device.");
    Ok(())
}
