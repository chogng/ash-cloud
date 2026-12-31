//! Prevent a domain from quietly depending on its siblings or the composition root.
use std::{collections::BTreeSet, process::Command};

#[test]
fn collaboration_domains_only_import_the_shared_cloud_contract() {
    let result = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let metadata: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let mut domains: BTreeSet<_> = ["call", "collab", "channel", "meeting", "media"]
        .into_iter()
        .map(|name| format!("ash-cloud-{name}"))
        .collect();
    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap();
        if !domains.remove(name) && name != "ash-cloud-collaboration-api" {
            continue;
        }
        for dep in package["dependencies"].as_array().unwrap() {
            let dependency = dep["name"].as_str().unwrap();
            if dep["path"].is_string() {
                assert_eq!(
                    dependency, "ash-cloud-collaboration-api",
                    "{name} depends on another implementation"
                );
            }
            if name != "ash-cloud-media" {
                assert!(
                    !dependency.contains("livekit"),
                    "{name} directly uses the media SDK"
                );
            }
        }
    }
    assert!(domains.is_empty(), "Missing {domains:?}");
}
