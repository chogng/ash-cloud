//! Updates come from the project's own stable GitHub releases. Pin all downloads
//! to one tag, verify the archive, then execute only the expected CLI entry.
use super::control;
use anyhow::{Context, Result, bail, ensure};
use ash_cloud_server::{backup, instance};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const RELEASES: &str = "https://github.com/chogng/ash-cloud/releases";
const LIMIT: usize = 128 * 1024 * 1024;

#[derive(clap::Args)]
pub struct Options {
    /// Only report the available version. Never stop the server.
    #[arg(long)]
    check: bool,
    /// Request a particular stable version, for example 0.2.0.
    #[arg(long)]
    version: Option<String>,
}

fn stable(value: &str) -> Result<Version> {
    let v = Version::parse(value.strip_prefix('v').unwrap_or(value))?;
    ensure!(
        v.pre.is_empty() && v.build.is_empty(),
        "Expected a stable X.Y.Z version"
    );
    Ok(v)
}

fn archive() -> Result<&'static str> {
    match (env::consts::OS, env::consts::ARCH) {
        ("linux", "x86_64") => Ok("ash-cloud-linux-x64.tar.gz"),
        ("linux", "aarch64") => Ok("ash-cloud-linux-arm64.tar.gz"),
        ("macos", "x86_64" | "aarch64") => Ok("ash-cloud-macos-universal.tar.gz"),
        ("windows", "x86_64") => Ok("ash-cloud-windows-x64.zip"),
        _ => bail!("No release archive for this platform"),
    }
}

pub fn brew_prefix(exe: &Path) -> Option<PathBuf> {
    let formula = exe.parent()?.parent()?.parent()?;
    let cellar = formula.parent()?;
    if cellar.ends_with("Cellar") && formula.ends_with("ash-cloud") {
        return Some(cellar.parent()?.to_owned());
    }
    None
}

// macOS can return the symlink used to launch the CLI. Check the actual
// installation before updating or removing a package manager's executable.
pub fn executable() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    #[cfg(unix)]
    let exe = exe.canonicalize()?;
    Ok(exe)
}

pub fn portable(exe: &Path) -> Result<()> {
    ensure!(
        brew_prefix(exe).is_none(),
        "Homebrew manages this binary. Use brew upgrade ash-cloud or brew uninstall ash-cloud"
    );
    if let Some(root) = exe.parent().and_then(Path::parent)
        && let Ok(info) = fs::read_to_string(root.join(".crates2.json"))
        && info.contains("\"ash-cloud ")
    {
        bail!("Cargo manages this binary. Use cargo install or cargo uninstall ash-cloud");
    }
    Ok(())
}

async fn fetch(client: &reqwest::Client, url: &str, limit: usize) -> Result<Vec<u8>> {
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            data.len() + chunk.len() <= limit,
            "Release download too large"
        );
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn verify(sums: &[u8], name: &str, bytes: &[u8]) -> Result<()> {
    let mut matches = std::str::from_utf8(sums)?
        .lines()
        .filter_map(|line| line.split_once("  "))
        .filter(|(_, file)| *file == name);
    let (hash, _) = matches.next().context("Archive missing from SHA256SUMS")?;
    ensure!(
        matches.next().is_none() && hash == format!("{:x}", Sha256::digest(bytes)),
        "Invalid SHA-256 checksum for {name}"
    );
    Ok(())
}

fn write_binary(input: impl Read, path: &Path) -> Result<()> {
    let mut out = fs::File::create_new(path)?;
    let size = io::copy(&mut input.take((LIMIT + 1) as u64), &mut out)?;
    ensure!(size > 0 && size <= LIMIT as u64, "Invalid executable size");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        out.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    out.sync_all()?;
    Ok(())
}

#[cfg(unix)]
fn extract(bytes: &[u8], path: &Path) -> Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    for entry in tar.entries()? {
        let entry = entry?;
        if entry.path()?.as_ref() == Path::new("ash-cloud") && entry.header().entry_type().is_file()
        {
            return write_binary(entry, path);
        }
    }
    bail!("Missing ash-cloud executable")
}

#[cfg(windows)]
fn extract(bytes: &[u8], path: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes))?;
    write_binary(zip.by_name("ash-cloud.exe")?, path)
}

fn verify_binary(binary: &Path, version: &Version) -> Result<()> {
    let output = Command::new(binary).arg("--version").output()?;
    ensure!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).trim() == format!("ash-cloud {version}"),
        "Unexpected executable version"
    );
    Ok(())
}

struct Running {
    server: instance::Instance,
    #[cfg(target_os = "linux")]
    systemd: bool,
}

impl Running {
    async fn stop(dir: &Path) -> Result<Option<Self>> {
        #[cfg(target_os = "linux")]
        let systemd = super::service::managed(dir)? && super::service::active()?;
        if !dir.join("cloud.lock").try_exists()? || !instance::locked(dir)? {
            #[cfg(target_os = "linux")]
            ensure!(
                !systemd,
                "Service is starting. Wait or stop it before updating"
            );
            return Ok(None);
        }
        let server = control::running(dir).await?;
        #[cfg(target_os = "linux")]
        if systemd {
            super::service::systemctl(&["stop"])?;
            return Ok(Some(Self { server, systemd }));
        }
        control::down(dir).await?;
        Ok(Some(Self {
            server,
            #[cfg(target_os = "linux")]
            systemd,
        }))
    }

    async fn restart(&self, exe: &Path, dir: &Path) -> Result<()> {
        #[cfg(target_os = "linux")]
        if self.systemd {
            return super::service::start(dir, false).await;
        }
        // Use the replaced path explicitly. current_exe may point to a deleted file.
        let mut cmd = Command::new(exe);
        cmd.env_remove("ASH_CLOUD_LAN")
            .arg("up")
            .arg("--no-pair")
            .arg("--data-dir")
            .arg(dir)
            .arg("--port")
            .arg(self.server.port.to_string());
        if let Some(ip) = self.server.lan {
            cmd.arg("--lan").arg(ip.to_string());
        } else {
            cmd.arg("--local");
        }
        ensure!(
            cmd.status()?.success(),
            "Restart failed. Check service.log before restoring a backup"
        );
        Ok(())
    }
}

fn replace(dir: &Path, exe: &Path, candidate: &Path) -> Result<()> {
    // Refuse to replace a file while a different process is starting this instance.
    let _lock = if dir.join("cloud.lock").try_exists()? {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("cloud.lock"))?;
        file.try_lock().context("Ash Cloud is still running")?;
        Some(file)
    } else {
        None
    };
    if dir.join(ash_cloud_storage::DATABASE_FILE).try_exists()? {
        let dest = dir
            .join("update-backups")
            .join(uuid::Uuid::new_v4().to_string());
        backup::backup(dir, &dest)?;
        println!("Verified backup: {}", dest.display());
        ensure!(
            Command::new(candidate)
                .args(["admin", "check", "--data-dir"])
                .arg(dir)
                .status()?
                .success(),
            "The new version rejected the existing data"
        );
    }
    // Stage on the same filesystem and retain only the original rwx bits.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = exe.metadata()?.permissions().mode() & 0o777;
        fs::set_permissions(candidate, fs::Permissions::from_mode(mode))?;
        fs::rename(candidate, exe).context("Cannot replace ash-cloud")
    }
    #[cfg(windows)]
    {
        ensure!(executable()? == exe, "Executable changed while updating");
        self_replace::self_replace(candidate).context("Cannot replace ash-cloud")
    }
}

async fn install(dir: &Path, exe: &Path, candidate: &Path, version: &Version) -> Result<()> {
    verify_binary(candidate, version)?;
    let running = Running::stop(dir).await?;
    let result = replace(dir, exe, candidate);
    if let Some(previous) = running
        && let Err(error) = previous.restart(exe, dir).await
    {
        if let Err(change) = result {
            bail!("Update failed: {change:#}. Restart failed: {error:#}");
        }
        return Err(error);
    }
    result?;
    println!("Installed ash-cloud {version}");
    Ok(())
}

impl Options {
    pub async fn run(self, dir: &Path) -> Result<()> {
        let current = stable(env!("CARGO_PKG_VERSION"))?;
        let exe = executable()?;
        if !self.check {
            portable(&exe)?;
        }
        let client = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .user_agent(concat!("ash-cloud/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let version = match self.version {
            Some(value) => stable(&value)?,
            None => {
                let data = fetch(
                    &client,
                    &format!("{RELEASES}/latest/download/version.txt"),
                    128,
                )
                .await?;
                stable(std::str::from_utf8(&data)?.trim())?
            }
        };
        println!("Current: {current}  Release: {version}");
        if self.check || current == version {
            println!(
                "{}",
                if version > current {
                    "Update available"
                } else {
                    "No upgrade available"
                }
            );
            return Ok(());
        }
        ensure!(
            version > current,
            "Refusing downgrade. Older binaries may not support this database"
        );
        let name = archive()?;
        let base = format!("{RELEASES}/download/v{version}");
        let sums = fetch(&client, &format!("{base}/SHA256SUMS"), 64 * 1024).await?;
        let bytes = fetch(&client, &format!("{base}/{name}"), LIMIT).await?;
        verify(&sums, name, &bytes)?;
        let stage = tempfile::Builder::new()
            .prefix(".ash-cloud-")
            .tempdir_in(exe.parent().context("Missing binary directory")?)?;
        let candidate = stage
            .path()
            .join(format!("ash-cloud{}", env::consts::EXE_SUFFIX));
        extract(&bytes, &candidate)?;
        install(dir, &exe, &candidate, &version).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_versions_only() {
        assert!(stable("v0.10.1").unwrap() > stable("0.9.9").unwrap());
        for bad in ["../1.0.0", "0.2", "0.2.1-rc.1", "0.2.0+build", "latest"] {
            assert!(stable(bad).is_err());
        }
    }

    #[test]
    fn require_one_exact_digest() {
        let sums = format!("{:x}  archive\n", Sha256::digest(b"ok"));
        verify(sums.as_bytes(), "archive", b"ok").unwrap();
        assert!(verify(sums.as_bytes(), "other", b"ok").is_err());
        assert!(verify(sums.as_bytes(), "archive", b"bad").is_err());
        assert!(verify(sums.repeat(2).as_bytes(), "archive", b"ok").is_err());
    }

    #[test]
    fn package_manager_owns_the_cellar() {
        let binary = Path::new("/opt/homebrew/Cellar/ash-cloud/0.1.0/bin/ash-cloud");
        assert_eq!(brew_prefix(binary).unwrap(), Path::new("/opt/homebrew"));
        assert!(portable(binary).is_err());
        assert!(brew_prefix(Path::new("/usr/local/bin/ash-cloud")).is_none());
    }
}
