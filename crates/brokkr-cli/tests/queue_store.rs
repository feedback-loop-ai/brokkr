//! End-to-end binary checks for `--store` on the journal-only queue
//! commands (#1531, decision 0131 R5): listing from an `fs:` backend warns
//! that its entry ids are not accepted by SQLite-journal-only commands,
//! passing that `--store` flag to `queue hold` refuses before opening
//! either store (leaving both byte-for-byte unchanged), a `postgres://`
//! target is refused without connecting and without echoing its password,
//! `--store sqlite:<path>` acts on that journal alone and names it, and
//! omitting `--store` names the workspace SQLite journal it changed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use brokkr_store::{EntryId, EntryState, Store};

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join("recipes/mark")).unwrap();
        std::fs::write(ws.join("recipes/mark/bundle.json"), "{}").unwrap();
        std::fs::create_dir_all(dir.path().join("store")).unwrap();
        std::fs::create_dir_all(dir.path().join("home")).unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        Self { dir }
    }

    fn ws(&self) -> PathBuf {
        self.dir.path().join("ws")
    }

    fn store_dir(&self) -> PathBuf {
        self.dir.path().join("store")
    }

    fn journal(&self) -> PathBuf {
        self.ws().join(".forge/forge.db")
    }

    fn run(&self, args: &[&str]) -> Output {
        crate::built::brokkr(args)
            .current_dir(self.ws())
            .env("HOME", self.dir.path().join("home"))
            .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env_remove("BROKKR_STORE_URL")
            .env_remove("PGPASSWORD")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn seed(&self, feature: &str, store: Option<&str>) -> Output {
        let mut args = vec![
            "queue",
            "add",
            "--bundle",
            "b",
            "--feature",
            feature,
            "--reason",
            "seed",
        ];
        if let Some(target) = store {
            args.extend(["--store", target]);
        }
        let out = self.run(&args);
        assert!(out.status.success(), "{out:?}");
        out
    }
}

fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            files.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    files
}

fn utf8(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn entry_state(db: &Path, id: i64) -> EntryState {
    Store::open(db)
        .unwrap()
        .queue_entry(EntryId(id))
        .unwrap()
        .state
}

#[test]
fn queue_list_then_hold_with_backend_store_refuses_without_touching_either_store() {
    let box_ = Sandbox::new();
    let fs_target = format!("fs:{}", box_.store_dir().display());

    box_.seed("ws-item", None);
    let seed_fs = box_.seed("fs-item", Some(&fs_target));
    let seed_fs_err = utf8(&seed_fs.stderr);
    assert_eq!(
        seed_fs_err,
        format!(
            "{fs_target}: --reason is not journaled on this store backend (decision 0131 R5)\nqueued entry 1\n"
        )
    );

    let journal_dir = box_.journal().parent().unwrap().to_path_buf();
    let journal_before = snapshot_files(&journal_dir);
    let fs_before = snapshot_files(&box_.store_dir());
    assert!(fs_before.contains_key(&box_.store_dir().join("queue.db")));

    // Issue scenario: `queue list --store fs:<dir> --json` warns on stderr that
    // its entry ids are not accepted by SQLite-journal-only commands, and
    // passing `--store fs:<dir>` to `queue hold` fails closed before opening either store.
    let listed = box_.run(&["queue", "list", "--store", &fs_target, "--json"]);
    assert!(listed.status.success(), "{listed:?}");
    assert!(utf8(&listed.stdout).contains("fs-item"));
    let list_err = utf8(&listed.stderr);
    assert!(
        list_err.starts_with(&format!(
            "{fs_target}: admission is not judged over this backend; the queue is shown as stored, \
             and its entry ids are not accepted by `judge`, `move`, `hold`, `release`, `drop` and \
             `merged`, which act on the SQLite journal only\n"
        )),
        "{list_err}"
    );

    let hold_fs = box_.run(&["queue", "hold", "1", "--store", &fs_target, "--reason", "x"]);
    assert!(!hold_fs.status.success(), "{hold_fs:?}");
    assert!(hold_fs.stdout.is_empty());
    assert_eq!(
        utf8(&hold_fs.stderr),
        format!(
            "error: --store names {fs_target}, and this command acts on the SQLite journal only (decision 0131 R5): name the journal with --store sqlite:<path>, --db <path> or --realms <map>, or omit --store\n"
        )
    );
    assert_eq!(snapshot_files(&journal_dir), journal_before);
    assert_eq!(snapshot_files(&box_.store_dir()), fs_before);

    // PostgreSQL backend: refused before any connection attempt, password redacted.
    let pg = "postgres://operator:s3cret@127.0.0.1:1/brokkr";
    let hold_pg = box_.run(&["queue", "hold", "1", "--store", pg, "--reason", "x"]);
    assert!(!hold_pg.status.success(), "{hold_pg:?}");
    assert!(hold_pg.stdout.is_empty());
    let pg_err = utf8(&hold_pg.stderr);
    assert!(!pg_err.contains("s3cret"), "{pg_err}");
    assert_eq!(
        pg_err,
        "error: --store names postgres://operator:***@127.0.0.1:1/brokkr, and this command acts on the SQLite journal only (decision 0131 R5): name the journal with --store sqlite:<path>, --db <path> or --realms <map>, or omit --store\n"
    );
    assert_eq!(snapshot_files(&journal_dir), journal_before);
}

#[test]
fn queue_hold_with_sqlite_store_and_default_journal_end_to_end() {
    let box_ = Sandbox::new();
    box_.seed("ws-item", None);
    let journal_dir = box_.journal().parent().unwrap().to_path_buf();
    let journal_before = snapshot_files(&journal_dir);

    let other_db = box_.dir.path().join("other.db");
    let other_target = format!("sqlite:{}", other_db.display());
    box_.seed("other-item", Some(&other_target));

    let hold_other = box_.run(&[
        "queue",
        "hold",
        "1",
        "--store",
        &other_target,
        "--reason",
        "x",
    ]);
    assert!(hold_other.status.success(), "{hold_other:?}");
    assert_eq!(
        utf8(&hold_other.stderr),
        format!("held queue entry 1 in {other_target}\n")
    );
    assert_eq!(entry_state(&other_db, 1), EntryState::Held);
    assert_eq!(snapshot_files(&journal_dir), journal_before);

    // No target acts on the workspace SQLite journal and names it in stderr,
    // so an operator who just listed a backend sees which journal changed.
    let ws_target = "sqlite:.forge/forge.db";
    let hold_ws = box_.run(&["queue", "hold", "1", "--reason", "x"]);
    assert!(hold_ws.status.success(), "{hold_ws:?}");
    assert_eq!(
        utf8(&hold_ws.stderr),
        format!("held queue entry 1 in {ws_target}\n")
    );
    assert_eq!(entry_state(&box_.journal(), 1), EntryState::Held);

    let release_ws = box_.run(&["queue", "release", "1", "--reason", "x"]);
    assert!(release_ws.status.success(), "{release_ws:?}");
    assert_eq!(
        utf8(&release_ws.stderr),
        format!("released queue entry 1 in {ws_target}\n")
    );
    assert_eq!(entry_state(&box_.journal(), 1), EntryState::Queued);

    let drop_ws = box_.run(&["queue", "drop", "1", "--reason", "x"]);
    assert!(drop_ws.status.success(), "{drop_ws:?}");
    assert_eq!(
        utf8(&drop_ws.stderr),
        format!("dropped queue entry 1 in {ws_target}\n")
    );
}
