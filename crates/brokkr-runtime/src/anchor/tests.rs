use super::*;
use serde_json::json;

/// git's well-known empty tree, used to forge malformed legacy anchors.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    crate::realms::tests::initialised(dir.path());
    dir
}

fn empty_store(dir: &Path, run_id: &str) -> Store {
    let mut store = Store::open(&dir.join("forge.db")).unwrap();
    store
        .create_run(run_id, "feature", "bundle", &json!({"files": {}}))
        .unwrap();
    store
}

#[test]
fn anchor_embeds_the_export_and_vouches_the_repository_head() {
    let dir = repo();
    let mut store = empty_store(dir.path(), "run");

    let unborn = anchor(&store, dir.path(), "run").unwrap();
    let message: serde_json::Value = serde_json::from_str(
        &git(dir.path(), &["log", "-1", "--format=%B", &unborn], None).unwrap(),
    )
    .unwrap();
    assert_eq!(message["anchor"], "forge.journal-anchor/v3");
    assert_eq!(message["repo_head"], serde_json::Value::Null);
    assert_eq!(message["base"], serde_json::Value::Null);
    assert_eq!(message["patch"], serde_json::Value::Null);
    assert_eq!(
        git(dir.path(), &["show", &format!("{unborn}:run.ndjson")], None).unwrap(),
        store.export_ndjson("run").unwrap()
    );

    std::fs::write(dir.path().join("change"), "vouched").unwrap();
    git(dir.path(), &["add", "change"], None).unwrap();
    git(dir.path(), &["commit", "-q", "-m", "vouched head"], None).unwrap();
    let reviewed = git(dir.path(), &["rev-parse", "HEAD"], None).unwrap();
    store
        .append_next(
            "run",
            brokkr_core::envelope::EventType::TransitionDecided,
            json!({"inputs": {"reviewed_heads": {"repo": reviewed}}}),
            None,
            None,
        )
        .unwrap();
    std::fs::write(dir.path().join("change"), "not reviewed").unwrap();
    git(dir.path(), &["add", "change"], None).unwrap();
    git(dir.path(), &["commit", "-q", "-m", "later head"], None).unwrap();
    anchor(&store, dir.path(), "run").unwrap();
    let report = verify(&store, dir.path(), "run").unwrap();
    assert_eq!(report["repo_head"], reviewed);
    assert_eq!(report["chain_length"], 2);
    // The vouched head sits on the default branch itself, so the slice
    // measured against that branch is empty: a base, and no entries.
    assert_eq!(report["anchor"], "forge.journal-anchor/v3");
    assert_eq!(report["base"], reviewed);
    assert_eq!(report["patch"], json!({}));
}

fn commit(dir: &Path, path: &str, contents: &str, message: &str) -> String {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
    git(dir, &["add", "-A"], None).unwrap();
    git(dir, &["commit", "-q", "-m", message], None).unwrap();
    git(dir, &["rev-parse", "HEAD"], None).unwrap()
}

fn vouch(store: &mut Store, run_id: &str, head: &str) {
    store
        .append_next(
            run_id,
            EventType::TransitionDecided,
            json!({"inputs": {"reviewed_heads": {"repo": head}}}),
            None,
            None,
        )
        .unwrap();
}

fn anchored_message(dir: &Path, sha: &str) -> serde_json::Value {
    serde_json::from_str(&git(dir, &["log", "-1", "--format=%B", sha], None).unwrap()).unwrap()
}

/// Decision 0038 ruling 1: the branch a slice is measured against is
/// the remote's HEAD, then `main`, then `master`, else nothing.
#[test]
fn the_default_branch_is_the_remote_head_then_main_then_master_else_none() {
    let unborn = repo();
    assert_eq!(default_branch(unborn.path()), None);

    let trunk = repo();
    git(
        trunk.path(),
        &["symbolic-ref", "HEAD", "refs/heads/trunk"],
        None,
    )
    .unwrap();
    commit(trunk.path(), "a", "a", "trunk");
    assert_eq!(default_branch(trunk.path()), None);

    let master = repo();
    git(
        master.path(),
        &["symbolic-ref", "HEAD", "refs/heads/master"],
        None,
    )
    .unwrap();
    commit(master.path(), "a", "a", "master");
    assert_eq!(default_branch(master.path()).as_deref(), Some("master"));

    let main = repo();
    git(
        main.path(),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
        None,
    )
    .unwrap();
    let sha = commit(main.path(), "a", "a", "main");
    assert_eq!(default_branch(main.path()).as_deref(), Some("main"));
    git(
        main.path(),
        &["update-ref", "refs/remotes/origin/main", &sha],
        None,
    )
    .unwrap();
    git(
        main.path(),
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
        None,
    )
    .unwrap();
    assert_eq!(default_branch(main.path()).as_deref(), Some("origin/main"));
}

/// Decision 0038 rulings 1 and 2: the anchor records what the slice
/// changed per file; a clean rebase keeps every entry, and a changed
/// hunk moves exactly the entry it lives in.
#[test]
fn the_patch_identity_survives_a_rebase_and_names_the_file_that_changed() {
    let dir = repo();
    git(
        dir.path(),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
        None,
    )
    .unwrap();
    commit(dir.path(), "src/lib.txt", "one\n", "base");
    let base = commit(dir.path(), "README.md", "# readme\n", "base readme");

    git(dir.path(), &["checkout", "-q", "-b", "slice"], None).unwrap();
    std::fs::write(dir.path().join("src/lib.txt"), "one\ntwo\n").unwrap();
    let head = commit(dir.path(), "docs/page.md", "# page\n", "the slice");

    // The journal lives beside the repository, not in it: `add -A` in the
    // fixture commits would otherwise sweep the SQLite files into main and
    // block the rebase (Windows keeps its -wal and -shm files open).
    let side = tempfile::tempdir().unwrap();
    let mut store = empty_store(side.path(), "first");
    vouch(&mut store, "first", &head);
    let first = anchored_message(dir.path(), &anchor(&store, dir.path(), "first").unwrap());
    assert_eq!(first["anchor"], "forge.journal-anchor/v3");
    assert_eq!(first["repo_head"], head);
    assert_eq!(first["base"], base);
    let patch = first["patch"].as_object().unwrap();
    assert_eq!(
        patch.keys().collect::<Vec<_>>(),
        ["docs/page.md", "src/lib.txt"]
    );
    let report = verify(&store, dir.path(), "first").unwrap();
    assert_eq!(report["patch"], first["patch"]);

    // main moves under the slice; the rebase renews the head and
    // nothing else.
    git(dir.path(), &["checkout", "-q", "main"], None).unwrap();
    commit(dir.path(), "CHANGELOG.md", "moved\n", "main moves");
    git(dir.path(), &["checkout", "-q", "slice"], None).unwrap();
    git(dir.path(), &["rebase", "-q", "main"], None).unwrap();
    let rebased = git(dir.path(), &["rev-parse", "HEAD"], None).unwrap();
    assert_ne!(rebased, head);
    store
        .create_run("second", "feature", "bundle", &json!({"files": {}}))
        .unwrap();
    vouch(&mut store, "second", &rebased);
    let second = anchored_message(dir.path(), &anchor(&store, dir.path(), "second").unwrap());
    assert_ne!(second["base"], base);
    assert_eq!(second["patch"], first["patch"]);

    // One more hunk in the page: only that entry moves.
    let edited = commit(
        dir.path(),
        "docs/page.md",
        "# page\n\nmore\n",
        "edit the page",
    );
    store
        .create_run("third", "feature", "bundle", &json!({"files": {}}))
        .unwrap();
    vouch(&mut store, "third", &edited);
    let third = anchored_message(dir.path(), &anchor(&store, dir.path(), "third").unwrap());
    assert_eq!(third["patch"]["src/lib.txt"], first["patch"]["src/lib.txt"]);
    assert_ne!(
        third["patch"]["docs/page.md"],
        first["patch"]["docs/page.md"]
    );

    // A file moved whole: a rename is never paired, so the map carries
    // the deletion and the addition as two paths, and the old path does
    // not vanish from the record by being moved.
    git(dir.path(), &["mv", "src/lib.txt", "src/moved.txt"], None).unwrap();
    git(dir.path(), &["commit", "-q", "-m", "move the file"], None).unwrap();
    let moved = git(dir.path(), &["rev-parse", "HEAD"], None).unwrap();
    store
        .create_run("fourth", "feature", "bundle", &json!({"files": {}}))
        .unwrap();
    vouch(&mut store, "fourth", &moved);
    let fourth = anchored_message(dir.path(), &anchor(&store, dir.path(), "fourth").unwrap());
    assert_eq!(
        fourth["patch"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["docs/page.md", "src/lib.txt", "src/moved.txt"]
    );
    assert_ne!(
        fourth["patch"]["src/lib.txt"],
        first["patch"]["src/lib.txt"]
    );
}

/// Decision 0038 ruling 1 says "per file", and a path is a name, not a
/// pattern: a leading `:` is not pathspec magic, `[1]` is not a glob
/// that also names its sibling, and a non-ASCII byte does not quote the
/// path into one that matches nothing. Each of those would otherwise
/// give the file an id that is empty (and null the whole map) or one
/// that is its sibling's too.
#[test]
fn a_path_is_a_name_not_a_pattern_and_keeps_its_own_id() {
    // The colon is pathspec magic and the point of the test.
    let odd = "docs/:a[1]ð.md";
    let dir = repo();
    git(
        dir.path(),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
        None,
    )
    .unwrap();
    commit(dir.path(), "docs/a1.md", "a\n", "base");
    git(dir.path(), &["checkout", "-q", "-b", "slice"], None).unwrap();
    std::fs::write(dir.path().join("docs/a1.md"), "a\nb\n").unwrap();
    let head = commit(dir.path(), odd, "x\n", "the slice");

    // The journal lives beside the repository, not in it: `add -A` in the
    // fixture commits would otherwise sweep the SQLite files into main and
    // block the rebase (Windows keeps its -wal and -shm files open).
    let side = tempfile::tempdir().unwrap();
    let mut store = empty_store(side.path(), "first");
    vouch(&mut store, "first", &head);
    let first = anchored_message(dir.path(), &anchor(&store, dir.path(), "first").unwrap());
    let patch = first["patch"].as_object().expect("a map, not null");
    // The map is keyed by path in byte order: the colon sorts before the
    // digit on Unix, and its absence sorts after it on Windows.
    let mut expected = [odd, "docs/a1.md"];
    expected.sort_unstable();
    assert_eq!(patch.keys().collect::<Vec<_>>(), expected);
    assert_eq!(patch[odd].as_str().unwrap().len(), 40);

    // The sibling the glob would have paired moves; the named path's id
    // does not.
    let edited = commit(dir.path(), "docs/a1.md", "a\nb\nc\n", "edit the sibling");
    store
        .create_run("second", "feature", "bundle", &json!({"files": {}}))
        .unwrap();
    vouch(&mut store, "second", &edited);
    let second = anchored_message(dir.path(), &anchor(&store, dir.path(), "second").unwrap());
    assert_eq!(second["patch"][odd], first["patch"][odd]);
    assert_ne!(second["patch"]["docs/a1.md"], first["patch"]["docs/a1.md"]);

    // The named path itself moves; so does its id, and only its id.
    let named = commit(dir.path(), odd, "x\ny\n", "edit the named path");
    store
        .create_run("third", "feature", "bundle", &json!({"files": {}}))
        .unwrap();
    vouch(&mut store, "third", &named);
    let third = anchored_message(dir.path(), &anchor(&store, dir.path(), "third").unwrap());
    assert_ne!(third["patch"][odd], first["patch"][odd]);
    assert_eq!(third["patch"]["docs/a1.md"], second["patch"]["docs/a1.md"]);
}

#[test]
fn an_unknown_anchor_version_is_refused_not_guessed() {
    let dir = repo();
    let store = empty_store(dir.path(), "run");
    let (seq, hash) = store.head_hash("run").unwrap();
    let future = json!({
        "anchor": "forge.journal-anchor/v9",
        "run_id": "run",
        "seq": seq,
        "journal_head_hash": hash,
    })
    .to_string();
    let commit = git(dir.path(), &["commit-tree", EMPTY_TREE], Some(&future)).unwrap();
    git(dir.path(), &["update-ref", &ref_name("run"), &commit], None).unwrap();
    assert!(matches!(
        verify(&store, dir.path(), "run"),
        Err(AnchorError::Mismatch(message)) if message.contains("unknown anchor version")
    ));
}

#[test]
fn a_vouched_head_is_one_full_recorded_object_id_or_nothing() {
    let event = |reviewed_heads: serde_json::Value| {
        crate::envelope_builder::EnvelopeBuilder::new(
            EventType::TransitionDecided,
            json!({"inputs": {"reviewed_heads": reviewed_heads}}),
        )
        .at("2026-09-02T00:00:00Z")
        .hash("a".repeat(64))
        .build()
    };
    let head = "A".repeat(40);
    assert_eq!(
        vouched_head(&[event(json!({"repo": head}))]),
        Some("a".repeat(40))
    );
    for invalid in [
        json!(null),
        json!({}),
        json!({"repo": null}),
        json!({"repo": "short"}),
        json!({"repo": "z".repeat(40)}),
        json!({"repo": "a".repeat(40), "other": "b".repeat(40)}),
    ] {
        assert_eq!(vouched_head(&[event(invalid)]), None);
    }
    let mut unrelated = event(json!({"repo": "b".repeat(40)}));
    unrelated.event_type = EventType::RunStarted;
    assert_eq!(vouched_head(&[unrelated]), None);
    let mut absent = event(json!({"repo": "b".repeat(40)}));
    absent.payload = json!({});
    assert_eq!(vouched_head(&[absent]), None);
}

#[test]
fn a_git_that_never_starts_is_no_answer_and_a_failure_is_one() {
    let missing = Path::new("/forge/definitely/missing/repository");
    let never = |asked| {
        matches!(
            asked,
            Err(AnchorError::Unanswered(Unanswered::NotStarted(
                std::io::ErrorKind::NotFound
            )))
        )
    };
    let hash = ["hash-object", "-t", "tree", "--stdin"];
    assert!(never(git(missing, &hash, Some(""))));
    assert!(never(git(missing, &["status"], None)));
    let unasked = answered(git(missing, &["status"], None)).unwrap_err();
    assert_eq!(
        unasked.to_string(),
        "git gave no answer: git could not start: entity not found"
    );
    let dir = repo();
    let absent = ["rev-parse", "--verify", "-q", "refs/heads/absent"];
    assert_eq!(answered(git(dir.path(), &absent, None)).unwrap(), None);
}

#[test]
fn malformed_and_hash_only_mismatched_anchors_refuse() {
    let dir = repo();
    let store = empty_store(dir.path(), "run");
    let reference = ref_name("run");

    let malformed = git(dir.path(), &["commit-tree", EMPTY_TREE], Some("not-json")).unwrap();
    git(dir.path(), &["update-ref", &reference, &malformed], None).unwrap();
    assert!(matches!(
        verify(&store, dir.path(), "run"),
        Err(AnchorError::Mismatch(message)) if message.contains("unreadable anchor message")
    ));

    let wrong_hash = json!({
        "anchor":"forge.journal-anchor/v1",
        "run_id":"run",
        "seq":0,
        "journal_head_hash":"wrong"
    })
    .to_string();
    let commit = git(dir.path(), &["commit-tree", EMPTY_TREE], Some(&wrong_hash)).unwrap();
    git(dir.path(), &["update-ref", &reference, &commit], None).unwrap();
    assert!(matches!(
        verify(&store, dir.path(), "run"),
        Err(AnchorError::Mismatch(_))
    ));
}

#[test]
fn parse_message_accepts_known_versions_and_refuses_unknown_or_incomplete() {
    let valid = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "run-1",
        "seq": 4,
        "journal_head_hash": "abc",
    })
    .to_string();
    let parsed = parse_message(&valid).unwrap();
    assert_eq!(
        parsed,
        AnchorMessage {
            run_id: "run-1".into(),
            seq: 4,
            journal_head_hash: "abc".into(),
        }
    );

    assert!(matches!(
        parse_message("not-json"),
        Err(AnchorError::Mismatch(msg)) if msg.contains("unreadable anchor message")
    ));
    assert!(matches!(
        parse_message(r#"{"anchor":"forge.journal-anchor/v99","run_id":"r","seq":1,"journal_head_hash":"h"}"#),
        Err(AnchorError::Mismatch(msg)) if msg.contains("unknown anchor version")
    ));
    assert!(matches!(
        parse_message(r#"{"anchor":"forge.journal-anchor/v3","run_id":"r"}"#),
        Err(AnchorError::Mismatch(msg)) if msg.contains("unreadable anchor message")
    ));

    let dir = repo();
    let store = empty_store(dir.path(), "run");
    let (seq, hash) = store.head_hash("run").unwrap();
    let wrong_run = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "other-run",
        "seq": seq,
        "journal_head_hash": hash,
    })
    .to_string();
    let commit = git(dir.path(), &["commit-tree", EMPTY_TREE], Some(&wrong_run)).unwrap();
    git(dir.path(), &["update-ref", &ref_name("run"), &commit], None).unwrap();
    assert!(matches!(
        verify(&store, dir.path(), "run"),
        Err(AnchorError::Mismatch(_))
    ));
    assert!(matches!(
        verify(&store, dir.path(), "missing-anchor"),
        Err(AnchorError::NoAnchor(ref id)) if id == "missing-anchor"
    ));
    let wrong_seq = json!({
        "anchor": "forge.journal-anchor/v3",
        "run_id": "run",
        "seq": seq + 1,
        "journal_head_hash": hash,
    })
    .to_string();
    let seq_commit = git(dir.path(), &["commit-tree", EMPTY_TREE], Some(&wrong_seq)).unwrap();
    git(
        dir.path(),
        &["update-ref", &ref_name("run"), &seq_commit],
        None,
    )
    .unwrap();
    assert!(matches!(
        verify(&store, dir.path(), "run"),
        Err(AnchorError::Mismatch(_))
    ));
}

#[test]
fn verify_supports_explicit_bare_repo_and_refuses_planted_non_bare_gitdir() {
    let dir = repo();
    let store = empty_store(dir.path(), "run");
    let first = anchor(&store, dir.path(), "run").unwrap();

    // 1. A genuine bare clone (`git init --bare`) verifies under safe.bareRepository=explicit.
    let bare = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("git")
        .args(["clone", "--bare", "--quiet"])
        .arg(dir.path())
        .arg(bare.path())
        .status()
        .unwrap();
    assert!(status.success());
    let fetch = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(bare.path())
        .args(["fetch", "--quiet"])
        .arg(dir.path())
        .arg("refs/forge/run:refs/forge/run")
        .status()
        .unwrap();
    assert!(fetch.success());
    let bare_report = verify(&store, bare.path(), "run").unwrap();
    assert_eq!(bare_report["verdict"], "anchored");
    assert_eq!(bare_report["tip"], first);
    assert_eq!(bare_report["chain_length"], 1);

    // 2. A planted non-bare gitdir (`core.bare=false`, `core.worktree=<dir>`) is
    //    never treated as an explicit bare repository, nor is a directory inside it.
    let planted = dir.path().join("packages");
    let planted_app = planted.join("app");
    std::fs::create_dir_all(planted.join("refs/forge")).unwrap();
    std::fs::create_dir_all(planted.join("objects/info")).unwrap();
    std::fs::create_dir_all(&planted_app).unwrap();
    std::fs::write(planted.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(planted.join("refs/forge/run"), format!("{first}\n")).unwrap();
    std::fs::write(
        planted.join("objects/info/alternates"),
        format!("{}\n", dir.path().join(".git/objects").display()),
    )
    .unwrap();
    std::fs::write(
        planted.join("config"),
        format!(
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = {}\n",
            dir.path().display()
        ),
    )
    .unwrap();
    assert!(is_explicit_bare_repo(&planted, HandsBoundary::Namespace)
        .unwrap()
        .is_none());
    assert!(
        is_explicit_bare_repo(&planted_app, HandsBoundary::Namespace)
            .unwrap()
            .is_none()
    );
    // Subdirectory inside a real bare repository is never treated as the bare repo itself.
    let bare_sub = bare.path().join("objects");
    assert!(is_explicit_bare_repo(&bare_sub, HandsBoundary::Namespace)
        .unwrap()
        .is_none());
    assert!(matches!(
        verify(&store, &planted, "run"),
        Err(AnchorError::NoAnchor(ref id)) if id == "run"
    ));
    assert!(matches!(
        verify(&store, &planted_app, "run"),
        Err(AnchorError::NoAnchor(ref id)) if id == "run"
    ));

    // 3. Nonexistent and empty non-git directories are refused cleanly.
    let empty = tempfile::tempdir().unwrap();
    assert!(matches!(
        verify(&store, empty.path(), "run"),
        Err(AnchorError::NoAnchor(ref id)) if id == "run"
    ));
    let absent = empty.path().join("does-not-exist");
    assert!(matches!(
        verify(&store, &absent, "run"),
        Err(AnchorError::NoAnchor(ref id)) if id == "run"
    ));
}

#[test]
fn verify_reports_git_errors_for_dangling_and_broken_anchor_chains() {
    // 1. An anchor ref pointing to a missing object fails `log` with AnchorError::Git.
    let dangling_repo = repo();
    let dangling_store = empty_store(dangling_repo.path(), "run");
    let ref_dir = dangling_repo.path().join(".git/refs/forge");
    std::fs::create_dir_all(&ref_dir).unwrap();
    std::fs::write(
        ref_dir.join("run"),
        "1111111111111111111111111111111111111111\n",
    )
    .unwrap();
    assert!(matches!(
        verify(&dangling_store, dangling_repo.path(), "run"),
        Err(AnchorError::Git {
            verb: "command",
            ..
        })
    ));

    // 2. A chained anchor whose parent loose object is missing fails `rev-list` with AnchorError::Git.
    let dir = repo();
    let mut store = empty_store(dir.path(), "run");
    let first = anchor(&store, dir.path(), "run").unwrap();
    store
        .append_next(
            "run",
            EventType::PhaseEntered,
            json!({"phase": "review"}),
            None,
            None,
        )
        .unwrap();
    let _second = anchor(&store, dir.path(), "run").unwrap();
    let parent_obj = dir
        .path()
        .join(".git/objects")
        .join(&first[..2])
        .join(&first[2..]);
    std::fs::remove_file(&parent_obj).unwrap();
    assert!(matches!(
        verify(&store, dir.path(), "run"),
        Err(AnchorError::Git {
            verb: "command",
            ..
        })
    ));
}

#[test]
fn verify_handles_relative_bare_repo_path_and_preserves_namespace_ownership_refusal() {
    const REL_BARE_DB: &str = "BROKKR_TEST_ANCHOR_REL_BARE_DB";
    const REL_BARE_NAME: &str = "BROKKR_TEST_ANCHOR_REL_BARE_NAME";
    const FOREIGN_BARE_DIR: &str = "BROKKR_TEST_ANCHOR_FOREIGN_BARE_DIR";

    if let (Some(db), Some(rel_name)) = (
        std::env::var_os(REL_BARE_DB),
        std::env::var_os(REL_BARE_NAME),
    ) {
        let store = Store::open(Path::new(&db)).unwrap();
        let rel_path = Path::new(&rel_name);
        assert!(rel_path.is_relative());
        let report = verify(&store, rel_path, "run").unwrap();
        assert_eq!(report["verdict"], "anchored");
        return;
    }
    if let (Some(db), Some(bare_dir)) = (
        std::env::var_os(REL_BARE_DB),
        std::env::var_os(FOREIGN_BARE_DIR),
    ) {
        let store = Store::open(Path::new(&db)).unwrap();
        let bare = Path::new(&bare_dir);
        assert!(
            is_explicit_bare_repo(bare, HandsBoundary::Namespace)
                .unwrap()
                .is_none(),
            "foreign-owned bare repo must refuse implicit ownership probe under Namespace"
        );
        assert!(
            is_explicit_bare_repo(bare, HandsBoundary::Container)
                .unwrap()
                .is_some(),
            "Container boundary scopes safe.directory to the explicit bare repo"
        );
        assert!(matches!(
            verify(&store, bare, "run"),
            Err(AnchorError::NoAnchor(ref id)) if id == "run"
        ));
        return;
    }

    let dir = repo();
    let db_path = dir.path().join("forge.db");
    let store = empty_store(dir.path(), "run");
    let tip = anchor(&store, dir.path(), "run").unwrap();

    let parent = tempfile::tempdir().unwrap();
    let bare = parent.path().join("backup.git");
    let init = std::process::Command::new("git")
        .args(["init", "--bare", "-q"])
        .arg(&bare)
        .status()
        .unwrap();
    assert!(init.success());
    let fetch = std::process::Command::new("git")
        .current_dir(&bare)
        .args(["fetch", "-q"])
        .arg(dir.path())
        .arg("refs/forge/run:refs/forge/run")
        .status()
        .unwrap();
    assert!(fetch.success());

    let test_name = concat!(
        module_path!(),
        "::verify_handles_relative_bare_repo_path_and_preserves_namespace_ownership_refusal"
    )
    .strip_prefix("brokkr_runtime::")
    .unwrap();

    // 1. Relative `--repo backup.git` verifies cleanly instead of returning NoAnchor.
    let rel_out = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(parent.path())
        .args(["--exact", test_name, "--nocapture"])
        .env(REL_BARE_DB, &db_path)
        .env(REL_BARE_NAME, "backup.git")
        .output()
        .unwrap();
    assert!(
        rel_out.status.success(),
        "relative bare repo verify failed: {}\n{}",
        String::from_utf8_lossy(&rel_out.stdout),
        String::from_utf8_lossy(&rel_out.stderr)
    );

    // 2. Foreign-owned bare repo under Namespace mode preserves ownership refusal.
    let bin_dir = tempfile::tempdir().unwrap();
    let foreign_path = crate::engine::worktree::tests::foreign_owner_git_path(bin_dir.path());
    let foreign_out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("PATH", foreign_path)
        .env(REL_BARE_DB, &db_path)
        .env(FOREIGN_BARE_DIR, &bare)
        .output()
        .unwrap();
    assert!(
        foreign_out.status.success(),
        "foreign bare repo ownership test failed: {}\n{}",
        String::from_utf8_lossy(&foreign_out.stdout),
        String::from_utf8_lossy(&foreign_out.stderr)
    );
    assert_eq!(verify(&store, &bare, "run").unwrap()["tip"], tip);
}

#[test]
fn anchor_commit_tree_uses_global_identity_and_falls_back_when_absent() {
    const MODE: &str = "BROKKR_TEST_ANCHOR_ID_MODE";
    const REPO_ENV: &str = "BROKKR_TEST_ANCHOR_ID_REPO";
    const DB_ENV: &str = "BROKKR_TEST_ANCHOR_ID_DB";

    if let Some(mode) = std::env::var_os(MODE) {
        let repo_path = PathBuf::from(std::env::var_os(REPO_ENV).unwrap());
        let store = Store::open(&PathBuf::from(std::env::var_os(DB_ENV).unwrap())).unwrap();
        let sha = anchor(&store, &repo_path, "run").unwrap();
        let author = git(
            &repo_path,
            &["show", "-s", "--format=%an <%ae>", &sha],
            None,
        )
        .unwrap();
        if mode == "global" {
            assert_eq!(author, "Global Operator <global@example.test>");
        } else {
            assert_eq!(author, "Brokkr Anchor <brokkr-anchor@local>");
        }
        return;
    }

    let test_name = concat!(
        module_path!(),
        "::anchor_commit_tree_uses_global_identity_and_falls_back_when_absent"
    )
    .strip_prefix("brokkr_runtime::")
    .unwrap();

    for (mode, global_body) in [
        (
            "global",
            "[user]\n\tname = Global Operator\n\temail = global@example.test\n",
        ),
        ("fallback", ""),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let repo_dir = dir.path().join("repo");
        std::fs::create_dir(&repo_dir).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&repo_dir)
            .status()
            .unwrap();
        assert!(init.success());
        // Require explicit config-only identity with NO local user.name/user.email.
        let cfg = std::process::Command::new("git")
            .current_dir(&repo_dir)
            .args(["config", "--local", "user.useConfigOnly", "true"])
            .status()
            .unwrap();
        assert!(cfg.success());

        let db_path = dir.path().join("forge.db");
        let _store = empty_store(dir.path(), "run");

        let global_cfg = dir.path().join("global.gitconfig");
        std::fs::write(&global_cfg, global_body).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test_name, "--nocapture"])
            .env(MODE, mode)
            .env(REPO_ENV, &repo_dir)
            .env(DB_ENV, &db_path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &global_cfg)
            .env_remove("GIT_CONFIG_SYSTEM")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "anchor identity mode={mode} failed: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// Commission 1088b13 finding 1 and 1088b15 item 2: the production
/// `anchor::verify` reader must never take direction from a seat-written
/// `.git/commondir`. With the chief's adversarial layout, it refuses with a
/// typed reason (the primary git dir carries `commondir`) and never invokes
/// the redirected `gpg.program`, whose marker script must stay absent.
#[test]
fn verify_refuses_poisoned_commondir_and_never_runs_gpg_program() {
    let dir = tempfile::tempdir().unwrap();
    let fx = crate::git_pin_fixture::plant(dir.path());
    let store = empty_store(dir.path(), "run");
    // Anchor the run while the repository is still unpoisoned, then plant
    // the seat-written commondir that redirects config and refs.
    let commondir = fx.repo.join(".git/commondir");
    std::fs::remove_file(&commondir).unwrap();
    anchor(&store, &fx.repo, "run").unwrap();
    std::fs::write(&commondir, "evil\n").unwrap();
    let outcome = verify(&store, &fx.repo, "run");
    assert!(
        !fx.marker.exists(),
        "verify must never run the redirected gpg.program"
    );
    let expected = fx.repo.canonicalize().unwrap().join(".git/commondir");
    assert!(
        matches!(
            &outcome,
            Err(AnchorError::Pin(GitPinError::PrimaryCommonDir { path }))
                if path.as_path() == expected
        ),
        "expected typed commondir pin refusal, got {outcome:?}"
    );
    // Keep-refs, which ask through the same helper, keep the typed refusal.
    let kept = crate::keep_refs::list(&fx.repo).unwrap_err();
    assert!(
        matches!(
            &kept,
            crate::keep_refs::KeepRefsError::Pin(GitPinError::PrimaryCommonDir { path })
                if path.as_path() == expected
        ),
        "expected typed pin error from keep-refs, got {kept:?}"
    );
}

/// Commission 1088b14 finding 1 and 1088b15 item 2: a partial clone whose
/// promised object is missing must never run its repository-configured
/// transport from production `anchor::verify`'s `log -1 --format=%B`; the
/// read fails cleanly and leaves no marker.
#[test]
fn verify_never_lazy_fetches_through_repository_transport() {
    for (name, variant) in [
        ("ext", crate::git_lazy_fetch_fixture::LazyFetchVariant::Ext),
        (
            "helper",
            crate::git_lazy_fetch_fixture::LazyFetchVariant::RemoteHelperAlias,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let fx = crate::git_lazy_fetch_fixture::plant(dir.path(), name, variant);
        let store = empty_store(dir.path(), "run");
        let reference = fx.repo.join(".git/refs/forge/run");
        std::fs::create_dir_all(reference.parent().unwrap()).unwrap();
        std::fs::write(&reference, format!("{}\n", fx.deleted_commit)).unwrap();
        let outcome = verify(&store, &fx.repo, "run");
        assert!(
            !fx.marker.exists(),
            "{variant:?}: verify must never run the promised transport"
        );
        assert!(
            matches!(
                &outcome,
                Err(AnchorError::Git {
                    verb: "command",
                    ..
                })
            ),
            "{variant:?}: expected typed git failure, got {outcome:?}"
        );
    }
}

fn unanswered<T: std::fmt::Debug>((answer, waited): (Result<T, AnchorError>, usize), waits: usize) {
    let error = answer.unwrap_err();
    assert!(
        matches!(
            error,
            AnchorError::Unanswered(Unanswered::Deadline)
                | AnchorError::Pin(GitPinError::Unanswered {
                    cause: Unanswered::Deadline,
                    ..
                })
        ),
        "{error}"
    );
    assert_eq!(waited, waits);
}

/// A bare repository the pins refuse is not one without an anchor: `verify`
/// refuses with their cause. Mutation: `is_explicit_bare_repo` keeping only
/// an unanswered Git's refusal.
#[test]
fn a_refused_bare_repository_is_not_called_unanchored() {
    let dir = repo();
    let store = empty_store(dir.path(), "run");
    anchor(&store, dir.path(), "run").unwrap();
    let bare = dir.path().join("bare.git");
    let cloned = std::process::Command::new("git")
        .args(["clone", "-q", "--bare"])
        .args([dir.path(), &bare])
        .status()
        .unwrap();
    assert!(cloned.success());
    let alternates = bare.join("objects/info/alternates");
    let _ = std::fs::remove_file(&alternates);
    brokkr_hands::hands::corpus::fifo(&alternates, 0o600);
    let refused = verify(&store, &bare, "run").unwrap_err();
    assert!(matches!(refused, AnchorError::Pin(_)), "{refused}");
    let alternates = alternates.canonicalize().unwrap();
    let told = refused.to_string();
    assert!(told.contains(&alternates.display().to_string()), "{told}");
}

/// A repository that stalls takes no anchor, keeps one it has from being
/// called absent or forged, and is waited on once. Mutation: `answered`
/// reading an unanswered question as no answer.
#[test]
fn a_stalled_repository_refuses_the_anchor_after_one_wait() {
    crate::engine::tests::own_engine!();
    use brokkr_hands::hands::corpus::{
        stall_alternate_chain, stall_branch, stall_included_config, stalled,
    };
    let anchored = |stall: fn(&Path)| {
        let dir = repo();
        let store = empty_store(dir.path(), "run");
        anchor(&store, dir.path(), "run").unwrap();
        stall(dir.path());
        (dir, store)
    };
    let stalls: [fn(&Path); 2] = [
        |repo| drop(stall_included_config(repo)),
        stall_alternate_chain,
    ];
    for stall in stalls {
        let (dir, store) = anchored(stall);
        unanswered(stalled(|| anchor(&store, dir.path(), "run")), 1);
        unanswered(stalled(|| verify(&store, dir.path(), "run")), 1);
    }

    let dir = repo();
    let head = crate::engine::tests::git_commit(dir.path(), "base");
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(dir.path(), trust).unwrap();
    stall_branch(dir.path());
    unanswered(stalled(|| patch_identity(&pins, trust, &head)), 1);
}
