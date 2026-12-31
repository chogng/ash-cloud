//! The sender remembers object names, never paths, contents or a second Git
//! object store. An uncommitted tree can disappear from Git after each send.
use anyhow::{Result, ensure};
use ash_cloud_protocol::execution::{Base, SnapshotSync};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub struct Destination<'a> {
    pub data: &'a Path,
    pub controller: &'a str,
    pub target: &'a str,
    pub bases: &'a [Base],
}

pub struct Transfer {
    pub header: SnapshotSync,
    path: PathBuf,
    ids: Vec<u8>,
}

impl Transfer {
    pub fn prepare(
        dest: Destination<'_>,
        root: &Path,
        include_untracked: bool,
        tree: &str,
        entries: &[u8],
    ) -> Result<Self> {
        let mut key = Sha256::new();
        for part in [dest.controller, dest.target] {
            key.update(part);
            key.update([0]);
        }
        key.update([include_untracked as u8]);
        key.update(fs::canonicalize(root)?.as_os_str().as_encoded_bytes());
        let project = format!("{:x}", key.finalize());
        let path = dest.data.join("snapshot-index").join(&project);
        let base = dest
            .bases
            .iter()
            .find(|b| b.valid() && b.project == project && b.tree.len() == tree.len())
            .map(|b| b.tree.clone());
        // ls-tree -rt -z lists every subtree and blob, except the root.
        let mut ids = tree.as_bytes().to_vec();
        ids.push(b'\n');
        for item in entries.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            let header = item.split(|&b| b == b'\t').next().unwrap();
            let id = header.rsplit(|&b| b == b' ').next().unwrap();
            ensure!(
                id.len() == tree.len() && id.iter().all(u8::is_ascii_hexdigit),
                "Invalid Git object ID"
            );
            ids.extend_from_slice(id);
            ids.push(b'\n');
        }
        Ok(Self {
            header: SnapshotSync { project, base },
            path,
            ids,
        })
    }

    /// Return only object names from the current tree. Nothing read from a
    /// cache or a peer may be passed to Git as a request for a local object.
    pub fn changes(&mut self, tree: &str) -> Option<Vec<u8>> {
        let base = self.header.base.as_deref()?;
        if base == tree {
            return Some(Vec::new());
        }
        let index = fs::read(&self.path)
            .ok()
            .filter(|bytes| bytes.split(|&b| b == b'\n').next() == Some(base.as_bytes()));
        let Some(index) = index else {
            self.header.base = None;
            return None;
        };
        let mut known = index
            .split_inclusive(|&b| b == b'\n')
            .collect::<HashSet<_>>();
        let mut changed = Vec::new();
        for id in self.ids.split_inclusive(|&b| b == b'\n') {
            if known.insert(id) {
                changed.extend_from_slice(id);
            }
        }
        Some(changed)
    }

    pub fn save(&self) -> Result<()> {
        let dir = self.path.parent().unwrap();
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&self.ids)?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}
