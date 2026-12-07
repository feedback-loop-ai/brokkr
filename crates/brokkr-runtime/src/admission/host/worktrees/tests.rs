use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::json;
use tempfile::tempdir;

use super::{declared_worktree_roots, HostWorktreeRoots};
use crate::admission::host::{config, Problem};

fn v6_with(worktrees: serde_json::Value) -> Vec<u8> {
    json!({
        "schema": "forge.host/v6",
        "providers": {},
        "floors": [{"place": "temp", "floor_bytes": 1}],
        "worktrees": worktrees
    })
    .to_string()
    .into_bytes()
}

#[test]
fn v6_reads_declared_per_realm_worktree_roots_and_optional_omission() {
    let parsed = config(&v6_with(json!({
        "roots": {
            "brokkr": "/var/lib/brokkr/trees/brokkr",
            "other": "/srv/wt/other"
        }
    })))
    .unwrap();
    assert_eq!(
        parsed.worktrees.roots,
        BTreeMap::from([
            (
                "brokkr".into(),
                PathBuf::from("/var/lib/brokkr/trees/brokkr")
            ),
            ("other".into(), PathBuf::from("/srv/wt/other")),
        ])
    );

    let without_block = json!({
        "schema": "forge.host/v6",
        "providers": {},
        "floors": [{"place": "temp", "floor_bytes": 1}]
    })
    .to_string();
    let parsed = config(without_block.as_bytes()).unwrap();
    assert!(parsed.worktrees.roots.is_empty());
}

#[test]
fn older_versions_refuse_worktrees_block_by_version() {
    for schema in [
        "forge.host/v1",
        "forge.host/v2",
        "forge.host/v3",
        "forge.host/v4",
        "forge.host/v5",
    ] {
        let mut obj = json!({
            "schema": schema,
            "providers": {},
            "floors": [{"place": "temp", "floor_bytes": 1}],
            "boxed_builds": {"ceiling": 1},
            "worktrees": {"roots": {"app": "/srv/wt"}}
        });
        if schema == "forge.host/v4" {
            obj["runs"] = json!({"ceiling": 1});
        }
        let err = config(obj.to_string().as_bytes()).unwrap_err();
        assert_eq!(err.contract(), schema);
        assert_eq!(
            err.to_string(),
            format!("{schema} declares no worktrees; only forge.host/v6 does")
        );
    }
}

#[test]
fn v6_refuses_blank_realm_and_relative_root_path() {
    let blank = config(&v6_with(json!({"roots": {"   ": "/srv/wt"}}))).unwrap_err();
    assert_eq!(blank.contract(), "forge.host/v6");
    assert!(matches!(
        blank,
        Problem::Worktrees(super::Problem::BlankRealm)
    ));

    let relative = config(&v6_with(json!({"roots": {"app": "relative/wt"}}))).unwrap_err();
    assert_eq!(relative.contract(), "forge.host/v6");
    assert!(matches!(
        relative,
        Problem::Worktrees(super::Problem::Relative { realm, path })
        if realm == "app" && path == Path::new("relative/wt")
    ));
}

#[test]
fn declared_worktree_roots_preserves_absent_unreadable_and_declared() {
    let dir = tempdir().unwrap();
    let absent = dir.path().join("missing.json");
    assert_eq!(
        declared_worktree_roots(&absent).unwrap(),
        HostWorktreeRoots::Absent
    );
    assert_eq!(
        declared_worktree_roots(dir.path()).unwrap(),
        HostWorktreeRoots::Unreadable(ErrorKind::IsADirectory)
    );
    let file = dir.path().join("host.json");
    std::fs::write(&file, v6_with(json!({"roots": {"brokkr": "/srv/wt"}}))).unwrap();
    assert_eq!(
        declared_worktree_roots(&file).unwrap(),
        HostWorktreeRoots::Declared(BTreeMap::from([(
            "brokkr".into(),
            PathBuf::from("/srv/wt")
        )]))
    );
}

#[test]
fn the_lifecycle_row_names_the_reader_and_a_v6_file_loads() {
    let row = crate::contract_lifecycle::row("contracts/host.v6.schema.json");
    assert_eq!(row.version, "forge.host/v6");
    assert_eq!(row.reader, "load brokkr_runtime::admission::host::read");
    let parsed = config(&v6_with(json!({"roots": {"brokkr": "/srv/wt/brokkr"}}))).unwrap();
    assert_eq!(
        parsed.worktrees.roots.get("brokkr"),
        Some(&PathBuf::from("/srv/wt/brokkr"))
    );
}
