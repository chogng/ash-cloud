use super::*;
use std::{fs, path::Path};

fn git(path: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .current_dir(path)
        .args(["-c", "user.name=test", "-c", "user.email=test@localhost"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    output.stdout
}

fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "--template="]);
    fs::write(root.join(".gitignore"), ".env\n").unwrap();
    fs::write(root.join("file"), "old").unwrap();
    fs::write(root.join("deleted"), "remove").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "--no-gpg-sign", "-qm", "private history"]);
    fs::write(root.join("file"), "staged").unwrap();
    fs::write(root.join("new file"), "new").unwrap();
    git(root, &["add", "."]);
    fs::write(root.join("file"), "unstaged").unwrap();
    fs::remove_file(root.join("deleted")).unwrap();
    fs::write(root.join("extra"), "untracked").unwrap();
    fs::write(root.join(".env"), "ignored").unwrap();
    dir
}

#[test]
fn conversation_snapshot_includes_new_files_with_git_ignore_rules_and_keeps_the_index() {
    let dir = repository();
    let root = dir.path();
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    let error = Snapshot::prepare_project(&nested, true, true, None)
        .err()
        .unwrap();
    assert!(error.to_string().contains("repository root"));
    fs::write(nested.join(".gitignore"), "*.tmp\n!test case.tmp\n").unwrap();
    fs::write(nested.join("test case.tmp"), "fixture").unwrap();
    fs::write(nested.join("ignored.tmp"), "ignored").unwrap();
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/exclude"), "local-only\n").unwrap();
    fs::write(root.join("local-only"), "excluded").unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    let snapshot = Snapshot::prepare_project(root, true, true, None).unwrap();
    assert_eq!(snapshot.untracked, 3);
    let target = tempfile::tempdir().unwrap();
    let path = target.path();
    snapshot::checkout(path, &snapshot.tree, snapshot.pack).unwrap();
    assert_eq!(fs::read(path.join("extra")).unwrap(), b"untracked");
    assert_eq!(
        fs::read(path.join("nested/test case.tmp")).unwrap(),
        b"fixture"
    );
    for ignored in [".env", "nested/ignored.tmp", "local-only"] {
        assert!(!path.join(ignored).exists());
    }
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
}

#[test]
fn conversation_snapshot_supports_a_new_repository_without_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "--template="]);
    fs::write(root.join("first-test.rs"), "new test").unwrap();
    let snapshot = Snapshot::prepare_project(root, true, true, None).unwrap();
    assert_eq!(snapshot.untracked, 1);
    assert!(!root.join(".git/index").exists());
    let target = tempfile::tempdir().unwrap();
    snapshot::checkout(target.path(), &snapshot.tree, snapshot.pack).unwrap();
    assert_eq!(
        fs::read(target.path().join("first-test.rs")).unwrap(),
        b"new test"
    );
}

#[test]
fn snapshots_include_working_changes_without_mutating_the_source_or_sending_history() {
    let dir = repository();
    let root = dir.path();
    let index = fs::read(root.join(".git/index")).unwrap();
    let objects = git(root, &["count-objects", "-v"]);
    let original = git(root, &["rev-parse", "HEAD"]);
    for include in [false, true] {
        let snapshot = Snapshot::prepare(root, include, true).unwrap();
        let target = tempfile::tempdir().unwrap();
        let path = target.path();
        snapshot::checkout(path, &snapshot.tree, snapshot.pack).unwrap();
        assert_eq!(fs::read(path.join("file")).unwrap(), b"unstaged");
        assert_eq!(fs::read(path.join("new file")).unwrap(), b"new");
        assert!(!path.join("deleted").exists());
        assert_eq!(path.join("extra").exists(), include);
        assert!(!path.join(".env").exists());
        assert_eq!(git(path, &["status", "--porcelain"]), b"");
        assert_eq!(git(path, &["rev-list", "--count", "HEAD"]), b"1\n");
        assert_eq!(git(path, &["remote"]), b"");
        let old_commit = String::from_utf8_lossy(&original);
        assert!(
            !Command::new("git")
                .current_dir(path)
                .args(["cat-file", "-e", old_commit.trim()])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(git(root, &["count-objects", "-v"]), objects);
}

fn run(snapshot: Snapshot, args: &[&str]) -> (i32, Vec<u8>) {
    let (input, upload) = io::pipe().unwrap();
    let (download, output) = io::pipe().unwrap();
    let server = std::thread::spawn(move || receive(input, output));
    let mut stdout = Vec::new();
    let args = args.iter().map(|s| s.to_string()).collect();
    let result = exchange(
        download,
        upload,
        Some(std::env::consts::OS),
        Some((snapshot, args)),
        &mut stdout,
    );
    server.join().unwrap().unwrap();
    (result.unwrap(), stdout)
}

#[test]
fn protocol_transfers_binary_stdout_literal_arguments_and_nonzero_exit() {
    let dir = repository();
    let root = dir.path();
    let file = "with spaces & dollar$";
    let bytes = (0..=255u8).cycle().take(200_000).collect::<Vec<_>>();
    fs::write(root.join(file), &bytes).unwrap();
    let snapshot = Snapshot::prepare(root, true, false).unwrap();
    assert_eq!(
        run(snapshot, &["git", "show", &format!("HEAD:{file}")]),
        (0, bytes)
    );
    let snapshot = Snapshot::prepare(root, false, false).unwrap();
    assert_eq!(
        run(
            snapshot,
            &["git", "diff", "--quiet", "--no-index", "file", "new file"]
        ),
        (1, vec![])
    );
}

#[test]
fn refuses_wrong_os_before_writing_any_request_or_source() {
    let hello = Hello {
        protocol: wire::PROTOCOL.into(),
        version: "1".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        git: "git".into(),
    };
    let mut input = Vec::new();
    wire::write_json(&mut input, &hello).unwrap();
    let mut sent = Vec::new();
    let snapshot = Snapshot {
        tree: "0".repeat(40),
        pack: tempfile::tempfile().unwrap(),
        bytes: 0,
        untracked: 0,
        transfer: None,
    };
    let err = exchange(
        &input[..],
        &mut sent,
        Some("windows"),
        Some((snapshot, vec!["git".into()])),
        io::sink(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("Expected windows"));
    assert!(sent.is_empty());
}

#[test]
fn truncated_upload_and_output_cannot_report_success() {
    let request = Request {
        tree: "0".repeat(40),
        bytes: 100,
        command: vec!["git".into(), "version".into()],
    };
    let mut input = Vec::new();
    wire::write_json(&mut input, &request).unwrap();
    input.extend_from_slice(b"short");
    let err = receive(&input[..], io::sink()).unwrap_err();
    assert!(err.to_string().contains("Incomplete upload"));
    let mut output = Vec::new();
    wire::stream(&b"test passed"[..], &mut output).unwrap();
    wire::finish(&mut output, 0).unwrap();
    for length in 0..output.len() {
        assert!(wire::read_result(&mut &output[..length], &mut io::sink()).is_err());
    }
    assert!(wire::read_result(&mut &[255u8; 4][..], &mut io::sink()).is_err());
}

#[test]
fn accepts_ssh_destinations_but_not_options_or_shell_commands() {
    for name in ["win", "developer@192.168.1.12", "my-box.test"] {
        validate_host(name).unwrap();
    }
    for name in [
        "",
        "-V",
        "x@-oProxyCommand=...",
        "a@b@c",
        "win echo",
        "win;ls",
        "win\nfoo",
    ] {
        assert!(validate_host(name).is_err());
    }
}

#[test]
fn device_delta_renames_blobs_and_drops_removed_inputs_without_changing_source() {
    use ash_cloud_protocol::execution::Base;
    let source = repository();
    let root = source.path();
    let index = fs::read(root.join(".git/index")).unwrap();
    let data = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let remote = target.path();
    let snapshot = |bases: &[Base], include| {
        Snapshot::prepare_project(
            root,
            include,
            true,
            Some(snapshot::Destination {
                data: data.path(),
                controller: "a",
                target: "b",
                bases,
            }),
        )
        .unwrap()
    };
    let bytes: Vec<_> = (0..1024)
        .flat_map(|_| uuid::Uuid::new_v4().into_bytes())
        .collect();
    fs::write(root.join("blob"), &bytes).unwrap();
    let full = snapshot(&[], true);
    let receipt = full.transfer.unwrap();
    assert!(receipt.header.base.is_none());
    assert!(full.bytes > 16000);
    let base = [Base {
        project: receipt.header.project.clone(),
        tree: full.tree.clone(),
    }];
    snapshot::checkout(remote, &full.tree, full.pack).unwrap();
    receipt.save().unwrap();
    let same = snapshot(&base, true);
    assert_eq!(same.bytes, 0);
    assert_eq!(same.tree, full.tree);
    assert_ne!(
        snapshot(&base, false).transfer.unwrap().header.project,
        base[0].project
    );

    fs::create_dir(root.join("nested")).unwrap();
    fs::rename(root.join("blob"), root.join("nested/renamed file")).unwrap();
    fs::remove_file(root.join("extra")).unwrap();
    fs::write(root.join("file"), "new contents").unwrap();
    let delta = snapshot(&base, true);
    assert!(delta.bytes > 0 && delta.bytes < 1024);
    assert_eq!(
        delta.transfer.unwrap().header.base.as_ref(),
        Some(&full.tree)
    );
    fs::create_dir_all(remote.join("nested/node_modules/test")).unwrap();
    fs::write(remote.join("nested/node_modules/test/index.js"), "cached").unwrap();
    fs::write(remote.join(".env"), "ignored test output").unwrap();
    fs::write(remote.join("file"), "dirty").unwrap();
    git(remote, &["add", "file"]);
    assert!(snapshot::update(remote, &full.tree, &delta.tree, Some(delta.pack), true).unwrap());
    assert_eq!(fs::read(remote.join("nested/renamed file")).unwrap(), bytes);
    assert_eq!(
        fs::read(remote.join("nested/node_modules/test/index.js")).unwrap(),
        b"cached"
    );
    assert_eq!(fs::read(remote.join("file")).unwrap(), b"new contents");
    for removed in ["extra", "blob", ".env"] {
        assert!(!remote.join(removed).exists());
    }
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(git(remote, &["rev-list", "--count", "HEAD"]), b"1\n");
}

#[test]
fn device_missing_or_stale_sender_index_uses_complete_pack() {
    use ash_cloud_protocol::execution::Base;
    let source = repository();
    let data = tempfile::tempdir().unwrap();
    let build = |bases: &[Base], target| {
        Snapshot::prepare_project(
            source.path(),
            true,
            true,
            Some(snapshot::Destination {
                data: data.path(),
                controller: "controller",
                target,
                bases,
            }),
        )
        .unwrap()
    };
    let initial = build(&[], "win");
    let transfer = initial.transfer.unwrap();
    let base = [Base {
        project: transfer.header.project.clone(),
        tree: initial.tree,
    }];
    assert_ne!(
        build(&base, "other").transfer.unwrap().header.project,
        base[0].project
    );
    fs::write(source.path().join("extra"), "unsaved in Git").unwrap();
    // The source lost the acknowledgement and did not save its index.
    let full = build(&base, "win");
    let transfer = full.transfer.unwrap();
    assert!(transfer.header.base.is_none());
    let target = tempfile::tempdir().unwrap();
    snapshot::checkout(target.path(), &full.tree, full.pack).unwrap();
    assert_eq!(
        fs::read(target.path().join("extra")).unwrap(),
        b"unsaved in Git"
    );
    transfer.save().unwrap();
    // The sender now has a newer index than the target.
    assert!(build(&base, "win").transfer.unwrap().header.base.is_none());
    assert!(build(&[], "win").bytes > 0);
}
