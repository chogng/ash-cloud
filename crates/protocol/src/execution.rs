//! Device identities are issued by the installation. Only command data and
//! optional Git pack bytes are supplied by a controller.
use serde::{Deserialize, Serialize};

pub const FRAME: usize = 64 * 1024;
pub const MAX_PACK: u64 = 512 * 1024 * 1024;
pub const STDOUT: u8 = 1;
pub const STDERR: u8 = 2;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub account: String,
    pub name: String,
}

impl Enrollment {
    pub fn valid(&self) -> bool {
        fn valid(s: &str, max: usize) -> bool {
            !s.is_empty()
                && s.len() <= max
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        }
        valid(&self.account, 32) && valid(&self.name, 31)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub account: String,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Peer {
    #[serde(flatten)]
    pub device: Device,
    pub os: Option<String>,
    pub busy: bool,
    /// Absent on older relays/runners. Only the authorized peer sees these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bases: Option<Vec<Base>>,
}

#[derive(Serialize, Deserialize)]
pub struct Directory {
    pub me: Device,
    pub peers: Vec<Peer>,
}

pub const MAX_BASES: usize = 2;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Base {
    pub project: String,
    pub tree: String,
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Base {
    pub fn valid(&self) -> bool {
        hex(&self.project, 64) && (hex(&self.tree, 40) || hex(&self.tree, 64))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotSync {
    pub project: String,
    pub base: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub tree: String,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<SnapshotSync>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub os: String,
    pub command: Vec<String>,
    pub snapshot: Option<Pack>,
}

impl Job {
    pub fn valid(&self) -> bool {
        matches!(self.os.as_str(), "windows" | "macos" | "linux")
            && self.command.first().is_some_and(|s| !s.is_empty())
            && self.command.iter().all(|s| !s.contains('\0'))
            && self.snapshot.as_ref().is_none_or(|p| {
                let base = p.sync.as_ref().and_then(|s| s.base.as_deref());
                p.bytes <= MAX_PACK
                    && (hex(&p.tree, 40) || hex(&p.tree, 64))
                    && p.sync.as_ref().is_none_or(|s| hex(&s.project, 64))
                    && base.is_none_or(|id| hex(id, p.tree.len()))
                    && (p.bytes == 0) == (base == Some(p.tree.as_str()))
            })
    }
}

// Each read is a bounded, repeatable operation. Only Start can create a process.
// A single byte cursor orders both pipes and excludes the per-frame channel byte.
pub const BATCH: usize = 512 * 1024;
pub const BATCH_FRAMES: usize = 128;
pub const READY: &str = "execution-v2";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Request {
    Start(Job),
    List,
    Read { id: String, cursor: u64 },
    Cancel { id: String },
}

impl Request {
    pub fn valid(&self) -> bool {
        match self {
            Self::Start(job) => job.valid(),
            Self::List => true,
            Self::Read { id, .. } | Self::Cancel { id } => valid_id(id),
        }
    }
    pub fn upload_bytes(&self) -> u64 {
        match self {
            Self::Start(job) => job.snapshot.as_ref().map_or(0, |p| p.bytes),
            _ => 0,
        }
    }
}

pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("cmd-")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dispatch {
    pub from: String,
    pub request: Request,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Exit(i32),
    Error(String),
    Cancelled,
    TimedOut,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: String,
    pub kind: String,
    pub started_at: u64,
    pub outcome: Option<Outcome>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reply {
    Started(String),
    Synced {
        id: String,
        reused: bool,
    },
    Jobs(Vec<Summary>),
    Output {
        start: u64,
        next: u64,
        outcome: Option<Outcome>,
    },
    Cancelling,
    Error(String),
}

// Unsolicited status updates have no reply. No log bytes are kept by Cloud.
#[derive(Serialize, Deserialize)]
pub struct Report {
    pub busy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bases: Option<Vec<Base>>,
    pub reply: Option<Reply>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_upload_requires_the_exact_project_base() {
        let job = |bytes, base: Option<&str>| Job {
            os: "windows".into(),
            command: vec!["test".into()],
            snapshot: Some(Pack {
                tree: "a".repeat(40),
                bytes,
                sync: base.map(|id| SnapshotSync {
                    project: "1".repeat(64),
                    base: Some(id.into()),
                }),
            }),
        };
        let same = "a".repeat(40);
        let other = "b".repeat(40);
        assert!(job(1, None).valid());
        assert!(!job(0, None).valid());
        assert!(job(0, Some(&same)).valid());
        assert!(!job(0, Some(&other)).valid());
        assert!(!job(1, Some(&same)).valid());
        assert!(job(1, Some(&other)).valid());
        assert!(!job(1, Some(&"b".repeat(64))).valid());
        assert!(!job(1, Some("HEAD")).valid());
        assert!(!job(MAX_PACK + 1, Some(&other)).valid());
    }
}
