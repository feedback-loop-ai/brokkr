use std::ffi::OsString;
use std::path::{Path, PathBuf};

use brokkr_runtime::realms::World;
use brokkr_runtime::worktree::FsKind;
use serde_json::json;
use tempfile::tempdir;

use super::{report_at, report_from};
use crate::doctor::Report;

fn write_v6_host(path: &Path, roots: serde_json::Value) {
    let body = json!({
        "schema": "forge.host/v6",
        "providers": {},
        "floors": [{"place": "temp", "floor_bytes": 1}],
        "worktrees": {"roots": roots}
    });
    std::fs::write(path, body.to_string()).unwrap();
}

#[test]
fn doctor_surfaces_valid_and_refused_declared_roots_by_name() {
    let dir = tempdir().unwrap();
    let valid_root = PathBuf::from("/brokkr-doctor-test-nonexistent/good-trees/brokkr");
    let git_repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let host = dir.path().join("host.json");
    write_v6_host(
        &host,
        json!({
            "good": valid_root,
            "bad-tmp": "/tmp/bad-trees",
            "bad-git": git_repo.join("src")
        }),
    );

    let mut report = Report::empty();
    report_at(&mut report, &host, None, None, None, |_| Ok(FsKind::Other));
    assert!(!report.healthy);
    let rendered = report.render();
    assert!(
        rendered.contains("ok       worktree-root: realm 'good' -> "),
        "{rendered}"
    );
    assert!(
        rendered.contains("MISSING  worktree-root: realm 'bad-tmp': ")
            && rendered.contains("under /tmp"),
        "{rendered}"
    );
    assert!(
        rendered.contains("MISSING  worktree-root: realm 'bad-git': ")
            && rendered.contains("inside Git worktree"),
        "{rendered}"
    );

    let host_tmpfs = dir.path().join("host-tmpfs.json");
    write_v6_host(&host_tmpfs, json!({"mem": valid_root}));
    let mut tmpfs_report = Report::empty();
    report_at(&mut tmpfs_report, &host_tmpfs, None, None, None, |_| {
        Ok(FsKind::Tmpfs)
    });
    assert!(!tmpfs_report.healthy);
    assert!(tmpfs_report.render().contains("on tmpfs"));
}

#[test]
fn doctor_validates_default_roots_for_realms_without_override() {
    let dir = tempdir().unwrap();
    let map_path = dir.path().join("realms.json");
    std::fs::write(
        &map_path,
        json!({
            "schema": "forge.realms/v1",
            "journal": "forge.db",
            "realms": [
                {"name": "alpha", "path": "alpha", "default_branch": "main"},
                {"name": "beta", "path": "beta", "default_branch": "main"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let world = World::load(&map_path).unwrap();

    let xdg_cfg = dir.path().join("cfg");
    std::fs::create_dir_all(xdg_cfg.join("brokkr")).unwrap();
    let override_root = PathBuf::from("/brokkr-doctor-test-nonexistent/custom-alpha");
    write_v6_host(
        &xdg_cfg.join("brokkr/host.json"),
        json!({"alpha": override_root}),
    );

    // Valid XDG_STATE_HOME: both alpha (override) and beta (default) are ok.
    let mut ok_report = Report::empty();
    report_from(
        &mut ok_report,
        Some(&world),
        Some(xdg_cfg.as_os_str().to_os_string()),
        Some(OsString::from("/brokkr-doctor-test-nonexistent/state")),
        None,
        |_| Ok(FsKind::Other),
    );
    assert!(ok_report.healthy, "{}", ok_report.render());
    assert!(ok_report.render().contains("realm 'alpha' ->"));
    assert!(ok_report.render().contains("realm 'beta' (default) ->"));

    // XDG_STATE_HOME under /tmp: beta's default root is refused by name.
    let mut bad_report = Report::empty();
    report_from(
        &mut bad_report,
        Some(&world),
        Some(xdg_cfg.as_os_str().to_os_string()),
        Some(OsString::from("/tmp/volatile-state")),
        None,
        |_| Ok(FsKind::Other),
    );
    assert!(!bad_report.healthy);
    assert!(
        bad_report
            .render()
            .contains("MISSING  worktree-root: realm 'beta' (default): ")
            && bad_report.render().contains("under /tmp"),
        "{}",
        bad_report.render()
    );

    // Absent host file still validates mapped realms' default worktree roots:
    // XDG_STATE_HOME=/tmp emits a worktree-root UnderTmp failure.
    let empty_cfg = tempdir().unwrap();
    let mut absent_tmp_report = Report::empty();
    report_from(
        &mut absent_tmp_report,
        Some(&world),
        Some(empty_cfg.path().as_os_str().to_os_string()),
        Some(OsString::from("/tmp/volatile-state")),
        None,
        |_| Ok(FsKind::Other),
    );
    assert!(!absent_tmp_report.healthy);
    let rendered = absent_tmp_report.render();
    assert!(
        rendered.contains("MISSING  worktree-root: realm 'alpha' (default): ")
            && rendered.contains("MISSING  worktree-root: realm 'beta' (default): ")
            && rendered.contains("under /tmp"),
        "{rendered}"
    );

    // Unplaced host config with a mapped world still validates default roots.
    let mut unplaced_mapped = Report::empty();
    report_from(
        &mut unplaced_mapped,
        Some(&world),
        None,
        Some(OsString::from("/tmp")),
        None,
        |_| Ok(FsKind::Other),
    );
    assert!(!unplaced_mapped.healthy);
    assert!(unplaced_mapped.render().contains("under /tmp"));

    // Unreadable/invalid host file does not duplicate host errors; absent world emits nothing.
    let mut bad_host_report = Report::empty();
    report_at(
        &mut bad_host_report,
        empty_cfg.path(),
        Some(&world),
        Some(OsString::from("/tmp")),
        None,
        |_| Ok(FsKind::Other),
    );
    assert!(bad_host_report.healthy);
    assert!(bad_host_report.render().is_empty());

    let mut unplaced_report = Report::empty();
    report_from(&mut unplaced_report, None, None, None, None, |_| {
        Ok(FsKind::Other)
    });
    assert!(unplaced_report.healthy);
    assert!(unplaced_report.render().is_empty());
}

#[test]
fn doctor_boundary_fails_closed_when_override_db_is_unreadable() {
    let dir = tempdir().unwrap();
    let workspace = dir.path().join("repo");
    std::fs::create_dir_all(&workspace).unwrap();
    let map_path = dir.path().join("realms.json");
    std::fs::write(
        &map_path,
        json!({
            "schema": "forge.realms/v4",
            "journal": "forge.db",
            "realms": [
                {"name": "alpha", "path": "repo", "default_branch": "main", "boundary": "open"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let corrupt_db = dir.path().join("corrupt.db");
    std::fs::write(&corrupt_db, b"not a sqlite database").unwrap();
    let defaults = crate::folder::DoctorDefaults::of(workspace, None);
    let report = crate::doctor::doctor(None, (Some(&corrupt_db), None), &defaults, Some(&map_path));
    assert!(!report.healthy);
    let rendered = report.render();
    assert!(
        rendered.contains("MISSING  database:")
            && rendered.contains("corrupt.db")
            && !rendered.contains("under `open`"),
        "{rendered}"
    );
}
