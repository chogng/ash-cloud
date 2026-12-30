//! One job at a time per installation. HTTP accepts opaque IDs, never paths.
//! Jobs outlive the originating HTTP request, including the 120s timeout.
use crate::{
    ApiError, App, Result, backup,
    storage::{DATABASE_FILE, now},
};
use anyhow::ensure;
use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

const SNAPSHOTS: &str = "web-backups";
const RESTORES: &str = "web-restores";

pub(crate) struct Maintenance {
    dir: PathBuf,
    last: Mutex<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Task {
    Check {},
    Backup {},
    Verify { id: String },
    Restore { id: String },
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id)
}

fn directory(path: &Path) -> anyhow::Result<()> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "Expected a local directory"
    );
    Ok(())
}

fn prepare(path: &Path) -> anyhow::Result<()> {
    if !path.try_exists()? {
        crate::instance::prepare(path)?;
    }
    directory(path)
}

impl Maintenance {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            last: Mutex::new(Value::Null),
        }
    }

    fn summary(&self) -> anyhow::Result<Value> {
        // A completed job must never be paired with a pre-commit directory listing.
        let last = self
            .last
            .lock()
            .map_err(|_| anyhow::anyhow!("Unavailable"))?
            .clone();
        let root = self.dir.join(SNAPSHOTS);
        let mut entries = Vec::new();
        if root.try_exists()? {
            directory(&root)?;
            for entry in fs::read_dir(&root)? {
                let entry = entry?;
                let id = entry.file_name().to_string_lossy().into_owned();
                if !valid_id(&id) || !entry.file_type()?.is_dir() {
                    continue;
                }
                let path = entry.path();
                let created = backup::snapshot_time(&path).ok();
                let bytes = path
                    .join(DATABASE_FILE)
                    .symlink_metadata()
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| {
                        m.len()
                            + path
                                .join(ash_cloud_collaboration::DATABASE)
                                .symlink_metadata()
                                .map_or(0, |db| db.len())
                    });
                entries.push(json!({"id":id,"createdAt":created,"bytes":bytes}));
            }
        }
        entries.sort_by_key(|e| std::cmp::Reverse(e["createdAt"].as_i64()));
        Ok(json!({"job":last, "backups":entries,"directory":root}))
    }

    fn execute(&self, task: Task) -> anyhow::Result<Value> {
        let root = self.dir.join(SNAPSHOTS);
        match task {
            Task::Check {} => {
                let report = backup::check(&self.dir)?;
                Ok(
                    json!({"blobs":report.blobs,"bodies":report.share_bodies,"version":report.version}),
                )
            }
            Task::Backup {} => {
                prepare(&root)?;
                let id = Uuid::new_v4().to_string();
                backup::backup(&self.dir, &root.join(&id))?;
                Ok(json!({"id":id}))
            }
            Task::Verify { ref id } | Task::Restore { ref id } => {
                ensure!(valid_id(id), "Invalid ID");
                directory(&root)?;
                let source = root.join(id);
                directory(&source)?;
                if matches!(task, Task::Restore { .. }) {
                    let restored = self.dir.join(RESTORES);
                    prepare(&restored)?;
                    let dest = restored.join(Uuid::new_v4().to_string());
                    backup::restore(&source, &dest)?;
                    Ok(json!({"id":id,"path":dest}))
                } else {
                    backup::verify(&source)?;
                    Ok(json!({"id":id}))
                }
            }
        }
    }
}

pub(super) async fn status(State(app): State<App>) -> Result<Json<Value>> {
    tokio::task::spawn_blocking(move || app.maintenance.summary())
        .await
        .map_err(|_| ApiError::internal())?
        .map(Json)
        .map_err(|_| ApiError::internal())
}

pub(super) async fn start(
    State(app): State<App>,
    Json(task): Json<Task>,
) -> Result<(StatusCode, Json<Value>)> {
    let action = match &task {
        Task::Check {} => "check",
        Task::Backup {} => "backup",
        Task::Verify { id } | Task::Restore { id } if !valid_id(id) => {
            return Err(ApiError::bad("Invalid backup ID"));
        }
        Task::Verify { .. } => "verify",
        Task::Restore { .. } => "restore",
    };
    let jobs = app.maintenance;
    let job = json!({"action":action,"startedAt":now(),"state":"running"});
    {
        let mut last = jobs.last.lock().map_err(|_| ApiError::internal())?;
        if last["state"] == "running" {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Maintenance already running",
            ));
        }
        *last = job.clone();
    }
    tokio::spawn(async move {
        let worker = jobs.clone();
        let outcome = tokio::task::spawn_blocking(move || worker.execute(task)).await;
        if let Ok(mut last) = jobs.last.lock() {
            last["finishedAt"] = json!(now());
            match outcome {
                Ok(Ok(report)) => {
                    last["state"] = json!("done");
                    last["result"] = report;
                }
                _ => {
                    last["state"] = json!("failed");
                    eprintln!("Maintenance {action} failed: {outcome:?}");
                }
            }
        }
    });
    Ok((StatusCode::ACCEPTED, Json(job)))
}
