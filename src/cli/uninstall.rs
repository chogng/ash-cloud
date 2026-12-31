//! Local-only removal of a portable installation. Never recurse into a supplied
//! directory or follow paths from collaboration.json to an external deployment.
use super::control;
use anyhow::{Context, Result, ensure};
use ash_cloud_server::{backup, instance};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub struct Options {
    /// Also permanently delete this installation's databases, keys and local runtime.
    #[arg(long)]
    purge: bool,
    /// Keep the executable when removing just one installation's data.
    #[arg(long, requires = "purge")]
    keep_binary: bool,
    /// Apply the displayed plan. Without this flag nothing changes.
    #[arg(long)]
    yes: bool,
}

// Explicit leaf names only. Web snapshots, restored copies and unrelated files
// are private user data that can outlive this installation.
const DATA: &[&str] = &[
    "cloud.sqlite3",
    "cloud.sqlite3-wal",
    "cloud.sqlite3-shm",
    "cloud.sqlite3-journal",
    "collaboration.sqlite3",
    "collaboration.sqlite3-wal",
    "collaboration.sqlite3-shm",
    "collaboration.sqlite3-journal",
    "admin.token",
    "collaboration.token",
    "ca.key",
    "ash-cloud-ca.crt",
    "collaboration.json",
    "service.log",
    "running.json",
    "running.json.tmp",
];
const MEDIA: &[&str] = &[
    "api.secret",
    "livekit.yaml",
    "livekit-server",
    "livekit-server.exe",
    "LIVEKIT-LICENSE",
    "LIVEKIT-NOTICE",
];

fn exists_as(path: &Path, directory: bool) -> Result<bool> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                ensure!(
                    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                    "Refusing reparse point: {}",
                    path.display()
                );
            }
            ensure!(
                if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                },
                "Refusing link or unexpected file type: {}",
                path.display()
            );
            Ok(true)
        }
    }
}

fn validate(dir: &Path) -> Result<()> {
    ensure!(
        dir.parent().is_some()
            && !dir.join("ash-cloud-backup.json").try_exists()?
            && exists_as(&dir.join("cloud.lock"), false)?
            && exists_as(&dir.join("admin.token"), false)?
            && exists_as(&dir.join(ash_cloud_storage::DATABASE_FILE), false)?,
        "Expected an Ash Cloud installation, not a backup or unrelated directory: {}",
        dir.display()
    );
    Ok(())
}

fn purge_targets(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    let media = dir.join("livekit");
    for (base, names) in [(dir, DATA), (media.as_path(), MEDIA)] {
        if exists_as(base, true)? {
            for name in names {
                let path = base.join(name);
                if exists_as(&path, false)? {
                    files.push(path);
                }
            }
        }
    }
    Ok(files)
}

fn remove_empty(dir: &Path) -> Result<()> {
    match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => {
            println!("Kept remaining files in {}", dir.display());
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

impl Options {
    pub async fn run(self, dir: &Path) -> Result<()> {
        let exe = super::update::executable()?;
        // A trailing separator would make symlink_metadata follow a directory link.
        let dir: PathBuf = std::path::absolute(dir)?.components().collect();
        let installed = exists_as(&dir, true)?;
        ensure!(installed || !self.purge, "No data directory to purge");
        if installed {
            validate(&dir)?;
            println!(
                "Stop Ash Cloud and its managed LiveKit if running in {}",
                dir.display()
            );
        }
        if self.purge {
            println!("Permanently delete local installation files, including credentials:");
            println!("  {}", dir.join("cloud.lock").display());
            for file in purge_targets(&dir)? {
                println!("  {}", file.display());
            }
            println!("Keep backups, restored copies, external paths and unrelated files.");
        } else {
            println!("Keep data in {}", dir.display());
        }
        if !self.keep_binary
            && let Err(manager) = super::update::portable(&exe)
        {
            if self.yes {
                return Err(manager);
            }
            println!("{manager}");
            println!("Preview only. Use --purge --keep-binary to remove only the data.");
            return Ok(());
        }
        if !self.keep_binary {
            println!(
                "Remove executable {} (shared by any installations using this path)",
                exe.display()
            );
        }
        if !self.yes {
            println!("Preview only. Add --yes to apply.");
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        ensure!(
            !super::service::managed(&dir)?,
            "Run ash-cloud service uninstall with the same --data-dir first"
        );
        if installed {
            if instance::locked(&dir)? {
                control::down(&dir).await?;
            }
            let lock_path = dir.join("cloud.lock");
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&lock_path)?;
            lock.try_lock().context("Ash Cloud is still running")?;
            if self.purge {
                // Recheck after shutdown. SQLite may have removed WAL sidecars.
                validate(&dir)?;
                purge_targets(&dir)?;
                backup::check(&dir).context("Cannot validate the installation for removal")?;
                for file in purge_targets(&dir)? {
                    fs::remove_file(&file)
                        .with_context(|| format!("Removing {}", file.display()))?;
                }
                remove_empty(&dir.join("livekit"))?;
                drop(lock);
                fs::remove_file(lock_path)?;
                remove_empty(&dir)?;
            }
        }
        if !self.keep_binary {
            #[cfg(windows)]
            self_replace::self_delete().context("Removing Ash Cloud executable")?;
            #[cfg(not(windows))]
            fs::remove_file(exe).context("Removing Ash Cloud executable")?;
        }
        println!("Ash Cloud uninstall complete.");
        Ok(())
    }
}
