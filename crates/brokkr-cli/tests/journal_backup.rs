//! `brokkr journal backup` and `brokkr journal restore` through the binary (decision 0100,
//! the journal half of #431): the two verbs are reachable as the operator
//! types them, each prints its document and its one stderr line, and a
//! backup the store refuses fails the command with the refusal's words.

use brokkr_core::envelope::EventType;
use brokkr_store::test_support::append;
use brokkr_store::Store;
use serde_json::{json, Value};
use std::path::Path;

use crate::boundary_readouts::brokkr;

/// A journal at `dir/forge.db` holding one run with one event.
fn one_run_journal(dir: &Path) {
    let mut store = Store::open(&dir.join("forge.db")).unwrap();
    store
        .create_run("alpha", "feature", "test", &json!({"files": {}}))
        .unwrap();
    append(
        &mut store,
        "alpha",
        EventType::PhaseEntered,
        json!({"phase": "work"}),
    );
}

#[test]
fn backup_and_restore_run_as_typed_and_a_refused_backup_fails_in_its_words() {
    let dir = tempfile::tempdir().unwrap();
    one_run_journal(dir.path());
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();

    let (stdout, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--to",
            &path("backup"),
            "--db",
            &path("forge.db"),
        ],
    );
    assert!(ok, "{stderr}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["boundary"], json!({"runs": 1, "events": 1}));
    assert!(stderr.contains("(1 runs, 1 events)"), "{stderr}");

    let (stdout, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore",
            "--from",
            &path("backup"),
            "--to",
            &path("restored.db"),
        ],
    );
    assert!(ok, "{stderr}");
    let document: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        document,
        json!({"restored": path("restored.db"), "runs": 1, "events": 1})
    );
    assert!(stderr.contains("nothing was started"), "{stderr}");

    std::fs::write(dir.path().join("a-file"), "operator bytes").unwrap();
    let (_, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--to",
            &path("a-file"),
            "--db",
            &path("forge.db"),
        ],
    );
    assert!(!ok, "a backup into a file succeeded");
    assert!(
        stderr.contains("exists and is not a directory; nothing was written"),
        "{stderr}"
    );
}

/// A path beginning `file:` is the literal path it spells, in both verbs
/// (decision 0100 ruling 3; landing 431L4's H1). The bundled SQLite reads
/// such a name as a URI, so before each verb bound its paths, a backup to
/// `file:victim?unused=1` wrote its snapshot over `victim`, and one to
/// `file:escaped` left a stray in `escaped/`.
#[test]
fn a_file_colon_path_is_the_literal_path_it_spells_in_both_verbs() {
    let dir = tempfile::tempdir().unwrap();
    one_run_journal(dir.path());
    std::fs::write(dir.path().join("victim"), "").unwrap();
    std::fs::create_dir(dir.path().join("escaped")).unwrap();

    let (_, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--to",
            "file:victim?unused=1",
            "--db",
            "forge.db",
        ],
    );
    assert!(ok, "{stderr}");
    let victim = std::fs::metadata(dir.path().join("victim")).unwrap();
    assert_eq!(victim.len(), 0, "the file the URI would name is untouched");
    let spelled = dir.path().join("file:victim?unused=1");
    assert!(spelled.join("journal.db").is_file(), "{stderr}");
    assert!(spelled.join("inventory.json").is_file(), "{stderr}");

    let (_, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--to",
            "file:escaped",
            "--db",
            "forge.db",
        ],
    );
    assert!(ok, "{stderr}");
    let strays = std::fs::read_dir(dir.path().join("escaped")).unwrap();
    assert_eq!(
        strays.count(),
        0,
        "nothing is written outside the destination"
    );
    assert!(dir.path().join("file:escaped/journal.db").is_file());

    let (_, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore",
            "--from",
            "file:escaped",
            "--to",
            "file:rest/journal.db",
        ],
    );
    assert!(ok, "{stderr}");
    assert!(
        dir.path().join("file:rest/journal.db").is_file(),
        "{stderr}"
    );
    assert!(!dir.path().join("rest").exists(), "{stderr}");
}

fn import_fixture_run(store: &mut Store, name: &str) {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/journals")
        .join(format!("{name}.ndjson"));
    let ndjson = std::fs::read_to_string(&base).unwrap();
    let raw_manifest = std::fs::read_to_string(base.with_extension("manifest.json")).unwrap();
    let manifest: Value = serde_json::from_str(&raw_manifest).unwrap();
    store.import_run(&ndjson, &manifest, &base).unwrap();
}

fn drill_checkpoint(call_id: &str, response_sha256: &str) -> (EventType, Value) {
    (
        EventType::EffectCheckpointed,
        json!({
            "effect_id": "e1",
            "attempt_id": "a1",
            "checkpoint": {
                "step": "seat-turn",
                "tool": "lookup",
                "capability": "library-docs",
                "dialect": "cap-library-docs",
                "call_id": call_id,
                "call_state": "succeeded",
                "response_sha256": response_sha256,
            }
        }),
    )
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let mut cmd = std::process::Command::new("git");
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("-C")
        .arg(dir)
        .args(args);
    let result = cmd.output().expect("spawn git");
    if !result.status.success() {
        panic!(
            "git {:?} in {} exited {}: {}",
            args,
            dir.display(),
            result.status,
            String::from_utf8_lossy(&result.stderr)
        );
    }
    String::from_utf8(result.stdout)
        .expect("git stdout UTF-8")
        .trim()
        .to_string()
}

fn assert_tree_absent_of_sentinels(dir: &Path, sentinels: &[&[u8]]) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let meta = entry.file_type().unwrap();
        let path = entry.path();
        if meta.is_dir() {
            assert_tree_absent_of_sentinels(&path, sentinels);
        } else if meta.is_file() {
            let contents = std::fs::read(&path).unwrap();
            for needle in sentinels {
                assert!(
                    !contents.windows(needle.len()).any(|slice| slice == *needle),
                    "excluded sentinel '{}' leaked into {}",
                    String::from_utf8_lossy(needle),
                    path.display()
                );
            }
        }
    }
}

const MISSING_DRILL_DIGEST: &str =
    "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

struct DrillSource {
    root: std::path::PathBuf,
    db: std::path::PathBuf,
    local: std::path::PathBuf,
    repo: std::path::PathBuf,
}

fn setup_drill_source(base: &Path) -> DrillSource {
    let source = base.join("source");
    let src_repo = source.join("repo");
    let src_local = source.join("forge-local");
    std::fs::create_dir_all(&src_repo).unwrap();
    std::fs::create_dir_all(src_local.join("artifacts/sha256")).unwrap();
    std::fs::create_dir_all(src_local.join("transcripts")).unwrap();

    run_git(&src_repo, &["init", "--quiet"]);
    run_git(&src_repo, &["config", "user.email", "drill@example.test"]);
    run_git(&src_repo, &["config", "user.name", "Drill Bot"]);
    run_git(
        &src_repo,
        &[
            "config",
            "remote.origin.url",
            "https://x:ghp_GIT_CONFIG_SECRET_TOKEN_431@example.invalid/r.git",
        ],
    );
    std::fs::write(src_repo.join("README.md"), "brokkr drill repo\n").unwrap();
    run_git(&src_repo, &["add", "README.md"]);
    run_git(
        &src_repo,
        &["commit", "--no-gpg-sign", "--quiet", "-m", "drill commit"],
    );
    let head = run_git(&src_repo, &["rev-parse", "HEAD"]);
    std::fs::write(
        src_repo.join("UNRELATED_WORKTREE_SECRET.txt"),
        "UNRELATED_WORKING_TREE_SENTINEL_431",
    )
    .unwrap();
    std::fs::write(
        src_local.join("secrets.env"),
        "API_KEY=BROKKR_SECRET_SENTINEL_431\n",
    )
    .unwrap();
    std::fs::write(
        src_local.join("transcripts/session.jsonl"),
        "{\"raw\":\"RAW_TRANSCRIPT_SENTINEL_431\"}\n",
    )
    .unwrap();

    let artifact_bytes =
        br#"{"result":{"content":[{"text":"offline-drill-evidence","type":"text"}]}}"#;
    let artifact_digest = brokkr_core::canonical::sha256_bytes(artifact_bytes);
    std::fs::write(
        src_local.join("artifacts/sha256").join(&artifact_digest),
        artifact_bytes,
    )
    .unwrap();

    let src_db = source.join("forge.db");
    plant_drill_journal(&src_db, &src_repo, &artifact_digest, &head);
    DrillSource {
        root: source,
        db: src_db,
        local: src_local,
        repo: src_repo,
    }
}

fn plant_drill_journal(src_db: &Path, src_repo: &Path, artifact_digest: &str, head: &str) {
    let mut store = Store::open(src_db).unwrap();
    import_fixture_run(&mut store, "conclude-already-done-hand-built");
    import_fixture_run(&mut store, "conclude-parked-hand-built");
    let run_id = "in-flight-drill";
    let manifest = json!({"engine": "0.17.0", "files": {"recipe.json": "sha"}});
    store
        .create_run(run_id, "drill feature", "test", &manifest)
        .unwrap();
    append(
        &mut store,
        run_id,
        EventType::RunStarted,
        json!({"feature": "drill feature", "manifest": manifest}),
    );
    append(
        &mut store,
        run_id,
        EventType::PhaseEntered,
        json!({"phase": "work"}),
    );
    append(
        &mut store,
        run_id,
        EventType::EffectRequested,
        json!({"effect_id": "e1", "seat": "worker", "phase": "work"}),
    );
    append(
        &mut store,
        run_id,
        EventType::EffectStarted,
        json!({"effect_id": "e1", "attempt_id": "a1", "driver": "d"}),
    );
    for (call_id, digest) in [
        ("a1:b:1", artifact_digest),
        ("a1:b:2", MISSING_DRILL_DIGEST),
    ] {
        let (kind, payload) = drill_checkpoint(call_id, digest);
        append(&mut store, run_id, kind, payload);
    }
    append(
        &mut store,
        run_id,
        EventType::EffectSucceeded,
        json!({"effect_id": "e1", "attempt_id": "a1", "result": {"result": "complete", "notes": "done"}}),
    );
    append(
        &mut store,
        run_id,
        EventType::TransitionDecided,
        json!({"rule_id": "R1", "from": "work", "next": "review", "result": "complete", "inputs": {"reviewed_heads": {"main": head}}}),
    );
    append(
        &mut store,
        run_id,
        EventType::PhaseEntered,
        json!({"phase": "review"}),
    );
    append(
        &mut store,
        run_id,
        EventType::EffectRequested,
        json!({"effect_id": "e2", "seat": "reviewer", "phase": "review"}),
    );
    append(
        &mut store,
        run_id,
        EventType::EffectStarted,
        json!({"effect_id": "e2", "attempt_id": "a2", "driver": "d"}),
    );
    brokkr_runtime::anchor(&store, src_repo, "conclude-already-done-hand-built").unwrap();
    brokkr_runtime::anchor(&store, src_repo, "conclude-parked-hand-built").unwrap();
}

fn assert_offline_drill_report(base: &Path, backup_dir: &Path) {
    let (stdout, stderr, ok) = brokkr(
        base,
        &[
            "journal",
            "restore-drill",
            "--from",
            backup_dir.to_str().unwrap(),
        ],
    );
    assert!(ok, "{stderr}");
    let drill: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(drill["format"], "brokkr.recovery-bundle.v1");
    assert!(drill["duration_ms"].as_u64().is_some());
    assert!(drill["snapshot_bytes"].as_u64().unwrap() > 0);
    assert!(
        drill["total_bundle_bytes"].as_u64().unwrap() >= drill["snapshot_bytes"].as_u64().unwrap()
    );
    assert_eq!(drill["recovery_point"]["runs"], 3);
    assert_eq!(drill["recovery_point"]["completed_runs"], 1);
    assert_eq!(drill["recovery_point"]["parked_runs"], 1);
    assert_eq!(drill["recovery_point"]["in_flight_runs"], 1);
    assert_eq!(drill["manifests_verified"], 3);
    assert_eq!(drill["artifacts_verified"], 1);
    assert_eq!(drill["git_anchors_verified"], 2);
    assert!(drill["git_refs_verified"].as_u64().unwrap() >= 3);
    assert_eq!(drill["agents_started"], false);
    assert_eq!(drill["verification"]["kind"], "integrity-only");
    assert_eq!(drill["verification"]["integrity_verified"], true);
    assert_eq!(drill["verification"]["authenticated_provenance"], false);
    let inflight = drill["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run_id"] == "in-flight-drill")
        .unwrap();
    assert_eq!(inflight["status"], "in-flight");
    assert_eq!(inflight["effect_in_flight"], true);
    assert_eq!(inflight["recovery"], "indeterminate");
    assert!(drill["unavailable_references"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |u| u["reference"] == MISSING_DRILL_DIGEST && u["reason"] == "missing-in-artifact-root"
        ));
}

fn assert_offline_restore_and_import_rules(base: &Path, backup_dir: &Path) {
    let restored_ws = base.join("restored-ws");
    std::fs::create_dir_all(&restored_ws).unwrap();
    let restored_db = restored_ws.join("restored.db");
    let restored_manifests = base.join("restored-manifests");
    let restored_artifacts = restored_ws.join(".forge");
    let restored_repo = base.join("restored-repo.git");
    let (stdout, stderr, ok) = brokkr(
        base,
        &[
            "journal",
            "restore",
            "--from",
            backup_dir.to_str().unwrap(),
            "--to",
            restored_db.to_str().unwrap(),
            "--manifests-to",
            restored_manifests.to_str().unwrap(),
            "--artifacts-to",
            restored_artifacts.to_str().unwrap(),
            "--repo-to",
            restored_repo.to_str().unwrap(),
        ],
    );
    assert!(ok, "{stderr}");
    let restored: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(restored["manifests_restored"], 3);
    assert_eq!(restored["artifacts_restored"], 1);
    assert!(restored["git_refs_restored"].as_u64().unwrap() >= 3);

    for (run_id, expected_status) in [
        ("conclude-already-done-hand-built", "completed"),
        ("conclude-parked-hand-built", "awaiting_operator"),
        ("in-flight-drill", "running"),
    ] {
        let (out, err, ok) = brokkr(
            &restored_ws,
            &[
                "runs",
                "inspect",
                "--run",
                run_id,
                "--db",
                restored_db.to_str().unwrap(),
                "--json",
            ],
        );
        assert!(ok, "{err}");
        let view: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(view["summary"]["status"], expected_status);
    }

    let (out, err, ok) = brokkr(
        &restored_ws,
        &[
            "runs",
            "inspect",
            "--run",
            "in-flight-drill",
            "--db",
            restored_db.to_str().unwrap(),
            "--capability-call",
            "a1:b:1",
            "--repo",
            restored_ws.to_str().unwrap(),
        ],
    );
    assert!(ok, "{err}");
    assert!(out.contains("offline-drill-evidence"), "{out}");

    let (out, err, ok) = brokkr(
        &restored_ws,
        &[
            "journal",
            "anchor",
            "--run",
            "conclude-already-done-hand-built",
            "--db",
            restored_db.to_str().unwrap(),
            "--repo",
            restored_repo.to_str().unwrap(),
            "--check",
        ],
    );
    assert!(ok, "{err}");
    let anchor_check: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(anchor_check["verdict"], "anchored");

    assert_import_rules_on_restored(base, &restored_ws, &restored_db);
}

fn assert_import_rules_on_restored(base: &Path, restored_ws: &Path, restored_db: &Path) {
    let exported = base.join("exported");
    let (_, err, ok) = brokkr(
        restored_ws,
        &[
            "journal",
            "export",
            "--run",
            "conclude-already-done-hand-built",
            "--db",
            restored_db.to_str().unwrap(),
            "--out",
            exported.to_str().unwrap(),
            "--redact",
        ],
    );
    assert!(ok, "{err}");
    let verbatim = exported.join("conclude-already-done-hand-built.ndjson");
    let (_, err, ok) = brokkr(
        restored_ws,
        &["journal", "verify", verbatim.to_str().unwrap()],
    );
    assert!(ok, "{err}");

    let (_, err, ok) = brokkr(
        restored_ws,
        &[
            "journal",
            "import",
            "--from",
            verbatim.to_str().unwrap(),
            "--db",
            restored_db.to_str().unwrap(),
        ],
    );
    assert!(!ok, "re-importing an existing run must collide");
    assert!(err.contains("already carries run"), "{err}");

    let redacted = exported.join("conclude-already-done-hand-built.redacted.ndjson");
    let (_, err, ok) = brokkr(
        restored_ws,
        &[
            "journal",
            "import",
            "--from",
            redacted.to_str().unwrap(),
            "--db",
            restored_db.to_str().unwrap(),
        ],
    );
    assert!(!ok, "redacted export must be refused");
    assert!(err.contains("redacted derivative"), "{err}");
}

#[test]
fn offline_restore_drill_proves_runs_artifacts_git_exclusions_and_import_rules() {
    let dir = tempfile::tempdir().unwrap();
    let src = setup_drill_source(dir.path());
    let backup_dir = dir.path().join("recovery-bundle");
    let (stdout, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--bundle",
            "--to",
            backup_dir.to_str().unwrap(),
            "--db",
            src.db.to_str().unwrap(),
            "--artifacts-root",
            src.local.to_str().unwrap(),
            "--repo",
            src.repo.to_str().unwrap(),
        ],
    );
    assert!(ok, "{stderr}");
    let backed: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(backed["format"], "brokkr.recovery-bundle.v1");
    assert_eq!(backed["boundary"]["runs"], 3);
    assert_eq!(backed["verification"]["kind"], "integrity-only");
    assert_eq!(backed["verification"]["authenticated_provenance"], false);

    // Remove access to the entire original source directory.
    std::fs::remove_dir_all(&src.root).unwrap();
    assert!(!src.root.exists());

    assert_tree_absent_of_sentinels(
        &backup_dir,
        &[
            b"ghp_GIT_CONFIG_SECRET_TOKEN_431",
            b"UNRELATED_WORKING_TREE_SENTINEL_431",
            b"BROKKR_SECRET_SENTINEL_431",
            b"RAW_TRANSCRIPT_SENTINEL_431",
        ],
    );
    assert_offline_drill_report(dir.path(), &backup_dir);
    assert_offline_restore_and_import_rules(dir.path(), &backup_dir);
}

#[test]
fn cli_journal_prune_dry_run_and_apply_report_exact_inventory() {
    let dir = tempfile::tempdir().unwrap();
    one_run_journal(dir.path());
    let backups = dir.path().join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let db = dir.path().join("forge.db");
    for name in ["b1", "b2", "b3"] {
        let dst = backups.join(name);
        let (_, stderr, ok) = brokkr(
            dir.path(),
            &[
                "journal",
                "backup",
                "--bundle",
                "--to",
                dst.to_str().unwrap(),
                "--db",
                db.to_str().unwrap(),
            ],
        );
        assert!(ok, "{stderr}");
    }

    let (stdout, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "prune",
            "--dir",
            backups.to_str().unwrap(),
            "--keep-last",
            "1",
            "--dry-run",
        ],
    );
    assert!(ok, "{stderr}");
    let dry: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["kept"].as_array().unwrap().len(), 1);
    assert_eq!(dry["remove"].as_array().unwrap().len(), 2);
    assert_eq!(dry["removed_count"], 0);
    assert!(
        backups.join("b1").exists() && backups.join("b2").exists() && backups.join("b3").exists()
    );

    let (stdout, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "prune",
            "--dir",
            backups.to_str().unwrap(),
            "--keep-last",
            "1",
        ],
    );
    assert!(ok, "{stderr}");
    let applied: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(applied["dry_run"], false);
    assert_eq!(applied["removed_count"], 2);
    let remaining = std::fs::read_dir(&backups).unwrap().count();
    assert_eq!(remaining, 1);
}

#[test]
fn cli_restore_and_restore_drill_refuse_interrupted_bundle_without_legacy_fallback() {
    let dir = tempfile::tempdir().unwrap();
    one_run_journal(dir.path());
    let db = dir.path().join("forge.db");
    let bundle = dir.path().join("partial-bundle");
    let (_, stderr, ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--bundle",
            "--to",
            bundle.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ],
    );
    assert!(ok, "{stderr}");
    // Simulate interruption after inventory.json + manifests/ landed and before bundle.json landed.
    std::fs::remove_file(bundle.join("bundle.json")).unwrap();
    assert!(bundle.join("inventory.json").is_file());
    assert!(bundle.join("manifests").is_dir());

    let restored_db = dir.path().join("must-stay-absent.db");
    let (_, restore_stderr, restore_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore",
            "--from",
            bundle.to_str().unwrap(),
            "--to",
            restored_db.to_str().unwrap(),
        ],
    );
    let expected_err = format!(
        "error: refused: '{}' contains recovery-bundle entry 'manifests' without bundle.json; \
         this may be an interrupted recovery bundle or an unrelated entry — remove it if this is \
         a journal-only backup, or retake the recovery bundle\n",
        bundle.display()
    );
    assert!(
        !restore_ok,
        "interrupted bundle must not fall back to legacy journal restore"
    );
    assert_eq!(restore_stderr, expected_err);
    assert!(
        !restored_db.exists(),
        "refused restore must leave destination journal absent"
    );

    let (_, drill_stderr, drill_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore-drill",
            "--from",
            bundle.to_str().unwrap(),
        ],
    );
    assert!(
        !drill_ok,
        "interrupted bundle must not fall back to legacy restore-drill"
    );
    assert_eq!(drill_stderr, expected_err);
}

fn encode_pem_block(label: &str, der: &[u8]) -> String {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    format!("-----BEGIN {label}-----\n{b64}\n-----END {label}-----\n")
}

fn ed25519_pem_pair(seed: [u8; 32]) -> (String, String, String, Vec<u8>) {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};

    const PKCS8_V1_PREFIX: [u8; 16] = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    const SPKI_PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    let kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    let pub_raw = kp.public_key().as_ref();
    let mut pkcs8 = PKCS8_V1_PREFIX.to_vec();
    pkcs8.extend_from_slice(&seed);
    let mut spki = SPKI_PREFIX.to_vec();
    spki.extend_from_slice(pub_raw);
    let key_id = format!("{:x}", Sha256::digest(pub_raw));
    (
        encode_pem_block("PRIVATE KEY", &pkcs8),
        encode_pem_block("PUBLIC KEY", &spki),
        key_id,
        pkcs8,
    )
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn assert_no_secret_in_tree(root: &Path, needles: &[Vec<u8>]) {
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_no_secret_in_tree(&path, needles);
        } else if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            for needle in needles {
                assert!(
                    !contains_subslice(&bytes, needle),
                    "private key material leaked into {}",
                    path.display()
                );
            }
        }
    }
}

fn foldable_run_journal(dir: &Path) {
    let mut store = Store::open(&dir.join("forge.db")).unwrap();
    import_fixture_run(&mut store, "conclude-already-done-hand-built");
}

fn write_signing_fixtures(
    dir: &Path,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    String,
    [u8; 32],
    Vec<u8>,
) {
    use std::os::unix::fs::PermissionsExt;
    let seed_a: [u8; 32] = *b"brokkr-1606-test-signing-seed-01";
    let seed_b: [u8; 32] = *b"brokkr-1606-test-signing-seed-02";
    let (priv_a_pem, pub_a_pem, key_id_a, pkcs8_a) = ed25519_pem_pair(seed_a);
    let (_, pub_b_pem, _, _) = ed25519_pem_pair(seed_b);

    let key_a = dir.join("signing-a.pem");
    std::fs::write(&key_a, &priv_a_pem).unwrap();
    std::fs::set_permissions(&key_a, std::fs::Permissions::from_mode(0o600)).unwrap();

    let open_key = dir.join("signing-open.pem");
    std::fs::write(&open_key, &priv_a_pem).unwrap();
    std::fs::set_permissions(&open_key, std::fs::Permissions::from_mode(0o644)).unwrap();

    let keyring = dir.join("keyring.pem");
    std::fs::write(
        &keyring,
        format!("# rotation keyring\n{pub_b_pem}\n{pub_a_pem}"),
    )
    .unwrap();
    (key_a, open_key, keyring, key_id_a, seed_a, pkcs8_a)
}

fn run_signed_backup(dir: &Path, key: &Path, to: &Path, db: &Path) -> (String, String, bool) {
    brokkr(
        dir,
        &[
            "journal",
            "backup",
            "--sign-key",
            key.to_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ],
    )
}

fn assert_signed_cli_unverified_status(dir: &Path, bundle_str: &str, verified_total_bytes: u64) {
    let expected = "integrity-only (unverified signature present)";
    let (vu_out, vu_err, vu_ok) = brokkr(dir, &["journal", "verify-backup", "--from", bundle_str]);
    assert!(vu_ok, "{vu_err}");
    let vu_doc: Value = serde_json::from_str(&vu_out).unwrap();
    assert_eq!(vu_doc["authenticity_status"], expected);
    assert_eq!(vu_doc["verification"]["kind"], "integrity-only");
    assert_eq!(vu_doc["verification"]["authenticated_provenance"], false);

    let (du_out, du_err, du_ok) = brokkr(dir, &["journal", "restore-drill", "--from", bundle_str]);
    assert!(du_ok, "{du_err}");
    let du_doc: Value = serde_json::from_str(&du_out).unwrap();
    assert_eq!(du_doc["authenticity_status"], expected);
    assert_eq!(du_doc["total_bundle_bytes"], verified_total_bytes);
}

#[test]
fn signed_recovery_bundle_cli_round_trip_and_secret_hygiene() {
    use base64::Engine as _;

    let dir = tempfile::tempdir().unwrap();
    foldable_run_journal(dir.path());
    let db = dir.path().join("forge.db");
    let (key_a, _, keyring, key_id_a, seed_a, pkcs8_a) = write_signing_fixtures(dir.path());
    let signed_dir = dir.path().join("signed-bundle");
    let (backup_out, backup_err, backup_ok) =
        run_signed_backup(dir.path(), &key_a, &signed_dir, &db);
    assert!(backup_ok, "{backup_err}");
    assert!(signed_dir.join("bundle.json").is_file());
    assert!(signed_dir.join("bundle.json.sig").is_file());
    assert!(
        backup_err.contains(&format!("signed ed25519 key {key_id_a}")),
        "{backup_err}"
    );

    let sidecar: Value =
        serde_json::from_slice(&std::fs::read(signed_dir.join("bundle.json.sig")).unwrap())
            .unwrap();
    assert_eq!(sidecar["schema"], "brokkr.recovery-bundle-signature.v1");
    assert_eq!(sidecar["algorithm"], "ed25519");
    assert_eq!(sidecar["key_id"], key_id_a);

    let seed_hex: String = seed_a.iter().map(|b| format!("{b:02x}")).collect();
    let b64 = &base64::engine::general_purpose::STANDARD;
    let needles = vec![
        seed_a.to_vec(),
        seed_hex.into_bytes(),
        b64.encode(seed_a).into_bytes(),
        b64.encode(&pkcs8_a).into_bytes(),
    ];
    for needle in &needles {
        assert!(!contains_subslice(backup_out.as_bytes(), needle));
        assert!(!contains_subslice(backup_err.as_bytes(), needle));
        assert!(!contains_subslice(&std::fs::read(&db).unwrap(), needle));
    }
    assert_no_secret_in_tree(&signed_dir, &needles);

    let expected_auth = format!("verified (ed25519 key {key_id_a})");
    let (s_str, k_str) = (signed_dir.to_str().unwrap(), keyring.to_str().unwrap());
    let (v_out, v_err, v_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "verify-backup",
            "--from",
            s_str,
            "--verify-key",
            k_str,
        ],
    );
    assert!(v_ok, "{v_err}");
    let v_doc: Value = serde_json::from_str(&v_out).unwrap();
    assert_eq!(v_doc["format"], "brokkr.recovery-bundle.v1");
    assert_eq!(v_doc["runs"], 1);
    assert_eq!(v_doc["events"], 8);
    assert_eq!(v_doc["manifests_verified"], 1);
    assert_eq!(v_doc["artifacts_verified"], 0);
    assert_eq!(v_doc["git_refs_verified"], 0);
    assert_eq!(v_doc["authenticity_status"], expected_auth);
    assert_eq!(v_doc["verification"]["kind"], "verified-ed25519");
    assert_eq!(v_doc["verification"]["authenticated_provenance"], true);

    let (d_out, d_err, d_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore-drill",
            "--from",
            s_str,
            "--verify-key",
            k_str,
        ],
    );
    assert!(d_ok, "{d_err}");
    let d_doc: Value = serde_json::from_str(&d_out).unwrap();
    assert_eq!(d_doc["authenticity_status"], expected_auth);
    assert!(
        d_err.contains(&format!("authenticity: {expected_auth}")),
        "{d_err}"
    );
    assert_signed_cli_unverified_status(
        dir.path(),
        s_str,
        d_doc["total_bundle_bytes"].as_u64().unwrap(),
    );

    let restored_db = dir.path().join("restored-signed.db");
    let (r_out, r_err, r_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore",
            "--from",
            s_str,
            "--to",
            restored_db.to_str().unwrap(),
            "--verify-key",
            k_str,
        ],
    );
    assert!(r_ok, "{r_err}");
    let r_doc: Value = serde_json::from_str(&r_out).unwrap();
    assert_eq!(r_doc["authenticity_status"], expected_auth);
    assert!(restored_db.is_file());
}

#[test]
fn signed_recovery_bundle_cli_refuses_open_key_unsigned_and_tampering() {
    let dir = tempfile::tempdir().unwrap();
    foldable_run_journal(dir.path());
    let db = dir.path().join("forge.db");
    let (key_a, open_key, keyring, _, _, _) = write_signing_fixtures(dir.path());
    let k_str = keyring.to_str().unwrap();

    let refused_dir = dir.path().join("refused-bundle");
    let (_, open_stderr, open_ok) = run_signed_backup(dir.path(), &open_key, &refused_dir, &db);
    assert!(!open_ok, "0644 private key must be refused");
    assert!(open_stderr.contains("permissions 0644"), "{open_stderr}");
    assert!(open_stderr.contains("chmod 600"), "{open_stderr}");
    assert!(!refused_dir.exists());

    let unsigned_dir = dir.path().join("unsigned-bundle");
    let u_str = unsigned_dir.to_str().unwrap();
    let (_, u_err, u_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "backup",
            "--bundle",
            "--to",
            u_str,
            "--db",
            db.to_str().unwrap(),
        ],
    );
    assert!(u_ok, "{u_err}");
    assert!(!unsigned_dir.join("bundle.json.sig").exists());
    let (ud_out, ud_err, ud_ok) =
        brokkr(dir.path(), &["journal", "restore-drill", "--from", u_str]);
    assert!(ud_ok, "{ud_err}");
    let ud_doc: Value = serde_json::from_str(&ud_out).unwrap();
    assert_eq!(ud_doc["authenticity_status"], "integrity-only (unsigned)");
    assert_eq!(ud_doc["verification"]["authenticated_provenance"], false);
    assert!(
        ud_err.contains("authenticity: integrity-only (unsigned)"),
        "{ud_err}"
    );

    let (_, uv_err, uv_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "verify-backup",
            "--from",
            u_str,
            "--verify-key",
            k_str,
        ],
    );
    assert!(!uv_ok, "unsigned bundle must fail closed with --verify-key");
    assert!(uv_err.contains("has no bundle.json.sig"), "{uv_err}");

    let signed_dir = dir.path().join("signed-bundle");
    let (_, sb_err, sb_ok) = run_signed_backup(dir.path(), &key_a, &signed_dir, &db);
    assert!(sb_ok, "{sb_err}");
    let mut manifest_bytes = std::fs::read(signed_dir.join("bundle.json")).unwrap();
    manifest_bytes[0] ^= 0x01;
    std::fs::write(signed_dir.join("bundle.json"), manifest_bytes).unwrap();
    let bad_restore_db = dir.path().join("must-stay-absent.db");
    let (_, tr_err, tr_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "restore",
            "--from",
            signed_dir.to_str().unwrap(),
            "--to",
            bad_restore_db.to_str().unwrap(),
            "--verify-key",
            k_str,
        ],
    );
    assert!(!tr_ok, "tampered bundle.json must fail closed");
    assert!(tr_err.contains("manifest_sha256"), "{tr_err}");
    assert!(!bad_restore_db.exists());

    // Single-byte whitespace mutation on `bundle.json.sig` must also fail closed.
    let ws_dir = dir.path().join("signed-ws-tamper");
    let (_, wsb_err, wsb_ok) = run_signed_backup(dir.path(), &key_a, &ws_dir, &db);
    assert!(wsb_ok, "{wsb_err}");
    let sig_text = std::fs::read_to_string(ws_dir.join("bundle.json.sig")).unwrap();
    std::fs::write(
        ws_dir.join("bundle.json.sig"),
        sig_text.replacen(' ', "\t", 1),
    )
    .unwrap();
    let (_, wsv_err, wsv_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "verify-backup",
            "--from",
            ws_dir.to_str().unwrap(),
            "--verify-key",
            k_str,
        ],
    );
    assert!(!wsv_ok, "space-to-tab bundle.json.sig must fail closed");
    assert!(wsv_err.contains("canonical"), "{wsv_err}");
}

#[test]
fn journal_anchor_check_accepts_relative_bare_repo_path() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(&work)
        .status()
        .unwrap();
    assert!(init.success());
    let db = dir.path().join("forge.db");
    let mut store = brokkr_store::Store::open(&db).unwrap();
    store
        .create_run(
            "rel-bare-run",
            "feature",
            "bundle",
            &serde_json::json!({"files": {}}),
        )
        .unwrap();
    drop(store);

    let db_str = db.to_str().unwrap();
    let work_str = work.to_str().unwrap();
    let (_, a_err, a_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "anchor",
            "--db",
            db_str,
            "--repo",
            work_str,
            "--run",
            "rel-bare-run",
        ],
    );
    assert!(a_ok, "anchor failed: {a_err}");

    let bare = dir.path().join("backup.git");
    let bare_init = std::process::Command::new("git")
        .args(["init", "--bare", "-q"])
        .arg(&bare)
        .status()
        .unwrap();
    assert!(bare_init.success());
    let fetch = std::process::Command::new("git")
        .current_dir(&bare)
        .args(["fetch", "-q"])
        .arg(&work)
        .arg("refs/forge/rel-bare-run:refs/forge/rel-bare-run")
        .status()
        .unwrap();
    assert!(fetch.success());

    let (chk_out, chk_err, chk_ok) = brokkr(
        dir.path(),
        &[
            "journal",
            "anchor",
            "--check",
            "--db",
            db_str,
            "--repo",
            "backup.git",
            "--run",
            "rel-bare-run",
        ],
    );
    assert!(chk_ok, "relative bare --check failed: {chk_err}");
    let report: serde_json::Value = serde_json::from_str(&chk_out).unwrap();
    assert_eq!(report["verdict"], "anchored");
}
