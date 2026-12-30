//! `brokkr journal backup` and `brokkr journal restore` through their handlers (decision
//! 0100, the journal half of #431): a backup written from the journal the
//! house's rule resolves, an inventory this build reads, a restore that
//! keeps every run `inspect` reads and starts nothing, and each refusal by
//! name.

use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use brokkr_store::Store;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{backup, restore, BackupArgs, RestoreArgs};
use crate::cli_args::{InspectArgs, JournalArgs};
use crate::verbs::readouts;

fn at(db: &Path) -> JournalArgs {
    JournalArgs {
        realms: None,
        db: Some(db.to_path_buf()),
    }
}

/// The repo's fixture journals, read and never regenerated.
fn fixture(name: &str) -> (String, PathBuf, brokkr_store::ImportSidecar) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let journal = root
        .join("fixtures/journals")
        .join(format!("{name}.ndjson"));
    let ndjson = std::fs::read_to_string(&journal).unwrap();
    let manifest = serde_json::from_str(
        &std::fs::read_to_string(journal.with_extension("manifest.json")).unwrap(),
    )
    .unwrap();
    (ndjson, journal, manifest)
}

/// A source journal holding a completed run, a parked run and one still in
/// flight, every projection caught up.
fn source(dir: &Path) -> PathBuf {
    let db = dir.join("forge.db");
    let mut store = Store::open(&db).unwrap();
    store
        .create_run("in-flight", "feature", "test", &json!({"files": {}}))
        .unwrap();
    store
        .append_next(
            "in-flight",
            EventType::RunStarted,
            json!({"feature": "feature", "manifest": {}}),
            None,
            None,
        )
        .unwrap();
    store
        .append_next(
            "in-flight",
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    drop(store);
    let mut store = Store::open(&db).unwrap();
    for name in [
        "conclude-already-done-hand-built",
        "conclude-parked-hand-built",
    ] {
        let (ndjson, origin, manifest) = fixture(name);
        store.import_run(&ndjson, &manifest, &origin).unwrap();
    }
    db
}

/// `inspect --json`'s exact bytes for `run` in `db`.
fn inspected(workspace: &Path, db: &Path, run: &str) -> String {
    let mut out = Vec::new();
    let args = InspectArgs {
        run: run.into(),
        read: crate::tests::read_at(db, true),
        phase: None,
        seat: None,
        capability_call: None,
        repo: None,
    };
    readouts::inspect(workspace, args, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

/// Every regular file under `dir`, in name order.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .collect();
    found.sort();
    found
}

fn sha256(path: &Path) -> [u8; 32] {
    Sha256::digest(std::fs::read(path).unwrap()).into()
}

#[test]
fn a_backup_and_restore_keep_what_inspect_reads_and_start_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let db = source(dir.path());
    let backup_dir = dir.path().join("backup");
    backup(
        &workspace,
        BackupArgs {
            to: backup_dir.clone(),
            journal: at(&db),
            bundle: false,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: None,
            sign_key: None,
        },
    )
    .unwrap();
    let inventory: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(backup_dir.join("inventory.json")).unwrap())
            .unwrap();
    assert_eq!(
        inventory["format"],
        brokkr_store::backup::JOURNAL_BACKUP_FORMAT
    );
    assert_eq!(inventory["schemas"]["database"], 1);
    assert_eq!(inventory["schemas"]["queue"], 9);
    assert_eq!(
        inventory["schemas"]["projection"],
        brokkr_view::VIEW_VERSION as u64
    );
    assert_eq!(inventory["boundary"]["runs"], 3);
    assert!(inventory["snapshot"]["sha256"].as_str().unwrap().len() == 64);

    let restored_dir = dir.path().join("restored");
    std::fs::create_dir(&restored_dir).unwrap();
    let restored = restored_dir.join("journal.db");
    restore(RestoreArgs {
        from: backup_dir.clone(),
        to: restored.clone(),
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: None,
    })
    .unwrap();
    // A completed run, a parked one and one still in flight, each read
    // from both journals.
    let runs = [
        ("conclude-already-done-hand-built", "completed"),
        ("conclude-parked-hand-built", "awaiting_operator"),
        ("in-flight", "running"),
    ];
    for (run, state) in runs {
        let before = inspected(&workspace, &db, run);
        let after = inspected(&workspace, &restored, run);
        let before: serde_json::Value = serde_json::from_str(&before).unwrap();
        let after: serde_json::Value = serde_json::from_str(&after).unwrap();
        assert_eq!(
            before["summary"]["status"], state,
            "the fixture for {run} is not {state}"
        );
        assert_eq!(before, after, "inspect changed for {run}");
    }
    // Nothing launched: the restored journal is the only file beside it,
    // and reading it wrote nothing beside it either.
    assert_eq!(files_under(&restored_dir), vec![restored.clone()]);
    let bytes = sha256(&restored);
    for (run, _) in runs {
        inspected(&workspace, &restored, run);
    }
    assert_eq!(
        sha256(&restored),
        bytes,
        "inspect wrote to the restored journal"
    );
    // The advertised boundary is exactly what was restored.
    let restored_store = Store::open_read_only(&restored).unwrap();
    let mut events = 0usize;
    for (run, _) in runs {
        events += restored_store.load(run).unwrap().len();
    }
    assert_eq!(inventory["boundary"]["events"], events as u64);
}

mod bundle_tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use brokkr_core::canonical::sha256_bytes;
    use brokkr_core::envelope::EventType;
    use brokkr_store::backup::BackupError;
    use brokkr_store::Store;
    use serde_json::json;

    use super::super::bundle::{
        BundleError, BundleExclusion, BundleManifest, ReferenceKind, UnavailableReason,
        UnavailableReference, BUNDLE_MANIFEST_FILE, DEFAULT_MAX_ARTIFACT_BYTES, INVENTORY_FILE,
        SNAPSHOT_FILE,
    };
    use super::super::collect::{take_bundle, take_bundle_with, BundleOptions};
    use super::super::drill::run_restore_drill;
    use super::super::git::{git_cmd, parse_git_object_format};
    use super::super::restore::{restore_bundle, BundleRestoreOptions};
    use super::super::retention::{prune_backups, RemovalReason, RetentionPolicy, SkippedReason};
    use super::super::{restore, restore_drill, RestoreArgs, RestoreDrillArgs};

    const MISSING_DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MISSING_COMMIT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    pub(super) fn init_repo_with_commit(dir: &Path) -> (PathBuf, String) {
        init_repo_with_format(dir, "repo", "sha1")
    }

    pub(super) fn write_artifact(root: &Path, bytes: &[u8]) -> String {
        let digest = sha256_bytes(bytes);
        let dir = root.join("artifacts").join("sha256");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(&digest), bytes).unwrap();
        digest
    }

    pub(super) fn plant_cited_run(
        db: &Path,
        run_id: &str,
        artifact_digests: &[&str],
        git_heads: &[&str],
    ) {
        let manifest = json!({"engine": "0.17.0", "files": {"recipe.json": "abc"}});
        let mut store = Store::open(db).unwrap();
        store
            .create_run(run_id, "feature", "test", &manifest)
            .unwrap();
        let mut push = |kind, payload| {
            store
                .append_next(run_id, kind, payload, None, None)
                .unwrap();
        };
        push(
            EventType::RunStarted,
            json!({"feature": "feature", "manifest": manifest}),
        );
        push(EventType::PhaseEntered, json!({"phase": "work"}));
        push(
            EventType::EffectRequested,
            json!({"effect_id": "e1", "seat": "worker", "phase": "work"}),
        );
        push(
            EventType::EffectStarted,
            json!({"effect_id": "e1", "attempt_id": "a1", "driver": "d"}),
        );
        for (i, digest) in artifact_digests.iter().enumerate() {
            store
                .append_next(
                    run_id,
                    EventType::EffectCheckpointed,
                    json!({
                        "effect_id": "e1",
                        "attempt_id": "a1",
                        "checkpoint": {
                            "step": "seat-turn",
                            "tool": "lookup",
                            "capability": "library-docs",
                            "dialect": "cap-library-docs",
                            "call_id": format!("a1:b:{i}"),
                            "call_state": "succeeded",
                            "response_sha256": digest,
                        }
                    }),
                    None,
                    None,
                )
                .unwrap();
        }
        if !git_heads.is_empty() {
            store
                .append_next(
                    run_id,
                    EventType::EffectSucceeded,
                    json!({"effect_id": "e1", "attempt_id": "a1", "result": {"result": "complete", "notes": "done"}}),
                    None,
                    None,
                )
                .unwrap();
        }
        for head in git_heads {
            store
                .append_next(
                    run_id,
                    EventType::TransitionDecided,
                    json!({"rule_id": "R1", "from": "work", "next": "work", "result": "complete", "inputs": {"reviewed_heads": {"main": head}}}),
                    None,
                    None,
                )
                .unwrap();
            store
                .append_next(
                    run_id,
                    EventType::PhaseEntered,
                    json!({"phase": "work"}),
                    None,
                    None,
                )
                .unwrap();
        }
    }

    pub(super) fn copy_tree(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let target = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    pub(super) fn restore_expect_err(from: &Path, to: &Path) -> BundleError {
        let err = restore_bundle(BundleRestoreOptions {
            from,
            to,
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        })
        .unwrap_err();
        assert!(
            !to.exists(),
            "refused restore must leave destination absent"
        );
        err
    }

    pub(super) fn take_interrupted_bundle(store: &Store, out: &Path) {
        let err = take_bundle_with(
            store,
            BundleOptions {
                to: out,
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: None,
                repo: None,
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
            &mut |_src, dst| {
                if dst.file_name().and_then(|n| n.to_str()) == Some(BUNDLE_MANIFEST_FILE) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "simulated power loss before bundle.json",
                    ));
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(matches!(err, BundleError::Io(_)), "got {err:?}");
        assert!(!out.join(BUNDLE_MANIFEST_FILE).exists());
    }

    fn create_interrupted_bundle(dir: &Path, name: &str) -> PathBuf {
        let (store, _) = empty_backups_root(dir);
        let out = dir.join(name);
        take_interrupted_bundle(&store, &out);
        assert!(out.join(SNAPSHOT_FILE).exists());
        assert!(out.join(INVENTORY_FILE).is_file());
        out
    }

    pub(super) fn empty_backups_root(dir: &Path) -> (Store, PathBuf) {
        let db = dir.join("forge.db");
        plant_cited_run(&db, "alpha", &[], &[]);
        let store = Store::open_read_only(&db).unwrap();
        let root = dir.join("backups");
        fs::create_dir_all(&root).unwrap();
        (store, root)
    }

    #[test]
    fn interrupted_bundle_backup_leaves_no_manifest_and_restore_refuses_it() {
        let dir = tempfile::tempdir().unwrap();
        let out = create_interrupted_bundle(dir.path(), "interrupted");

        let err = restore_expect_err(&out, &dir.path().join("restored.db"));
        assert!(
            matches!(err, BundleError::MissingBundleManifest(_)),
            "{err:?}"
        );
    }

    pub(super) fn build_full_bundle(dir: &Path) -> (PathBuf, PathBuf, String) {
        let (repo, head) = init_repo_with_commit(dir);
        let artifacts = dir.join("run-local");
        let digest = write_artifact(&artifacts, br#"{"ok":true}"#);
        let db = dir.join("forge.db");
        plant_cited_run(&db, "alpha", &[&digest], &[&head]);
        let store = Store::open_read_only(&db).unwrap();
        let good = dir.join("good");
        take_bundle(
            &store,
            BundleOptions {
                to: &good,
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: Some(&artifacts),
                repo: Some(&repo),
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
        )
        .unwrap();
        (good, artifacts, digest)
    }

    #[test]
    fn tampered_manifest_artifact_git_and_snapshot_refuse_restore() {
        let dir = tempfile::tempdir().unwrap();
        let (good, _, digest) = build_full_bundle(dir.path());

        let bad_manifest = dir.path().join("bad-manifest");
        copy_tree(&good, &bad_manifest);
        let mpath = bad_manifest.join("manifests/alpha.manifest.json");
        let mut mbytes = fs::read(&mpath).unwrap();
        mbytes[0] = b' ';
        fs::write(&mpath, mbytes).unwrap();
        let err = restore_expect_err(&bad_manifest, &dir.path().join("r2.db"));
        assert!(
            matches!(err, BundleError::EntryChecksumMismatch { .. }),
            "{err:?}"
        );

        let bad_art = dir.path().join("bad-art");
        copy_tree(&good, &bad_art);
        fs::write(bad_art.join(format!("artifacts/sha256/{digest}")), b"short").unwrap();
        let err = restore_expect_err(&bad_art, &dir.path().join("r3.db"));
        assert!(
            matches!(err, BundleError::EntrySizeMismatch { .. }),
            "{err:?}"
        );

        let bad_git = dir.path().join("bad-git");
        copy_tree(&good, &bad_git);
        let gpath = bad_git.join("git/objects.bundle");
        let mut gbytes = fs::read(&gpath).unwrap();
        let last = gbytes.len() - 1;
        gbytes[last] ^= 0xff;
        fs::write(&gpath, gbytes).unwrap();
        let err = restore_expect_err(&bad_git, &dir.path().join("r4.db"));
        assert!(
            matches!(err, BundleError::EntryChecksumMismatch { .. }),
            "{err:?}"
        );

        let bad_db = dir.path().join("bad-db");
        copy_tree(&good, &bad_db);
        let dpath = bad_db.join(SNAPSHOT_FILE);
        let mut dbytes = fs::read(&dpath).unwrap();
        dbytes[0] ^= 0xff;
        fs::write(&dpath, dbytes).unwrap();
        let err = restore_expect_err(&bad_db, &dir.path().join("r5.db"));
        assert!(
            matches!(
                err,
                BundleError::Backup(BackupError::ChecksumMismatch { .. })
            ),
            "{err:?}"
        );
    }

    #[test]
    fn format_mismatch_unsafe_path_sidecar_and_corrupt_source_refuse() {
        let dir = tempfile::tempdir().unwrap();
        let (good, artifacts, digest) = build_full_bundle(dir.path());

        let bad_fmt = dir.path().join("bad-fmt");
        copy_tree(&good, &bad_fmt);
        let mut manifest: BundleManifest =
            serde_json::from_slice(&fs::read(bad_fmt.join(BUNDLE_MANIFEST_FILE)).unwrap()).unwrap();
        manifest.format = "brokkr.recovery-bundle.v999".into();
        fs::write(
            bad_fmt.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let err = restore_expect_err(&bad_fmt, &dir.path().join("r1.db"));
        assert!(
            matches!(err, BundleError::UnknownBundleFormat { .. }),
            "{err:?}"
        );

        let bad_sync = dir.path().join("bad-sync");
        copy_tree(&good, &bad_sync);
        let alt_manifest = br#"{"engine":"0.17.0","files":{"recipe.json":"forged"}}"#;
        fs::write(bad_sync.join("manifests/alpha.manifest.json"), alt_manifest).unwrap();
        let mut m_sync: BundleManifest =
            serde_json::from_slice(&fs::read(bad_sync.join(BUNDLE_MANIFEST_FILE)).unwrap())
                .unwrap();
        m_sync.manifests[0].file.bytes = alt_manifest.len() as u64;
        m_sync.manifests[0].file.sha256 = sha256_bytes(alt_manifest);
        fs::write(
            bad_sync.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&m_sync).unwrap(),
        )
        .unwrap();
        let err = restore_expect_err(&bad_sync, &dir.path().join("r5b.db"));
        assert!(
            matches!(err, BundleError::ManifestMismatch { .. }),
            "{err:?}"
        );

        let bad_path = dir.path().join("bad-path");
        copy_tree(&good, &bad_path);
        let mut m2: BundleManifest =
            serde_json::from_slice(&fs::read(bad_path.join(BUNDLE_MANIFEST_FILE)).unwrap())
                .unwrap();
        m2.manifests[0].file.path = "../escape.json".into();
        fs::write(
            bad_path.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&m2).unwrap(),
        )
        .unwrap();
        let err = restore_expect_err(&bad_path, &dir.path().join("r6.db"));
        assert!(
            matches!(err, BundleError::UnsafeRelativePath { .. }),
            "{err:?}"
        );

        let occupied = dir.path().join("live.db");
        fs::write(dir.path().join("live.db-wal"), b"hot wal").unwrap();
        let err = restore_expect_err(&good, &occupied);
        assert!(
            matches!(
                err,
                BundleError::Backup(BackupError::RestoreDestinationExists(_))
            ),
            "{err:?}"
        );

        let store = Store::open_read_only(&dir.path().join("forge.db")).unwrap();
        fs::write(
            artifacts.join(format!("artifacts/sha256/{digest}")),
            b"corrupted bytes",
        )
        .unwrap();
        let err = take_bundle(
            &store,
            BundleOptions {
                to: &dir.path().join("corrupt-src"),
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: Some(&artifacts),
                repo: None,
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
        )
        .unwrap_err();
        assert!(
            matches!(err, BundleError::CorruptSourceArtifact { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn bundle_retention_scope_exclusions_and_unavailable_references_are_declared() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, head) = init_repo_with_commit(dir.path());
        let artifacts = dir.path().join("run-local");
        let small = write_artifact(&artifacts, br#"{"size":"small"}"#);
        let large = write_artifact(&artifacts, &vec![b'x'; 512]);
        let db = dir.path().join("forge.db");
        plant_cited_run(
            &db,
            "alpha",
            &[&small, &large, MISSING_DIGEST],
            &[&head, MISSING_COMMIT],
        );
        let store = Store::open_read_only(&db).unwrap();

        let scoped = dir.path().join("scoped");
        let manifest = take_bundle(
            &store,
            BundleOptions {
                to: &scoped,
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: Some(&artifacts),
                repo: Some(&repo),
                max_artifact_bytes: 128,
                sign_key: None,
            },
        )
        .unwrap();
        assert_eq!(manifest.artifacts.len(), 1);
        assert_eq!(manifest.artifacts[0].sha256, small);
        assert_eq!(
            manifest.excluded,
            vec![
                BundleExclusion::Credentials,
                BundleExclusion::RawHarnessTranscripts,
                BundleExclusion::UnrelatedWorkingTrees,
            ]
        );
        let reasons: BTreeSet<(ReferenceKind, String, UnavailableReason)> = manifest
            .unavailable_references
            .iter()
            .map(|u| (u.kind, u.reference.clone(), u.reason))
            .collect();
        assert!(reasons.contains(&(
            ReferenceKind::Artifact,
            large,
            UnavailableReason::ExceedsRetentionScope
        )));
        assert!(reasons.contains(&(
            ReferenceKind::Artifact,
            MISSING_DIGEST.to_owned(),
            UnavailableReason::MissingInArtifactRoot
        )));
        assert!(reasons.contains(&(
            ReferenceKind::GitObject,
            MISSING_COMMIT.to_owned(),
            UnavailableReason::MissingInRepository
        )));

        let bare = dir.path().join("bare");
        let bare_manifest = take_bundle(
            &store,
            BundleOptions {
                to: &bare,
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: None,
                repo: None,
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
        )
        .unwrap();
        assert!(bare_manifest
            .excluded
            .contains(&BundleExclusion::ArtifactsOutsideTheJournal));
        assert!(bare_manifest
            .excluded
            .contains(&BundleExclusion::GitObjectsAndAnchors));
        assert!(bare_manifest
            .unavailable_references
            .iter()
            .any(|u| u.reason == UnavailableReason::ArtifactRootNotProvided));
        assert!(bare_manifest
            .unavailable_references
            .iter()
            .any(|u| u.reason == UnavailableReason::GitRepoNotProvided));
    }

    #[test]
    fn bundle_under_concurrent_wal_writer_passes_offline_drill() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("forge.db");
        plant_cited_run(&db, "concurrent-run", &[], &[]);
        let stop = Arc::new(AtomicBool::new(false));
        let writer_stop = Arc::clone(&stop);
        let writer_db = db.clone();
        let handle = std::thread::spawn(move || {
            let mut writer = Store::open(&writer_db).unwrap();
            let mut i = 0u64;
            while !writer_stop.load(Ordering::Relaxed) && i < 60 {
                writer
                    .append_next(
                        "concurrent-run",
                        EventType::EffectCheckpointed,
                        json!({"effect_id": "e1", "attempt_id": "a1", "checkpoint": {"step": "seat-turn", "tool": "lookup", "capability": "library-docs", "dialect": "cap-library-docs", "call_id": format!("a1:w:{i}"), "call_state": "succeeded"}}),
                        None,
                        None,
                    )
                    .unwrap();
                i += 1;
            }
        });
        let reader = Store::open_read_only(&db).unwrap();
        let out = dir.path().join("concurrent-bundle");
        let manifest = take_bundle(
            &reader,
            BundleOptions {
                to: &out,
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: None,
                repo: None,
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
        )
        .unwrap();
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();

        let drill = run_restore_drill(&out, None, None).unwrap();
        assert_eq!(drill.recovery_point.events, manifest.boundary.events);
        assert_eq!(drill.manifests_verified, 1);
        assert!(!drill.agents_started);
    }

    fn populate_retention_fixture(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let (store, root) = empty_backups_root(dir);
        for (name, ts, full_bundle) in [
            ("b1-oldest", "2026-10-01T00:00:00Z", true),
            ("b2-old", "2026-11-01T00:00:00Z", false),
            ("b3-recent", "2026-11-25T00:00:00Z", true),
            ("b4-newest", "2026-12-01T00:00:00Z", true),
        ] {
            let dst = root.join(name);
            if full_bundle {
                take_bundle(
                    &store,
                    BundleOptions {
                        to: &dst,
                        now: ts,
                        projection: brokkr_view::VIEW_VERSION,
                        artifacts_root: None,
                        repo: None,
                        max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                        sign_key: None,
                    },
                )
                .unwrap();
            } else {
                brokkr_store::backup::backup(
                    &store,
                    brokkr_store::backup::BackupOptions {
                        to: &dst,
                        now: ts,
                        projection: brokkr_view::VIEW_VERSION,
                    },
                )
                .unwrap();
            }
        }
        let incomplete = root.join("b-incomplete");
        fs::create_dir_all(&incomplete).unwrap();
        fs::write(incomplete.join(SNAPSHOT_FILE), b"half").unwrap();
        fs::create_dir_all(root.join("unmanaged")).unwrap();
        fs::write(root.join("note.txt"), b"keep me").unwrap();
        let external = dir.join("outside");
        fs::create_dir_all(&external).unwrap();
        std::os::unix::fs::symlink(&external, root.join("link-backup")).unwrap();
        (root, incomplete, external)
    }

    #[test]
    fn retention_dry_run_inventory_and_prune_protect_unmanaged_and_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let (root, incomplete, external) = populate_retention_fixture(dir.path());

        let v2_drill = run_restore_drill(&root.join("b2-old"), None, None).unwrap();
        assert_eq!(v2_drill.format, brokkr_store::backup::JOURNAL_BACKUP_FORMAT);
        assert_eq!(v2_drill.recovery_point.runs, 1);
        assert_eq!(v2_drill.manifests_verified, 0);
        assert!(!v2_drill.verification.authenticated_provenance);

        let empty_err = prune_backups(
            &root,
            RetentionPolicy {
                keep_last: None,
                max_age_days: None,
                max_total_bytes: None,
            },
            "2026-12-05T00:00:00Z",
            true,
        )
        .unwrap_err();
        assert!(matches!(empty_err, BundleError::EmptyRetentionPolicy));

        let policy = RetentionPolicy {
            keep_last: Some(2),
            max_age_days: Some(20),
            max_total_bytes: None,
        };
        let dry = prune_backups(&root, policy, "2026-12-05T00:00:00Z", true).unwrap();
        assert!(dry.dry_run && dry.removed_count == 0);
        let kept_names: Vec<&str> = dry.kept.iter().map(|b| b.name.as_str()).collect();
        let rem_names: Vec<&str> = dry.remove.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(kept_names, vec!["b4-newest", "b3-recent"]);
        assert_eq!(rem_names, vec!["b2-old", "b1-oldest"]);
        for planned in &dry.remove {
            assert!(planned.reasons.contains(&RemovalReason::KeepLast));
            assert!(planned.reasons.contains(&RemovalReason::MaxAge));
            assert!(Path::new(&planned.path).exists());
        }
        let skipped: BTreeSet<SkippedReason> = dry.skipped.iter().map(|s| s.reason).collect();
        assert_eq!(
            skipped,
            BTreeSet::from([
                SkippedReason::IncompleteBackup,
                SkippedReason::NotABackup,
                SkippedReason::NotDirectory,
                SkippedReason::Symlink,
            ])
        );

        let by_bytes = prune_backups(
            &root,
            RetentionPolicy {
                keep_last: None,
                max_age_days: None,
                max_total_bytes: Some(dry.kept[0].bytes),
            },
            "2026-12-05T00:00:00Z",
            true,
        )
        .unwrap();
        assert_eq!((by_bytes.kept.len(), by_bytes.remove.len()), (1, 3));
        assert!(by_bytes
            .remove
            .iter()
            .all(|r| r.reasons == vec![RemovalReason::MaxTotalBytes]));

        let applied = prune_backups(&root, policy, "2026-12-05T00:00:00Z", false).unwrap();
        assert!(!applied.dry_run && applied.removed_count == 2);
        assert!(root.join("b4-newest").join(BUNDLE_MANIFEST_FILE).exists());
        assert!(root.join("b3-recent").join(BUNDLE_MANIFEST_FILE).exists());
        assert!(!root.join("b2-old").exists() && !root.join("b1-oldest").exists());
        assert!(incomplete.exists() && root.join("unmanaged").exists());
        assert!(root.join("note.txt").exists() && external.exists());
        assert!(root.join("b4-newest").join(INVENTORY_FILE).exists());
    }

    pub(super) fn take_bundle_at(
        store: &Store,
        to: &Path,
        now: &str,
        artifacts_root: Option<&Path>,
        repo: Option<&Path>,
    ) -> BundleManifest {
        take_bundle(
            store,
            BundleOptions {
                to,
                now,
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root,
                repo,
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
        )
        .unwrap()
    }

    fn init_repo_with_format(dir: &Path, name: &str, object_format: &str) -> (PathBuf, String) {
        let repo = dir.join(name);
        fs::create_dir_all(&repo).unwrap();
        git_cmd(
            &repo,
            &[
                "init",
                "--quiet",
                &format!("--object-format={object_format}"),
            ],
            None,
        )
        .unwrap();
        git_cmd(&repo, &["config", "user.email", "drill@example.test"], None).unwrap();
        git_cmd(&repo, &["config", "user.name", "Drill Bot"], None).unwrap();
        git_cmd(&repo, &["config", "commit.gpgsign", "false"], None).unwrap();
        fs::write(repo.join("README.md"), format!("hello {object_format}\n")).unwrap();
        git_cmd(&repo, &["add", "README.md"], None).unwrap();
        git_cmd(&repo, &["commit", "--quiet", "-m", "init"], None).unwrap();
        let head = git_cmd(&repo, &["rev-parse", "HEAD"], None)
            .unwrap()
            .trim()
            .to_owned();
        (repo, head)
    }

    #[test]
    fn interrupted_bundle_publication_refuses_restore_and_drill_entry_points() {
        let dir = tempfile::tempdir().unwrap();
        let interrupted = create_interrupted_bundle(dir.path(), "interrupted-entry");

        let restored_db = dir.path().join("must-not-exist.db");
        let restore_err = restore(RestoreArgs {
            from: interrupted.clone(),
            to: restored_db.clone(),
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        })
        .unwrap_err();
        assert!(
            matches!(
                restore_err.downcast_ref::<BundleError>(),
                Some(BundleError::PartialBundleLayout { ref entry, .. }) if entry == "manifests"
            ),
            "expected PartialBundleLayout from restore handler, got {restore_err:?}"
        );
        assert!(restore_err.to_string().contains("manifests"));
        assert!(!restored_db.exists(), "refused restore must not publish db");

        let work = dir.path().join("drill-work-absent");
        let drill_err = restore_drill(RestoreDrillArgs {
            from: interrupted.clone(),
            work_dir: Some(work.clone()),
            verify_key: None,
        })
        .unwrap_err();
        assert!(
            matches!(
                drill_err.downcast_ref::<BundleError>(),
                Some(BundleError::PartialBundleLayout { ref entry, .. }) if entry == "manifests"
            ),
            "expected PartialBundleLayout from restore-drill handler, got {drill_err:?}"
        );
        assert!(!work.exists(), "refused drill must not create work_dir");
    }

    #[test]
    fn retention_prune_preserves_raw_non_utf8_paths_without_deleting_fffd_sibling() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let (store, root) = empty_backups_root(dir.path());

        let staged_old = dir.path().join("staged-old");
        take_bundle_at(&store, &staged_old, "2026-10-01T00:00:00Z", None, None);
        let non_utf8_dir = root.join(OsStr::from_bytes(b"backup-\xff"));
        if let Err(refused) = fs::rename(&staged_old, &non_utf8_dir) {
            eprintln!("skipped: filesystem refuses non-UTF-8 names: {refused}");
            return;
        }
        let fffd_dir = root.join("backup-\u{FFFD}");
        take_bundle_at(&store, &fffd_dir, "2026-12-01T00:00:00Z", None, None);

        let report = prune_backups(
            &root,
            RetentionPolicy {
                keep_last: Some(1),
                max_age_days: None,
                max_total_bytes: None,
            },
            "2026-12-05T00:00:00Z",
            false,
        )
        .unwrap();
        assert_eq!(report.kept.len(), 1);
        assert_eq!(report.removed_count, 1);
        assert!(
            !non_utf8_dir.exists(),
            "older non-UTF-8 backup must be deleted"
        );
        assert!(
            fffd_dir.join(BUNDLE_MANIFEST_FILE).is_file(),
            "newer U+FFFD sibling must not be deleted by lossy path collision"
        );
    }

    #[test]
    fn retention_does_not_rank_damaged_or_incomplete_backups_ahead_of_restorable_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (store, root) = empty_backups_root(dir.path());

        let restorable = root.join("b1-valid-oldest");
        take_bundle_at(&store, &restorable, "2026-11-01T00:00:00Z", None, None);

        let missing_bundle_db = root.join("b2-bundle-missing-db");
        take_bundle_at(
            &store,
            &missing_bundle_db,
            "2026-12-01T00:00:00Z",
            None,
            None,
        );
        fs::remove_file(missing_bundle_db.join(SNAPSHOT_FILE)).unwrap();

        let missing_legacy_db = root.join("b3-legacy-missing-db");
        brokkr_store::backup::backup(
            &store,
            brokkr_store::backup::BackupOptions {
                to: &missing_legacy_db,
                now: "2026-12-02T00:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
            },
        )
        .unwrap();
        fs::remove_file(missing_legacy_db.join(SNAPSHOT_FILE)).unwrap();

        let interrupted_bundle = root.join("b4-interrupted-bundle");
        take_bundle_at(
            &store,
            &interrupted_bundle,
            "2026-12-03T00:00:00Z",
            None,
            None,
        );
        fs::remove_file(interrupted_bundle.join(BUNDLE_MANIFEST_FILE)).unwrap();

        let report = prune_backups(
            &root,
            RetentionPolicy {
                keep_last: Some(1),
                max_age_days: None,
                max_total_bytes: None,
            },
            "2026-12-05T00:00:00Z",
            false,
        )
        .unwrap();
        let kept_names: Vec<&str> = report.kept.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(kept_names, vec!["b1-valid-oldest"]);
        assert!(report.remove.is_empty());
        assert_eq!(report.removed_count, 0);
        assert_eq!(report.skipped.len(), 3);
        assert!(report
            .skipped
            .iter()
            .all(|s| s.reason == SkippedReason::IncompleteBackup));
        assert!(restorable.join(SNAPSHOT_FILE).is_file());
        run_restore_drill(&restorable, None, None).unwrap();
    }

    #[test]
    fn retention_max_age_days_handles_u64_max_and_large_values_without_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let (store, root) = empty_backups_root(dir.path());
        let yesterday = root.join("b-yesterday");
        take_bundle_at(&store, &yesterday, "2026-12-04T00:00:00Z", None, None);

        for huge_days in [u64::MAX, i64::MAX as u64, (i64::MAX as u64) + 1, 10_000_000] {
            let report = prune_backups(
                &root,
                RetentionPolicy {
                    keep_last: None,
                    max_age_days: Some(huge_days),
                    max_total_bytes: None,
                },
                "2026-12-05T00:00:00Z",
                false,
            )
            .unwrap();
            assert_eq!(report.kept.len(), 1, "days={huge_days}");
            assert!(report.remove.is_empty(), "days={huge_days}");
            assert_eq!(report.removed_count, 0, "days={huge_days}");
            assert!(yesterday.join(BUNDLE_MANIFEST_FILE).is_file());
        }

        let zero_days = prune_backups(
            &root,
            RetentionPolicy {
                keep_last: None,
                max_age_days: Some(0),
                max_total_bytes: None,
            },
            "2026-12-05T00:00:00Z",
            true,
        )
        .unwrap();
        assert_eq!(zero_days.remove.len(), 1);
        assert_eq!(zero_days.remove[0].reasons, vec![RemovalReason::MaxAge]);
    }

    #[test]
    fn restore_and_drill_refuse_when_bundle_strips_cited_artifacts_silently() {
        let dir = tempfile::tempdir().unwrap();
        let (good, _, digest) = build_full_bundle(dir.path());

        let stripped = dir.path().join("stripped-artifacts");
        copy_tree(&good, &stripped);
        let mut manifest: BundleManifest =
            serde_json::from_slice(&fs::read(stripped.join(BUNDLE_MANIFEST_FILE)).unwrap())
                .unwrap();
        manifest.artifacts.clear();
        manifest.unavailable_references.clear();
        fs::write(
            stripped.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let err = restore_expect_err(&stripped, &dir.path().join("r-stripped.db"));
        assert!(
            matches!(
                err,
                BundleError::UndeclaredCitedArtifact { ref run_id, ref sha256 }
                    if run_id == "alpha" && sha256 == &digest
            ),
            "expected UndeclaredCitedArtifact, got {err:?}"
        );
        let drill_err = run_restore_drill(&stripped, None, None).unwrap_err();
        assert!(
            matches!(
                drill_err,
                BundleError::UndeclaredCitedArtifact { ref run_id, ref sha256 }
                    if run_id == "alpha" && sha256 == &digest
            ),
            "expected UndeclaredCitedArtifact from drill, got {drill_err:?}"
        );

        manifest.unavailable_references.push(UnavailableReference {
            kind: ReferenceKind::Artifact,
            run_id: "alpha".into(),
            reference: digest,
            reason: UnavailableReason::MissingInArtifactRoot,
        });
        fs::write(
            stripped.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let ok_report = run_restore_drill(&stripped, None, None).unwrap();
        assert_eq!(ok_report.artifacts_verified, 0);
        assert_eq!(ok_report.unavailable_references.len(), 1);
    }

    #[test]
    fn restore_refuses_aliased_and_overlapping_output_paths_upfront() {
        let dir = tempfile::tempdir().unwrap();
        let (good, _, _) = build_full_bundle(dir.path());

        let shared = dir.path().join("shared-dir");
        let db1 = dir.path().join("out1.db");
        let err = restore_bundle(BundleRestoreOptions {
            from: &good,
            to: &db1,
            manifests_to: Some(&shared),
            artifacts_to: Some(&shared),
            repo_to: None,
            verify_key: None,
        })
        .unwrap_err();
        assert!(
            matches!(
                err,
                BundleError::AliasedRestoreDestination {
                    first_flag: "--manifests-to",
                    second_flag: "--artifacts-to",
                    ..
                }
            ),
            "got {err:?}"
        );
        assert!(!db1.exists() && !shared.exists());

        let real_parent = dir.path().join("real-parent");
        fs::create_dir_all(&real_parent).unwrap();
        let link_parent = dir.path().join("link-parent");
        std::os::unix::fs::symlink(&real_parent, &link_parent).unwrap();
        let db2 = dir.path().join("out2.db");
        let err = restore_bundle(BundleRestoreOptions {
            from: &good,
            to: &db2,
            manifests_to: Some(&link_parent.join("sub")),
            artifacts_to: Some(&real_parent.join("sub")),
            repo_to: None,
            verify_key: None,
        })
        .unwrap_err();
        assert!(
            matches!(err, BundleError::AliasedRestoreDestination { .. }),
            "got {err:?}"
        );
        assert!(!db2.exists() && !real_parent.join("sub").exists());

        let nested_root = dir.path().join("nested");
        let db3 = nested_root.join("journal.db");
        let err = restore_bundle(BundleRestoreOptions {
            from: &good,
            to: &db3,
            manifests_to: Some(&nested_root),
            artifacts_to: None,
            repo_to: None,
            verify_key: None,
        })
        .unwrap_err();
        assert!(
            matches!(
                err,
                BundleError::AliasedRestoreDestination {
                    first_flag: "--to",
                    second_flag: "--manifests-to",
                    ..
                }
            ),
            "got {err:?}"
        );
        assert!(!db3.exists() && !nested_root.exists());
    }

    #[test]
    fn bundle_collects_git_objects_and_anchors_from_linked_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let (main_repo, _) = init_repo_with_commit(dir.path());
        let wt = dir.path().join("linked-wt");
        git_cmd(
            &main_repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "wt-branch",
                wt.to_str().unwrap(),
            ],
            None,
        )
        .unwrap();
        assert!(wt.join(".git").is_file(), "linked worktree uses .git file");
        fs::write(wt.join("wt.txt"), "worktree commit\n").unwrap();
        git_cmd(&wt, &["add", "wt.txt"], None).unwrap();
        git_cmd(&wt, &["commit", "--quiet", "-m", "wt commit"], None).unwrap();
        let wt_head = git_cmd(&wt, &["rev-parse", "HEAD"], None)
            .unwrap()
            .trim()
            .to_owned();

        let db = dir.path().join("forge.db");
        plant_cited_run(&db, "wt-run", &[], &[&wt_head]);
        let store = Store::open_read_only(&db).unwrap();
        brokkr_runtime::anchor(&store, &wt, "wt-run").unwrap();

        let out = dir.path().join("wt-bundle");
        let manifest = take_bundle_at(&store, &out, "2026-12-01T10:00:00Z", None, Some(&wt));
        assert!(manifest.git.is_some());
        assert!(manifest.unavailable_references.is_empty());

        fs::remove_dir_all(&wt).unwrap();
        fs::remove_dir_all(&main_repo).unwrap();
        let drill = run_restore_drill(&out, None, None).unwrap();
        assert_eq!(drill.git_anchors_verified, 1);
        assert_eq!(drill.git_refs_verified, 2);

        let bad_fmt = parse_git_object_format("md5").unwrap_err();
        assert!(
            matches!(
                bad_fmt,
                BundleError::Git {
                    verb: "object-format",
                    ..
                }
            ),
            "got {bad_fmt:?}"
        );
    }

    /// Commission 1088b14 finding 1: recovery-bundle collection asks
    /// `cat-file -t` for each cited object; a partial clone whose missing
    /// object is promised by a repository-configured transport must leave the
    /// marker absent and record the object unavailable.
    #[test]
    fn bundle_collect_never_lazy_fetches_through_repository_transport() {
        for (name, variant) in [
            ("ext", crate::git_lazy_fetch_fixture::LazyFetchVariant::Ext),
            (
                "helper",
                crate::git_lazy_fetch_fixture::LazyFetchVariant::RemoteHelperAlias,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let fx = crate::git_lazy_fetch_fixture::plant(dir.path(), name, variant);
            let db = dir.path().join("forge.db");
            plant_cited_run(&db, "run-a", &[], &[&fx.deleted_commit]);
            let store = Store::open_read_only(&db).unwrap();
            let out = dir.path().join("bundle");
            let manifest =
                take_bundle_at(&store, &out, "2026-12-01T10:00:00Z", None, Some(&fx.repo));
            assert!(
                !fx.marker.exists(),
                "{variant:?}: bundle collection must never run the promised transport"
            );
            assert!(
                manifest.unavailable_references.iter().any(|entry| {
                    entry.reference == fx.deleted_commit
                        && entry.reason == UnavailableReason::MissingInRepository
                }),
                "{variant:?}: expected MissingInRepository, got {:?}",
                manifest.unavailable_references
            );
        }
    }

    #[test]
    fn bundle_collect_refuses_poisoned_commondir_with_typed_pin_error() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, head) = init_repo_with_commit(dir.path());
        std::fs::write(repo.join(".git/commondir"), "evil\n").unwrap();
        let db = dir.path().join("forge.db");
        plant_cited_run(&db, "run-a", &[], &[&head]);
        let store = Store::open_read_only(&db).unwrap();
        let out = dir.path().join("bundle");
        let err = take_bundle(
            &store,
            BundleOptions {
                to: &out,
                now: "2026-12-01T10:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: None,
                repo: Some(&repo),
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: None,
            },
        )
        .unwrap_err();
        let expected = repo.canonicalize().unwrap().join(".git/commondir");
        assert!(
            matches!(
                err,
                BundleError::Pin(brokkr_hands::hands::GitPinError::PrimaryCommonDir { ref path })
                    if path.as_path() == expected
            ),
            "expected typed commondir pin refusal, got {err:?}"
        );
    }

    pub(super) fn advance_run_and_anchor(
        db_n: &Path,
        db_n1: &Path,
        repo: &Path,
        run_id: &str,
    ) -> String {
        fs::copy(db_n, db_n1).unwrap();
        let mut live = Store::open(db_n1).unwrap();
        live.append_next(
            run_id,
            EventType::EffectRequested,
            json!({"effect_id": "e2", "seat": "reviewer", "phase": "work"}),
            None,
            None,
        )
        .unwrap();
        brokkr_runtime::anchor(&live, repo, run_id).unwrap()
    }

    #[test]
    fn bundle_pins_anchor_to_snapshot_boundary_and_never_seals_concurrent_n_plus_1() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, head) = init_repo_with_commit(dir.path());

        let db_n = dir.path().join("at-n.db");
        plant_cited_run(&db_n, "alpha", &[], &[&head]);
        let store_n = Store::open_read_only(&db_n).unwrap();
        let anchor_n = brokkr_runtime::anchor(&store_n, &repo, "alpha").unwrap();

        let db_n1 = dir.path().join("at-n1.db");
        let anchor_n1 = advance_run_and_anchor(&db_n, &db_n1, &repo, "alpha");
        assert_ne!(anchor_n1, anchor_n);

        let db_beta_n = dir.path().join("beta-n.db");
        plant_cited_run(&db_beta_n, "beta", &[], &[&head]);
        let db_beta_n1 = dir.path().join("beta-n1.db");
        advance_run_and_anchor(&db_beta_n, &db_beta_n1, &repo, "beta");

        let out_a = dir.path().join("pinned-alpha");
        let manifest_a =
            take_bundle_at(&store_n, &out_a, "2026-12-01T10:00:00Z", None, Some(&repo));
        let alpha_ref = manifest_a
            .git
            .as_ref()
            .unwrap()
            .refs
            .iter()
            .find(|r| r.name == "refs/forge/alpha")
            .expect("pinned alpha anchor ref");
        assert_eq!(alpha_ref.oid, anchor_n, "must pin seq N anchor, not N+1");
        let drill_a = run_restore_drill(&out_a, None, None).unwrap();
        assert_eq!(drill_a.git_anchors_verified, 1);

        let store_beta_n = Store::open_read_only(&db_beta_n).unwrap();
        let out_b = dir.path().join("unanchored-beta");
        let manifest_b = take_bundle_at(
            &store_beta_n,
            &out_b,
            "2026-12-01T10:00:00Z",
            None,
            Some(&repo),
        );
        let has_beta_anchor = manifest_b
            .git
            .as_ref()
            .is_some_and(|g| g.refs.iter().any(|r| r.name == "refs/forge/beta"));
        assert!(
            !has_beta_anchor,
            "must never seal N+1 anchor for seq N snapshot"
        );
        assert!(manifest_b.unavailable_references.iter().any(|u| {
            u.kind == ReferenceKind::GitObject
                && u.run_id == "beta"
                && u.reference == "refs/forge/beta"
                && u.reason == UnavailableReason::AheadOfSnapshotBoundary
        }));
        let drill_b = run_restore_drill(&out_b, None, None).unwrap();
        assert_eq!(drill_b.git_anchors_verified, 0);

        // Tampered bundle: swap git/objects.bundle from an N+1 bundle into the seq-N bundle.
        let store_n1 = Store::open_read_only(&db_n1).unwrap();
        let out_n1 = dir.path().join("at-n1-bundle");
        let manifest_n1 = take_bundle_at(
            &store_n1,
            &out_n1,
            "2026-12-01T10:00:00Z",
            None,
            Some(&repo),
        );
        let forged = dir.path().join("forged-n1-anchor");
        copy_tree(&out_a, &forged);
        fs::copy(
            out_n1.join("git/objects.bundle"),
            forged.join("git/objects.bundle"),
        )
        .unwrap();
        let mut fm = manifest_a;
        fm.git = manifest_n1.git;
        fs::write(
            forged.join(BUNDLE_MANIFEST_FILE),
            serde_json::to_vec_pretty(&fm).unwrap(),
        )
        .unwrap();
        let forged_err = restore_expect_err(&forged, &dir.path().join("r-forged-anchor.db"));
        assert!(
            matches!(
                forged_err,
                BundleError::AnchorVerificationFailed { ref run_id, .. } if run_id == "alpha"
            ),
            "expected AnchorVerificationFailed for forged N+1 anchor, got {forged_err:?}"
        );
    }

    #[test]
    fn bundle_and_restore_respect_sha256_git_object_format() {
        let dir = tempfile::tempdir().unwrap();
        let (repo256, head256) = init_repo_with_format(dir.path(), "repo-sha256", "sha256");
        assert_eq!(head256.len(), 64);

        let db = dir.path().join("forge.db");
        plant_cited_run(&db, "sha256-run", &[], &[&head256]);
        let store = Store::open_read_only(&db).unwrap();
        let anchor256 = brokkr_runtime::anchor(&store, &repo256, "sha256-run").unwrap();
        assert_eq!(anchor256.len(), 64);

        let out = dir.path().join("sha256-bundle");
        let manifest = take_bundle_at(&store, &out, "2026-12-01T10:00:00Z", None, Some(&repo256));
        let git = manifest.git.as_ref().expect("git bundle present");
        assert_eq!(git.refs.len(), 2);
        assert!(git.refs.iter().all(|r| r.oid.len() == 64));

        fs::remove_dir_all(&repo256).unwrap();

        let restored_repo = dir.path().join("restored-sha256.git");
        let restored = restore_bundle(BundleRestoreOptions {
            from: &out,
            to: &dir.path().join("restored-sha256.db"),
            manifests_to: None,
            artifacts_to: None,
            repo_to: Some(&restored_repo),
            verify_key: None,
        })
        .unwrap();
        assert_eq!(restored.git_refs_restored, 2);
        let fmt = git_cmd(&restored_repo, &["rev-parse", "--show-object-format"], None)
            .unwrap()
            .trim()
            .to_owned();
        assert_eq!(fmt, "sha256");
        let kind = git_cmd(&restored_repo, &["cat-file", "-t", &head256], None)
            .unwrap()
            .trim()
            .to_owned();
        assert_eq!(kind, "commit");

        let drill = run_restore_drill(&out, None, None).unwrap();
        assert_eq!(drill.git_anchors_verified, 1);
        assert_eq!(drill.git_refs_verified, 2);
    }

    #[test]
    fn resolve_git_common_dir_handles_relative_primary_and_absolute_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        git_cmd(&repo, &["init", "-q"], None).unwrap();
        git_cmd(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-q",
                "-m",
                "init",
            ],
            None,
        )
        .unwrap();
        let expected = repo.join(".git").canonicalize().unwrap();
        assert_eq!(
            super::super::git::resolve_git_common_dir(&repo).unwrap(),
            expected
        );

        let wt = dir.path().join("wt");
        git_cmd(
            &repo,
            &["worktree", "add", "-q", wt.to_str().unwrap()],
            None,
        )
        .unwrap();
        assert_eq!(
            super::super::git::resolve_git_common_dir(&wt).unwrap(),
            expected
        );
    }
}

mod hardening;
mod residuals;
mod seal_rollback;
mod signing;
