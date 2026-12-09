//! Commission 431a5 hardening tests for #431: intermediate directory symlink
//! refusal, exact `inventory.json`/`journal.db` paths, full first-parent
//! anchor chain verification on restore/retention + non-monotonic rejection,
//! duplicate manifest/artifact/ref refusal, single-read legacy drill TOCTOU,
//! staged Git bundle + concurrent sidecar rollback, raw-byte Git ref checks,
//! and `refs/forge/keep/` directory tolerance.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::envelope::EventType;
use brokkr_store::backup::{
    backup as store_backup, BackupError, BackupOptions, INVENTORY_MAX_BYTES,
};
use brokkr_store::Store;
use serde_json::json;

use super::super::bundle::{
    dir_regular_bytes, private_tempdir, private_tempdir_in, read_bundle_manifest, BundleError,
    BundleManifest, GitBundleEntry, GitRefEntry, ManifestEntry, ReferenceKind, UnavailableReason,
    BUNDLE_MANIFEST_FILE, DEFAULT_MAX_ARTIFACT_BYTES, INVENTORY_FILE, MANIFEST_MAX_BYTES,
    SNAPSHOT_FILE,
};
use super::super::collect::{take_bundle, take_bundle_with, BundleOptions};
use super::super::drill::{run_restore_drill_with, DrillTarget};
use super::super::git::git_cmd;
use super::super::restore::{
    check_bundle_refs, check_output_case_collisions_with, find_case_collision, parse_bundle_refs,
    probe_case_insensitive, publish_and_sync_journal, restore_bundle, restore_bundle_with,
    restore_bundle_with_seams, stage_legacy_journal, unbundle_and_check_refs,
    verify_bundle_for_retention_with, BundleRestoreOptions,
};
use super::super::retention::{prune_backups, PruneReport, RetentionPolicy, SkippedReason};
use super::bundle_tests::{
    build_full_bundle, copy_tree, init_repo_with_commit, plant_cited_run, restore_expect_err,
    take_bundle_at,
};

fn prune_keep_last_1(backups: &Path, dry_run: bool) -> PruneReport {
    prune_backups(
        backups,
        RetentionPolicy {
            keep_last: Some(1),
            max_age_days: None,
            max_total_bytes: None,
        },
        "2026-12-05T00:00:00Z",
        dry_run,
    )
    .unwrap()
}

fn assert_prune_keeps_old_skips_new(backups: &Path, dry_run: bool) {
    let report = prune_keep_last_1(backups, dry_run);
    assert_eq!(report.kept[0].name, "b-old");
    assert!(report
        .skipped
        .iter()
        .any(|s| s.name == "b-new" && s.reason == SkippedReason::IncompleteBackup));
}

fn seed_zero_and_one_stores(root: &Path) -> (Store, Store) {
    let store0 = Store::open(&root.join("zero.db")).unwrap();
    let db1 = root.join("one.db");
    plant_cited_run(&db1, "run-one", &[], &[]);
    (store0, Store::open_read_only(&db1).unwrap())
}

fn minimal_inventory_json(format: &str, with_orders: bool) -> String {
    let schemas = if with_orders {
        json!({"database": 1, "queue": 1, "projection": 1, "orders": null})
    } else {
        json!({"database": 1, "queue": 1, "projection": 1})
    };
    json!({
        "format": format,
        "engine": "0.17.0",
        "schemas": schemas,
        "snapshot": {"bytes": 0, "sha256": "0".repeat(64)},
        "boundary": {"taken_at": "2026-12-01T10:00:00Z", "runs": 0, "events": 0, "heads": []},
        "excluded": []
    })
    .to_string()
}

fn expect_repo_case_collision(bundle: &Path, to_path: &Path, repo_to: &Path) -> (String, String) {
    let err = restore_bundle_with_seams(
        BundleRestoreOptions {
            from: bundle,
            to: to_path,
            manifests_to: None,
            artifacts_to: None,
            repo_to: Some(repo_to),
            verify_key: None,
        },
        &mut || {},
        &mut |_| true,
        &mut |_| {},
    )
    .unwrap_err();
    match err {
        BundleError::CaseCollision {
            destination,
            first,
            second,
        } if destination == repo_to => (first, second),
        other => panic!("expected CaseCollision for {repo_to:?}, got {other:?}"),
    }
}

fn make_two_bundles(root: &Path) -> (PathBuf, PathBuf) {
    let backups = root.join("backups");
    fs::create_dir_all(&backups).unwrap();
    let (template, _, _) = build_full_bundle(&root.join("seed"));
    let old_bundle = backups.join("b-old");
    let new_bundle = backups.join("b-new");
    copy_tree(&template, &old_bundle);
    copy_tree(&template, &new_bundle);
    bump_bundle_taken_at(&new_bundle, "2026-12-02T10:00:00Z");
    (old_bundle, new_bundle)
}

fn rewrite_bundle_manifest(dir: &Path, manifest: &BundleManifest) {
    fs::write(
        dir.join(BUNDLE_MANIFEST_FILE),
        serde_json::to_vec_pretty(manifest).unwrap(),
    )
    .unwrap();
}

fn bump_bundle_taken_at(dir: &Path, taken_at: &str) {
    let mut inv: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(INVENTORY_FILE)).unwrap()).unwrap();
    inv["boundary"]["taken_at"] = json!(taken_at);
    let inv_bytes = serde_json::to_vec_pretty(&inv).unwrap();
    fs::write(dir.join(INVENTORY_FILE), &inv_bytes).unwrap();

    let mut manifest = read_bundle_manifest(dir).unwrap();
    manifest.boundary.taken_at = taken_at.into();
    manifest.journal_inventory.bytes = inv_bytes.len() as u64;
    manifest.journal_inventory.sha256 = sha256_bytes(&inv_bytes);
    rewrite_bundle_manifest(dir, &manifest);
}

#[test]
fn retention_and_restore_refuse_symlinked_intermediate_directories() {
    for sub in ["manifests", "artifacts", "artifacts/sha256", "git"] {
        let dir = tempfile::tempdir().unwrap();
        let (old_bundle, new_bundle) = make_two_bundles(dir.path());
        let backups = old_bundle.parent().unwrap();

        let target_dir = new_bundle.join(sub);
        fs::remove_dir_all(&target_dir).unwrap();
        symlink(old_bundle.join(sub), &target_dir).unwrap();

        let out_db = dir.path().join("out.db");
        let err = restore_expect_err(&new_bundle, &out_db);
        assert!(
            matches!(err, BundleError::SymlinkNotAllowed(_)),
            "symlinked '{sub}' must be refused with SymlinkNotAllowed, got {err:?}"
        );
        assert!(!out_db.exists());

        let report = prune_keep_last_1(backups, false);
        assert_eq!(report.kept.len(), 1, "sub={sub}: {report:?}");
        assert_eq!(report.kept[0].name, "b-old", "sub={sub}");
        assert_eq!(report.removed_count, 0, "sub={sub}");
        assert!(old_bundle.exists(), "b-old must NOT be deleted for {sub}");
        assert!(report
            .skipped
            .iter()
            .any(|s| s.name == "b-new" && s.reason == SkippedReason::IncompleteBackup));
    }

    let dir = tempfile::tempdir().unwrap();
    let (bundle, _, _) = build_full_bundle(dir.path());
    fs::remove_dir_all(bundle.join("manifests")).unwrap();
    fs::write(bundle.join("manifests"), b"not-a-dir").unwrap();
    let err = restore_expect_err(&bundle, &dir.path().join("out-notdir.db"));
    assert!(matches!(err, BundleError::NotDirectory(_)), "{err:?}");
}

#[test]
fn restore_and_retention_require_exact_inventory_and_snapshot_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (old_bundle, new_bundle) = make_two_bundles(dir.path());
    let backups = old_bundle.parent().unwrap();

    fs::rename(
        new_bundle.join(INVENTORY_FILE),
        new_bundle.join("other.json"),
    )
    .unwrap();
    let mut manifest = read_bundle_manifest(&new_bundle).unwrap();
    manifest.journal_inventory.path = "other.json".into();
    rewrite_bundle_manifest(&new_bundle, &manifest);

    let err = restore_expect_err(&new_bundle, &dir.path().join("out-inv.db"));
    assert!(
        matches!(err, BundleError::InventoryDisagreement { ref detail } if detail.contains("journal_inventory.path")),
        "{err:?}"
    );
    assert_prune_keeps_old_skips_new(backups, true);

    let snap_dir = dir.path().join("bad-snap-path");
    copy_tree(&old_bundle, &snap_dir);
    fs::rename(snap_dir.join(SNAPSHOT_FILE), snap_dir.join("other.db")).unwrap();
    let mut snap_manifest = read_bundle_manifest(&snap_dir).unwrap();
    snap_manifest.snapshot.path = "other.db".into();
    rewrite_bundle_manifest(&snap_dir, &snap_manifest);
    let err = restore_expect_err(&snap_dir, &dir.path().join("out-snap.db"));
    assert!(
        matches!(err, BundleError::InventoryDisagreement { ref detail } if detail.contains("snapshot.path")),
        "{err:?}"
    );
}

fn commit_anchor(repo: &Path, parent: Option<&str>, message: &str) -> String {
    let tree = git_cmd(repo, &["mktree"], Some("")).unwrap();
    let mut args = vec!["commit-tree", tree.trim()];
    if let Some(p) = parent {
        args.push("-p");
        args.push(p);
    }
    git_cmd(repo, &args, Some(message))
        .unwrap()
        .trim()
        .to_owned()
}

fn anchor_v3_msg(version: &str, run_id: &str, seq: u64, hash: &str) -> String {
    json!({
        "anchor": version,
        "run_id": run_id,
        "seq": seq,
        "journal_head_hash": hash,
    })
    .to_string()
}

fn rebundle_single_anchor(bundle_dir: &Path, repo: &Path, run_id: &str, tip_oid: &str) {
    let refname = format!("refs/forge/{run_id}");
    git_cmd(repo, &["update-ref", &refname, tip_oid], None).unwrap();
    let bundle_path = bundle_dir.join("git/objects.bundle");
    fs::create_dir_all(bundle_path.parent().unwrap()).unwrap();
    git_cmd(
        repo,
        &[
            "bundle",
            "create",
            "--quiet",
            bundle_path.to_str().unwrap(),
            &refname,
        ],
        None,
    )
    .unwrap();
    let bytes = fs::read(&bundle_path).unwrap();
    let mut manifest = read_bundle_manifest(bundle_dir).unwrap();
    manifest.git = Some(GitBundleEntry {
        path: "git/objects.bundle".into(),
        bytes: bytes.len() as u64,
        sha256: sha256_bytes(&bytes),
        refs: vec![GitRefEntry {
            name: refname,
            oid: tip_oid.to_owned(),
        }],
    });
    rewrite_bundle_manifest(bundle_dir, &manifest);
}

fn seed_two_event_run(db: &Path, run_id: &str) -> (u64, String, u64, String) {
    plant_cited_run(db, run_id, &[], &[]);
    let mut live = Store::open(db).unwrap();
    live.append_next(
        run_id,
        EventType::EffectRequested,
        json!({"effect_id": "e2", "seat": "reviewer", "phase": "work"}),
        None,
        None,
    )
    .unwrap();
    let evs = live.load(run_id).unwrap();
    let prev = &evs[evs.len() - 2];
    let last = evs.last().unwrap();
    (
        prev.seq,
        prev.event_hash.clone(),
        last.seq,
        last.event_hash.clone(),
    )
}

#[test]
fn collection_and_restore_reject_non_monotonic_and_corrupt_ancestor_anchor_chains() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let (repo, _) = init_repo_with_commit(dir.path());
    let (seq1, h1, seq2, h2) = seed_two_event_run(&db, "alpha");
    let store = Store::open_read_only(&db).unwrap();

    // 1. Collection: valid seq==N tip whose first parent is seq==N+1 MUST fail!
    let ahead_parent = commit_anchor(
        &repo,
        None,
        &anchor_v3_msg(
            "forge.journal-anchor/v3",
            "alpha",
            seq2 + 1,
            &"a".repeat(64),
        ),
    );
    let tip_n_over_ahead = commit_anchor(
        &repo,
        Some(&ahead_parent),
        &anchor_v3_msg("forge.journal-anchor/v3", "alpha", seq2, &h2),
    );
    git_cmd(
        &repo,
        &["update-ref", "refs/forge/alpha", &tip_n_over_ahead],
        None,
    )
    .unwrap();
    let collect_err = take_bundle(
        &store,
        BundleOptions {
            to: &dir.path().join("out-nonmono"),
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: Some(&repo),
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            collect_err,
            BundleError::AnchorVerificationFailed { ref run_id, ref detail }
                if run_id == "alpha" && detail.contains("non-monotonic anchor history")
        ),
        "{collect_err:?}"
    );

    // 2. Valid multi-commit anchor chain (seq2 -> seq1) succeeds on collection & restore.
    let good_parent = commit_anchor(
        &repo,
        None,
        &anchor_v3_msg("forge.journal-anchor/v3", "alpha", seq1, &h1),
    );
    let good_tip = commit_anchor(
        &repo,
        Some(&good_parent),
        &anchor_v3_msg("forge.journal-anchor/v3", "alpha", seq2, &h2),
    );
    git_cmd(&repo, &["update-ref", "refs/forge/alpha", &good_tip], None).unwrap();
    let good_bundle = dir.path().join("good-chain");
    take_bundle_at(
        &store,
        &good_bundle,
        "2026-12-01T10:00:00Z",
        None,
        Some(&repo),
    );
    let ok_restore = restore_bundle(BundleRestoreOptions {
        from: &good_bundle,
        to: &dir.path().join("good-chain-out.db"),
        manifests_to: None,
        artifacts_to: None,
        repo_to: Some(&dir.path().join("good-chain-repo.git")),
        verify_key: None,
    })
    .unwrap();
    assert_eq!(ok_restore.git_refs_restored, 1);

    let chain = AnchorChainFixture {
        seq1,
        h1: &h1,
        seq2,
        h2: &h2,
        tip_n_over_ahead: &tip_n_over_ahead,
    };
    assert_restore_and_retention_reject_corrupt_ancestors(dir.path(), &repo, &good_bundle, &chain);
}

struct AnchorChainFixture<'a> {
    seq1: u64,
    h1: &'a str,
    seq2: u64,
    h2: &'a str,
    tip_n_over_ahead: &'a str,
}

fn assert_restore_and_retention_reject_corrupt_ancestors(
    root: &Path,
    repo: &Path,
    good_bundle: &Path,
    chain: &AnchorChainFixture<'_>,
) {
    let (seq1, h1, seq2, h2) = (chain.seq1, chain.h1, chain.seq2, chain.h2);
    let tip_n_over_ahead = chain.tip_n_over_ahead;
    // 3. Restore & retention: valid tip N with unknown-version first parent N-1 MUST fail!
    let bad_ver_bundle = root.join("bad-ver-parent");
    copy_tree(good_bundle, &bad_ver_bundle);
    let unknown_parent = commit_anchor(
        repo,
        None,
        &anchor_v3_msg("forge.journal-anchor/v99", "alpha", seq1, h1),
    );
    let tip_over_unknown = commit_anchor(
        repo,
        Some(&unknown_parent),
        &anchor_v3_msg("forge.journal-anchor/v3", "alpha", seq2, h2),
    );
    rebundle_single_anchor(&bad_ver_bundle, repo, "alpha", &tip_over_unknown);
    let ver_err = restore_expect_err(&bad_ver_bundle, &root.join("bad-ver-out.db"));
    assert!(
        matches!(
            ver_err,
            BundleError::AnchorVerificationFailed { ref run_id, ref detail }
                if run_id == "alpha" && detail.contains("unknown anchor version")
        ),
        "{ver_err:?}"
    );
    let prune_dir = root.join("prune-anchor");
    fs::create_dir_all(&prune_dir).unwrap();
    copy_tree(good_bundle, &prune_dir.join("b-old"));
    copy_tree(&bad_ver_bundle, &prune_dir.join("b-new"));
    bump_bundle_taken_at(&prune_dir.join("b-new"), "2026-12-02T10:00:00Z");
    assert_prune_keeps_old_skips_new(&prune_dir, true);

    // 4. Restore: valid tip N with contradicting-hash first parent N-1 MUST fail!
    let bad_hash_bundle = root.join("bad-hash-parent");
    copy_tree(good_bundle, &bad_hash_bundle);
    let wrong_parent = commit_anchor(
        repo,
        None,
        &anchor_v3_msg("forge.journal-anchor/v3", "alpha", seq1, &"f".repeat(64)),
    );
    let tip_over_wrong = commit_anchor(
        repo,
        Some(&wrong_parent),
        &anchor_v3_msg("forge.journal-anchor/v3", "alpha", seq2, h2),
    );
    rebundle_single_anchor(&bad_hash_bundle, repo, "alpha", &tip_over_wrong);
    let hash_err = restore_expect_err(&bad_hash_bundle, &root.join("bad-hash-out.db"));
    assert!(
        matches!(
            hash_err,
            BundleError::AnchorVerificationFailed { ref run_id, ref detail }
                if run_id == "alpha" && detail.contains("contradicts snapshot history")
        ),
        "{hash_err:?}"
    );

    // 5. Restore: valid tip N with non-monotonic parent N+1 MUST fail!
    let nonmono_bundle = root.join("nonmono-parent");
    copy_tree(good_bundle, &nonmono_bundle);
    rebundle_single_anchor(&nonmono_bundle, repo, "alpha", tip_n_over_ahead);
    let nm_err = restore_expect_err(&nonmono_bundle, &root.join("nm-out.db"));
    assert!(
        matches!(
            nm_err,
            BundleError::AnchorVerificationFailed { ref run_id, ref detail }
                if run_id == "alpha" && detail.contains("non-monotonic anchor history")
        ),
        "{nm_err:?}"
    );
}

#[test]
fn restore_and_retention_refuse_duplicate_artifact_and_manifest_entries() {
    let dir = tempfile::tempdir().unwrap();
    let (old_bundle, new_bundle) = make_two_bundles(dir.path());
    let backups = old_bundle.parent().unwrap();
    let mut manifest = read_bundle_manifest(&new_bundle).unwrap();
    let dup = manifest.artifacts[0].clone();
    manifest.artifacts.push(dup);
    rewrite_bundle_manifest(&new_bundle, &manifest);

    let out_db = dir.path().join("dup-art.db");
    let out_art = dir.path().join("dup-art-dir");
    let err = restore_bundle(BundleRestoreOptions {
        from: &new_bundle,
        to: &out_db,
        manifests_to: None,
        artifacts_to: Some(&out_art),
        repo_to: None,
        verify_key: None,
    })
    .unwrap_err();
    assert!(
        matches!(err, BundleError::InventoryDisagreement { ref detail } if detail.contains("duplicate artifact digest")),
        "{err:?}"
    );
    assert!(!out_db.exists() && !out_art.exists());

    let report = prune_keep_last_1(backups, false);
    assert_eq!(report.kept.len(), 1);
    assert_eq!(report.kept[0].name, "b-old");
    assert_eq!(report.removed_count, 0);
    assert!(old_bundle.exists());

    // Duplicate artifact path with different digest is also refused.
    let dup_art_path = dir.path().join("dup-art-path");
    copy_tree(&old_bundle, &dup_art_path);
    let mut m_art_path = read_bundle_manifest(&dup_art_path).unwrap();
    let mut second = m_art_path.artifacts[0].clone();
    second.sha256 = "0".repeat(64);
    m_art_path.artifacts.push(second);
    rewrite_bundle_manifest(&dup_art_path, &m_art_path);
    let err = restore_expect_err(&dup_art_path, &dir.path().join("dup-art-path.db"));
    assert!(
        matches!(err, BundleError::InventoryDisagreement { ref detail } if detail.contains("duplicate artifact path")),
        "{err:?}"
    );

    // Duplicate manifest run_id and duplicate manifest path on a 2-run bundle.
    let db2 = dir.path().join("two.db");
    plant_cited_run(&db2, "run-a", &[], &[]);
    plant_cited_run(&db2, "run-b", &[], &[]);
    let store2 = Store::open_read_only(&db2).unwrap();
    let two_bundle = dir.path().join("two-bundle");
    take_bundle_at(&store2, &two_bundle, "2026-12-01T10:00:00Z", None, None);

    let dup_run = dir.path().join("dup-run");
    copy_tree(&two_bundle, &dup_run);
    let mut m_run = read_bundle_manifest(&dup_run).unwrap();
    m_run.manifests[1] = ManifestEntry {
        run_id: m_run.manifests[0].run_id.clone(),
        file: m_run.manifests[1].file.clone(),
    };
    rewrite_bundle_manifest(&dup_run, &m_run);
    let err = restore_expect_err(&dup_run, &dir.path().join("dup-run.db"));
    assert!(
        matches!(err, BundleError::InventoryDisagreement { ref detail } if detail.contains("duplicate manifest entry")),
        "{err:?}"
    );

    let dup_mpath = dir.path().join("dup-mpath");
    copy_tree(&two_bundle, &dup_mpath);
    let mut m_path = read_bundle_manifest(&dup_mpath).unwrap();
    m_path.manifests[1].file = m_path.manifests[0].file.clone();
    rewrite_bundle_manifest(&dup_mpath, &m_path);
    let err = restore_expect_err(&dup_mpath, &dir.path().join("dup-mpath.db"));
    assert!(
        matches!(err, BundleError::InventoryDisagreement { ref detail } if detail.contains("duplicate manifest path")),
        "{err:?}"
    );
}

#[test]
fn legacy_drill_reads_inventory_once_from_exact_staged_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (store0, store1) = seed_zero_and_one_stores(dir.path());
    let b0 = dir.path().join("legacy-0");
    store_backup(
        &store0,
        BackupOptions {
            to: &b0,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();

    let b1 = dir.path().join("legacy-1");
    store_backup(
        &store1,
        BackupOptions {
            to: &b1,
            now: "2026-12-02T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();

    let work = dir.path().join("work-legacy");
    copy_tree(&b0, &work);
    let drill_out = dir.path().join("drill-out");
    let report = run_restore_drill_with(
        &work,
        Some(&drill_out),
        None,
        &mut || {
            fs::copy(b1.join(INVENTORY_FILE), work.join(INVENTORY_FILE)).unwrap();
            fs::copy(b1.join(SNAPSHOT_FILE), work.join(SNAPSHOT_FILE)).unwrap();
        },
        &mut || {
            fs::remove_file(work.join(INVENTORY_FILE)).unwrap();
        },
    )
    .unwrap();
    assert_eq!(report.recovery_point.runs, 1);
    assert_eq!(report.runs.len(), 1);
    assert_eq!(report.runs[0].run_id, "run-one");
}

#[test]
fn restore_stages_git_bundle_before_publish_and_rolls_back_on_concurrent_sidecars() {
    let dir = tempfile::tempdir().unwrap();
    let (template, _, _) = build_full_bundle(&dir.path().join("seed"));

    // 1. Removing from/git/objects.bundle after verification MUST NOT break --repo-to.
    let src = dir.path().join("src-git-remove");
    copy_tree(&template, &src);
    let to_ok = dir.path().join("ok.db");
    let repo_ok = dir.path().join("ok.git");
    let report = restore_bundle_with(
        BundleRestoreOptions {
            from: &src,
            to: &to_ok,
            manifests_to: None,
            artifacts_to: None,
            repo_to: Some(&repo_ok),
            verify_key: None,
        },
        &mut || {
            fs::remove_file(src.join("git/objects.bundle")).unwrap();
        },
    )
    .unwrap();
    assert!(to_ok.is_file());
    assert!(repo_ok.is_dir());
    assert!(report.git_refs_restored >= 1);

    // 2. Concurrent <to>-wal appearing before publication refuses before publishing --to.
    let to_pre_wal = dir.path().join("pre-wal.db");
    let wal_pre = PathBuf::from(format!("{}-wal", to_pre_wal.display()));
    let pre_err = restore_bundle_with(
        BundleRestoreOptions {
            from: &template,
            to: &to_pre_wal,
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        },
        &mut || {
            fs::write(&wal_pre, b"concurrent-wal").unwrap();
        },
    )
    .unwrap_err();
    assert!(
        matches!(pre_err, BundleError::Backup(BackupError::RestoreDestinationExists(ref p)) if p == &wal_pre),
        "{pre_err:?}"
    );
    assert!(!to_pre_wal.exists());

    // 3. Concurrent <to>-wal appearing during publish/sync rolls back --to!
    let staged = dir.path().join("staged-sidecar.db");
    fs::write(&staged, b"snapshot-bytes").unwrap();
    let dest = dir.path().join("post-wal.db");
    let wal_post = PathBuf::from(format!("{}-wal", dest.display()));
    let post_err = publish_and_sync_journal(&staged, &dest, &mut |_parent| {
        assert!(dest.is_file(), "dest exists before post-publish rollback");
        fs::write(&wal_post, b"concurrent-wal-during-sync").unwrap();
        Ok(())
    })
    .unwrap_err();
    assert!(
        matches!(post_err, BundleError::Backup(BackupError::RestoreDestinationExists(ref p)) if p == &wal_post),
        "{post_err:?}"
    );
    assert!(!dest.exists());

    // 4. If a concurrent writer atomically replaces `dest` with a different
    //    inode and creates `<dest>-wal` during sync, rollback must leave the
    //    writer's file intact while still refusing with RestoreDestinationExists.
    let staged_rep = dir.path().join("staged-replaced.db");
    fs::write(&staged_rep, b"snapshot-bytes").unwrap();
    let dest_rep = dir.path().join("post-replaced.db");
    let writer_tmp = dir.path().join("writer-tmp.db");
    let wal_rep = PathBuf::from(format!("{}-wal", dest_rep.display()));
    let writer_bytes = b"concurrent-writer-db";
    let rep_err = publish_and_sync_journal(&staged_rep, &dest_rep, &mut |_parent| {
        fs::write(&writer_tmp, writer_bytes).unwrap();
        fs::rename(&writer_tmp, &dest_rep).unwrap();
        fs::write(&wal_rep, b"writer-wal").unwrap();
        Ok(())
    })
    .unwrap_err();
    assert!(
        matches!(rep_err, BundleError::Backup(BackupError::RestoreDestinationExists(ref p)) if p == &wal_rep),
        "{rep_err:?}"
    );
    assert_eq!(fs::read(&dest_rep).unwrap(), writer_bytes);
}

#[test]
fn git_bundle_ref_comparison_uses_raw_bytes_not_lossy_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let (src, head_oid) = init_repo_with_commit(dir.path());
    git_cmd(
        &src,
        &["update-ref", "refs/forge/keep/alpha/X", &head_oid],
        None,
    )
    .unwrap();
    let bundle_path = dir.path().join("raw.bundle");
    git_cmd(
        &src,
        &[
            "bundle",
            "create",
            "--quiet",
            bundle_path.to_str().unwrap(),
            "refs/forge/keep/alpha/X",
        ],
        None,
    )
    .unwrap();

    let mut raw_bundle = fs::read(&bundle_path).unwrap();
    let needle = b"refs/forge/keep/alpha/X";
    let pos = raw_bundle
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("ref header bytes present in bundle");
    raw_bundle[pos + needle.len() - 1] = 0xff;
    let patched = dir.path().join("raw-0xff.bundle");
    fs::write(&patched, &raw_bundle).unwrap();

    let entry_fffd = GitBundleEntry {
        path: "git/objects.bundle".into(),
        bytes: raw_bundle.len() as u64,
        sha256: sha256_bytes(&raw_bundle),
        refs: vec![GitRefEntry {
            name: "refs/forge/keep/alpha/\u{fffd}".into(),
            oid: head_oid.clone(),
        }],
    };
    let dst1 = dir.path().join("dst1.git");
    fs::create_dir_all(&dst1).unwrap();
    let err = unbundle_and_check_refs(&dst1, &patched, &entry_fffd).unwrap_err();
    assert!(matches!(err, BundleError::GitRefMismatch { .. }), "{err:?}");

    let entry_empty = GitBundleEntry {
        refs: Vec::new(),
        ..entry_fffd
    };
    let dst2 = dir.path().join("dst2.git");
    fs::create_dir_all(&dst2).unwrap();
    let err2 = unbundle_and_check_refs(&dst2, &patched, &entry_empty).unwrap_err();
    assert!(
        matches!(err2, BundleError::UnlistedGitRef { .. }),
        "{err2:?}"
    );

    let parsed = parse_bundle_refs(b"aaaa refs/forge/one\r\nbbbb refs/forge/two\n\n");
    assert_eq!(
        parsed.get(b"refs/forge/one".as_slice()),
        Some(&b"aaaa".to_vec())
    );
    assert_eq!(
        parsed.get(b"refs/forge/two".as_slice()),
        Some(&b"bbbb".to_vec())
    );
    let dup_err = check_bundle_refs(
        &parsed,
        &[
            GitRefEntry {
                name: "refs/forge/one".into(),
                oid: "aaaa".into(),
            },
            GitRefEntry {
                name: "refs/forge/one".into(),
                oid: "aaaa".into(),
            },
        ],
    )
    .unwrap_err();
    assert!(
        matches!(dup_err, BundleError::InventoryDisagreement { ref detail } if detail.contains("duplicate git ref")),
        "{dup_err:?}"
    );
}

#[test]
fn collect_ignores_refs_forge_keep_directory_when_run_is_named_keep() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, head) = init_repo_with_commit(dir.path());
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
    assert!(repo.join(".git/refs/forge/keep").is_dir());

    let db = dir.path().join("keep.db");
    plant_cited_run(&db, "keep", &[], &[]);
    let store = Store::open_read_only(&db).unwrap();
    let out = dir.path().join("out-keep");
    let manifest = take_bundle_at(&store, &out, "2026-12-01T10:00:00Z", None, Some(&repo));
    assert!(manifest.unavailable_references.iter().any(|u| {
        u.kind == ReferenceKind::GitObject
            && u.run_id == "keep"
            && u.reference == "refs/forge/keep"
            && u.reason == UnavailableReason::MissingInRepository
    }));
}

#[test]
fn bundle_fs_and_inventory_agreement_edge_guards() {
    use std::os::unix::net::UnixListener;

    use super::super::bundle::{
        check_absent_or_empty_dir, dir_regular_bytes, open_regular_file, prepare_empty_dir,
        validate_relative_path, validate_run_id, verify_file_entry, FileEntry,
    };

    let dir = tempfile::tempdir().unwrap();

    // 1. check_absent_or_empty_dir & prepare_empty_dir branches.
    let empty_dir = dir.path().join("empty");
    fs::create_dir_all(&empty_dir).unwrap();
    check_absent_or_empty_dir(&empty_dir).unwrap();
    prepare_empty_dir(&empty_dir).unwrap();
    let nonempty = dir.path().join("nonempty");
    fs::create_dir_all(&nonempty).unwrap();
    fs::write(nonempty.join("f"), b"1").unwrap();
    assert!(matches!(
        check_absent_or_empty_dir(&nonempty),
        Err(BundleError::DestinationNotEmpty(_))
    ));
    let plain_file = dir.path().join("plain-file");
    fs::write(&plain_file, b"1").unwrap();
    assert!(matches!(
        check_absent_or_empty_dir(&plain_file),
        Err(BundleError::DestinationNotDirectory(_))
    ));
    assert!(matches!(
        check_absent_or_empty_dir(&plain_file.join("child")),
        Err(BundleError::Io(_))
    ));

    // 2. validate_run_id & validate_relative_path branches.
    for bad_id in ["", &*"a".repeat(129), ".", "..", "a..b", "a/b"] {
        assert!(
            matches!(validate_run_id(bad_id), Err(BundleError::UnsafeRunId(_))),
            "bad_id={bad_id:?}"
        );
    }
    for bad_rel in ["", "a\0b", "../x", "/abs", "./x"] {
        assert!(
            matches!(
                validate_relative_path(bad_rel),
                Err(BundleError::UnsafeRelativePath { .. })
            ),
            "bad_rel={bad_rel:?}"
        );
    }

    // 3. open_at_mapped UnreadableFile (Unix socket), ensure_regular_fd NotRegularFile (dir),
    //    read_bundle_manifest error pass-through, and open_verified_entry invalid hex.
    let sock_dir = dir.path().join("sock-bundle");
    fs::create_dir_all(&sock_dir).unwrap();
    let _sock = UnixListener::bind(sock_dir.join(BUNDLE_MANIFEST_FILE)).unwrap();
    assert!(matches!(
        read_bundle_manifest(&sock_dir),
        Err(BundleError::UnreadableFile { .. })
    ));
    let dir_manifest = dir.path().join("dir-manifest");
    fs::create_dir_all(dir_manifest.join(BUNDLE_MANIFEST_FILE)).unwrap();
    assert!(matches!(
        open_regular_file(&dir_manifest.join(BUNDLE_MANIFEST_FILE)),
        Err(BundleError::NotRegularFile(_))
    ));
    // Leaf symlink hits ELOOP (separate from intermediate dir ENOTDIR on Linux).
    let leaf_sym = dir.path().join("leaf-sym-manifest");
    fs::create_dir_all(&leaf_sym).unwrap();
    symlink(&plain_file, leaf_sym.join(BUNDLE_MANIFEST_FILE)).unwrap();
    assert!(matches!(
        read_bundle_manifest(&leaf_sym),
        Err(BundleError::SymlinkNotAllowed(_))
    ));
    // Malformed JSON in bundle.json hits InvalidBundleManifest.
    let bad_json_dir = dir.path().join("bad-json-bundle");
    fs::create_dir_all(&bad_json_dir).unwrap();
    fs::write(bad_json_dir.join(BUNDLE_MANIFEST_FILE), b"{not-json").unwrap();
    assert!(matches!(
        read_bundle_manifest(&bad_json_dir),
        Err(BundleError::InvalidBundleManifest { .. })
    ));
    assert!(matches!(
        verify_file_entry(
            dir.path(),
            &FileEntry {
                path: "x".into(),
                bytes: 0,
                sha256: "not-hex".into(),
            },
            16,
        ),
        Err(BundleError::EntryChecksumMismatch { ref found, .. }) if found == "<invalid-expected-digest>"
    ));

    // 4. dir_regular_bytes ignores symlinks and non-regular entries (FIFOs).
    let acc_dir = dir.path().join("acc");
    fs::create_dir_all(&acc_dir).unwrap();
    fs::write(acc_dir.join("real"), b"12345").unwrap();
    symlink(acc_dir.join("real"), acc_dir.join("sym")).unwrap();
    let fifo = acc_dir.join("pipe");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    assert_eq!(dir_regular_bytes(&acc_dir).unwrap(), 5);
}

#[test]
fn inventory_agreement_and_manifest_count_disagreements_are_refused() {
    use super::super::bundle::parse_journal_inventory;

    let dir = tempfile::tempdir().unwrap();
    // 5. parse_journal_inventory v1 format + unknown format.
    let v1_inv_json = minimal_inventory_json("brokkr.journal-backup.v1", false);
    assert_eq!(
        parse_journal_inventory(v1_inv_json.as_bytes(), &dir.path().join(INVENTORY_FILE))
            .unwrap()
            .format,
        "brokkr.journal-backup.v1"
    );
    let bad_inv_json = minimal_inventory_json("brokkr.journal-backup.v99", true);
    assert!(matches!(
        parse_journal_inventory(bad_inv_json.as_bytes(), &dir.path().join(INVENTORY_FILE)),
        Err(BundleError::InvalidJournalInventory { ref detail, .. }) if detail.contains("unknown journal inventory format")
    ));

    // 6. verify_inventory_agreement & verify_manifests disagreement branches.
    let (template, _, _) = build_full_bundle(&dir.path().join("inv-seed"));

    // 6a. journal_inventory_format mismatch
    let d_fmt = dir.path().join("inv-fmt");
    copy_tree(&template, &d_fmt);
    let mut m = read_bundle_manifest(&d_fmt).unwrap();
    m.journal_inventory_format = "brokkr.journal-backup.v1".into();
    rewrite_bundle_manifest(&d_fmt, &m);
    assert!(matches!(
        restore_expect_err(&d_fmt, &dir.path().join("o1.db")),
        BundleError::InventoryDisagreement { ref detail } if detail.contains("format")
    ));

    // 6b. snapshot bytes mismatch & snapshot sha256 mismatch
    let d_bytes = dir.path().join("inv-bytes");
    copy_tree(&template, &d_bytes);
    let mut m = read_bundle_manifest(&d_bytes).unwrap();
    m.snapshot.bytes += 1;
    rewrite_bundle_manifest(&d_bytes, &m);
    assert!(matches!(
        restore_expect_err(&d_bytes, &dir.path().join("o2.db")),
        BundleError::InventoryDisagreement { ref detail } if detail.contains("snapshot size or sha256")
    ));

    let d_sha = dir.path().join("inv-sha");
    copy_tree(&template, &d_sha);
    let mut m = read_bundle_manifest(&d_sha).unwrap();
    m.snapshot.sha256 = "0".repeat(64);
    rewrite_bundle_manifest(&d_sha, &m);
    assert!(matches!(
        restore_expect_err(&d_sha, &dir.path().join("o3.db")),
        BundleError::InventoryDisagreement { ref detail } if detail.contains("snapshot size or sha256")
    ));

    // 6c. boundary mismatch
    let d_bnd = dir.path().join("inv-bnd");
    copy_tree(&template, &d_bnd);
    let mut m = read_bundle_manifest(&d_bnd).unwrap();
    m.boundary.events += 1;
    rewrite_bundle_manifest(&d_bnd, &m);
    assert!(matches!(
        restore_expect_err(&d_bnd, &dir.path().join("o4.db")),
        BundleError::InventoryDisagreement { ref detail } if detail.contains("snapshot boundary")
    ));

    // 6d. manifest count mismatch
    let d_mc = dir.path().join("inv-mc");
    copy_tree(&template, &d_mc);
    let mut m = read_bundle_manifest(&d_mc).unwrap();
    m.manifests.clear();
    rewrite_bundle_manifest(&d_mc, &m);
    assert!(matches!(
        restore_expect_err(&d_mc, &dir.path().join("o5.db")),
        BundleError::InventoryDisagreement { ref detail } if detail.contains("manifest count")
    ));
}

const BACKUP_UMASK_ROLE: &str = "BROKKR_BACKUP_UMASK_000_ROLE";

fn mode_bits(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

fn assert_all_staging_modes_0700_0600() {
    let dir = tempfile::tempdir().unwrap();
    let (bundle, _, _) = build_full_bundle(&dir.path().join("seed"));

    // Direct private tempdir helpers and DrillTarget::open(None)
    let td_in = private_tempdir_in(dir.path(), ".brokkr-test-in-").unwrap();
    assert_eq!(mode_bits(td_in.path()), 0o700);
    let td_sys = private_tempdir(".brokkr-test-sys-").unwrap();
    assert_eq!(mode_bits(td_sys.path()), 0o700);
    let drill_target = DrillTarget::open(None).unwrap();
    assert_eq!(mode_bits(&drill_target.root), 0o700);

    // collect::take_bundle_with staging directory
    let collect_db = dir.path().join("collect.db");
    plant_cited_run(&collect_db, "collect-run", &[], &[]);
    let collect_store = Store::open_read_only(&collect_db).unwrap();
    let collect_out = dir.path().join("collect-out");
    let mut collect_stage_checked = false;
    take_bundle_with(
        &collect_store,
        BundleOptions {
            to: &collect_out,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
        &mut |staged, _dest| {
            if let Some(parent) = staged.parent() {
                if parent != collect_out {
                    let mut cur = parent;
                    while cur.parent() != Some(collect_out.as_path()) && cur.parent().is_some() {
                        cur = cur.parent().unwrap();
                    }
                    if cur.parent() == Some(collect_out.as_path()) {
                        assert_eq!(mode_bits(cur), 0o700, "collect stage dir must be 0700");
                        collect_stage_checked = true;
                    }
                }
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(collect_stage_checked);

    // stage_legacy_journal staging dir (0700) + staged journal.db (0600)
    let legacy_dir = dir.path().join("legacy-src");
    store_backup(
        &collect_store,
        BackupOptions {
            to: &legacy_dir,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();
    let staged_legacy =
        stage_legacy_journal(&legacy_dir, &dir.path().join("legacy-dest.db")).unwrap();
    assert_eq!(
        mode_bits(staged_legacy.staged_db.parent().unwrap()),
        0o700,
        "legacy restore stage dir must be 0700"
    );
    assert_eq!(
        mode_bits(&staged_legacy.staged_db),
        0o600,
        "legacy staged journal.db must be 0600"
    );

    assert_restore_and_retention_staging_modes(dir.path(), &bundle);
}

fn record_stage_modes(label: &str, staged_file: &Path, count: &mut usize) {
    assert_eq!(
        mode_bits(staged_file.parent().unwrap()),
        0o700,
        "{label} stage dir for {staged_file:?} must be 0700"
    );
    assert_eq!(
        mode_bits(staged_file),
        0o600,
        "{label} staged file {staged_file:?} must be 0600"
    );
    *count += 1;
}

fn assert_restore_and_retention_staging_modes(root: &Path, bundle: &Path) {
    let restored_db = root.join("restored-0700.db");
    let mut restore_stages = 0usize;
    restore_bundle_with_seams(
        BundleRestoreOptions {
            from: bundle,
            to: &restored_db,
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        },
        &mut || {},
        &mut probe_case_insensitive,
        &mut |staged_file| record_stage_modes("restore", staged_file, &mut restore_stages),
    )
    .unwrap();
    assert_eq!(
        restore_stages, 2,
        "must observe both journal and git stages"
    );
    assert_eq!(mode_bits(&restored_db), 0o600);

    let mut retention_stages = 0usize;
    verify_bundle_for_retention_with(bundle, &mut |staged_file| {
        record_stage_modes("retention", staged_file, &mut retention_stages);
    })
    .unwrap();
    assert_eq!(retention_stages, 2, "must observe both retention stages");
}

#[test]
#[ignore = "played only when staging_directories_are_0700_and_staged_db_0600_under_umask_000 re-executes this binary"]
fn umask_000_staging_role() {
    if std::env::var_os(BACKUP_UMASK_ROLE).is_none() {
        return;
    }
    rustix::process::umask(rustix::fs::Mode::from_bits_truncate(0o000));
    assert_all_staging_modes_0700_0600();
}

#[test]
fn staging_directories_are_0700_and_staged_db_0600_under_umask_000() {
    assert_all_staging_modes_0700_0600();
    let exact = "verbs::backup::tests::hardening::umask_000_staging_role";
    let seen = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", exact, "--ignored"])
        .env(BACKUP_UMASK_ROLE, "1")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&seen.stdout);
    let err = String::from_utf8_lossy(&seen.stderr);
    assert!(seen.status.success(), "stdout={out}\nstderr={err}");
    assert!(out.contains("1 passed"), "the role must run: {out}");
}

#[test]
fn oversized_inventory_in_bundle_rejected_by_restore_and_retention() {
    let dir = tempfile::tempdir().unwrap();
    let (old_bundle, new_bundle) = make_two_bundles(dir.path());
    let backups = old_bundle.parent().unwrap();

    // Pad b-new/inventory.json with JSON whitespace to INVENTORY_MAX_BYTES + 1
    // and update bundle.json's declared size and sha256 to match.
    let inv_path = new_bundle.join(INVENTORY_FILE);
    let mut inv_bytes = fs::read(&inv_path).unwrap();
    inv_bytes.resize(MANIFEST_MAX_BYTES as usize + 1, b' ');
    fs::write(&inv_path, &inv_bytes).unwrap();
    let mut manifest = read_bundle_manifest(&new_bundle).unwrap();
    manifest.journal_inventory.bytes = inv_bytes.len() as u64;
    manifest.journal_inventory.sha256 = sha256_bytes(&inv_bytes);
    rewrite_bundle_manifest(&new_bundle, &manifest);

    // 1. Restore rejects as Backup(InventoryTooLarge) and leaves --to absent.
    let out_db = dir.path().join("oversized-inv-restore.db");
    let err = restore_expect_err(&new_bundle, &out_db);
    assert!(
        matches!(
            err,
            BundleError::Backup(BackupError::InventoryTooLarge { bound, .. })
                if bound == MANIFEST_MAX_BYTES
        ),
        "expected InventoryTooLarge, got {err:?}"
    );
    assert!(!out_db.exists());

    // 2. Retention (--keep-last 1) rejects b-new as IncompleteBackup (citing
    //    the 16 MiB bound) and NEVER displaces valid conforming b-old.
    let report = prune_backups(
        backups,
        RetentionPolicy {
            keep_last: Some(1),
            max_age_days: None,
            max_total_bytes: None,
        },
        "2026-12-05T00:00:00Z",
        false,
    )
    .unwrap();
    assert_eq!(report.kept.len(), 1, "{report:?}");
    assert_eq!(report.kept[0].name, "b-old");
    assert_eq!(report.removed_count, 0);
    assert!(old_bundle.exists(), "valid b-old must not be displaced");
    assert!(report.skipped.iter().any(|s| {
        s.name == "b-new"
            && s.reason == SkippedReason::IncompleteBackup
            && s.detail.contains(&MANIFEST_MAX_BYTES.to_string())
    }));

    // 3. Non-FileTooLarge errors on inventory.json (e.g. missing file) pass through unchanged.
    fs::remove_file(&inv_path).unwrap();
    let missing_err = restore_expect_err(&new_bundle, &dir.path().join("missing-inv.db"));
    assert!(
        matches!(missing_err, BundleError::MissingBundleEntry(ref p) if p == &inv_path),
        "{missing_err:?}"
    );

    // 4. verify_file_entry caps strictly at max_bytes even when entry.bytes is larger.
    let small_root = dir.path().join("bound-check");
    fs::create_dir_all(&small_root).unwrap();
    fs::write(small_root.join("f.json"), b"0123456789").unwrap();
    let bound_err = super::super::bundle::verify_file_entry(
        &small_root,
        &super::super::bundle::FileEntry {
            path: "f.json".into(),
            bytes: 10,
            sha256: sha256_bytes(b"0123456789"),
        },
        5,
    )
    .unwrap_err();
    assert!(
        matches!(bound_err, BundleError::FileTooLarge { bound: 5, .. }),
        "{bound_err:?}"
    );
}

#[test]
fn bundle_drill_reads_bundle_manifest_once_and_never_mismatches_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (store0, store1) = seed_zero_and_one_stores(dir.path());
    let b0 = dir.path().join("bundle-0");
    take_bundle_at(&store0, &b0, "2026-12-01T10:00:00Z", None, None);
    let b1 = dir.path().join("bundle-1");
    take_bundle_at(&store1, &b1, "2026-12-02T10:00:00Z", None, None);

    // 1. Swapping 0-run -> 1-run before restore_bundle_with_manifest runs must
    //    restore AND verify the 1-run bundle (never reporting 0 runs for a 1-run DB).
    let work1 = dir.path().join("work-swap-before");
    copy_tree(&b0, &work1);
    let drill1 = dir.path().join("drill-1");
    let report1 = run_restore_drill_with(
        &work1,
        Some(&drill1),
        None,
        &mut || {
            fs::remove_dir_all(&work1).unwrap();
            copy_tree(&b1, &work1);
        },
        &mut || {},
    )
    .unwrap();
    assert_eq!(report1.recovery_point.runs, 1);
    assert_eq!(report1.runs.len(), 1);
    assert_eq!(report1.runs[0].run_id, "run-one");
    let b0_bytes = dir_regular_bytes(&b0).unwrap();
    let b1_bytes = dir_regular_bytes(&b1).unwrap();
    assert_ne!(b0_bytes, b1_bytes);
    assert_eq!(
        report1.total_bundle_bytes, b1_bytes,
        "total_bundle_bytes must reflect the verified bundle, not the pre-swap directory"
    );

    // 2. Removing bundle.json right after verify_bundle_files (before staging
    //    journal.db) still succeeds with 0 verified runs because drill never
    //    re-reads bundle.json.
    let work2 = dir.path().join("work-remove-after");
    copy_tree(&b0, &work2);
    let drill2 = dir.path().join("drill-2");
    let report2 = run_restore_drill_with(&work2, Some(&drill2), None, &mut || {}, &mut || {
        fs::remove_file(work2.join(BUNDLE_MANIFEST_FILE)).unwrap();
    })
    .unwrap();
    assert_eq!(report2.recovery_point.runs, 0);
    assert!(report2.runs.is_empty());

    // 3. Swapping journal.db to 1-run after verify_bundle_files read 0-run
    //    bundle.json fails closed rather than publishing a mismatched DB.
    let work3 = dir.path().join("work-swap-db-after");
    copy_tree(&b0, &work3);
    let drill3 = dir.path().join("drill-3");
    let err = run_restore_drill_with(&work3, Some(&drill3), None, &mut || {}, &mut || {
        fs::copy(b1.join(SNAPSHOT_FILE), work3.join(SNAPSHOT_FILE)).unwrap();
    })
    .unwrap_err();
    assert!(
        matches!(
            err,
            BundleError::Backup(
                BackupError::SizeMismatch { .. } | BackupError::ChecksumMismatch { .. }
            )
        ),
        "{err:?}"
    );
    assert!(!drill3.join(SNAPSHOT_FILE).exists());
}

#[test]
fn restore_refuses_case_colliding_outputs_before_publishing_journal() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        probe_case_insensitive(&dir.path().join("nonexistent-probe")),
        "unprobeable dir must fail closed (true)"
    );
    if probe_case_insensitive(dir.path()) {
        // Default macOS APFS cannot materialize both `Alpha.manifest.json` and
        // `alpha.manifest.json` in one directory; pure collision checks run
        // unconditionally in `find_case_collision_catches_exact_and_ref_prefix_conflicts`.
        return;
    }

    // Build a recovery bundle containing runs "Alpha" and "alpha", both anchored in Git.
    let db = dir.path().join("case.db");
    plant_cited_run(&db, "Alpha", &[], &[]);
    plant_cited_run(&db, "alpha", &[], &[]);
    let store = Store::open_read_only(&db).unwrap();
    let (repo, _) = init_repo_with_commit(&dir.path().join("repo"));
    brokkr_runtime::anchor(&store, &repo, "Alpha").unwrap();
    brokkr_runtime::anchor(&store, &repo, "alpha").unwrap();
    let bundle = dir.path().join("bundle");
    take_bundle(
        &store,
        BundleOptions {
            to: &bundle,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: Some(&repo),
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap();

    // 1. Simulated case-insensitive FS refuses --manifests-to BEFORE publishing --to,
    //    and probes an already-existing empty destination dir itself (e.g. a mountpoint).
    let to_path = dir.path().join("restored.db");
    let manifests_to = dir.path().join("manifests-out");
    fs::create_dir(&manifests_to).unwrap();
    let mut probed_dir: Option<PathBuf> = None;
    let err = restore_bundle_with_seams(
        BundleRestoreOptions {
            from: &bundle,
            to: &to_path,
            manifests_to: Some(&manifests_to),
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        },
        &mut || {},
        &mut |dir_probed| {
            probed_dir = Some(dir_probed.to_path_buf());
            true
        },
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(
        probed_dir.as_deref(),
        Some(fs::canonicalize(&manifests_to).unwrap().as_path()),
        "case probe must inspect existing empty destination dir itself"
    );
    assert!(
        matches!(
            err,
            BundleError::CaseCollision {
                ref destination,
                ref first,
                ref second,
            } if destination == &manifests_to
                && first.eq_ignore_ascii_case("alpha")
                && second.eq_ignore_ascii_case("alpha")
                && first != second
        ),
        "{err:?}"
    );
    assert!(
        !err.to_string().contains("  "),
        "error message must not contain collapsed/stray spaces: {err}"
    );
    assert!(!to_path.exists(), "--to must NOT be published on collision");
    assert!(fs::read_dir(&manifests_to).unwrap().next().is_none());

    assert_case_collision_repo_and_sensitive_retry(&bundle, &to_path, &manifests_to, dir.path());
}

fn assert_case_collision_repo_and_sensitive_retry(
    bundle: &Path,
    to_path: &Path,
    manifests_to: &Path,
    root: &Path,
) {
    // 2. Simulated case-insensitive FS refuses --repo-to BEFORE publishing --to.
    let repo_to = root.join("repo-out.git");
    let (first, second) = expect_repo_case_collision(bundle, to_path, &repo_to);
    assert!(
        first.eq_ignore_ascii_case("refs/forge/alpha")
            && second.eq_ignore_ascii_case("refs/forge/alpha")
            && first != second,
        "({first}, {second})"
    );
    assert!(
        !to_path.exists(),
        "--to must NOT be published on repo collision"
    );
    assert!(!repo_to.exists());

    // 3. Retry on a case-sensitive FS succeeds cleanly on the exact same --to path.
    let report = restore_bundle_with_seams(
        BundleRestoreOptions {
            from: bundle,
            to: to_path,
            manifests_to: Some(manifests_to),
            artifacts_to: None,
            repo_to: Some(&repo_to),
            verify_key: None,
        },
        &mut || {},
        &mut |_| false,
        &mut |_| {},
    )
    .unwrap()
    .report;
    assert!(to_path.is_file());
    assert_eq!(report.manifests_restored, 2);
    assert_eq!(report.git_refs_restored, 2);
}

#[test]
fn consecutive_same_seq_reanchors_pass_backup_restore_and_prune_pinning_tip_nearest() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("reanchor.db");
    plant_cited_run(&db, "alpha", &[], &[]);
    let store = Store::open_read_only(&db).unwrap();
    let (repo, _) = init_repo_with_commit(&dir.path().join("repo"));

    // Anchor twice at the exact same seq through `brokkr_runtime::anchor`
    // (just like running `brokkr journal anchor` twice or conclusion re-anchoring).
    let oid_first = brokkr_runtime::anchor(&store, &repo, "alpha").unwrap();
    let oid_second = brokkr_runtime::anchor(&store, &repo, "alpha").unwrap();
    assert_ne!(oid_first, oid_second);
    let tree = git_cmd(&repo, &["rev-parse", "refs/forge/alpha^{tree}"], None)
        .unwrap()
        .trim()
        .to_owned();

    // 1. Backup with --repo succeeds and pins the tip-nearest matching commit (oid_second).
    let backups = dir.path().join("backups");
    let bundle = backups.join("b-reanchor");
    let manifest = take_bundle_at(&store, &bundle, "2026-12-01T10:00:00Z", None, Some(&repo));
    let git = manifest.git.as_ref().expect("git bundle must be present");
    let pinned = git
        .refs
        .iter()
        .find(|r| r.name == "refs/forge/alpha")
        .expect("refs/forge/alpha must be bundled");
    assert_eq!(
        pinned.oid, oid_second,
        "must pin the tip-nearest (newest) matching commit, not the older parent"
    );

    // 2. Restore with --repo-to succeeds and restores oid_second.
    let to_db = dir.path().join("restored.db");
    let repo_to = dir.path().join("restored.git");
    let restored = restore_bundle(BundleRestoreOptions {
        from: &bundle,
        to: &to_db,
        manifests_to: None,
        artifacts_to: None,
        repo_to: Some(&repo_to),
        verify_key: None,
    })
    .unwrap();
    assert_eq!(restored.git_refs_restored, 1);
    assert_eq!(
        git_cmd(&repo_to, &["rev-parse", "refs/forge/alpha"], None)
            .unwrap()
            .trim(),
        oid_second
    );

    assert_reanchor_prune_and_reversed_refusal(
        &store,
        &repo,
        &backups,
        &tree,
        &oid_second,
        dir.path(),
    );
}

fn assert_reanchor_prune_and_reversed_refusal(
    store: &Store,
    repo: &Path,
    backups: &Path,
    tree: &str,
    oid_second: &str,
    root: &Path,
) {
    // 3. Prune accepts the re-anchored bundle as valid (kept, not skipped).
    let prune = prune_backups(
        backups,
        RetentionPolicy {
            keep_last: Some(1),
            max_age_days: None,
            max_total_bytes: None,
        },
        "2026-12-05T00:00:00Z",
        true,
    )
    .unwrap();
    assert_eq!(prune.kept.len(), 1, "{prune:?}");
    assert!(prune.skipped.is_empty(), "{prune:?}");

    // 4. Descending reversal (parent seq > child seq) is STILL refused.
    let events = store.load("alpha").unwrap();
    let seq1 = events[0].seq;
    let h1 = events[0].event_hash.clone();
    let rev_msg = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "alpha",
        "seq": seq1,
        "journal_head_hash": h1,
    })
    .to_string();
    let reversed_tip = git_cmd(
        repo,
        &["commit-tree", tree, "-p", oid_second],
        Some(&rev_msg),
    )
    .unwrap()
    .trim()
    .to_owned();
    git_cmd(
        repo,
        &["update-ref", "refs/forge/alpha", &reversed_tip],
        None,
    )
    .unwrap();
    let err = take_bundle(
        store,
        BundleOptions {
            to: &root.join("b-reversed"),
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: Some(repo),
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            BundleError::AnchorVerificationFailed { ref run_id, ref detail }
                if run_id == "alpha" && detail.contains("non-monotonic anchor history")
        ),
        "{err:?}"
    );
}

#[test]
fn find_case_collision_catches_exact_and_ref_prefix_conflicts() {
    let sha = "a".repeat(40);
    let keep_child = format!("refs/forge/keep/run/{sha}");

    // Exact case-folded duplicate.
    assert_eq!(
        find_case_collision(["Alpha", "alpha"]),
        Some(("Alpha".into(), "alpha".into()))
    );
    // File ref before descendant directory ref, even with lexicographically
    // intervening '-' entry (`keep-2` sorts between `keep` and `keep/`).
    assert_eq!(
        find_case_collision(["refs/forge/KEEP", "refs/forge/keep-2", keep_child.as_str()]),
        Some(("refs/forge/KEEP".into(), keep_child.clone()))
    );
    // Descendant directory ref before file ref.
    assert_eq!(
        find_case_collision([keep_child.as_str(), "refs/forge/KEEP"]),
        Some((keep_child.clone(), "refs/forge/KEEP".into()))
    );
    // Shared non-slash prefix and sibling refs under the same folded directory do not collide.
    assert_eq!(
        find_case_collision(["refs/forge/keep", "refs/forge/keeper"]),
        None
    );
    assert_eq!(
        find_case_collision(["refs/forge/keep/a/1", "refs/forge/KEEP/b/2"]),
        None
    );

    // Cross-platform check through `check_output_case_collisions_with` using an
    // in-memory BundleManifest (no case-colliding files materialized on disk).
    let dir = tempfile::tempdir().unwrap();
    let (bundle, _, _) = build_full_bundle(&dir.path().join("seed"));
    let mut manifest = read_bundle_manifest(&bundle).unwrap();
    manifest.git = Some(GitBundleEntry {
        path: "git/objects.bundle".into(),
        bytes: 1,
        sha256: "0".repeat(64),
        refs: vec![
            GitRefEntry {
                name: "refs/forge/KEEP".into(),
                oid: sha.clone(),
            },
            GitRefEntry {
                name: keep_child.clone(),
                oid: sha,
            },
        ],
    });
    let to = dir.path().join("out.db");
    let repo_to = dir.path().join("repo.git");
    let err = check_output_case_collisions_with(
        &BundleRestoreOptions {
            from: &bundle,
            to: &to,
            manifests_to: None,
            artifacts_to: None,
            repo_to: Some(&repo_to),
            verify_key: None,
        },
        &manifest,
        &mut |_| true,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            BundleError::CaseCollision {
                ref destination,
                ref first,
                ref second,
            } if destination == &repo_to
                && first == "refs/forge/KEEP"
                && second == &keep_child
        ),
        "{err:?}"
    );
}

#[test]
fn restore_refuses_case_folded_ref_prefix_collision_before_publishing_journal() {
    let dir = tempfile::tempdir().unwrap();
    if probe_case_insensitive(dir.path()) {
        // Default macOS APFS cannot hold loose refs `refs/forge/KEEP` and
        // `refs/forge/keep/run/<sha>` simultaneously; `find_case_collision_catches_exact_and_ref_prefix_conflicts`
        // still covers the full detection path on case-insensitive filesystems.
        return;
    }
    let db = dir.path().join("prefix.db");
    let (repo, head_oid) = init_repo_with_commit(&dir.path().join("repo"));
    plant_cited_run(&db, "KEEP", &[], &[]);
    plant_cited_run(&db, "run", &[], &[head_oid.as_str()]);
    let store = Store::open_read_only(&db).unwrap();
    brokkr_runtime::anchor(&store, &repo, "KEEP").unwrap();
    let keep_ref = format!("refs/forge/keep/run/{head_oid}");
    let bundle = dir.path().join("bundle");
    let manifest = take_bundle_at(&store, &bundle, "2026-12-01T10:00:00Z", None, Some(&repo));
    let bundled_refs: Vec<&str> = manifest
        .git
        .as_ref()
        .unwrap()
        .refs
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert!(
        bundled_refs.contains(&"refs/forge/KEEP"),
        "{bundled_refs:?}"
    );
    assert!(
        bundled_refs.contains(&keep_ref.as_str()),
        "{bundled_refs:?}"
    );

    let to_path = dir.path().join("restored.db");
    let repo_to = dir.path().join("repo-out.git");
    let (first, second) = expect_repo_case_collision(&bundle, &to_path, &repo_to);
    assert!(
        (first == "refs/forge/KEEP" && second == keep_ref)
            || (first == keep_ref && second == "refs/forge/KEEP"),
        "({first}, {second})"
    );
    assert!(
        !to_path.exists(),
        "--to must not be published on ref prefix collision"
    );
    assert!(!repo_to.exists());
}

#[test]
fn take_bundle_rejects_oversized_pinned_manifest_and_matches_inventory_bound() {
    assert_eq!(INVENTORY_MAX_BYTES, 16 * 1024 * 1024);
    assert_eq!(MANIFEST_MAX_BYTES, INVENTORY_MAX_BYTES);

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("huge.db");
    let mut store = Store::open(&db).unwrap();
    let huge_manifest = json!({ "padding": "x".repeat(MANIFEST_MAX_BYTES as usize) });
    store
        .create_run("huge", "feature", "test", &huge_manifest)
        .unwrap();
    store
        .append_next(
            "huge",
            EventType::RunStarted,
            json!({ "feature": "feature", "manifest": {} }),
            None,
            None,
        )
        .unwrap();
    drop(store);

    let ro = Store::open_read_only(&db).unwrap();
    let bundle = dir.path().join("bundle");
    let err = take_bundle(
        &ro,
        BundleOptions {
            to: &bundle,
            now: "2026-12-01T10:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap_err();
    let expected_path = bundle.join("manifests").join("huge.manifest.json");
    assert!(
        matches!(
            err,
            BundleError::FileTooLarge { ref path, bound }
                if path == &expected_path && bound == MANIFEST_MAX_BYTES
        ),
        "{err:?}"
    );
    assert!(!bundle.join(BUNDLE_MANIFEST_FILE).exists());
    assert!(
        fs::read_dir(&bundle).unwrap().next().is_none(),
        "oversized manifest refusal must not emit a partial bundle"
    );
}

#[test]
fn bundle_error_display_pins_symlink_not_directory_and_case_collision_wording() {
    assert_eq!(
        BundleError::SymlinkNotAllowed(PathBuf::from("/tmp/link")).to_string(),
        "refused: '/tmp/link' is a symbolic link"
    );
    assert_eq!(
        BundleError::NotDirectory(PathBuf::from("/tmp/file")).to_string(),
        "refused: '/tmp/file' is not a directory"
    );
    assert_eq!(
        BundleError::CaseCollision {
            destination: PathBuf::from("/tmp/out"),
            first: "Alpha".into(),
            second: "alpha".into(),
        }
        .to_string(),
        "refused: restore destination '/tmp/out' is case-insensitive and entries 'Alpha' and 'alpha' would collide; nothing was written"
    );
    assert_eq!(
        BackupError::SymlinkNotAllowed(PathBuf::from("/tmp/inv")).to_string(),
        "refused: '/tmp/inv' is a symbolic link; backups must hold regular files"
    );
}
