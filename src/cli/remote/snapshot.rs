//! Only a Git tree and its reachable blobs cross the connection. Keep the
//! temporary index and any new objects outside the user's repository.
mod incremental;
use anyhow::{Context, Result, ensure};
pub use incremental::{Destination, Transfer};
use std::{
    fs::{self, File},
    io::{Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn private_dir() -> Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("ash-test-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir()?)
}

fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit());
    // A helper launched from a Git hook must never check out into the caller's
    // worktree. Always discover the repository from the selected directory.
    for variable in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        cmd.env_remove(variable);
    }
    // Snapshot operations must not trigger the user's index/checkout hooks.
    cmd.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.splitIndex=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.longpaths=true",
    ]);
    cmd
}

fn output(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd.output().context("Could not start Git")?;
    ensure!(result.status.success(), "Git failed ({})", result.status);
    Ok(result.stdout)
}

fn line(cmd: &mut Command) -> Result<String> {
    let value = String::from_utf8(output(cmd)?)?;
    let value = value.trim_end_matches(['\r', '\n']);
    ensure!(
        !value.is_empty() && !value.contains(['\r', '\n']),
        "Expected a single line from Git"
    );
    Ok(value.to_owned())
}

pub fn version() -> Result<String> {
    line(git(Path::new(".")).arg("--version"))
}

pub struct Snapshot {
    pub tree: String,
    pub pack: File,
    pub bytes: u64,
    pub untracked: usize,
    pub transfer: Option<Transfer>,
}

impl Snapshot {
    pub fn prepare(source: &Path, include_untracked: bool, preview: bool) -> Result<Self> {
        Self::prepare_inner(source, include_untracked, preview, false, None)
    }

    /// A conversation grants its checkout only. Git must not discover a
    /// parent repository and silently include files from outside that grant.
    pub fn prepare_project(
        source: &Path,
        include_untracked: bool,
        require_root: bool,
        dest: Option<Destination<'_>>,
    ) -> Result<Self> {
        Self::prepare_inner(source, include_untracked, false, require_root, dest)
    }

    fn prepare_inner(
        source: &Path,
        include_untracked: bool,
        preview: bool,
        require_root: bool,
        dest: Option<Destination<'_>>,
    ) -> Result<Self> {
        let root = PathBuf::from(
            line(git(source).args(["rev-parse", "--show-toplevel"]))
                .context("Choose a Git working directory with --repo")?,
        );
        if require_root {
            ensure!(
                fs::canonicalize(&root)? == fs::canonicalize(source)?,
                "Open the Git repository root in this conversation to run a Cloud test"
            );
        }
        eprintln!("Source: {}", root.display());
        let git_path = |name: &str| {
            line(git(&root).args(["rev-parse", "--path-format=absolute", "--git-path", name]))
        };
        let tmp = private_dir()?;
        let index = tmp.path().join("index");
        let objects = tmp.path().join("objects");
        fs::create_dir_all(objects.join("info"))?;
        fs::write(
            objects.join("info/alternates"),
            format!("{}\n", git_path("objects")?),
        )?;
        let original = PathBuf::from(git_path("index")?);
        if original.try_exists()? {
            fs::copy(original, &index)?;
        }
        let staged = || {
            let mut cmd = git(&root);
            cmd.env("GIT_INDEX_FILE", &index)
                .env("GIT_OBJECT_DIRECTORY", &objects);
            cmd
        };
        ensure!(
            output(staged().args(["ls-files", "-u", "-z"]))?.is_empty(),
            "Resolve merge conflicts before testing"
        );
        let extra = output(staged().args(["ls-files", "--others", "--exclude-standard", "-z"]))?;
        let count = extra.iter().filter(|&&b| b == 0).count();
        if count > 0 {
            if include_untracked {
                eprintln!("Including {count} untracked file(s)");
            } else {
                eprintln!(
                    "Skipping {count} untracked file(s). Stage new files or pass --include-untracked to include them."
                );
            }
            if preview {
                for path in extra.split(|&b| b == 0).filter(|p| !p.is_empty()) {
                    eprintln!("  {:?}", String::from_utf8_lossy(path));
                }
            }
        }
        // Git applies its normal ignore rules, including nested exceptions,
        // to new files. Only the temporary index and object directory change.
        let mode = if include_untracked {
            "--all"
        } else {
            "--update"
        };
        output(staged().args(["add", mode, "--", "."]))?;
        let tree = line(staged().arg("write-tree"))?;
        let files = output(staged().args(["ls-tree", "-rt", "-z", &tree]))?;
        ensure!(
            !files.is_empty(),
            "No files to test. Check which files Git ignores or excludes from this snapshot."
        );
        ensure!(
            !files.split(|&b| b == 0).any(|p| p.starts_with(b"160000 ")),
            "Git submodules and embedded repositories cannot be included in a single snapshot"
        );
        let mut transfer = dest
            .map(|d| Transfer::prepare(d, &root, include_untracked, &tree, &files))
            .transpose()?;
        let changes = transfer.as_mut().and_then(|t| t.changes(&tree));
        let mut pack = tempfile::tempfile()?;
        if changes.as_ref().is_none_or(|ids| !ids.is_empty()) {
            let mut cmd = staged();
            cmd.args(["pack-objects", "--stdout", "--quiet"]);
            if changes.is_none() {
                cmd.arg("--revs");
            }
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(pack.try_clone()?)
                .spawn()?;
            let written = match changes {
                Some(ids) => child.stdin.take().unwrap().write_all(&ids),
                None => writeln!(child.stdin.take().unwrap(), "{tree}"),
            };
            let status = child.wait()?;
            written?;
            ensure!(status.success(), "Git could not pack the snapshot");
        }
        let bytes = pack.metadata()?.len();
        pack.rewind()?;
        eprintln!("Snapshot: {tree} ({bytes} bytes packed)");
        Ok(Self {
            tree,
            pack,
            bytes,
            untracked: count,
            transfer,
        })
    }
}

// Use a new, private repository so checkout applies the target's native Git
// settings and .gitattributes, without touching any existing checkout or refs.
pub fn checkout(root: &Path, tree: &str, pack: File) -> Result<()> {
    let format = match tree.len() {
        40 => "sha1",
        64 => "sha256",
        _ => anyhow::bail!("Invalid snapshot tree"),
    };
    ensure!(
        tree.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid snapshot tree"
    );
    output(git(root).args([
        "init",
        "--quiet",
        "--template=",
        &format!("--object-format={format}"),
    ]))?;
    unpack(root, pack)?;
    materialize(root, tree, Checkout::Fresh)
}

fn unpack(root: &Path, pack: File) -> Result<()> {
    output(
        git(root)
            .args(["index-pack", "--stdin", "--strict"])
            .stdin(pack),
    )
    .context("Invalid or incomplete snapshot pack")?;
    Ok(())
}

// Only retain known build/dependency directories. Other test-created files
// (including ignored files) must not become inputs to a later test.
const CACHE_DIRS: &[&str] = &[
    "node_modules/",
    "target/",
    ".venv/",
    ".gradle/",
    ".next/cache/",
    ".turbo/",
    ".parcel-cache/",
    ".pytest_cache/",
    ".mypy_cache/",
];

fn dependency(path: &[u8]) -> bool {
    let name = path.rsplit(|&b| b == b'/').next().unwrap();
    matches!(
        name,
        b"package.json"
            | b"package-lock.json"
            | b"npm-shrinkwrap.json"
            | b"pnpm-lock.yaml"
            | b"pnpm-workspace.yaml"
            | b"yarn.lock"
            | b"bun.lock"
            | b"bun.lockb"
            | b".npmrc"
            | b".yarnrc.yml"
            | b"Cargo.lock"
            | b"Cargo.toml"
            | b"rust-toolchain"
            | b"rust-toolchain.toml"
            | b"pyproject.toml"
            | b"poetry.lock"
            | b"uv.lock"
            | b"Pipfile"
            | b"Pipfile.lock"
            | b"setup.py"
            | b"setup.cfg"
            | b"go.mod"
            | b"go.sum"
            | b"gradle.lockfile"
            | b"gradle.properties"
            | b"libs.versions.toml"
            | b"pom.xml"
    ) || (name.starts_with(b"requirements") && name.ends_with(b".txt"))
        || name.ends_with(b".gradle")
        || name.ends_with(b".gradle.kts")
}

pub fn update(
    root: &Path,
    old: &str,
    tree: &str,
    pack: Option<File>,
    compact: bool,
) -> Result<bool> {
    // A test may have removed or replaced its .git. Never let a destructive
    // Git command discover a repository outside the private checkout.
    ensure!(
        fs::symlink_metadata(root)?.is_dir()
            && fs::symlink_metadata(root.join(".git"))?.is_dir()
            && fs::canonicalize(line(git(root).args(["rev-parse", "--show-toplevel"]))?)?
                == fs::canonicalize(root)?,
        "Test checkout was replaced"
    );
    if let Some(file) = pack {
        unpack(root, file)?;
    }
    let reuse = old == tree
        || !output(git(root).args([
            "diff-tree",
            "--no-renames",
            "--name-only",
            "-r",
            "-z",
            old,
            tree,
            "--",
        ]))?
        .split(|&b| b == 0)
        .any(dependency);
    materialize(
        root,
        tree,
        if reuse {
            Checkout::ReuseCaches
        } else {
            Checkout::Clean
        },
    )?;
    // Synthetic commits have no parents. Periodically discard unreachable
    // packs so long-lived grants do not retain a copy of every past build.
    if compact {
        output(git(root).args([
            "-c",
            "gc.reflogExpire=now",
            "-c",
            "gc.reflogExpireUnreachable=now",
            "gc",
            "--quiet",
            "--prune=now",
        ]))?;
    }
    Ok(reuse)
}

#[derive(PartialEq)]
enum Checkout {
    Fresh,
    Clean,
    ReuseCaches,
}

fn materialize(root: &Path, tree: &str, mode: Checkout) -> Result<()> {
    // A synthetic root commit gives build scripts a usable HEAD without
    // transmitting the source repository's history, remotes or credentials.
    let head = line(git(root).args([
        "-c",
        "user.name=Ash Cloud",
        "-c",
        "user.email=ash-cloud@localhost",
        "commit-tree",
        tree,
        "-m",
        "Ash Cloud test snapshot",
    ]))?;
    if mode != Checkout::Fresh {
        output(git(root).args([
            "checkout",
            "--quiet",
            "--force",
            "--detach",
            "--no-recurse-submodules",
            &head,
        ]))?;
        let mut clean = git(root);
        clean.args(["clean", "-ffdx", "-q"]);
        if mode == Checkout::ReuseCaches {
            for pattern in CACHE_DIRS {
                clean.args(["-e", pattern]);
            }
        }
        output(&mut clean)?;
    } else {
        output(git(root).args(["checkout", "--quiet", "--detach", &head]))?;
    }
    // Git can warn and still return success for names that collide on a
    // case-insensitive target. Do not test an incomplete checkout.
    let mut status = git(root);
    status.args(["status", "--porcelain", "-z"]);
    if mode == Checkout::ReuseCaches {
        status.arg("--untracked-files=no");
    }
    ensure!(
        output(&mut status)?.is_empty(),
        "Remote checkout differs from the snapshot. Check file names and Git filters."
    );
    Ok(())
}
