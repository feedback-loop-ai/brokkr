//! Pinned-store transcript masking proofs (decision 0012's 2026-11-30
//! addendum, #1461 item 5, R8).

use std::os::unix::fs::PermissionsExt;

use brokkr_core::envelope::EventType;
use brokkr_hands::secret::store_set;
use brokkr_store::Store;
use brokkr_view::transcript::{Block, BlockKind, TranscriptKind, TranscriptRead, Turn};
use serde_json::json;

use super::*;
use crate::tests::fresh_value::{assert_no_path_holds, fresh_value};

fn empty_read() -> TranscriptRead {
    TranscriptRead::readable(
        None,
        false,
        TranscriptKind::DshSession,
        None,
        Vec::new(),
        false,
        0,
        0,
    )
}

fn mask_dirs() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let journal = root.join("state/forge.db");
    let beside = root.join("state/secrets.env");
    let host = root.join("xdg/brokkr/secrets.env");
    std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    (dir, root, journal, beside, host)
}

fn open_and_start(runs: &[(&str, serde_json::Value)]) -> (tempfile::TempDir, PathBuf, Store) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    for (run_id, payload) in runs {
        store.create_run(run_id, "b", "d", &json!({})).unwrap();
        store
            .append_next(run_id, EventType::RunStarted, payload.clone(), None, None)
            .unwrap();
    }
    (dir, db, store)
}

fn assert_one_notice_contains(read: &TranscriptRead, needles: &[&str]) {
    assert_eq!(read.notices.len(), 1, "{:?}", read.notices);
    for needle in needles {
        assert!(
            read.notices[0].contains(needle),
            "missing {needle:?} in {:?}",
            read.notices
        );
    }
}

fn sample_read(text: &str) -> TranscriptRead {
    let mut read = empty_read();
    read.turns.push(Turn {
        role: brokkr_view::transcript::Role::Assistant,
        ts: "2026-11-30T12:00:00Z".into(),
        blocks: vec![Block {
            kind: BlockKind::Text,
            text: text.into(),
        }],
    });
    read
}

#[test]
fn pinned_host_store_masks_values_held_there_and_names_each_store() {
    let (_dir, _root, journal, beside, host) = mask_dirs();

    let host_val = "fake-host-only-secret-1461b";
    let local_val = "fake-journal-beside-secret-1461b";
    store_set(&host, "DASHSCOPE_API_KEY", host_val).unwrap();

    // 1. Value held ONLY in the pinned host store -> masked, notice names host store
    let read = mask_run_secrets(
        sample_read(&format!("leaked {host_val}")),
        Ok(Some(&host)),
        &journal,
    );
    assert_eq!(
        read.turns[0].blocks[0].text,
        "leaked [secret:DASHSCOPE_API_KEY]"
    );
    assert_one_notice_contains(&read, &[&host.display().to_string(), "DASHSCOPE_API_KEY"]);

    // 2. Values in BOTH host store AND store beside journal -> superset masked, notice names EACH
    store_set(&beside, "GH_TOKEN", local_val).unwrap();
    let read = mask_run_secrets(
        sample_read(&format!("host={host_val} local={local_val}")),
        Ok(Some(&host)),
        &journal,
    );
    assert_eq!(
        read.turns[0].blocks[0].text,
        "host=[secret:DASHSCOPE_API_KEY] local=[secret:GH_TOKEN]"
    );
    assert_one_notice_contains(
        &read,
        &[
            &host.display().to_string(),
            &beside.display().to_string(),
            "DASHSCOPE_API_KEY",
            "GH_TOKEN",
        ],
    );

    // 3. Pinned to the same store as beside the journal -> store named once
    let read = mask_run_secrets(
        sample_read(&format!("local={local_val}")),
        Ok(Some(&beside)),
        &journal,
    );
    assert_eq!(read.turns[0].blocks[0].text, "local=[secret:GH_TOKEN]");
    assert_eq!(
        read.notices[0]
            .matches(&beside.display().to_string())
            .count(),
        1,
        "{:?}",
        read.notices
    );
}

#[test]
fn unpinned_run_keeps_todays_behaviour_and_pinned_errors_and_empty_stores_report_cleanly() {
    let (_dir, root, journal, beside, host) = mask_dirs();

    let local_val = "fake-unpinned-local-1461b";
    store_set(&beside, "GH_TOKEN", local_val).unwrap();

    // Unpinned run matches mask_secrets verbatim (populated, empty turns, absent store, broad mode)
    let unpinned = mask_run_secrets(sample_read(&format!("val={local_val}")), Ok(None), &journal);
    let direct =
        crate::local_transcript::mask_secrets(sample_read(&format!("val={local_val}")), &beside);
    assert_eq!(unpinned, direct);
    assert!(crate::local_transcript::mask_secrets(empty_read(), &beside)
        .notices
        .is_empty());
    assert_one_notice_contains(
        &crate::local_transcript::mask_secrets(sample_read("plain"), &root.join("none.env")),
        &["no values found"],
    );

    // Empty turns returns unchanged
    let empty_read = mask_run_secrets(empty_read(), Ok(Some(&host)), &journal);
    assert!(empty_read.notices.is_empty());

    // Neither store has values -> notice names both stores
    let missing_journal = root.join("empty/forge.db");
    let missing_beside = root.join("empty/secrets.env");
    let read = mask_run_secrets(sample_read("plain"), Ok(Some(&host)), &missing_journal);
    assert_one_notice_contains(
        &read,
        &[
            &host.display().to_string(),
            &missing_beside.display().to_string(),
        ],
    );

    // Broad-mode host store beside readable journal store -> nothing is shown
    store_set(&host, "DASHSCOPE_API_KEY", "fake-broad-host-1461b").unwrap();
    too_wide(&host);
    let read = mask_run_secrets(
        sample_read(&format!("val={local_val}")),
        Ok(Some(&host)),
        &journal,
    );
    assert_refused_naming(&read, &host, "broader than 0600");

    // Single broad-mode store (pinned and unpinned) -> the same refusal
    too_wide(&beside);
    for read in [
        mask_run_secrets(sample_read("plain"), Ok(Some(&beside)), &journal),
        crate::local_transcript::mask_secrets(sample_read("plain"), &beside),
    ] {
        assert_refused_naming(&read, &beside, "broader than 0600");
    }
    std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o600)).unwrap();

    // Duplicate variable name across both stores appears once in the notice
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o600)).unwrap();
    store_set(&host, "GH_TOKEN", "fake-host-gh-token-1461b").unwrap();
    let read = mask_run_secrets(
        sample_read(&format!("val={local_val}")),
        Ok(Some(&host)),
        &journal,
    );
    assert_eq!(
        read.notices[0].matches("GH_TOKEN").count(),
        1,
        "{:?}",
        read.notices
    );
}

/// Nothing of `read` is shown, and its refusal names `store` and `reason`.
fn assert_refused_naming(read: &TranscriptRead, store: &Path, reason: &str) {
    assert_eq!(read.unavailable, Some(Unavailable::Unreadable));
    assert!(read.turns.is_empty(), "{:?}", read.turns);
    let why = read.explanation.as_deref().unwrap_or("");
    // The v1 document carries the refusal in its notices, and a surface that
    // paints the explanation says it once (#1461).
    assert_eq!(read.notices, [why]);
    assert_eq!(further_notices(read).count(), 0);
    assert!(why.contains(&store.display().to_string()), "{why}");
    assert!(why.contains(reason), "{why}");
}

/// A way to break a store, and the words its refusal carries.
type Failure = (fn(&Path), &'static str);

fn too_wide(store: &Path) {
    std::fs::set_permissions(store, std::fs::Permissions::from_mode(0o644)).unwrap();
}

/// A directory of a store's own mode: it opens, and the reader refuses its
/// type, whoever asks.
fn a_directory(store: &Path) {
    std::fs::remove_file(store).unwrap();
    std::fs::create_dir(store).unwrap();
    std::fs::set_permissions(store, std::fs::Permissions::from_mode(0o700)).unwrap();
}

fn malformed(store: &Path) {
    std::fs::write(store, "no assignment here\n").unwrap();
}

fn a_broken_link(store: &Path) {
    std::fs::remove_file(store).unwrap();
    std::os::unix::fs::symlink(store.with_file_name("gone"), store).unwrap();
}

/// #1461: a store file that stands and cannot be read, pinned or beside the
/// journal, refuses the read through the one refusal, and neither store's
/// value shows.
#[test]
fn a_store_that_stands_and_cannot_be_read_refuses_the_transcript_by_name() {
    let (host_val, local_val) = ("fake?host*1461br2", "fake?beside*1461br2");
    let failures: [Failure; 4] = [
        (too_wide, "permissions 644 are broader than 0600"),
        (a_directory, "it is a directory, not a regular file"),
        (malformed, "line 1 is not NAME=value"),
        (a_broken_link, "cannot read secrets store"),
    ];
    for (arrange, reason) in failures {
        // Whether the run is pinned, and whether the store beside the journal
        // is the broken one.
        for (pinned, breaks_beside) in [(true, false), (true, true), (false, true)] {
            let (_dir, _root, journal, beside, host) = mask_dirs();
            store_set(&host, "DASHSCOPE_API_KEY", host_val).unwrap();
            store_set(&beside, "GH_TOKEN", local_val).unwrap();
            let broken = if breaks_beside { &beside } else { &host };
            arrange(broken);

            let read = mask_run_secrets(
                sample_read(&format!("host={host_val} beside={local_val}")),
                Ok(pinned.then_some(host.as_path())),
                &journal,
            );

            assert_refused_naming(&read, broken, reason);
            let shown = format!("{read:?}");
            assert!(
                !shown.contains(host_val) && !shown.contains(local_val),
                "{shown}"
            );
            let refusal = gather_bindings(std::slice::from_ref(broken))
                .err()
                .expect("the store is refused");
            assert_eq!(&refusal.path, broken);
            assert_eq!(read.explanation, Some(refusal.to_string()));
        }
    }
}

/// How a store that stands turns unreadable to a lookup: the directory it
/// stands in loses search permission, either with the store left at its path,
/// or with the path made a link into it, which the first lookup finds
/// standing and only the next one fails to follow.
#[derive(Debug, Clone, Copy)]
enum Shut {
    Parent,
    BehindALink,
}

/// #1461: a store whose lookup fails, after it was found standing too, never
/// reads as absent: the transcript is refused by name and shows nothing, for
/// the pinned store and the one beside the journal.
#[test]
fn a_store_whose_lookup_fails_refuses_the_transcript_by_name() {
    let (host_val, local_val) = ("fake?host*1461br3", "fake?beside*1461br3");
    for shut in [Shut::Parent, Shut::BehindALink] {
        for (pinned, shuts_beside) in [(true, false), (true, true), (false, true)] {
            let (_dir, root, journal, beside, host) = mask_dirs();
            store_set(&host, "DASHSCOPE_API_KEY", host_val).unwrap();
            store_set(&beside, "GH_TOKEN", local_val).unwrap();
            let broken = if shuts_beside { &beside } else { &host };
            let within = match shut {
                Shut::Parent => broken.parent().unwrap().to_path_buf(),
                Shut::BehindALink => {
                    let away = root.join("away");
                    std::fs::create_dir(&away).unwrap();
                    std::fs::rename(broken, away.join("secrets.env")).unwrap();
                    std::os::unix::fs::symlink(away.join("secrets.env"), broken).unwrap();
                    away
                }
            };
            let mode =
                |mode| std::fs::set_permissions(&within, std::fs::Permissions::from_mode(mode));

            mode(0o000).unwrap();
            let read = mask_run_secrets(
                sample_read(&format!("host={host_val} beside={local_val}")),
                Ok(pinned.then_some(host.as_path())),
                &journal,
            );
            mode(0o700).unwrap();

            assert_refused_naming(&read, broken, "Permission denied (os error 13)");
            let shown = format!("{read:?}");
            assert!(
                !shown.contains(host_val) && !shown.contains(local_val),
                "{shut:?} {shown}"
            );
        }
    }
}

/// A mode-0600 FIFO at `path` that nothing writes to, made by `mkfifo(1)`
/// because rustix offers no FIFO call on macOS.
fn a_writerless_fifo(path: &Path) {
    let made = std::process::Command::new("mkfifo")
        .args(["-m", "600"])
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo {}", path.display());
}

/// #1461: a writerless mode-0600 FIFO at the pinned path, or beside the
/// journal, refuses the transcript through the masking path itself, by name,
/// within five seconds, and nothing of it shows. A read that waited on a
/// writer would miss the bound and fail rather than hang.
#[test]
fn a_writerless_fifo_at_either_store_refuses_the_transcript_at_once() {
    let value = fresh_value("fake-fifo-never-shown");
    let value = value.as_str();
    for at_the_pin in [true, false] {
        let (_dir, root, journal, beside, host) = mask_dirs();
        // The refusal names these paths, so none may hold the value.
        assert_no_path_holds(value, &[&root, &journal, &beside, &host]);
        let (fifo, other) = match at_the_pin {
            true => (&host, &beside),
            false => (&beside, &host),
        };
        store_set(other, "GH_TOKEN", value).unwrap();
        a_writerless_fifo(fifo);

        let (sent, answer) = std::sync::mpsc::channel();
        let (pin, held) = (host.clone(), sample_read(&format!("held {value}")));
        std::thread::spawn(move || {
            // A receiver that gave up at the bound takes nothing.
            sent.send(mask_run_secrets(held, Ok(Some(&pin)), &journal))
                .ok();
        });
        let read = answer
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("masking answers without waiting on a writer");

        assert_refused_naming(&read, fifo, "it is a FIFO, not a regular file");
        let shown = format!("{read:?}");
        assert!(!shown.contains(value), "{shown}");
    }
}

#[test]
fn the_unreadable_store_refusal_says_the_stores_own_words() {
    let (_dir, _root, journal, beside, _host) = mask_dirs();
    store_set(&beside, "GH_TOKEN", "fake-words-1461br2").unwrap();
    too_wide(&beside);
    let read = mask_run_secrets(sample_read("plain"), Ok(None), &journal);
    assert_eq!(
        read.explanation,
        Some(format!(
            "transcript not shown, since a secrets store it must be masked against cannot be \
             read: refusing secrets store {}: permissions 644 are broader than 0600",
            beside.display()
        ))
    );
}

/// #1461: an absent store holds nothing, as before, and only an absent one: a
/// path that cannot be looked up refuses. A read with no turns is refused
/// alike, and an already refused read keeps its own words.
#[test]
fn only_an_absent_store_holds_nothing() {
    let (_dir, root, journal, beside, host) = mask_dirs();
    let local_val = "fake-beside-only-1461br2";
    store_set(&beside, "GH_TOKEN", local_val).unwrap();

    let read = mask_run_secrets(
        sample_read(&format!("val={local_val}")),
        Ok(Some(&host)),
        &journal,
    );
    assert_eq!(read.turns[0].blocks[0].text, "val=[secret:GH_TOKEN]");
    // The one store that held a value is named, the absent pin not.
    assert_eq!(
        read.notices,
        [format!(
            "secrets masked against current values from {} for GH_TOKEN; a value rotated or \
             removed since the run is not masked",
            beside.display()
        )]
    );

    std::fs::write(root.join("plain"), "x").unwrap();
    let under_a_file = root.join("plain/secrets.env");
    let read = mask_run_secrets(sample_read(local_val), Ok(Some(&under_a_file)), &journal);
    assert_refused_naming(&read, &under_a_file, "cannot read secrets store");

    too_wide(&beside);
    let read = crate::local_transcript::mask_secrets(empty_read(), &beside);
    assert_refused_naming(&read, &beside, "broader than 0600");
    let own = TranscriptRead::refused(
        None,
        false,
        Unavailable::NotFound,
        "its own words",
        None,
        false,
        0,
        0,
        None,
    );
    assert_eq!(
        crate::local_transcript::mask_secrets(own.clone(), &beside),
        own
    );
    assert_eq!(
        mask_run_secrets(own.clone(), Ok(Some(&host)), &journal),
        own
    );
}

/// #1461: which stores are read is decided by the two paths as given. A pin
/// that a symlink or a `..` spelling leads to the same file is still its own
/// path, so both are read; only paths equal as given are one.
#[test]
fn a_pin_that_aliases_the_store_beside_the_journal_is_read_beside_it() {
    let (_dir, root, _journal, beside, host) = mask_dirs();
    store_set(&host, "DASHSCOPE_API_KEY", "fake-aliased-host-value").unwrap();
    std::os::unix::fs::symlink(&host, &beside).unwrap();
    assert_eq!(
        stores_to_read(&host, beside.clone()),
        [host.clone(), beside.clone()]
    );

    std::fs::remove_file(&beside).unwrap();
    store_set(&beside, "GH_TOKEN", "fake-aliased-beside-value").unwrap();
    let dotted = root.join("xdg/../state/secrets.env");
    assert_eq!(
        stores_to_read(&dotted, beside.clone()),
        [dotted.clone(), beside.clone()]
    );

    assert_eq!(stores_to_read(&beside, beside.clone()), [beside]);
}

/// #1461: through the masking entry point too, a pin that is the store beside
/// the journal under another path, by a link or by a `..` spelling, is read
/// beside it: the notice names both paths, so nothing looked up on disk chose
/// between them.
#[test]
fn masking_a_pinned_run_reads_both_paths_of_an_alias() {
    let (_dir, root, journal, beside, host) = mask_dirs();
    let value = "fake-aliased-entry-value";
    let masked_from_both = |pin: &Path| {
        let held = sample_read(&format!("held {value}"));
        let read = mask_run_secrets(held, Ok(Some(pin)), &journal);
        assert_eq!(read.turns[0].blocks[0].text, "held [secret:GH_TOKEN]");
        assert_eq!(
            read.notices,
            [format!(
                "secrets masked against current values from {}, {} for GH_TOKEN; a value \
                 rotated or removed since the run is not masked",
                pin.display(),
                beside.display()
            )]
        );
    };

    store_set(&host, "GH_TOKEN", value).unwrap();
    std::os::unix::fs::symlink(&host, &beside).unwrap();
    masked_from_both(&host);

    std::fs::remove_file(&beside).unwrap();
    store_set(&beside, "GH_TOKEN", value).unwrap();
    masked_from_both(&root.join("xdg/../state/secrets.env"));
}

/// #1461: the store beside the journal starts as a link to the pinned store
/// and is replaced by a store too wide to read. The replacement is opened and
/// refuses the transcript, whether it is put there before the read or after
/// the stores to read were chosen, and its value is never shown.
#[test]
fn a_store_that_replaces_an_alias_of_the_pin_still_refuses_the_transcript() {
    let replaced = fresh_value("fake-replacement-never-shown");
    let replaced = replaced.as_str();
    for after_the_choice in [true, false] {
        let (_dir, root, journal, beside, host) = mask_dirs();
        store_set(&host, "DASHSCOPE_API_KEY", "fake-pinned-host-value").unwrap();
        std::os::unix::fs::symlink(&host, &beside).unwrap();
        let replace = || {
            std::fs::remove_file(&beside).unwrap();
            store_set(&beside, "GH_TOKEN", replaced).unwrap();
            too_wide(&beside);
        };
        let held = sample_read(&format!("held {replaced}"));

        let read = if after_the_choice {
            let chosen = stores_to_read(&host, crate::local_transcript::store_beside(&journal));
            replace();
            mask_against(held, &chosen)
        } else {
            replace();
            mask_run_secrets(held, Ok(Some(&host)), &journal)
        };

        assert_refused_naming(&read, &beside, "permissions 644 are broader than 0600");
        assert_no_path_holds(replaced, &[&root, &journal, &beside, &host]);
        let shown = format!("{read:?}");
        assert!(!shown.contains(replaced), "{shown}");
    }
}

#[test]
fn pinned_store_reads_run_started_secrets_store_from_journal() {
    let (_dir, _db, store) = open_and_start(&[
        (
            "pinned-run",
            json!({"feature": "f", "secrets_store": "/opt/host/secrets.env"}),
        ),
        ("legacy-run", json!({"feature": "f"})),
    ]);
    assert_eq!(
        pinned_store(&store, "pinned-run"),
        Ok(Some(PathBuf::from("/opt/host/secrets.env")))
    );
    assert_eq!(pinned_store(&store, "legacy-run"), Ok(None));
}

/// L1: a malformed pin (`secrets_store: 7`, `secrets_store: ""`) and an
/// unloadable run each fail closed via `PinnedStoreError`, and
/// `mask_run_secrets` refuses the transcript read by name with nothing shown
/// (`Unavailable::Unreadable`, empty turns).
#[test]
fn malformed_pin_and_unloadable_run_refuse_transcript_with_nothing_shown() {
    use brokkr_runtime::launch::JsonKind;

    let (_dir, db, store) = open_and_start(&[
        ("bad-pin", json!({"feature": "f", "secrets_store": 7})),
        ("empty-pin", json!({"feature": "f", "secrets_store": ""})),
    ]);
    let secret = "fake?l1*must-never-appear-unmasked";

    // 1. Malformed non-string pin (`secrets_store: 7`).
    let err = pinned_store(&store, "bad-pin").unwrap_err();
    assert_eq!(
        err,
        PinnedStoreError::Malformed {
            run_id: "bad-pin".into(),
            field: "secrets_store",
            found: JsonKind::Number,
        }
    );
    let refused = mask_run_secrets(sample_read(&format!("leak {secret}")), Err(&err), &db);
    assert_eq!(refused.unavailable, Some(Unavailable::Unreadable));
    assert!(refused.turns.is_empty(), "must show no turns on refusal");
    let why = refused.explanation.as_deref().unwrap_or("");
    assert!(
        why.contains("bad-pin") && why.contains("secrets_store") && why.contains("number"),
        "{why}"
    );
    assert!(!why.contains(secret), "{why}");

    // 2. Empty-string pin (`secrets_store: ""`).
    let empty_err = pinned_store(&store, "empty-pin").unwrap_err();
    assert_eq!(
        empty_err,
        PinnedStoreError::Empty {
            run_id: "empty-pin".into(),
        }
    );
    let refused_empty = mask_run_secrets(sample_read(secret), Err(&empty_err), &db);
    assert_eq!(refused_empty.unavailable, Some(Unavailable::Unreadable));
    assert!(refused_empty.turns.is_empty());
    assert!(refused_empty
        .explanation
        .as_deref()
        .unwrap_or("")
        .contains("empty-pin"));

    // 3. Unloadable run (unknown run id).
    let load_err = pinned_store(&store, "no-such-run").unwrap_err();
    assert!(
        matches!(load_err, PinnedStoreError::Load { ref run_id, .. } if run_id == "no-such-run"),
        "{load_err:?}"
    );
    let refused_load = mask_run_secrets(sample_read(secret), Err(&load_err), &db);
    assert_eq!(refused_load.unavailable, Some(Unavailable::Unreadable));
    assert!(refused_load.turns.is_empty());
    let load_why = refused_load.explanation.as_deref().unwrap_or("");
    assert!(load_why.contains("no-such-run"), "{load_why}");
    assert!(!load_why.contains(secret), "{load_why}");
}

fn qoder_fixture_with(
    name: &str,
    slug: &str,
    text: &str,
    auth_json: &str,
    short_locator: bool,
) -> (
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
    String,
    brokkr_view::Subject,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join(name);
    let projects = home.join("projects").join(slug);
    std::fs::create_dir_all(&projects).unwrap();
    let id = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let body = format!(
        "{}\n{}\n",
        serde_json::json!({"type":"system","subtype":"init","session_id":id,"model":"Fast"}),
        serde_json::json!({
            "type":"assistant",
            "session_id":id,
            "message":{"content":[{"type":"text","text":text}]}
        }),
    );
    let transcript = projects.join(format!("{id}.jsonl"));
    std::fs::write(&transcript, &body).unwrap();
    std::fs::write(home.join("auth.json"), auth_json).unwrap();
    let locator = if short_locator {
        format!("{id}.jsonl")
    } else {
        format!("projects/{slug}/{id}.jsonl")
    };
    let subject = brokkr_view::Subject {
        run: format!("run-{name}"),
        key: "seat-a".into(),
        reference: Some(brokkr_view::Transcript {
            kind: "qoder-session".into(),
            locator,
            home: home.to_str().unwrap().into(),
        }),
        provenance: brokkr_view::transcript::LegacyProvenance::Other,
        legacy_id: None,
        working: false,
        tab: 0,
        realm: None,
    };
    (dir, root, home, transcript, body, subject)
}

fn assert_qoder_refused(read: TranscriptRead, journal: &Path) {
    let refused = mask_run_secrets(read, Ok(None), journal);
    assert_eq!(refused.unavailable, Some(Unavailable::Unreadable));
    assert!(refused.turns.is_empty());
}

#[test]
fn qoder_local_transcript_masks_staged_auth_tokens_and_fails_closed() {
    let slug = format!("-{}", "a".repeat(105));
    let (_dir, root, home, _transcript, _body, subject) = qoder_fixture_with(
        "qoder-home",
        &slug,
        "echo synthetic-qoder-tok-99 and abc1234",
        "{\"access_token\":\"synthetic-qoder-tok-99\",\"pin\":\"abc1234\"}",
        false,
    );
    assert!(subject.reference.as_ref().unwrap().locator.len() > 100);
    let journal = root.join("journal.db");
    let read = crate::local_transcript::read_local(&subject, None);
    assert_eq!(read.unavailable, None);
    let masked = mask_run_secrets(read, Ok(None), &journal);
    assert_eq!(masked.unavailable, None);
    let text = &masked.turns[0].blocks[0].text;
    assert!(!text.contains("synthetic-qoder-tok-99"), "{text}");
    assert!(!text.contains("abc1234"), "{text}");
    assert!(text.contains("[secret:QODER_AUTH_CREDENTIAL]"), "{text}");

    // Path fallback (empty reference.home) derives the config dir beside `projects/`.
    let mut path_only = crate::local_transcript::read_local(&subject, None);
    path_only.reference.as_mut().unwrap().home.clear();
    let masked_via_path = mask_run_secrets(path_only, Ok(None), &journal);
    assert_eq!(masked_via_path.unavailable, None);
    assert!(!masked_via_path.turns[0].blocks[0]
        .text
        .contains("synthetic-qoder-tok-99"));

    // No auth files leaves the transcript readable without error.
    std::fs::remove_file(home.join("auth.json")).unwrap();
    let unmasked = mask_run_secrets(
        crate::local_transcript::read_local(&subject, None),
        Ok(None),
        &journal,
    );
    assert_eq!(unmasked.unavailable, None);

    // Unsafe symlink auth file refuses instead of printing unmasked.
    let target = root.join("outside.json");
    std::fs::write(&target, "{\"access_token\":\"outside-secret-123\"}").unwrap();
    std::os::unix::fs::symlink(&target, home.join("auth.json")).unwrap();
    assert_qoder_refused(
        crate::local_transcript::read_local(&subject, None),
        &journal,
    );
    let preload_refused =
        crate::local_transcript::read_local_masked(&subject, None, Ok(None), &journal);
    assert_eq!(preload_refused.unavailable, Some(Unavailable::Unreadable));
    assert!(preload_refused.turns.is_empty());
    let io_err = QoderAuthError::from(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    assert!(matches!(
        io_err,
        QoderAuthError::Io(std::io::ErrorKind::PermissionDenied)
    ));
}

#[test]
fn qoder_locators_at_80_and_81_chars_resolve_the_same_session() {
    let slug = "w".repeat(28);
    let (_dir, _root, home, transcript, _body, mut subject) =
        qoder_fixture_with("qoder-locator", &slug, "same session", "{}", false);
    assert_eq!(subject.reference.as_ref().unwrap().locator.len(), 80);
    let direct = crate::local_transcript::read_local(&subject, None);
    assert_eq!(direct.unavailable, None);
    assert_eq!(direct.path.as_deref(), transcript.to_str());
    assert_eq!(direct.turns[0].blocks[0].text, "same session");

    // Grow the slug by one character while retaining the same session file.
    let longer = home.join("projects").join(format!("{slug}w"));
    std::fs::rename(transcript.parent().unwrap(), &longer).unwrap();
    let filename = transcript.file_name().unwrap().to_str().unwrap();
    let moved = longer.join(filename);
    assert_eq!(
        moved.strip_prefix(&home).unwrap().to_str().unwrap().len(),
        81
    );
    subject.reference.as_mut().unwrap().locator = filename.into();
    let by_name = crate::local_transcript::read_local(&subject, None);
    assert_eq!(by_name.unavailable, None);
    assert_eq!(by_name.path.as_deref(), moved.to_str());
    assert_eq!(
        by_name.source_identity,
        Some(direct.source_identity.unwrap())
    );
    assert_eq!(by_name.turns, direct.turns);
}

#[test]
fn qoder_short_basename_locator_resolves_long_slug_and_validates_v9() {
    let slug = format!("-{}", "a".repeat(101));
    let (_dir, root, home, _transcript, _body, subject) = qoder_fixture_with(
        "qoder-short",
        &slug,
        "tok=synthetic-long-slug-tok",
        "{\"access_token\":\"synthetic-long-slug-tok\"}",
        true,
    );
    let locator = &subject.reference.as_ref().unwrap().locator;
    assert!(format!("projects/{slug}/{locator}").len() > 80);
    assert!(locator.len() <= 80);

    let record = serde_json::json!({
        "step": "transcript",
        "model": "not reported",
        "transcript": {
            "kind": "qoder-session",
            "locator": locator,
            "home": home.to_str().unwrap(),
        }
    });
    brokkr_store::validate_seat_record(&record, 1, brokkr_store::SeatRecordVersion::V10)
        .expect("short basename qoder locator must satisfy seat-record.v10");

    let read = crate::local_transcript::read_local(&subject, None);
    assert_eq!(read.unavailable, None);
    let masked = mask_run_secrets(read, Ok(None), &root.join("journal.db"));
    assert_eq!(masked.unavailable, None);
    let text = &masked.turns[0].blocks[0].text;
    assert!(!text.contains("synthetic-long-slug-tok"), "{text}");
    assert!(text.contains("[secret:QODER_AUTH_CREDENTIAL]"), "{text}");
}

#[test]
fn qoder_auth_loading_fails_closed_on_mismatched_or_swapped_root() {
    let slug = "-tmp-work";
    let (_dir, root, home, _transcript, body, subject) = qoder_fixture_with(
        "qoder-swap",
        slug,
        "secret-value-42",
        "{\"access_token\":\"secret-value-42\"}",
        false,
    );
    let other_home = root.join("other-home");
    std::fs::create_dir_all(&other_home).unwrap();
    let id = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let journal = root.join("journal.db");

    // 1. Tampered reference.home pointing to another directory refuses.
    let mut mismatched = crate::local_transcript::read_local(&subject, None);
    mismatched.reference.as_mut().unwrap().home = other_home.to_str().unwrap().into();
    assert_qoder_refused(mismatched, &journal);

    // 2. Missing projects/ parent refuses instead of skipping auth masking.
    let mut no_owner = crate::local_transcript::read_local(&subject, None);
    no_owner.path = Some(root.join("stray.jsonl").to_str().unwrap().into());
    no_owner.reference.as_mut().unwrap().home.clear();
    assert_qoder_refused(no_owner, &journal);

    // 3. Config root replaced with a fresh copy (different transcript inode) refuses.
    let opened = crate::local_transcript::read_local(&subject, None);
    let moved = root.join("moved-home");
    std::fs::rename(&home, &moved).unwrap();
    std::fs::create_dir_all(home.join("projects").join(slug)).unwrap();
    std::fs::write(
        home.join("projects").join(slug).join(format!("{id}.jsonl")),
        &body,
    )
    .unwrap();
    assert_qoder_refused(opened, &journal);
}

fn qoder_fixture(
    name: &str,
    token: &str,
) -> (
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
    brokkr_view::Subject,
) {
    let (dir, root, home, transcript, _body, subject) = qoder_fixture_with(
        name,
        "-tmp-work",
        &format!("tok={token}"),
        &format!("{{\"access_token\":\"{token}\"}}"),
        false,
    );
    (dir, root, home, transcript, subject)
}

fn assert_qoder_masked_race_refused(
    subject: &brokkr_view::Subject,
    journal: &Path,
    between: impl FnOnce(),
) {
    let refused =
        crate::local_transcript::read_local_masked_with(subject, None, Ok(None), journal, between);
    assert_eq!(refused.unavailable, Some(Unavailable::Unreadable));
    assert!(refused.turns.is_empty());
    assert!(
        refused.notices[0].contains("auth file changed"),
        "{:?}",
        refused.notices
    );
}

#[test]
fn qoder_auth_replacement_removal_and_root_swap_fail_closed() {
    let (_dir, root, home, _transcript, subject) = qoder_fixture("qoder-race", "token-alpha-111");
    let journal = root.join("journal.db");

    // End-to-end read_local_masked happy path masks the preloaded token.
    let masked = crate::local_transcript::read_local_masked(&subject, None, Ok(None), &journal);
    assert_eq!(masked.unavailable, None);
    let text = &masked.turns[0].blocks[0].text;
    assert!(!text.contains("token-alpha-111"), "{text}");
    assert!(text.contains("[secret:QODER_AUTH_CREDENTIAL]"), "{text}");

    // Auth replacement (token A -> token B) between auth load and transcript read refuses.
    let replaced_path = home.join("auth.json");
    let temp_auth = root.join("auth-beta.json");
    std::fs::write(&temp_auth, "{\"access_token\":\"token-beta-222\"}").unwrap();
    assert_qoder_masked_race_refused(&subject, &journal, || {
        std::fs::rename(&temp_auth, &replaced_path).unwrap();
    });

    // Auth removal between auth load and transcript read refuses.
    assert_qoder_masked_race_refused(&subject, &journal, || {
        std::fs::remove_file(home.join("auth.json")).unwrap();
    });

    // Direct load_qoder_auth_bindings_with catches root swap and auth replacement/symlink.
    std::fs::write(
        home.join("auth.json"),
        "{\"access_token\":\"token-gamma-333\"}",
    )
    .unwrap();
    let opened = crate::local_transcript::read_local(&subject, None);
    let moved = root.join("moved-race-home");
    let err = load_qoder_auth_bindings_with(&opened, || {
        std::fs::rename(&home, &moved).unwrap();
        std::fs::create_dir(&home).unwrap();
    })
    .err()
    .unwrap();
    assert!(matches!(err, QoderAuthError::RootChanged), "{err:?}");
    std::fs::remove_dir(&home).unwrap();
    std::fs::rename(&moved, &home).unwrap();

    // Non-regular auth entry (directory) fails closed in auth_identities.
    std::fs::remove_file(home.join("auth.json")).unwrap();
    std::fs::create_dir(home.join("auth.json")).unwrap();
    let err = load_qoder_auth_bindings_with(&opened, || {}).err().unwrap();
    assert!(matches!(err, QoderAuthError::AuthChanged), "{err:?}");
}

#[test]
fn qoder_verify_transcript_under_root_and_bare_discovery_refuse_invalid_paths() {
    let (_dir, root, home, transcript, subject) = qoder_fixture("qoder-paths", "secret-paths-1");
    let opened = crate::local_transcript::read_local(&subject, None);
    let id = opened.source_identity.unwrap();
    let expected = crate::local_transcript::safe_fs::Identity {
        device: id.device,
        inode: id.inode,
    };
    let dir_handle =
        crate::local_transcript::safe_fs::Dir::open_root(home.to_str().unwrap()).unwrap();

    // Non-normal component (`..`) fails closed.
    let dotdot = format!(
        "{}/projects/../projects/-tmp-work/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl",
        home.display()
    );
    assert!(matches!(
        verify_transcript_under_root(&dir_handle, &home, &dotdot, expected),
        Err(QoderAuthError::TranscriptChanged)
    ));
    // Path equal to config dir (no file name) fails closed.
    assert!(matches!(
        verify_transcript_under_root(&dir_handle, &home, home.to_str().unwrap(), expected),
        Err(QoderAuthError::TranscriptChanged)
    ));
    // Missing parent directory fails closed.
    let missing_dir = format!(
        "{}/projects/missing/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl",
        home.display()
    );
    assert!(matches!(
        verify_transcript_under_root(&dir_handle, &home, &missing_dir, expected),
        Err(QoderAuthError::TranscriptChanged)
    ));
    // Missing leaf file fails closed.
    let missing_file = transcript.with_file_name("00000000-0000-4000-8000-000000000000.jsonl");
    assert!(matches!(
        verify_transcript_under_root(&dir_handle, &home, missing_file.to_str().unwrap(), expected),
        Err(QoderAuthError::TranscriptChanged)
    ));

    // Bare <uuid>.jsonl locator in a home with no projects/ directory refuses cleanly.
    let empty_home = root.join("no-projects");
    std::fs::create_dir(&empty_home).unwrap();
    let bare = brokkr_view::transcript::ValidReference {
        kind: TranscriptKind::QoderSession,
        locator: "32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl".into(),
        home: empty_home.to_str().unwrap().into(),
    };
    assert!(matches!(
        crate::local_transcript::discover(&bare),
        crate::local_transcript::Discovery::Refused(..)
    ));
}

#[test]
fn qoder_auth_files_match_driver_config() {
    let config_src = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../brokkr-drivers/src/adapters/qoder/config.rs"),
    )
    .unwrap();
    let start = config_src.find("const AUTH_FILES: [&str; 6] = [").unwrap();
    let body = &config_src[start..];
    let end = body.find("];").unwrap();
    let parsed: Vec<&str> = body[..end]
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim().trim_end_matches(',');
            trimmed.strip_prefix('"')?.strip_suffix('"')
        })
        .collect();
    assert_eq!(parsed, QODER_AUTH_FILES);
    for declared in [
        format!("const AUTH_DIR: &str = {QODER_AUTH_DIR:?};"),
        format!("const NESTED_AUTH_FILES: [&str; 2] = {QODER_NESTED_AUTH_FILES:?};"),
    ] {
        assert!(config_src.contains(&declared), "{declared}");
    }
}

/// Qoder CLI's nested login is masked as `auth.json` is, a login replaced
/// across the read is refused, and so is a login path that is not the
/// expected directory of regular files.
#[test]
fn qoder_nested_login_is_masked_and_held_across_the_read() {
    let (_dir, root, home, _transcript, subject) = qoder_fixture("qoder-nested", "nested-tok-111");
    let journal = root.join("journal.db");
    std::fs::remove_file(home.join("auth.json")).unwrap();
    let login = home.join(".auth");
    std::fs::create_dir(&login).unwrap();
    std::fs::write(login.join("user"), "{\"token\":\"nested-tok-111\"}").unwrap();
    std::fs::write(login.join("machine_id"), "machine-111").unwrap();

    let masked = crate::local_transcript::read_local_masked(&subject, None, Ok(None), &journal);
    assert_eq!(masked.unavailable, None);
    assert_eq!(
        masked.turns[0].blocks[0].text,
        "tok=[secret:QODER_AUTH_CREDENTIAL]"
    );

    for name in ["user", "machine_id"] {
        let refreshed = root.join("refreshed");
        std::fs::write(&refreshed, "refreshed-222").unwrap();
        assert_qoder_masked_race_refused(&subject, &journal, || {
            std::fs::rename(&refreshed, login.join(name)).unwrap();
        });
    }

    let opened = crate::local_transcript::read_local(&subject, None);
    let refused = || load_qoder_auth_bindings_with(&opened, || {}).err().unwrap();
    std::fs::remove_file(login.join("user")).unwrap();
    std::fs::create_dir(login.join("user")).unwrap();
    assert!(matches!(refused(), QoderAuthError::AuthChanged));
    let moved = root.join("moved-login");
    std::fs::rename(&login, &moved).unwrap();
    std::fs::write(&login, "not a directory").unwrap();
    assert!(matches!(refused(), QoderAuthError::AuthChanged));
    std::fs::remove_file(&login).unwrap();
    std::fs::remove_dir(moved.join("user")).unwrap();
    std::os::unix::fs::symlink(&moved, &login).unwrap();
    assert!(matches!(refused(), QoderAuthError::AuthChanged));
}
