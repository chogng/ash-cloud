#[cfg(unix)]
#[test]
fn homebrew_links_survive_update_and_removal_attempts() {
    use std::{fs, os::unix::fs::symlink, process::Command};

    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    let installed = root.path().join("Cellar/ash-cloud/0.1.0/bin");
    fs::create_dir_all(&installed).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let link = bin.join("ash-cloud");
    let exe = installed.join("ash-cloud");
    fs::copy(env!("CARGO_BIN_EXE_ash-cloud"), &exe).unwrap();
    symlink("../Cellar/ash-cloud/0.1.0/bin/ash-cloud", &link).unwrap();
    for args in [
        &["update", "--version", "0.1.0"][..],
        &["uninstall", "--yes"],
    ] {
        let result = Command::new(&link)
            .args(args)
            .env("ASH_CLOUD_DATA", root.path().join("data"))
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Homebrew manages"));
        assert!(link.is_symlink() && exe.is_file());
    }
}
