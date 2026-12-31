//! State owned by one local serve grant, deliberately outside any socket.
//! Dropping the grant drops Ash's executor and terminates its process tree.
use super::output::Log;
use anyhow::{Result, anyhow, ensure};
use ash_async_utils::CancellationSource;
use ash_cloud_protocol::execution::{Base, MAX_BASES, Outcome, Reply, Request, Summary};
use ash_file_access::Dir;
use ash_protocol::ProcessExitStatus;
use exec_server::execution::{
    CommandEnvironment, CommandExecutionAuthority, CommandInput, CommandRequest, CommandSessionId,
    CommandSessionOptions, CommandSessionStatus, ExecutionError, ExecutionLimits, ProcessExecutor,
    ProcessSessionOwner,
};
use std::{
    collections::VecDeque,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const KEEP: Duration = Duration::from_secs(3600);
const MAX_JOBS: usize = 8;

pub(super) struct Workspace {
    pub dir: tempfile::TempDir,
    pub base: Option<Base>,
    pub updates: usize,
    pub reused: bool,
}

struct Active {
    executor: ProcessExecutor<Log>,
    // Drop the executor before deleting any files in the working directory.
    workspace: Option<Workspace>,
}

struct Task {
    id: CommandSessionId,
    kind: &'static str,
    started_at: u64,
    log: Log,
    active: Option<Active>,
    finished: Option<(Instant, Outcome)>,
}

impl Task {
    fn summary(&self) -> Summary {
        Summary {
            id: self.id.as_str().to_string(),
            kind: self.kind.into(),
            started_at: self.started_at,
            outcome: self.finished.as_ref().map(|(_, status)| status.clone()),
        }
    }
}

pub(super) struct Jobs {
    owner: ProcessSessionOwner,
    tasks: VecDeque<Task>,
    idle: VecDeque<Workspace>,
}

fn failure(err: ExecutionError) -> anyhow::Error {
    anyhow!("Ash execution failed: {err:?}")
}

impl Jobs {
    pub fn new(controller: &str) -> Self {
        Self {
            owner: ProcessSessionOwner::new(controller),
            tasks: VecDeque::new(),
            idle: VecDeque::new(),
        }
    }

    pub fn busy(&self) -> bool {
        self.tasks.front().is_some_and(|task| task.active.is_some())
    }

    pub fn bases(&self) -> Vec<Base> {
        self.idle.iter().filter_map(|w| w.base.clone()).collect()
    }

    // Move the directory into checkout, then the executor. A cancelled,
    // failed or detached checkout can never publish a half-updated tree.
    pub fn take(&mut self, project: &str) -> Option<Workspace> {
        let i = self
            .idle
            .iter()
            .position(|w| w.base.as_ref().is_some_and(|b| b.project == project))?;
        self.idle.remove(i)
    }

    pub fn refresh(&mut self) -> Result<()> {
        self.tasks.retain(|task| {
            task.finished
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() < KEEP)
        });
        let Some(task) = self.tasks.front_mut() else {
            return Ok(());
        };
        let Some(active) = &task.active else {
            return Ok(());
        };
        if active
            .executor
            .command_session_is_running(&self.owner, &task.id)
            .map_err(failure)?
        {
            return Ok(());
        }
        let update = active
            .executor
            .read_session(&self.owner, &task.id, Default::default(), Duration::ZERO)
            .map_err(failure)?;
        let outcome = match update.status {
            CommandSessionStatus::Exited(ProcessExitStatus::Code(code)) => Outcome::Exit(code),
            CommandSessionStatus::TimedOut => Outcome::TimedOut,
            CommandSessionStatus::Cancelled | CommandSessionStatus::Terminated => {
                Outcome::Cancelled
            }
            CommandSessionStatus::Failed(reason) => Outcome::Error(reason),
            CommandSessionStatus::Running => return Ok(()),
            _ => Outcome::Error("Process terminated without an exit code".into()),
        };
        let Active {
            executor,
            workspace,
        } = task.active.take().unwrap();
        drop(executor);
        if let Some(workspace) = workspace
            && workspace.base.is_some()
            && matches!(outcome, Outcome::Exit(_))
            && workspace.dir.path().join(".git/objects").is_dir()
        {
            self.idle.push_front(workspace);
            self.idle.truncate(MAX_BASES);
        }
        eprintln!("Finished {} {}", task.kind, task.id);
        task.finished = Some((Instant::now(), outcome));
        Ok(())
    }

    pub fn start(
        &mut self,
        command: Vec<String>,
        workspace: Option<Workspace>,
        cwd: &Path,
        timeout: Duration,
    ) -> Result<Reply> {
        ensure!(!self.busy(), "Target is busy");
        let reused = workspace
            .as_ref()
            .filter(|w| w.base.is_some())
            .map(|w| w.reused);
        let dir = Dir::open_local(workspace.as_ref().map_or(cwd, |w| w.dir.path()))?;
        let log = Log::default();
        let executor = ProcessExecutor::new(
            dir,
            log.clone(),
            ExecutionLimits {
                timeout,
                max_output_bytes: 64 * 1024,
            },
        );
        // Only the local operator controls the environment. Preserve the Windows
        // developer shell (including SDK overrides), never import controller vars.
        let environment = CommandEnvironment::new(
            std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect(),
        );
        let request = CommandRequest {
            program: command[0].clone(),
            arguments: command.into_iter().skip(1).collect(),
            working_directory: ".".into(),
            input: CommandInput::Closed,
            environment,
        };
        let id = executor
            .start_retained_session(
                request,
                CommandExecutionAuthority::Unrestricted,
                &CancellationSource::new().token(),
                None,
                None,
                self.owner.clone(),
                CommandSessionOptions {
                    execution_timeout: timeout,
                    wait_budget: Duration::ZERO,
                    terminal: None,
                },
            )
            .map_err(failure)?;
        // Ash's retained-session API initially opens a writable pipe.
        executor
            .close_session_input(&self.owner, &id)
            .map_err(failure)?;
        let kind = if workspace.is_some() { "test" } else { "exec" };
        eprintln!("Started {kind} {id}");
        self.tasks.push_front(Task {
            id: id.clone(),
            kind,
            log,
            active: Some(Active {
                executor,
                workspace,
            }),
            finished: None,
            started_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        });
        self.tasks.truncate(MAX_JOBS);
        let id = id.as_str().to_owned();
        Ok(match reused {
            Some(reused) => Reply::Synced { id, reused },
            None => Reply::Started(id),
        })
    }

    fn lookup(&self, id: &str) -> Result<&Task> {
        self.tasks
            .iter()
            .find(|task| task.id.as_str() == id)
            .ok_or_else(|| anyhow!("No such job in this grant. It may have expired."))
    }

    pub fn query(&self, request: Request) -> Result<(Reply, Vec<Vec<u8>>)> {
        match request {
            Request::List => Ok((
                Reply::Jobs(self.tasks.iter().map(Task::summary).collect()),
                vec![],
            )),
            Request::Cancel { id } => {
                let task = self.lookup(&id)?;
                let active = task
                    .active
                    .as_ref()
                    .ok_or_else(|| anyhow!("Job already finished"))?;
                active
                    .executor
                    .terminate_session(&self.owner, &task.id)
                    .map_err(failure)?;
                Ok((Reply::Cancelling, vec![]))
            }
            Request::Read { id, cursor } => {
                let task = self.lookup(&id)?;
                let page = task.log.read(cursor)?;
                let outcome = if page.more {
                    None
                } else {
                    task.finished.as_ref().map(|(_, status)| status.clone())
                };
                Ok((
                    Reply::Output {
                        start: page.start,
                        next: page.next,
                        outcome,
                    },
                    page.frames,
                ))
            }
            Request::Start(_) => anyhow::bail!("Cannot submit a job as a query"),
        }
    }
}
