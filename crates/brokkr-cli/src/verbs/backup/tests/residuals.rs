//! Regression tests for #431 security, correctness, and exact-coverage
//! residuals across Git anchor pinning, retention validation, snapshot
//! consistency, Git bundle ref checks, legacy TOCTOU re-check, destination
//! aliasing, and non-UTF-8 `--git-common-dir` handling.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::super::bundle::{
    cited_artifact_digests, detect_backup_layout, parse_journal_inventory, read_bundle_manifest,
    recheck_legacy_layout, verify_file_entry_streaming, BackupLayout, BundleBoundary, BundleError,
    BundleHead, BundleManifest, FileEntry, GitBundleEntry, GitRefEntry, ReferenceKind,
    UnavailableReason, BUNDLE_MANIFEST_FILE, DEFAULT_MAX_ARTIFACT_BYTES, INVENTORY_FILE,
    MANIFEST_MAX_BYTES, SNAPSHOT_FILE,
};
use super::super::collect::{
    parse_forge_ref_line, publish_bundle_signed, take_bundle, take_bundle_with, BundleOptions,
};
use super::super::drill::{
    check_restored_projections, run_restore_drill, run_restore_drill_with,
    verify_restored_artifacts, verify_restored_git, verify_restored_manifest, verify_runs,
};
use super::super::git::{
    detect_bundle_object_format, git_cmd, parse_git_object_format, pin_anchor_from_log,
    pin_boundary_anchor, resolve_git_common_objects_dir, trim_trailing_line_endings,
    GitObjectFormat, PinnedAnchor,
};
use super::super::restore::{
    check_distinct_destinations_with, import_bundle_refs_with, parent_of,
    probe_normalization_insensitive, probe_resolved_parent, publish_and_sync_journal,
    publish_restored_journal, resolve_destination_path, restore_bundle, restore_bundle_with,
    unbundle_and_check_refs, verify_snapshot_consistency, BundleRestoreOptions,
};
use super::super::retention::{prune_backups, remove_backup_dir, RetentionPolicy, SkippedReason};
use super::super::{backup, restore, restore_with, BackupArgs, RestoreArgs};
use super::bundle_tests::{
    advance_run_and_anchor, build_full_bundle, copy_tree, empty_backups_root,
    init_repo_with_commit, plant_cited_run, restore_expect_err, take_bundle_at,
    take_interrupted_bundle,
};
use brokkr_core::{canonical::sha256_bytes, envelope::EventType};
use brokkr_store::{backup::BackupError, Store};

fn write_custom_anchor_ref(repo: &Path, run_id: &str, message: &str) {
    let tree = git_cmd(repo, &["mktree"], Some("")).unwrap();
    let sha = git_cmd(repo, &["commit-tree", tree.trim()], Some(message)).unwrap();
    let refname = format!("refs/forge/{run_id}");
    git_cmd(repo, &["update-ref", &refname, sha.trim()], None).unwrap();
}

fn take_repo_bundle_err(store: &Store, to: &Path, repo: &Path) -> BundleError {
    take_bundle(
        store,
        BundleOptions {
            to,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: Some(repo),
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap_err()
}

#[test]
fn anchor_states_lagging_and_missing_ref_are_recorded_honestly() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, head) = init_repo_with_commit(dir.path());

    // Exercise existing keep-refs (matching + unrelated), nested ref, and unrelated anchor.
    git_cmd(
        &repo,
        &[
            "update-ref",
            &format!("refs/forge/keep/missing-run/{head}"),
            &head,
        ],
        None,
    )
    .unwrap();
    git_cmd(
        &repo,
        &[
            "update-ref",
            &format!("refs/forge/keep/other/{head}"),
            &head,
        ],
        None,
    )
    .unwrap();
    git_cmd(
        &repo,
        &["update-ref", "refs/forge/nested/extra", &head],
        None,
    )
    .unwrap();
    git_cmd(
        &repo,
        &["update-ref", "refs/forge/unlisted-run", &head],
        None,
    )
    .unwrap();
    git_cmd(&repo, &["update-ref", "refs/forge/keep/bare", &head], None).unwrap();
    let empty_store = Store::open(&dir.path().join("zero-git.db")).unwrap();
    let empty_git_bundle = take_bundle_at(
        &empty_store,
        &dir.path().join("b-zero-git"),
        "2026-12-01T10:00:00Z",
        None,
        Some(&repo),
    );
    assert!(empty_git_bundle.git.is_none());
    let db_missing = dir.path().join("missing.db");
    plant_cited_run(&db_missing, "missing-run", &[], &[&head]);
    let store_missing = Store::open_read_only(&db_missing).unwrap();
    let m_missing = take_bundle_at(
        &store_missing,
        &dir.path().join("b-missing"),
        "2026-12-01T10:00:00Z",
        None,
        Some(&repo),
    );
    assert!(m_missing.unavailable_references.iter().any(|u| {
        u.kind == ReferenceKind::GitObject
            && u.run_id == "missing-run"
            && u.reference == "refs/forge/missing-run"
            && u.reason == UnavailableReason::MissingInRepository
    }));

    let db_lag = dir.path().join("lag.db");
    plant_cited_run(&db_lag, "lag-run", &[], &[&head]);
    {
        let store_k = Store::open_read_only(&db_lag).unwrap();
        brokkr_runtime::anchor(&store_k, &repo, "lag-run").unwrap();
    }
    {
        let mut live = Store::open(&db_lag).unwrap();
        live.append_next(
            "lag-run",
            EventType::EffectRequested,
            json!({"effect_id": "e-lag", "seat": "coder", "phase": "work"}),
            None,
            None,
        )
        .unwrap();
    }
    let store_lag = Store::open_read_only(&db_lag).unwrap();
    let m_lag = take_bundle_at(
        &store_lag,
        &dir.path().join("b-lag"),
        "2026-12-01T10:00:00Z",
        None,
        Some(&repo),
    );
    assert!(m_lag.unavailable_references.iter().any(|u| {
        u.kind == ReferenceKind::GitObject
            && u.run_id == "lag-run"
            && u.reference == "refs/forge/lag-run"
            && u.reason == UnavailableReason::BehindSnapshotBoundary
    }));
    assert!(!m_lag
        .git
        .as_ref()
        .is_some_and(|g| g.refs.iter().any(|r| r.name == "refs/forge/lag-run")));
}

#[test]
fn anchor_states_contradicting_unknown_and_malformed_refuse_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, head) = init_repo_with_commit(dir.path());
    let db = dir.path().join("run.db");
    plant_cited_run(&db, "lag-run", &[], &[&head]);
    let store = Store::open_read_only(&db).unwrap();
    let (seq, head_hash) = store.head_hash("lag-run").unwrap();

    for (label, msg) in [
        (
            "same-seq",
            json!({"anchor": "forge.journal-anchor/v3", "run_id": "lag-run", "seq": seq, "journal_head_hash": "0".repeat(64)}).to_string(),
        ),
        (
            "prefix",
            json!({"anchor": "forge.journal-anchor/v3", "run_id": "lag-run", "seq": seq - 1, "journal_head_hash": "f".repeat(64)}).to_string(),
        ),
        (
            "unknown-ver",
            json!({"anchor": "forge.journal-anchor/v99", "run_id": "lag-run", "seq": seq, "journal_head_hash": head_hash}).to_string(),
        ),
        (
            "wrong-run",
            json!({"anchor": "forge.journal-anchor/v3", "run_id": "other-run", "seq": seq, "journal_head_hash": head_hash}).to_string(),
        ),
        ("malformed", "not-json".to_owned()),
    ] {
        write_custom_anchor_ref(&repo, "lag-run", &msg);
        let err = take_repo_bundle_err(&store, &dir.path().join(format!("b-{label}")), &repo);
        assert!(
            matches!(err, BundleError::AnchorVerificationFailed { ref run_id, .. } if run_id == "lag-run"),
            "{label}: {err:?}"
        );
    }

    let fake_head = BundleHead {
        run_id: "lag-run".into(),
        seq,
        chain_head: head_hash,
    };
    let log_err = pin_anchor_from_log("bad-record-without-sep\x1e", &fake_head, &BTreeMap::new())
        .unwrap_err();
    assert!(matches!(
        log_err,
        BundleError::AnchorVerificationFailed { .. }
    ));
    let missing_tip_err =
        pin_boundary_anchor(&repo, &"0".repeat(40), &fake_head, &BTreeMap::new()).unwrap_err();
    assert!(matches!(missing_tip_err, BundleError::Git { .. }));
}

#[test]
fn retention_rejects_stripped_artifacts_bundle_and_v2_missing_orders_schema() {
    let dir = tempfile::tempdir().unwrap();
    let (good, _, _) = build_full_bundle(dir.path());
    let root_a = dir.path().join("prune-bundles");
    fs::create_dir_all(&root_a).unwrap();
    let older = root_a.join("01-older-valid");
    copy_tree(&good, &older);

    let newer_stripped = root_a.join("02-newer-stripped");
    copy_tree(&good, &newer_stripped);
    let mut bm: BundleManifest =
        serde_json::from_slice(&fs::read(newer_stripped.join(BUNDLE_MANIFEST_FILE)).unwrap())
            .unwrap();
    bm.boundary.taken_at = "2026-12-04T10:00:00Z".into();
    bm.artifacts.clear();
    bm.unavailable_references.clear();
    let mut inv_v: serde_json::Value =
        serde_json::from_slice(&fs::read(newer_stripped.join(INVENTORY_FILE)).unwrap()).unwrap();
    inv_v["boundary"]["taken_at"] = json!("2026-12-04T10:00:00Z");
    let new_inv = serde_json::to_vec_pretty(&inv_v).unwrap();
    fs::write(newer_stripped.join(INVENTORY_FILE), &new_inv).unwrap();
    bm.journal_inventory.bytes = new_inv.len() as u64;
    bm.journal_inventory.sha256 = sha256_bytes(&new_inv);
    fs::write(
        newer_stripped.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&bm).unwrap(),
    )
    .unwrap();

    let policy = RetentionPolicy {
        keep_last: Some(1),
        max_age_days: None,
        max_total_bytes: None,
    };
    let report_a = prune_backups(&root_a, policy, "2026-12-05T10:00:00Z", false).unwrap();
    assert_eq!(report_a.kept.len(), 1);
    assert_eq!(report_a.kept[0].name, "01-older-valid");
    assert!(older.exists());
    assert!(report_a
        .skipped
        .iter()
        .any(|s| { s.name == "02-newer-stripped" && s.reason == SkippedReason::IncompleteBackup }));

    let (store, root_b) = empty_backups_root(&dir.path().join("legacy-case"));
    let older_j = root_b.join("01-older-v2");
    let newer_bad_v2 = root_b.join("02-newer-missing-orders");
    for (dest, ts) in [
        (&older_j, "2026-12-01T10:00:00Z"),
        (&newer_bad_v2, "2026-12-04T10:00:00Z"),
    ] {
        brokkr_store::backup::backup(
            &store,
            brokkr_store::backup::BackupOptions {
                to: dest,
                now: ts,
                projection: brokkr_view::VIEW_VERSION,
            },
        )
        .unwrap();
    }
    let mut raw_inv: serde_json::Value =
        serde_json::from_slice(&fs::read(newer_bad_v2.join(INVENTORY_FILE)).unwrap()).unwrap();
    raw_inv["schemas"].as_object_mut().unwrap().remove("orders");
    fs::write(
        newer_bad_v2.join(INVENTORY_FILE),
        serde_json::to_vec_pretty(&raw_inv).unwrap(),
    )
    .unwrap();

    let report_b = prune_backups(&root_b, policy, "2026-12-05T10:00:00Z", false).unwrap();
    assert_eq!(report_b.kept.len(), 1);
    assert_eq!(report_b.kept[0].name, "01-older-v2");
    assert!(older_j.exists());
    assert!(report_b.skipped.iter().any(|s| {
        s.name == "02-newer-missing-orders" && s.reason == SkippedReason::IncompleteBackup
    }));
}

#[test]
fn restore_and_consistency_check_never_swallow_sqlite_errors_or_locks() {
    let dir = tempfile::tempdir().unwrap();
    let (good, _, digest) = build_full_bundle(dir.path());
    let manifest: BundleManifest =
        serde_json::from_slice(&fs::read(good.join(BUNDLE_MANIFEST_FILE)).unwrap()).unwrap();
    let parsed_alpha: serde_json::Value =
        serde_json::from_slice(&fs::read(good.join("manifests/alpha.manifest.json")).unwrap())
            .unwrap();
    let parsed = BTreeMap::from([("alpha".to_owned(), parsed_alpha)]);

    let garbage = dir.path().join("not-sqlite.db");
    fs::write(&garbage, b"not a sqlite file").unwrap();
    assert!(matches!(
        verify_snapshot_consistency(&garbage, &manifest, &parsed).unwrap_err(),
        BundleError::Store(_)
    ));

    let empty_db = dir.path().join("empty.db");
    let _ = Store::open(&empty_db).unwrap();
    assert!(matches!(
        verify_snapshot_consistency(&empty_db, &manifest, &parsed).unwrap_err(),
        BundleError::Store(_)
    ));

    let corrupt_events = dir.path().join("corrupt-events.db");
    fs::copy(good.join(SNAPSHOT_FILE), &corrupt_events).unwrap();
    {
        let conn = rusqlite::Connection::open(&corrupt_events).unwrap();
        conn.execute("DROP TABLE events", []).unwrap();
    }
    assert!(matches!(
        verify_snapshot_consistency(&corrupt_events, &manifest, &parsed).unwrap_err(),
        BundleError::Store(_)
    ));

    let locked_stripped = dir.path().join("locked-stripped");
    copy_tree(&good, &locked_stripped);
    let mut stripped = manifest;
    stripped.artifacts.clear();
    stripped.unavailable_references.clear();
    fs::write(
        locked_stripped.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&stripped).unwrap(),
    )
    .unwrap();
    let lock_conn = rusqlite::Connection::open(locked_stripped.join(SNAPSHOT_FILE)).unwrap();
    lock_conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();
    let locked_target = dir.path().join("locked-restored.db");
    let err = restore_expect_err(&locked_stripped, &locked_target);
    assert!(
        matches!(
            err,
            BundleError::UndeclaredCitedArtifact { ref run_id, ref sha256 }
                if run_id == "alpha" && sha256 == &digest
        ),
        "expected UndeclaredCitedArtifact even under source DB lock, got {err:?}"
    );
    assert!(!locked_target.exists());
    drop(lock_conn);
}

#[test]
fn restore_refuses_unlisted_git_refs_and_mismatched_ref_lists() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, head) = init_repo_with_commit(dir.path());
    let db_n = dir.path().join("n.db");
    plant_cited_run(&db_n, "alpha", &[], &[&head]);
    let store_n = Store::open_read_only(&db_n).unwrap();
    brokkr_runtime::anchor(&store_n, &repo, "alpha").unwrap();

    let db_n1 = dir.path().join("n1.db");
    advance_run_and_anchor(&db_n, &db_n1, &repo, "alpha");

    let out_n = dir.path().join("b-n");
    let manifest_n = take_bundle_at(&store_n, &out_n, "2026-12-01T10:00:00Z", None, Some(&repo));
    let store_n1 = Store::open_read_only(&db_n1).unwrap();
    let out_n1 = dir.path().join("b-n1");
    let manifest_n1 = take_bundle_at(
        &store_n1,
        &out_n1,
        "2026-12-01T10:00:00Z",
        None,
        Some(&repo),
    );

    let smuggled = dir.path().join("smuggled-n1");
    copy_tree(&out_n, &smuggled);
    fs::copy(
        out_n1.join("git/objects.bundle"),
        smuggled.join("git/objects.bundle"),
    )
    .unwrap();
    let mut sm = manifest_n.clone();
    let mut git = manifest_n1.git.clone().unwrap();
    git.refs.retain(|r| r.name != "refs/forge/alpha");
    sm.git = Some(git);
    fs::write(
        smuggled.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&sm).unwrap(),
    )
    .unwrap();

    let repo_out = dir.path().join("smuggled-repo.git");
    let db_out = dir.path().join("smuggled.db");
    let err = restore_bundle(BundleRestoreOptions {
        from: &smuggled,
        to: &db_out,
        manifests_to: None,
        artifacts_to: None,
        repo_to: Some(&repo_out),
        verify_key: None,
    })
    .unwrap_err();
    assert!(
        matches!(err, BundleError::UnlistedGitRef { ref name, .. } if name == "refs/forge/alpha"),
        "expected UnlistedGitRef, got {err:?}"
    );
    assert!(!db_out.exists() && !repo_out.exists());

    let mismatched = dir.path().join("mismatched-ref");
    copy_tree(&out_n, &mismatched);
    let mut mm = manifest_n;
    mm.git.as_mut().unwrap().refs[0].oid = "0".repeat(40);
    fs::write(
        mismatched.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&mm).unwrap(),
    )
    .unwrap();
    let err = restore_expect_err(&mismatched, &dir.path().join("mm.db"));
    assert!(matches!(err, BundleError::GitRefMismatch { .. }), "{err:?}");

    // Non-refs/forge/ ref listed in bundle.json -> refused by unbundle_and_check_refs.
    let non_forge = dir.path().join("non-forge-ref");
    copy_tree(&out_n, &non_forge);
    let mut nf: BundleManifest =
        serde_json::from_slice(&fs::read(non_forge.join(BUNDLE_MANIFEST_FILE)).unwrap()).unwrap();
    nf.git.as_mut().unwrap().refs[0].name = "refs/heads/main".into();
    fs::write(
        non_forge.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&nf).unwrap(),
    )
    .unwrap();
    let err = restore_expect_err(&non_forge, &dir.path().join("nf.db"));
    assert!(matches!(err, BundleError::GitRefMismatch { .. }), "{err:?}");

    assert_ghost_anchor_refused(dir.path(), &repo, &out_n);
}

fn assert_ghost_anchor_refused(root: &Path, repo: &Path, out_n: &Path) {
    let ghost_repo_dir = root.join("ghost-stage");
    fs::create_dir_all(&ghost_repo_dir).unwrap();
    git_cmd(&ghost_repo_dir, &["init", "--bare", "--quiet"], None).unwrap();
    let ghost_oid = git_cmd(repo, &["rev-parse", "refs/forge/alpha"], None)
        .unwrap()
        .trim()
        .to_owned();
    // Fixture setup only: the shipped git invocation denies the file
    // transport (`protocol.allow=never`), so this test builds its ghost
    // repository with a bare git process.
    let fetched = std::process::Command::new("git")
        .current_dir(&ghost_repo_dir)
        .args([
            "fetch",
            "--quiet",
            repo.to_str().unwrap(),
            "refs/forge/alpha:refs/forge/ghost",
        ])
        .output()
        .unwrap();
    assert!(fetched.status.success(), "{:?}", fetched.stderr);
    let ghost_bundle_dir = root.join("ghost-bundle");
    copy_tree(out_n, &ghost_bundle_dir);
    let gb_path = ghost_bundle_dir.join("git/objects.bundle");
    git_cmd(
        &ghost_repo_dir,
        &[
            "bundle",
            "create",
            "--quiet",
            gb_path.to_str().unwrap(),
            "--all",
        ],
        None,
    )
    .unwrap();
    let gb_bytes = fs::read(&gb_path).unwrap();
    let mut gm: BundleManifest =
        serde_json::from_slice(&fs::read(ghost_bundle_dir.join(BUNDLE_MANIFEST_FILE)).unwrap())
            .unwrap();
    gm.git = Some(super::super::bundle::GitBundleEntry {
        path: "git/objects.bundle".into(),
        bytes: gb_bytes.len() as u64,
        sha256: sha256_bytes(&gb_bytes),
        refs: vec![super::super::bundle::GitRefEntry {
            name: "refs/forge/ghost".into(),
            oid: ghost_oid,
        }],
    });
    fs::write(
        ghost_bundle_dir.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&gm).unwrap(),
    )
    .unwrap();
    let err = restore_expect_err(&ghost_bundle_dir, &root.join("ghost.db"));
    assert!(
        matches!(err, BundleError::AnchorVerificationFailed { ref run_id, .. } if run_id == "ghost"),
        "{err:?}"
    );
}

#[test]
fn zero_run_interrupted_bundle_and_legacy_recheck_refuse_partial_entries() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("empty-runs.db");
    let store = Store::open(&db).unwrap();
    let interrupted = dir.path().join("zero-run-interrupted");
    take_interrupted_bundle(&store, &interrupted);
    assert!(interrupted.join("manifests").is_dir());

    let r_err = restore(RestoreArgs {
        from: interrupted.clone(),
        to: dir.path().join("zr.db"),
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: None,
    })
    .unwrap_err();
    assert!(matches!(
        r_err.downcast_ref::<BundleError>(),
        Some(BundleError::PartialBundleLayout { ref entry, .. }) if entry == "manifests"
    ));
    let d_err = run_restore_drill(&interrupted, None, None).unwrap_err();
    assert!(matches!(
        d_err,
        BundleError::PartialBundleLayout { ref entry, .. } if entry == "manifests"
    ));

    let clean = dir.path().join("clean-legacy");
    fs::create_dir_all(&clean).unwrap();
    recheck_legacy_layout(&clean).unwrap();
    assert_eq!(
        detect_backup_layout(&dir.path().join("does-not-exist")).unwrap(),
        BackupLayout::JournalOnly
    );
    for entry_name in [
        "artifacts",
        "git",
        ".brokkr-bundle-stage-1",
        "bundle.json.tmp",
    ] {
        let probe = dir.path().join(format!("partial-{entry_name}"));
        fs::create_dir_all(&probe).unwrap();
        fs::write(probe.join(entry_name), b"x").unwrap();
        assert!(matches!(
            detect_backup_layout(&probe),
            Err(BundleError::PartialBundleLayout { ref entry, .. }) if entry == entry_name
        ));
    }
    let not_a_dir = dir.path().join("regular-file");
    fs::write(&not_a_dir, b"x").unwrap();
    assert!(matches!(
        detect_backup_layout(&not_a_dir),
        Err(BundleError::Io(_))
    ));
    {
        use std::os::unix::fs::PermissionsExt;
        let unreadable = dir.path().join("unreadable-dir");
        fs::create_dir_all(&unreadable).unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o100)).unwrap();
        let is_unreadable = fs::read_dir(&unreadable).is_err();
        let u_err = detect_backup_layout(&unreadable);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o700)).unwrap();
        if is_unreadable {
            assert!(matches!(u_err, Err(BundleError::Io(_))));
        }
    }
    fs::write(clean.join(BUNDLE_MANIFEST_FILE), b"{}").unwrap();
    let appeared = recheck_legacy_layout(&clean).unwrap_err();
    assert!(matches!(
        appeared,
        BundleError::BundleManifestAppeared { .. }
    ));
    assert_eq!(
        appeared.to_string(),
        format!(
            "refused: '{}' acquired bundle.json while reading it as a journal-only \
             backup; rerun the command so it reads the complete recovery bundle",
            clean.display()
        )
    );
}

#[test]
fn restore_refuses_sqlite_sidecars_and_case_folded_aliases_upfront() {
    let dir = tempfile::tempdir().unwrap();
    let (good, _, _) = build_full_bundle(dir.path());
    let to = dir.path().join("journal.db");

    for (suffix, which) in [
        ("-journal", "artifacts"),
        ("-wal", "manifests"),
        ("-shm", "repo"),
    ] {
        let sidecar = dir.path().join(format!("journal.db{suffix}"));
        let opts = BundleRestoreOptions {
            from: &good,
            to: &to,
            manifests_to: (which == "manifests").then_some(sidecar.as_path()),
            artifacts_to: (which == "artifacts").then_some(sidecar.as_path()),
            repo_to: (which == "repo").then_some(sidecar.as_path()),
            verify_key: None,
        };
        let err = restore_bundle(opts).unwrap_err();
        assert!(
            matches!(err, BundleError::AliasedRestoreDestination { .. }),
            "expected sidecar {suffix} collision refusal, got {err:?}"
        );
        assert!(!to.exists());
    }

    let err = restore_bundle(BundleRestoreOptions {
        from: &good,
        to: &to,
        manifests_to: Some(&dir.path().join("Out")),
        artifacts_to: Some(&dir.path().join("out")),
        repo_to: None,
        verify_key: None,
    })
    .unwrap_err();
    assert!(matches!(err, BundleError::AliasedRestoreDestination { .. }));
    assert!(!to.exists());

    let err = restore_bundle(BundleRestoreOptions {
        from: &good,
        to: &to,
        manifests_to: None,
        artifacts_to: Some(&dir.path().join("JOURNAL.DB-WAL")),
        repo_to: None,
        verify_key: None,
    })
    .unwrap_err();
    assert!(matches!(err, BundleError::AliasedRestoreDestination { .. }));

    let rel = resolve_destination_path(Path::new("rel/./missing/../leaf")).unwrap();
    assert!(rel.ends_with("rel/leaf"));
    let existing_parent = resolve_destination_path(&dir.path().join("..").join("leaf")).unwrap();
    assert!(existing_parent.ends_with("leaf"));
    let non_utf8_leaf = dir.path().join(OsStr::from_bytes(b"dir-\xff-out"));
    let non_utf8_same = dir.path().join(OsStr::from_bytes(b"DIR-\xff-OUT"));
    let err = restore_bundle(BundleRestoreOptions {
        from: &good,
        to: &to,
        manifests_to: Some(&non_utf8_leaf),
        artifacts_to: Some(&non_utf8_same),
        repo_to: None,
        verify_key: None,
    })
    .unwrap_err();
    assert!(matches!(err, BundleError::AliasedRestoreDestination { .. }));
    assert_eq!(parent_of(Path::new("bare.db")), Path::new("."));
    let file_parent = dir.path().join("not-a-dir");
    fs::write(&file_parent, b"x").unwrap();
    assert!(matches!(
        restore_expect_err(&good, &file_parent.join("journal.db")),
        BundleError::Io(_)
    ));
    let full_drill = run_restore_drill(&good, None, None).unwrap();
    assert_eq!(full_drill.artifacts_verified, 1);
    let staged = dir.path().join("staged-file");
    let existing = dir.path().join("existing-file");
    fs::write(&staged, b"a").unwrap();
    fs::write(&existing, b"b").unwrap();
    assert!(matches!(
        publish_restored_journal(&staged, &existing),
        Err(BundleError::Backup(BackupError::RestoreDestinationExists(
            _
        )))
    ));
    assert!(matches!(
        publish_restored_journal(&dir.path().join("no-such-staged"), &dir.path().join("x")),
        Err(BundleError::Io(_))
    ));
}

#[test]
fn git_common_dir_preserves_non_utf8_bytes_and_trims_crlf() {
    assert_eq!(
        trim_trailing_line_endings(b"/a/\xff/git\r\n"),
        b"/a/\xff/git"
    );
    assert_eq!(trim_trailing_line_endings(b"/a/git\n"), b"/a/git");
    assert_eq!(trim_trailing_line_endings(b""), b"");
    assert_eq!(trim_trailing_line_endings(b"\r\n"), b"");
    assert!(matches!(
        parse_git_object_format("md5"),
        Err(BundleError::Git {
            verb: "object-format",
            ..
        })
    ));
    let dir = tempfile::tempdir().unwrap();
    let eof_bundle = dir.path().join("eof.bundle");
    fs::write(&eof_bundle, b"# v2 git bundle\n").unwrap();
    assert_eq!(
        detect_bundle_object_format(&eof_bundle).unwrap(),
        GitObjectFormat::Sha1
    );
    assert!(matches!(
        git_cmd(&dir.path().join("nonexistent-cwd"), &["status"], None),
        Err(BundleError::Git { verb: "run", .. })
    ));
    assert!(matches!(
        git_cmd(
            &dir.path().join("nonexistent-cwd"),
            &["hash-object", "--stdin"],
            Some("hi")
        ),
        Err(BundleError::Git { verb: "spawn", .. })
    ));

    let non_utf8_dir = dir.path().join(OsStr::from_bytes(b"repo-\xff-dir"));
    if fs::create_dir_all(&non_utf8_dir).is_err() {
        return;
    }
    git_cmd(&non_utf8_dir, &["init", "--quiet", "-b", "main"], None).unwrap();
    git_cmd(&non_utf8_dir, &["config", "user.email", "t@t"], None).unwrap();
    git_cmd(&non_utf8_dir, &["config", "user.name", "t"], None).unwrap();
    fs::write(non_utf8_dir.join("f.txt"), "hi\n").unwrap();
    git_cmd(&non_utf8_dir, &["add", "f.txt"], None).unwrap();
    git_cmd(
        &non_utf8_dir,
        &["commit", "--no-gpg-sign", "--quiet", "-m", "init"],
        None,
    )
    .unwrap();

    let objects_dir = resolve_git_common_objects_dir(&non_utf8_dir).unwrap();
    let expected_objects = non_utf8_dir.canonicalize().unwrap().join(".git/objects");
    assert_eq!(objects_dir, expected_objects);
    assert!(objects_dir.as_os_str().as_bytes().contains(&0xff));

    // A linked worktree causes `git rev-parse --git-common-dir` to emit the
    // absolute non-UTF-8 common dir on stdout, proving raw bytes survive.
    let wt_dir = dir.path().join("linked-wt");
    git_cmd(
        &non_utf8_dir,
        &[
            "worktree",
            "add",
            "--quiet",
            wt_dir.to_str().unwrap(),
            "-b",
            "wt-branch",
        ],
        None,
    )
    .unwrap();
    let wt_objects = resolve_git_common_objects_dir(&wt_dir).unwrap();
    assert_eq!(wt_objects, expected_objects);
    assert!(wt_objects.as_os_str().as_bytes().contains(&0xff));
}

fn relative_path_to(abs: &Path) -> std::path::PathBuf {
    let cwd = std::env::current_dir().unwrap();
    let depth = cwd
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count();
    let mut rel = std::path::PathBuf::new();
    for _ in 0..depth {
        rel.push("..");
    }
    rel.push(abs.strip_prefix("/").unwrap());
    assert!(!rel.is_absolute());
    rel
}

fn take_legacy_at(store: &Store, to: &Path, now: &str) {
    brokkr_store::backup::backup(
        store,
        brokkr_store::backup::BackupOptions {
            to,
            now,
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();
}

fn keep_last_1_with_single_run(root: &Path) -> (RetentionPolicy, Store) {
    let policy = RetentionPolicy {
        keep_last: Some(1),
        max_age_days: None,
        max_total_bytes: None,
    };
    let db = root.join("src.db");
    plant_cited_run(&db, "r1", &[], &[]);
    (policy, Store::open_read_only(&db).unwrap())
}

#[test]
fn retention_refuses_symlink_and_non_sqlite_under_keep_last_1() {
    let dir = tempfile::tempdir().unwrap();
    let (policy, store) = keep_last_1_with_single_run(dir.path());

    // (a) Newer backup whose journal.db is a symlink to ../older/journal.db
    let sym_root = dir.path().join("case-symlink");
    fs::create_dir_all(&sym_root).unwrap();
    let older = sym_root.join("older");
    take_legacy_at(&store, &older, "2026-12-01T10:00:00Z");
    let newer = sym_root.join("newer-symlink");
    fs::create_dir_all(&newer).unwrap();
    let mut inv: serde_json::Value =
        serde_json::from_slice(&fs::read(older.join(INVENTORY_FILE)).unwrap()).unwrap();
    inv["boundary"]["taken_at"] = json!("2026-12-02T10:00:00Z");
    fs::write(
        newer.join(INVENTORY_FILE),
        serde_json::to_vec_pretty(&inv).unwrap(),
    )
    .unwrap();
    std::os::unix::fs::symlink("../older/journal.db", newer.join(SNAPSHOT_FILE)).unwrap();

    let report = prune_backups(&sym_root, policy, "2026-12-03T00:00:00Z", false).unwrap();
    assert_eq!(report.kept.len(), 1);
    assert_eq!(report.kept[0].name, "older");
    assert_eq!(report.removed_count, 0);
    assert!(older.join(SNAPSHOT_FILE).exists());
    assert!(report
        .skipped
        .iter()
        .any(|s| s.name == "newer-symlink" && s.reason == SkippedReason::IncompleteBackup));

    // (b) Newer journal-only backup with non-SQLite text bytes + matching digest
    let txt_root = dir.path().join("case-non-sqlite");
    fs::create_dir_all(&txt_root).unwrap();
    let older_txt = txt_root.join("older");
    take_legacy_at(&store, &older_txt, "2026-12-01T10:00:00Z");
    let newer_txt = txt_root.join("newer-text");
    fs::create_dir_all(&newer_txt).unwrap();
    let fake_bytes = b"not a sqlite database at all";
    fs::write(newer_txt.join(SNAPSHOT_FILE), fake_bytes).unwrap();
    let mut inv_txt: serde_json::Value =
        serde_json::from_slice(&fs::read(older_txt.join(INVENTORY_FILE)).unwrap()).unwrap();
    inv_txt["boundary"]["taken_at"] = json!("2026-12-02T10:00:00Z");
    inv_txt["snapshot"]["bytes"] = json!(fake_bytes.len() as u64);
    inv_txt["snapshot"]["sha256"] = json!(sha256_bytes(fake_bytes));
    fs::write(
        newer_txt.join(INVENTORY_FILE),
        serde_json::to_vec_pretty(&inv_txt).unwrap(),
    )
    .unwrap();

    let report_txt = prune_backups(&txt_root, policy, "2026-12-03T00:00:00Z", false).unwrap();
    assert_eq!(report_txt.kept.len(), 1);
    assert_eq!(report_txt.kept[0].name, "older");
    assert_eq!(report_txt.removed_count, 0);
    assert!(report_txt
        .skipped
        .iter()
        .any(|s| s.name == "newer-text" && s.reason == SkippedReason::IncompleteBackup));
}

#[test]
fn retention_refuses_mismatched_boundary_events_under_keep_last_1() {
    let dir = tempfile::tempdir().unwrap();
    let (policy, store) = keep_last_1_with_single_run(dir.path());

    // (c1) Newer journal-only backup with boundary.events off by 1 + matching digest
    let jroot = dir.path().join("case-bad-events-journal");
    fs::create_dir_all(&jroot).unwrap();
    let older_j = jroot.join("older");
    take_legacy_at(&store, &older_j, "2026-12-01T10:00:00Z");
    let newer_j = jroot.join("newer-bad-events");
    copy_tree(&older_j, &newer_j);
    let mut inv: serde_json::Value =
        serde_json::from_slice(&fs::read(newer_j.join(INVENTORY_FILE)).unwrap()).unwrap();
    inv["boundary"]["taken_at"] = json!("2026-12-02T10:00:00Z");
    inv["boundary"]["events"] = json!(inv["boundary"]["events"].as_u64().unwrap() + 1);
    fs::write(
        newer_j.join(INVENTORY_FILE),
        serde_json::to_vec_pretty(&inv).unwrap(),
    )
    .unwrap();

    let report_j = prune_backups(&jroot, policy, "2026-12-03T00:00:00Z", false).unwrap();
    assert_eq!(report_j.kept.len(), 1);
    assert_eq!(report_j.kept[0].name, "older");
    assert_eq!(report_j.removed_count, 0);
    assert!(report_j
        .skipped
        .iter()
        .any(|s| s.name == "newer-bad-events" && s.reason == SkippedReason::IncompleteBackup));

    // (c2) Newer recovery bundle with boundary.events off by 1 + updated matching digests
    let (good_bundle, _, _) = build_full_bundle(&dir.path().join("bundle-src"));
    let broot = dir.path().join("case-bad-events-bundle");
    fs::create_dir_all(&broot).unwrap();
    let older_b = broot.join("older-bundle");
    copy_tree(&good_bundle, &older_b);
    let newer_b = broot.join("newer-bad-bundle");
    copy_tree(&good_bundle, &newer_b);

    let mut binv: serde_json::Value =
        serde_json::from_slice(&fs::read(newer_b.join(INVENTORY_FILE)).unwrap()).unwrap();
    let bumped_events = binv["boundary"]["events"].as_u64().unwrap() + 1;
    binv["boundary"]["taken_at"] = json!("2026-12-02T10:00:00Z");
    binv["boundary"]["events"] = json!(bumped_events);
    let new_inv_bytes = serde_json::to_vec_pretty(&binv).unwrap();
    fs::write(newer_b.join(INVENTORY_FILE), &new_inv_bytes).unwrap();

    let mut bm: BundleManifest =
        serde_json::from_slice(&fs::read(newer_b.join(BUNDLE_MANIFEST_FILE)).unwrap()).unwrap();
    bm.boundary.taken_at = "2026-12-02T10:00:00Z".into();
    bm.boundary.events = bumped_events;
    bm.journal_inventory.bytes = new_inv_bytes.len() as u64;
    bm.journal_inventory.sha256 = sha256_bytes(&new_inv_bytes);
    fs::write(
        newer_b.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(&bm).unwrap(),
    )
    .unwrap();

    let report_b = prune_backups(&broot, policy, "2026-12-03T00:00:00Z", false).unwrap();
    assert_eq!(report_b.kept.len(), 1);
    assert_eq!(report_b.kept[0].name, "older-bundle");
    assert_eq!(report_b.removed_count, 0);
    assert!(report_b
        .skipped
        .iter()
        .any(|s| s.name == "newer-bad-bundle" && s.reason == SkippedReason::IncompleteBackup));
}

#[test]
fn verify_file_entry_streaming_refuses_oversized_short_and_tampered_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("payload.bin"), b"abcdef").unwrap();
    let good_sha = sha256_bytes(b"abcdef");
    assert!(matches!(
        verify_file_entry_streaming(
            dir.path(),
            &FileEntry {
                path: "payload.bin".into(),
                bytes: 3,
                sha256: good_sha.clone(),
            },
            3,
        ),
        Err(BundleError::FileTooLarge { bound: 3, .. })
    ));
    assert!(matches!(
        verify_file_entry_streaming(
            dir.path(),
            &FileEntry {
                path: "payload.bin".into(),
                bytes: 10,
                sha256: good_sha,
            },
            16,
        ),
        Err(BundleError::EntrySizeMismatch {
            found: 6,
            expected: 10,
            ..
        })
    ));
    assert!(matches!(
        verify_file_entry_streaming(
            dir.path(),
            &FileEntry {
                path: "payload.bin".into(),
                bytes: 6,
                sha256: "0".repeat(64),
            },
            16,
        ),
        Err(BundleError::EntryChecksumMismatch { .. })
    ));
    assert!(matches!(
        parse_journal_inventory(b"not-json", Path::new("inventory.json")),
        Err(BundleError::InvalidJournalInventory { .. })
    ));
    let bad_fmt = json!({
        "format": "brokkr.journal-backup.v99",
        "engine": "0.17.0",
        "schemas": {"database": 1, "queue": 1, "projection": 1},
        "snapshot": {"bytes": 0, "sha256": "0".repeat(64)},
        "boundary": {"taken_at": "2026-12-01T00:00:00Z", "runs": 0, "events": 0, "heads": []},
        "excluded": []
    });
    assert!(matches!(
        parse_journal_inventory(
            &serde_json::to_vec(&bad_fmt).unwrap(),
            Path::new("inventory.json")
        ),
        Err(BundleError::InvalidJournalInventory { .. })
    ));
}

fn repo_with_alpha_store(root: &Path) -> (PathBuf, Store) {
    let (repo, _) = init_repo_with_commit(root);
    let db = root.join("journal.db");
    plant_cited_run(&db, "alpha", &[], &[]);
    (repo, Store::open_read_only(&db).unwrap())
}

#[test]
fn backup_refuses_blob_and_broken_loose_forge_refs() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, store) = repo_with_alpha_store(dir.path());

    // (a) refs/forge/alpha pointing to a blob object is refused as malformed.
    let blob = git_cmd(&repo, &["hash-object", "-w", "--stdin"], Some("hello")).unwrap();
    git_cmd(
        &repo,
        &["update-ref", "refs/forge/alpha", blob.trim()],
        None,
    )
    .unwrap();
    let blob_err = take_repo_bundle_err(&store, &dir.path().join("out-blob"), &repo);
    assert!(matches!(
        blob_err,
        BundleError::AnchorVerificationFailed { ref run_id, ref detail }
            if run_id == "alpha" && detail.contains("blob")
    ));

    // (b) Broken loose ref under .git/refs/forge/alpha is refused (never treated as absent).
    git_cmd(&repo, &["update-ref", "-d", "refs/forge/alpha"], None).unwrap();
    let loose_ref = repo.join(".git/refs/forge/alpha");
    fs::create_dir_all(loose_ref.parent().unwrap()).unwrap();
    fs::write(&loose_ref, "not-a-valid-sha\n").unwrap();
    let broken_err = take_repo_bundle_err(&store, &dir.path().join("out-broken"), &repo);
    assert!(matches!(
        broken_err,
        BundleError::AnchorVerificationFailed { ref run_id, ref detail }
            if run_id == "alpha" && detail.contains("broken")
    ));
    fs::remove_file(&loose_ref).unwrap();

    // (b2) Non-directory `.git/refs/forge` (ENOTDIR) fails closed as Io error.
    let forge_refs_path = repo.join(".git/refs/forge");
    fs::remove_dir_all(&forge_refs_path).unwrap();
    fs::write(&forge_refs_path, b"not-a-dir").unwrap();
    let enotdir_err = take_repo_bundle_err(&store, &dir.path().join("out-enotdir"), &repo);
    assert!(matches!(enotdir_err, BundleError::Io(_)), "{enotdir_err:?}");

    assert_eq!(parse_forge_ref_line("malformed-line"), None);
    assert_eq!(parse_forge_ref_line("refs/forge/a commit"), None);
}

#[test]
fn backup_refuses_contradicting_or_unknown_version_anchor_ancestors() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, store) = repo_with_alpha_store(dir.path());
    let events = store.load("alpha").unwrap();
    let (seq1, h1) = (
        events[events.len() - 2].seq,
        events[events.len() - 2].event_hash.clone(),
    );
    let (seq2, h2) = (
        events[events.len() - 1].seq,
        events[events.len() - 1].event_hash.clone(),
    );

    let tree = git_cmd(&repo, &["mktree"], Some("")).unwrap();
    let good_tip_msg = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "alpha",
        "seq": seq2,
        "journal_head_hash": h2,
    })
    .to_string();

    // (c1) Matching seq N tip whose first-parent anchor at N-1 has a contradicting hash.
    let bad_parent_msg = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "alpha",
        "seq": seq1,
        "journal_head_hash": "f".repeat(64),
    })
    .to_string();
    let bad_parent = git_cmd(&repo, &["commit-tree", tree.trim()], Some(&bad_parent_msg)).unwrap();
    let tip = git_cmd(
        &repo,
        &["commit-tree", tree.trim(), "-p", bad_parent.trim()],
        Some(&good_tip_msg),
    )
    .unwrap();
    git_cmd(&repo, &["update-ref", "refs/forge/alpha", tip.trim()], None).unwrap();
    let bad_err = take_repo_bundle_err(&store, &dir.path().join("out-bad-anchor"), &repo);
    assert!(matches!(
        bad_err,
        BundleError::AnchorVerificationFailed { ref run_id, ref detail }
            if run_id == "alpha" && detail.contains("contradicts")
    ));

    // (c2) Matching seq N tip whose first-parent anchor at N-1 has an unknown version.
    let unknown_parent_msg = json!({
        "anchor": "forge.journal-anchor/v99",
        "run_id": "alpha",
        "seq": seq1,
        "journal_head_hash": h1,
    })
    .to_string();
    let unknown_parent = git_cmd(
        &repo,
        &["commit-tree", tree.trim()],
        Some(&unknown_parent_msg),
    )
    .unwrap();
    let tip2 = git_cmd(
        &repo,
        &["commit-tree", tree.trim(), "-p", unknown_parent.trim()],
        Some(&good_tip_msg),
    )
    .unwrap();
    git_cmd(
        &repo,
        &["update-ref", "refs/forge/alpha", tip2.trim()],
        None,
    )
    .unwrap();
    let ver_err = take_repo_bundle_err(&store, &dir.path().join("out-ver-anchor"), &repo);
    assert!(matches!(
        ver_err,
        BundleError::AnchorVerificationFailed { ref run_id, ref detail }
            if run_id == "alpha" && detail.contains("unknown anchor version")
    ));

    assert_pin_anchor_from_log_monotonic_edges(seq1, h1, seq2, h2, &good_tip_msg);
}

fn assert_pin_anchor_from_log_monotonic_edges(
    seq1: u64,
    h1: String,
    seq2: u64,
    h2: String,
    good_tip_msg: &str,
) {
    let head = BundleHead {
        run_id: "alpha".into(),
        seq: seq2,
        chain_head: h2.clone(),
    };
    let history = BTreeMap::from([(seq1, h1.clone()), (seq2, h2)]);
    assert!(matches!(
        pin_anchor_from_log("", &head, &history),
        Err(BundleError::AnchorVerificationFailed { ref run_id, .. }) if run_id == "alpha"
    ));
    let dup_log = format!("oid-first\x1f{good_tip_msg}\x1eoid-second\x1f{good_tip_msg}\x1e");
    assert_eq!(
        pin_anchor_from_log(&dup_log, &head, &history).unwrap(),
        PinnedAnchor::Pinned("oid-first".into())
    );
    let seq1_msg = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "alpha",
        "seq": seq1,
        "journal_head_hash": h1,
    })
    .to_string();
    let reversed_log =
        format!("oid-child-seq1\x1f{seq1_msg}\x1eoid-parent-seq2\x1f{good_tip_msg}\x1e");
    assert!(matches!(
        pin_anchor_from_log(&reversed_log, &head, &history),
        Err(BundleError::AnchorVerificationFailed { ref run_id, ref detail })
            if run_id == "alpha" && detail.contains("non-monotonic anchor history")
    ));
}

#[test]
fn restore_bundle_prevents_source_swap_toctou_via_seam() {
    let dir = tempfile::tempdir().unwrap();

    // 0-run recovery bundle
    let db0 = dir.path().join("zero.db");
    let store0 = Store::open(&db0).unwrap();
    let bundle0 = dir.path().join("bundle-zero");
    take_bundle_at(&store0, &bundle0, "2026-12-01T10:00:00Z", None, None);

    // 1-run journal backup
    let db1 = dir.path().join("one.db");
    plant_cited_run(&db1, "swapped-run", &[], &[]);
    let store1 = Store::open_read_only(&db1).unwrap();
    let backup1 = dir.path().join("backup-one");
    brokkr_store::backup::backup(
        &store1,
        brokkr_store::backup::BackupOptions {
            to: &backup1,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();

    // Swap source inventory.json + journal.db from 0-run to 1-run right after
    // verify_bundle_files and before staging journal.db.
    let target = dir.path().join("restored-swapped.db");
    let err = restore_bundle_with(
        BundleRestoreOptions {
            from: &bundle0,
            to: &target,
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        },
        &mut || {
            fs::copy(backup1.join(INVENTORY_FILE), bundle0.join(INVENTORY_FILE)).unwrap();
            fs::copy(backup1.join(SNAPSHOT_FILE), bundle0.join(SNAPSHOT_FILE)).unwrap();
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            BundleError::Backup(
                BackupError::SizeMismatch { .. } | BackupError::ChecksumMismatch { .. }
            )
        ),
        "expected size or checksum mismatch on mid-restore swap, got {err:?}"
    );
    assert!(
        !target.exists(),
        "swapped 1-run database must never be published for a 0-run bundle"
    );

    // Truncating journal.db after inventory verification hits stage_bundle_snapshot's SizeMismatch.
    let bundle_trunc = dir.path().join("bundle-trunc");
    take_bundle_at(&store0, &bundle_trunc, "2026-12-01T10:00:00Z", None, None);
    let trunc_target = dir.path().join("restored-trunc.db");
    let trunc_err = restore_bundle_with(
        BundleRestoreOptions {
            from: &bundle_trunc,
            to: &trunc_target,
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        },
        &mut || {
            fs::write(bundle_trunc.join(SNAPSHOT_FILE), b"short").unwrap();
        },
    )
    .unwrap_err();
    assert!(matches!(
        trunc_err,
        BundleError::Backup(BackupError::SizeMismatch { found: 5, .. })
    ));
    assert!(!trunc_target.exists());
}

#[test]
fn legacy_restore_and_drill_recheck_layout_after_staging() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("src.db");
    plant_cited_run(&db, "r1", &[], &[]);
    let store = Store::open_read_only(&db).unwrap();
    let clean = dir.path().join("legacy");
    brokkr_store::backup::backup(
        &store,
        brokkr_store::backup::BackupOptions {
            to: &clean,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();

    let restore_raced = |work: PathBuf, to: PathBuf, mut race: Box<dyn FnMut(&Path)>| {
        copy_tree(&clean, &work);
        let work_for_hook = work.clone();
        restore_with(
            RestoreArgs {
                from: work,
                to,
                manifests_to: None,
                artifacts_to: None,
                repo_to: None,
                verify_key: None,
            },
            &mut || race(&work_for_hook),
        )
        .unwrap_err()
    };

    // 1. backup::restore_with call site — partial entry appears after staging
    {
        let to = dir.path().join("out-r1.db");
        let err = restore_raced(
            dir.path().join("legacy-r1"),
            to.clone(),
            Box::new(|w| fs::create_dir_all(w.join("manifests")).unwrap()),
        );
        assert!(matches!(
            err.downcast_ref::<BundleError>(),
            Some(BundleError::PartialBundleLayout { ref entry, .. }) if entry == "manifests"
        ));
        assert!(!to.exists());
    }

    // 2. backup::restore_with call site — bundle.json appears after staging
    {
        let to = dir.path().join("out-r2.db");
        let err = restore_raced(
            dir.path().join("legacy-r2"),
            to.clone(),
            Box::new(|w| fs::write(w.join(BUNDLE_MANIFEST_FILE), b"{}").unwrap()),
        );
        assert!(matches!(
            err.downcast_ref::<BundleError>(),
            Some(BundleError::BundleManifestAppeared { .. })
        ));
        assert!(!err.to_string().contains("without bundle.json"));
        assert!(!to.exists());
    }

    // 3. drill::run_restore_drill_with call site — partial entry appears after staging
    {
        let work = dir.path().join("legacy-d1");
        copy_tree(&clean, &work);
        let drill_dir = dir.path().join("drill-d1");
        let err = run_restore_drill_with(&work, Some(&drill_dir), None, &mut || {}, &mut || {
            fs::create_dir_all(work.join("manifests")).unwrap();
        })
        .unwrap_err();
        assert!(matches!(
            err,
            BundleError::PartialBundleLayout { ref entry, .. } if entry == "manifests"
        ));
        assert!(!drill_dir.join(SNAPSHOT_FILE).exists());
    }

    // 4. drill::run_restore_drill_with call site — bundle.json appears after staging
    {
        let work = dir.path().join("legacy-d2");
        copy_tree(&clean, &work);
        let drill_dir = dir.path().join("drill-d2");
        let err = run_restore_drill_with(&work, Some(&drill_dir), None, &mut || {}, &mut || {
            fs::write(work.join(BUNDLE_MANIFEST_FILE), b"{}").unwrap();
        })
        .unwrap_err();
        assert!(matches!(err, BundleError::BundleManifestAppeared { .. }));
        assert!(!drill_dir.join(SNAPSHOT_FILE).exists());
    }
}

#[test]
fn unbundle_imports_many_refs_via_stdin_and_refuses_unlisted_ref() {
    let dir = tempfile::tempdir().unwrap();
    let (src, head_oid) = init_repo_with_commit(dir.path());

    let mut batch = format!("create refs/forge/alpha {head_oid}\n");
    let mut expected_refs = vec![GitRefEntry {
        name: "refs/forge/alpha".into(),
        oid: head_oid.clone(),
    }];
    for idx in 0..128 {
        let name = format!("refs/forge/keep/alpha/{idx:04}");
        batch.push_str(&format!("create {name} {head_oid}\n"));
        expected_refs.push(GitRefEntry {
            name,
            oid: head_oid.clone(),
        });
    }
    git_cmd(&src, &["update-ref", "--stdin"], Some(&batch)).unwrap();

    let bundle_path = dir.path().join("many.bundle");
    git_cmd(
        &src,
        &[
            "bundle",
            "create",
            "--quiet",
            bundle_path.to_str().unwrap(),
            "--glob=refs/forge/*",
        ],
        None,
    )
    .unwrap();
    let bundle_bytes = fs::read(&bundle_path).unwrap();
    let entry = GitBundleEntry {
        path: "git/objects.bundle".into(),
        bytes: bundle_bytes.len() as u64,
        sha256: sha256_bytes(&bundle_bytes),
        refs: expected_refs,
    };

    let dst = dir.path().join("dst.git");
    fs::create_dir_all(&dst).unwrap();
    unbundle_and_check_refs(&dst, &bundle_path, &entry).unwrap();
    let imported = git_cmd(
        &dst,
        &["for-each-ref", "--format=%(refname)", "refs/forge/"],
        None,
    )
    .unwrap();
    assert_eq!(imported.lines().count(), 129);

    let mut missing_one = entry;
    missing_one.refs.pop();
    let dst_bad = dir.path().join("dst-bad.git");
    fs::create_dir_all(&dst_bad).unwrap();
    let unlisted_err = unbundle_and_check_refs(&dst_bad, &bundle_path, &missing_one).unwrap_err();
    assert!(matches!(unlisted_err, BundleError::UnlistedGitRef { .. }));

    // Bind O(1) argv scaling for 25,000 refs: reverting to `git fetch <bundle> <refspec>...`
    // would explode argv.len() to 25,002 and fail immediately.
    let huge_refs: Vec<GitRefEntry> = (0..25_000)
        .map(|idx| GitRefEntry {
            name: format!("refs/forge/keep/alpha/{idx:06}"),
            oid: head_oid.clone(),
        })
        .collect();
    let mut calls: Vec<(Vec<String>, Option<usize>)> = Vec::new();
    import_bundle_refs_with(&dst, &bundle_path, &huge_refs, &mut |_cwd, argv, stdin| {
        calls.push((
            argv.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
            stdin.map(|s| s.lines().count()),
        ));
        Ok(Vec::new())
    })
    .unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0.len(), 3);
    assert_eq!(calls[0].0[0], "bundle");
    assert_eq!(calls[0].0[1], "unbundle");
    assert_eq!(calls[0].1, None);
    assert_eq!(calls[1].0, vec!["update-ref", "--stdin"]);
    assert_eq!(calls[1].1, Some(25_000));
    assert!(calls.iter().all(|(argv, _)| argv.len() <= 3));
}

#[test]
fn sync_failure_removes_published_destination_and_relative_to_returns_absolute() {
    let dir = tempfile::tempdir().unwrap();
    let staged = dir.path().join("staged.db");
    fs::write(&staged, b"snapshot-bytes").unwrap();
    let dest = dir.path().join("published.db");

    let err = publish_and_sync_journal(&staged, &dest, &mut |_| {
        Err(BundleError::Io(std::io::Error::other(
            "simulated sync failure",
        )))
    })
    .unwrap_err();
    assert!(matches!(err, BundleError::Io(_)));
    assert!(
        !dest.exists(),
        "failed parent sync must remove published --to so retries do not hit RestoreDestinationExists"
    );

    let (good_bundle, _, _) = build_full_bundle(&dir.path().join("rel-src"));
    let target_abs = dir.path().join("rel-restored.db");
    let target_rel = relative_path_to(&target_abs);
    let report = restore_bundle(BundleRestoreOptions {
        from: &good_bundle,
        to: &target_rel,
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: None,
    })
    .unwrap();
    assert!(
        Path::new(&report.restored).is_absolute(),
        "expected absolute restored path, got {}",
        report.restored
    );
    assert_eq!(
        Path::new(&report.restored),
        std::path::absolute(&target_rel).unwrap()
    );
}

#[test]
fn restore_probes_unicode_normalization_sensitivity_for_nfc_nfd_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let (good, _, _) = build_full_bundle(dir.path());
    let to = dir.path().join("journal.db");
    let nfc_dir = dir.path().join("test-\u{00e9}");
    let nfd_dir = dir.path().join("test-e\u{0301}");

    // When target parent is normalization-insensitive (e.g. APFS), NFC vs NFD is refused upfront.
    let opts = BundleRestoreOptions {
        from: &good,
        to: &to,
        manifests_to: Some(&nfc_dir),
        artifacts_to: Some(&nfd_dir),
        repo_to: None,
        verify_key: None,
    };
    let err = check_distinct_destinations_with(&opts, &mut |_| true).unwrap_err();
    assert!(matches!(
        err,
        BundleError::AliasedRestoreDestination {
            first_flag: "--manifests-to",
            second_flag: "--artifacts-to",
            ..
        }
    ));

    let nfc_upper_db = dir.path().join("TEST-\u{00c9}.db");
    let nfd_lower_repo = dir.path().join("test-e\u{0301}.db");
    let opts2 = BundleRestoreOptions {
        from: &good,
        to: &nfc_upper_db,
        manifests_to: None,
        artifacts_to: None,
        repo_to: Some(&nfd_lower_repo),
        verify_key: None,
    };
    let err2 = check_distinct_destinations_with(&opts2, &mut |_| true).unwrap_err();
    assert!(matches!(
        err2,
        BundleError::AliasedRestoreDestination {
            first_flag: "--to",
            second_flag: "--repo-to",
            ..
        }
    ));

    // Unprobeable parent fails closed (true), and probe_resolved_parent with no existing ancestor fails closed.
    assert!(probe_normalization_insensitive(
        &dir.path().join("does-not-exist")
    ));
    assert!(probe_resolved_parent(Path::new("no-ancestor"), &mut |_| {
        false
    }));

    // Real filesystem behavior: normalization-sensitive Linux ext4/tmpfs allows distinct NFC/NFD
    // siblings while normalization-insensitive filesystems (APFS) refuse them upfront.
    if probe_normalization_insensitive(dir.path()) {
        assert!(matches!(
            restore_bundle(opts),
            Err(BundleError::AliasedRestoreDestination { .. })
        ));
        assert!(!to.exists());
    } else {
        let report = restore_bundle(opts).unwrap();
        assert_eq!(report.manifests_restored, 1);
        assert_eq!(report.artifacts_restored, 1);
        assert!(nfc_dir.is_dir());
        assert!(nfd_dir.is_dir());
    }
}

#[test]
fn backup_cli_flags_and_cited_digest_filters_cover_implication_edges() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir(&ws).unwrap();
    let db = dir.path().join("src.db");
    let _ = Store::open(&db).unwrap();
    let journal = super::at(&db);

    // `--artifacts-root` implies `--bundle` even when `bundle: false`.
    let art_out = dir.path().join("implied-art");
    backup(
        &ws,
        BackupArgs {
            to: art_out.clone(),
            journal: super::at(&db),
            bundle: false,
            artifacts_root: Some(dir.path().join("no-artifacts")),
            repo: None,
            max_artifact_bytes: None,
            sign_key: None,
        },
    )
    .unwrap();
    assert!(art_out.join(BUNDLE_MANIFEST_FILE).is_file());

    // `--repo` implies `--bundle` and surfaces `take_bundle` failure on occupied `--to`.
    assert!(backup(
        &ws,
        BackupArgs {
            to: art_out,
            journal,
            bundle: false,
            artifacts_root: None,
            repo: Some(dir.path().to_path_buf()),
            max_artifact_bytes: None,
            sign_key: None,
        },
    )
    .is_err());

    // Legacy backup paired with `--manifests-to` or `--artifacts-to` routes through bundle restore.
    let legacy = dir.path().join("legacy");
    let ro = Store::open_read_only(&db).unwrap();
    brokkr_store::backup::backup(
        &ro,
        brokkr_store::backup::BackupOptions {
            to: &legacy,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();
    assert!(restore(RestoreArgs {
        from: legacy.clone(),
        to: dir.path().join("r1.db"),
        manifests_to: Some(dir.path().join("m1")),
        artifacts_to: None,
        repo_to: None,
        verify_key: None,
    })
    .is_err());
    assert!(restore(RestoreArgs {
        from: legacy,
        to: dir.path().join("r2.db"),
        manifests_to: None,
        artifacts_to: Some(dir.path().join("a2")),
        repo_to: None,
        verify_key: None,
    })
    .is_err());

    // `cited_artifact_digests` ignores checkpoints without `response_sha256` or with invalid hex.
    let mut store = Store::open(&db).unwrap();
    store.create_run("chk", "feat", "test", &json!({})).unwrap();
    store
        .append_next(
            "chk",
            EventType::RunStarted,
            json!({"feature": "feat", "manifest": {}}),
            None,
            None,
        )
        .unwrap();
    let template = store.load("chk").unwrap().pop().unwrap();
    let mut missing_sha = template.clone();
    missing_sha.event_type = EventType::EffectCheckpointed;
    missing_sha.payload = json!({"checkpoint": {}});
    let mut invalid_sha = template;
    invalid_sha.event_type = EventType::EffectCheckpointed;
    invalid_sha.payload = json!({"checkpoint": {"response_sha256": "not-hex"}});
    assert!(cited_artifact_digests(&[missing_sha, invalid_sha]).is_empty());
}

#[test]
fn collect_artifact_roots_publish_race_and_retention_tiebreak_edges() {
    let dir = tempfile::tempdir().unwrap();
    let payload = b"direct-root-payload";
    let digest = sha256_bytes(payload);
    let db = dir.path().join("art.db");
    plant_cited_run(&db, "r-art", &[digest.as_str()], &[]);
    let store = Store::open_read_only(&db).unwrap();

    // Direct `<root>/sha256/<digest>` layout is captured.
    let direct_root = dir.path().join("direct-root");
    fs::create_dir_all(direct_root.join("sha256")).unwrap();
    fs::write(direct_root.join("sha256").join(&digest), payload).unwrap();
    let b_direct = dir.path().join("b-direct");
    let m_direct = take_bundle_at(
        &store,
        &b_direct,
        "2026-12-01T10:00:00Z",
        Some(&direct_root),
        None,
    );
    assert_eq!(m_direct.artifacts.len(), 1);

    // Root lacking both `sha256/` and `artifacts/sha256/` marks artifact missing.
    let empty_root = dir.path().join("empty-root");
    fs::create_dir(&empty_root).unwrap();
    let m_empty = take_bundle_at(
        &store,
        &dir.path().join("b-empty-root"),
        "2026-12-01T10:00:00Z",
        Some(&empty_root),
        None,
    );
    assert!(m_empty
        .unavailable_references
        .iter()
        .any(|u| u.reason == UnavailableReason::MissingInArtifactRoot));

    // Symlinked artifact source fails closed as `CorruptSourceArtifact`.
    let sym_root = dir.path().join("sym-root");
    fs::create_dir_all(sym_root.join("sha256")).unwrap();
    std::os::unix::fs::symlink(
        direct_root.join("sha256").join(&digest),
        sym_root.join("sha256").join(&digest),
    )
    .unwrap();
    let sym_err = take_bundle(
        &store,
        BundleOptions {
            to: &dir.path().join("b-sym"),
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: Some(&sym_root),
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap_err();
    assert!(matches!(sym_err, BundleError::CorruptSourceArtifact { .. }));

    // `publish_bundle` rejects a serialized `bundle.json` exceeding `MANIFEST_MAX_BYTES`.
    let mut oversized = m_direct;
    oversized.engine = "e".repeat(MANIFEST_MAX_BYTES as usize);
    let over_dir = dir.path().join("over-manifest");
    let over_err =
        publish_bundle_signed(dir.path(), &over_dir, &oversized, None, &mut |_, _| Ok(()))
            .unwrap_err();
    assert!(matches!(
        over_err,
        BundleError::FileTooLarge { bound, .. } if bound == MANIFEST_MAX_BYTES
    ));

    // `AlreadyExists` during publish maps to `DestinationNotEmpty`.
    let race_dir = dir.path().join("race");
    let race_err = take_bundle_with(
        &store,
        BundleOptions {
            to: &race_dir,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
        &mut |_, _| {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "exists",
            ))
        },
    )
    .unwrap_err();
    assert!(matches!(race_err, BundleError::DestinationNotEmpty(ref p) if p == &race_dir));
}

#[test]
fn retention_handles_invalid_timestamps_tiebreaks_and_symlink_removal() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ret.db");
    let _ = Store::open(&db).unwrap();
    let store = Store::open_read_only(&db).unwrap();
    let policy = RetentionPolicy {
        keep_last: Some(1),
        max_age_days: None,
        max_total_bytes: None,
    };
    let bad_now = prune_backups(dir.path(), policy, "not-rfc3339", true).unwrap_err();
    assert!(matches!(bad_now, BundleError::InvalidTimestamp { .. }));

    let pdir = dir.path().join("prune-tie");
    fs::create_dir(&pdir).unwrap();
    take_bundle_at(&store, &pdir.join("a"), "2026-12-01T10:00:00Z", None, None);
    take_bundle_at(&store, &pdir.join("b"), "2026-12-01T10:00:00Z", None, None);
    take_bundle_at(&store, &pdir.join("bad-ts"), "not-a-timestamp", None, None);
    let report = prune_backups(&pdir, policy, "2026-12-05T00:00:00Z", true).unwrap();
    assert_eq!(report.kept[0].name, "b");
    assert_eq!(report.remove[0].name, "a");
    assert!(report
        .skipped
        .iter()
        .any(|s| s.name == "bad-ts" && s.reason == SkippedReason::UnreadableTimestamp));

    let link = dir.path().join("link-dir");
    std::os::unix::fs::symlink(&pdir, &link).unwrap();
    assert!(!remove_backup_dir(&link).unwrap());
    assert!(pdir.is_dir());
}

#[test]
fn drill_verification_helpers_bind_stopped_runs_and_every_failure_arm() {
    let dir = tempfile::tempdir().unwrap();
    let (bundle, _, _) = build_full_bundle(&dir.path().join("seed"));
    let manifest = read_bundle_manifest(&bundle).unwrap();

    // `verify_restored_manifest` mismatch.
    let db_path = dir.path().join("restored.db");
    let mdir = dir.path().join("manifests");
    let adir = dir.path().join("run-local");
    let rdir = dir.path().join("repo.git");
    restore_bundle(BundleRestoreOptions {
        from: &bundle,
        to: &db_path,
        manifests_to: Some(&mdir),
        artifacts_to: Some(&adir),
        repo_to: Some(&rdir),
        verify_key: None,
    })
    .unwrap();
    let run_id = &manifest.boundary.heads[0].run_id;
    fs::write(mdir.join(format!("{run_id}.manifest.json")), b"{\"bad\":1}").unwrap();
    let ro = Store::open_read_only(&db_path).unwrap();
    assert!(matches!(
        verify_restored_manifest(&ro, &mdir, run_id),
        Err(BundleError::ManifestMismatch { .. })
    ));

    // `verify_restored_artifacts` wrong length and missing artifact.
    let mut wrong_len = manifest.clone();
    wrong_len.artifacts[0].bytes += 1;
    assert!(matches!(
        verify_restored_artifacts(&adir, &wrong_len),
        Err(BundleError::ArtifactVerificationFailed { .. })
    ));
    assert!(matches!(
        verify_restored_artifacts(&dir.path().join("no-adir"), &manifest),
        Err(BundleError::ArtifactVerificationFailed { .. })
    ));

    // `verify_restored_git` non-`refs/forge/` ref skipped, missing anchor fails.
    let git_entry = manifest.git.as_ref().unwrap();
    let sample_oid = git_entry.refs[0].oid.clone();
    let non_forge = GitBundleEntry {
        path: git_entry.path.clone(),
        bytes: git_entry.bytes,
        sha256: git_entry.sha256.clone(),
        refs: vec![GitRefEntry {
            name: "refs/heads/main".into(),
            oid: sample_oid.clone(),
        }],
    };
    let (cnt, anchored) = verify_restored_git(&ro, &rdir, &non_forge).unwrap();
    assert_eq!((cnt, anchored.len()), (1, 0));
    let missing_anchor = GitBundleEntry {
        path: git_entry.path.clone(),
        bytes: git_entry.bytes,
        sha256: git_entry.sha256.clone(),
        refs: vec![GitRefEntry {
            name: "refs/forge/no-such-anchor".into(),
            oid: sample_oid,
        }],
    };
    assert!(matches!(
        verify_restored_git(&ro, &rdir, &missing_anchor),
        Err(BundleError::AnchorVerificationFailed { .. })
    ));
    drop(ro);

    // `check_restored_projections` reports tampered `run_summary`.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute(
        "UPDATE run_summary SET residual_count = 7 WHERE run_id = ?1",
        [run_id],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        check_restored_projections(&Store::open_read_only(&db_path).unwrap()),
        Err(BundleError::DrillCheckFailed { ref detail }) if detail.contains("projection")
    ));
}

#[test]
fn drill_verify_runs_covers_stopped_fold_failure_and_broken_chain() {
    let dir = tempfile::tempdir().unwrap();
    let stopped_db = dir.path().join("stopped.db");
    let mut s = Store::open(&stopped_db).unwrap();
    s.create_run("stop", "feat", "test", &json!({})).unwrap();
    s.append_next(
        "stop",
        EventType::RunStarted,
        json!({"feature": "feat", "manifest": {}}),
        None,
        None,
    )
    .unwrap();
    s.append_next("stop", EventType::RunStopped, json!({}), None, None)
        .unwrap();
    let (seq, head) = s.head_hash("stop").unwrap();
    let (_, rp, _) = verify_runs(
        &s,
        &BundleBoundary {
            taken_at: "2026-12-01T10:00:00Z".into(),
            runs: 1,
            events: 2,
            heads: vec![BundleHead {
                run_id: "stop".into(),
                seq,
                chain_head: head,
            }],
        },
        None,
        &BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(rp.stopped_runs, 1);

    s.create_run("bad-fold", "feat", "test", &json!({}))
        .unwrap();
    s.append_next(
        "bad-fold",
        EventType::PhaseEntered,
        json!({"phase": "work"}),
        None,
        None,
    )
    .unwrap();
    let (fseq, fhead) = s.head_hash("bad-fold").unwrap();
    assert!(matches!(
        verify_runs(
            &s,
            &BundleBoundary {
                taken_at: "2026-12-01T10:00:00Z".into(),
                runs: 1,
                events: 1,
                heads: vec![BundleHead {
                    run_id: "bad-fold".into(),
                    seq: fseq,
                    chain_head: fhead,
                }],
            },
            None,
            &BTreeSet::new(),
        ),
        Err(BundleError::DrillCheckFailed { ref detail }) if detail.contains("fold failed")
    ));
    drop(s);

    let conn = rusqlite::Connection::open(&stopped_db).unwrap();
    conn.execute_batch(
        "DROP TRIGGER events_append_only_update;
         UPDATE events SET envelope = replace(envelope, '\"feat\"', '\"tampered\"')
         WHERE run_id = 'stop' AND seq = 1;",
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        verify_runs(
            &Store::open_read_only(&stopped_db).unwrap(),
            &BundleBoundary {
                taken_at: "2026-12-01T10:00:00Z".into(),
                runs: 1,
                events: 2,
                heads: vec![BundleHead {
                    run_id: "stop".into(),
                    seq: 2,
                    chain_head: "0".repeat(64),
                }],
            },
            None,
            &BTreeSet::new(),
        ),
        Err(BundleError::Store(brokkr_store::StoreError::Chain(_)))
    ));
}
