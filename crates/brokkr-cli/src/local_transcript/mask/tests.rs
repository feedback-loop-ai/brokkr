//! Pinned-store transcript masking proofs (decision 0012's 2026-11-30
//! addendum, #1461 item 5, R8).

use std::os::unix::fs::PermissionsExt;

use brokkr_core::envelope::EventType;
use brokkr_hands::secret::store_set;
use brokkr_store::Store;
use brokkr_view::transcript::{Block, BlockKind, TranscriptKind, TranscriptRead, Turn};
use serde_json::json;

use super::*;
use crate::tests::own_paths::{tempdir_named, without_own_paths};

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
    mask_dirs_in(tempfile::tempdir().unwrap())
}

/// [`mask_dirs`] laid out in `dir`.
fn mask_dirs_in(dir: tempfile::TempDir) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, PathBuf) {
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
        role: "assistant".into(),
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
    let value = "fake?fifo value*never shown";
    for at_the_pin in [true, false] {
        let (_dir, root, journal, beside, host) = mask_dirs_in(tempdir_named(value));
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
        let shown = without_own_paths(&format!("{read:?}"), &[&root]);
        assert!(!shown.contains(value), "{shown}");
    }
}

/// #1461 (fix round 1461cr1): the absence check strips only whole paths. A
/// store in a sibling of the owned directory, named longer and so holding the
/// value too, is a path the test never made: its text stays, and the check
/// fails, as it must.
#[test]
#[should_panic(expected = "TranscriptRead")]
fn a_store_in_a_longer_named_sibling_of_the_owned_directory_fails_the_absence_check() {
    let value = "fake?sibling value*never shown";
    let owned = tempdir_named(value);
    let sibling = tempfile::Builder::new()
        .prefix(&format!(
            "{}-different",
            owned.path().file_name().unwrap().to_string_lossy()
        ))
        .tempdir_in(owned.path().parent().unwrap())
        .unwrap();
    let (_sibling, _root, journal, beside, _host) = mask_dirs_in(sibling);
    store_set(&beside, "GH_TOKEN", value).unwrap();
    too_wide(&beside);

    let read = mask_run_secrets(sample_read("plain"), Ok(None), &journal);

    assert_refused_naming(&read, &beside, "permissions 644 are broader than 0600");
    let shown = without_own_paths(&format!("{read:?}"), &[owned.path()]);
    assert!(!shown.contains(value), "{shown}");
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
    let replaced = "fake?replacement value*never shown";
    for after_the_choice in [true, false] {
        let (_dir, root, journal, beside, host) = mask_dirs_in(tempdir_named(replaced));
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
        let shown = without_own_paths(&format!("{read:?}"), &[&root]);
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
