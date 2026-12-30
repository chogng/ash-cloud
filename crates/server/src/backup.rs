//! Installation snapshots contain the SQLite database and stable credentials.
//! Never copy process locks, temporary files, logs or arbitrary directory entries.
use anyhow::{Context, Result, ensure};
use ash_cloud_collaboration::{DATABASE as COLLAB_DB, TOKEN as COLLAB_TOKEN};
use ash_cloud_storage::{
    self as storage, DATABASE_FILE,
    backup::{file_digest, snapshot},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) const MANIFEST: &str = "ash-cloud-backup.json";
const TOKEN: &str = "admin.token";
const CA: &str = "ash-cloud-ca.crt";
const KEY: &str = "ca.key";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    created: i64,
    automatic: bool,
    files: BTreeMap<String, String>,
}

fn regular(path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Expected a regular file: {}",
        path.display()
    );
    Ok(())
}

fn installation_files(dir: &Path) -> Result<Vec<&'static str>> {
    let mut names = vec![TOKEN, DATABASE_FILE];
    if dir.join(COLLAB_TOKEN).try_exists()? || dir.join(COLLAB_DB).try_exists()? {
        names.extend([COLLAB_TOKEN, COLLAB_DB]);
    }
    if dir.join(CA).try_exists()? || dir.join(KEY).try_exists()? {
        names.extend([CA, KEY]);
    }
    for name in &names {
        regular(&dir.join(name))?;
    }
    ensure!(
        ash_cloud_auth::valid_token(fs::read_to_string(dir.join(TOKEN))?.trim()),
        "Invalid admin token"
    );
    if names.contains(&COLLAB_TOKEN) {
        let credential = fs::read_to_string(dir.join(COLLAB_TOKEN))?;
        ensure!(
            ash_cloud_collaboration::valid_token(credential.trim())
                && credential.trim() != fs::read_to_string(dir.join(TOKEN))?.trim(),
            "Invalid collaboration credential"
        );
    }
    if names.contains(&KEY) {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
        let cert = CertificateDer::from_pem_file(dir.join(CA)).context("Invalid CA certificate")?;
        let key = PrivateKeyDer::from_pem_file(dir.join(KEY)).context("Invalid CA key")?;
        rustls::sign::CertifiedKey::from_der(
            vec![cert],
            key,
            &rustls::crypto::aws_lc_rs::default_provider(),
        )
        .context("Invalid or mismatched CA credentials")?;
    }
    Ok(names)
}

fn checksums(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    for name in installation_files(dir)? {
        let file = dir.join(name);
        regular(&file)?;
        files.insert(name.to_owned(), file_digest(&file)?);
    }
    Ok(files)
}

fn load(dir: &Path) -> Result<Manifest> {
    let file = dir.join(MANIFEST);
    regular(&file)?;
    let manifest: Manifest = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(manifest.format == 1, "Unknown backup format");
    Ok(manifest)
}

fn validate(dir: &Path, manifest: &Manifest) -> Result<()> {
    ensure!(
        checksums(dir)? == manifest.files,
        "Backup checksum mismatch"
    );
    check(dir)?;
    Ok(())
}

fn verified_manifest(dir: &Path) -> Result<Manifest> {
    let manifest = load(dir)?;
    ensure!(
        fs::read_dir(dir)?.count() == manifest.files.len() + 1,
        "Unexpected backup files"
    );
    validate(dir, &manifest)?;
    Ok(manifest)
}

/// Only inspect the manifest for listing. Full verification runs before restore.
pub(crate) fn snapshot_time(dir: &Path) -> Result<i64> {
    Ok(load(dir)?.created)
}

pub fn check(dir: &Path) -> Result<storage::Check> {
    let report = storage::check(&dir.join(DATABASE_FILE))?;
    if dir.join(COLLAB_DB).try_exists()? || dir.join(COLLAB_TOKEN).try_exists()? {
        installation_files(dir)?;
        storage::backup::check_collaboration(&dir.join(COLLAB_DB))?;
    }
    Ok(report)
}

/// Import a stopped standalone host before this installation first opens collaboration.
/// No existing database or WAL may be replaced, even if the installation is idle.
pub fn import_collaboration(source: &Path, dir: &Path) -> Result<()> {
    regular(source)?;
    crate::instance::prepare(dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("cloud.lock"))?;
    lock.try_lock()
        .context("Stop Ash Cloud before importing collaboration")?;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        ensure!(
            !dir.join(format!("{COLLAB_DB}{suffix}")).try_exists()?,
            "Collaboration already initialized. Choose a new data directory"
        );
    }
    let tmp = tempfile::Builder::new()
        .prefix(".collaboration-")
        .tempdir_in(dir)?;
    let copy = tmp.path().join(COLLAB_DB);
    storage::backup::collaboration_snapshot(source, &copy)?;
    storage::backup::check_collaboration(&copy)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(copy, dir.join(COLLAB_DB))?;
    Ok(())
}

pub fn verify(dir: &Path) -> Result<()> {
    verified_manifest(dir).map(|_| ())
}

// Build beside the destination so failed or interrupted copies never appear
// as completed backups or partially restored installations.
fn stage(dest: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    ensure!(!dest.try_exists()?, "Choose a new destination directory");
    let parent = dest.parent().context("Missing destination parent")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    crate::instance::prepare(parent)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".ash-cloud-staging-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let stage = builder.tempdir_in(parent)?;
    write(stage.path())?;
    for entry in fs::read_dir(stage.path())? {
        let path = entry?.path();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        fs::File::options().write(true).open(path)?.sync_all()?;
    }
    ensure!(!dest.try_exists()?, "Destination already exists");
    fs::rename(stage.path(), dest)?;
    Ok(())
}

fn create(dir: &Path, dest: &Path, automatic: bool) -> Result<()> {
    let names = installation_files(dir)?;
    stage(dest, |out| {
        // Copy the content DB last so its disk reserve also covers collaboration.
        if names.contains(&COLLAB_DB) {
            storage::backup::collaboration_snapshot(&dir.join(COLLAB_DB), &out.join(COLLAB_DB))?;
        }
        snapshot(&dir.join(DATABASE_FILE), &out.join(DATABASE_FILE))?;
        for name in names {
            if name != DATABASE_FILE && name != COLLAB_DB {
                fs::copy(dir.join(name), out.join(name))?;
            }
        }
        let manifest = Manifest {
            format: 1,
            created: storage::now(),
            automatic,
            files: checksums(out)?,
        };
        fs::write(out.join(MANIFEST), serde_json::to_vec_pretty(&manifest)?)?;
        verify(out)
    })
}

pub fn backup(dir: &Path, dest: &Path) -> Result<()> {
    create(dir, dest, false)
}

pub fn restore(source: &Path, dest: &Path) -> Result<()> {
    let manifest = verified_manifest(source)?;
    stage(dest, |out| {
        // Copy only known names, then recheck the staged snapshot.
        for name in installation_files(source)? {
            fs::copy(source.join(name), out.join(name))?;
        }
        validate(out, &manifest)
    })
}

pub fn vacuum(dir: &Path) -> Result<()> {
    ensure!(!dir.join(MANIFEST).try_exists()?, "Cannot compact a backup");
    regular(&dir.join(DATABASE_FILE))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("cloud.lock"))?;
    lock.try_lock().context("Stop the service before vacuum")?;
    storage::backup::vacuum(&dir.join(DATABASE_FILE))
}

const DAY: i64 = 86_400_000;

// Retain only our own managed snapshots. Never rotate manual backups or
// directories containing additional user files.
fn daily(dir: &Path, root: &Path, day: i64) -> Result<()> {
    let token_digest = file_digest(&dir.join(TOKEN))?;
    let prefix = format!("ash-cloud-{}-", &token_digest[..16]);
    let dest = root.join(format!("{prefix}{day}"));
    if dest.try_exists()? {
        let current = verified_manifest(&dest)?;
        ensure!(
            current.automatic && current.files.get(TOKEN) == Some(&token_digest),
            "Backup destination occupied"
        );
    } else {
        create(dir, &dest, true)?;
    }
    let mut managed = Vec::new();
    for item in fs::read_dir(root)? {
        let item = item?;
        if !item.file_type()?.is_dir() {
            continue;
        }
        let Some(number) = item
            .file_name()
            .to_string_lossy()
            .strip_prefix(&prefix)
            .and_then(|s| s.parse::<i64>().ok())
        else {
            continue;
        };
        let path = item.path();
        if let Ok(m) = load(&path)
            && m.automatic
            && m.files.get(TOKEN) == Some(&token_digest)
            && number <= day
        {
            managed.push((number, path));
        }
    }
    managed.sort_unstable();
    for (_, old) in managed.into_iter().rev().skip(7) {
        if verify(&old).is_ok() {
            for name in installation_files(&old)?.into_iter().chain([MANIFEST]) {
                fs::remove_file(old.join(name))?;
            }
            fs::remove_dir(old)?;
        }
    }
    Ok(())
}

pub(crate) fn schedule(dir: &Path) -> Option<tokio::task::JoinHandle<()>> {
    let root = PathBuf::from(std::env::var_os("ASH_CLOUD_BACKUP_DIR").filter(|v| !v.is_empty())?);
    let dir = dir.to_owned();
    Some(tokio::spawn(async move {
        let mut completed = None;
        loop {
            let day = storage::now() / DAY;
            if completed != Some(day) {
                let (source, dest) = (dir.clone(), root.clone());
                match tokio::task::spawn_blocking(move || daily(&source, &dest, day)).await {
                    Ok(Ok(())) => completed = Some(day),
                    Ok(Err(e)) => eprintln!("Automatic backup failed: {e:#}"),
                    Err(e) => eprintln!("Backup worker failed: {e}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn tls_identity_survives_restore_and_mismatched_pair_is_rejected() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("data");
        crate::instance::prepare(&dir)?;
        fs::write(dir.join(TOKEN), ash_cloud_auth::new_token())?;
        let _db = storage::Db::open(&dir.join(DATABASE_FILE))?;
        let key = rcgen::KeyPair::generate()?;
        let cert = rcgen::CertificateParams::new(Vec::<String>::new())?.self_signed(&key)?;
        fs::write(dir.join(CA), cert.pem())?;
        fs::write(dir.join(KEY), key.serialize_pem())?;
        let saved = tmp.path().join("snapshot");
        backup(&dir, &saved)?;
        assert!(crate::instance::prepare(&saved).is_err());
        let restored = tmp.path().join("restored");
        restore(&saved, &restored)?;
        for name in [CA, KEY] {
            assert_eq!(fs::read(dir.join(name))?, fs::read(restored.join(name))?);
        }
        fs::write(dir.join(KEY), rcgen::KeyPair::generate()?.serialize_pem())?;
        assert!(backup(&dir, &tmp.path().join("invalid")).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn rotation_keeps_manual_backups_and_restores_wal_data() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("snapshots");
        let dir = tmp.path().join("live");
        crate::instance::prepare(&dir)?;
        fs::write(dir.join(TOKEN), ash_cloud_auth::new_token())?;
        fs::write(dir.join("service.log"), "not part of snapshot")?;
        let db = storage::Db::open(&dir.join(DATABASE_FILE))?;
        db.run(|tx| tx.add_file("id", "name", b"first", 1)).await?;
        let manual = root.join("manual");
        backup(&dir, &manual)?;
        assert!(!manual.join("service.log").exists());
        assert!(backup(&dir, &manual).is_err());
        db.run(|tx| tx.delete_file("id")).await?;
        for day in 1..=9 {
            daily(&dir, &root, day)?;
        }
        daily(&dir, &root, 9)?;
        assert_eq!(fs::read_dir(&root)?.count(), 8);
        let restored = tmp.path().join("restored");
        restore(&manual, &restored)?;
        assert!(restore(&manual, &dir).is_err());
        let copy = storage::Db::open(&restored.join(DATABASE_FILE))?;
        assert_eq!(copy.run(|tx| tx.file_by_id("id")).await?.1, b"first");
        assert_eq!(fs::read(restored.join(TOKEN))?, fs::read(dir.join(TOKEN))?);
        fs::write(manual.join(TOKEN), ash_cloud_auth::new_token())?;
        assert!(verify(&manual).is_err());
        let bad = tmp.path().join("bad");
        assert!(restore(&manual, &bad).is_err());
        assert!(!bad.exists());
        Ok(())
    }
}
