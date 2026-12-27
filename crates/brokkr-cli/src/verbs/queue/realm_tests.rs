//! `brokkr queue list`, `judge` and `move` over per-realm queues (decision
//! 0152 ruling 7): the active realm's queue by default, `--realm`,
//! `--repo` and `--all-realms`, each entry labelled where the listing
//! covers more than one realm, and a move kept within its realm.

use std::path::Path;

use brokkr_store::EntryId;
use serde_json::Value;

use super::tests::{completed, failed, library, own_host, parsed, queue_in, refused_in};
use super::*;

/// A library at `dir` whose map holds realm `alpha` at its root and realm
/// `beta` at `beta/`, with entries 1 and 3 queued from the root, in alpha,
/// and entry 2 from `beta/`.
fn two_realms(dir: &tempfile::TempDir) -> (&Path, PathBuf) {
    let (ws, db) = library(dir);
    map_two_realms(ws);
    let add = |feature: &str, repo: &[&str]| {
        let mut words = vec![
            "add",
            "--bundle",
            "b",
            "--feature",
            feature,
            "--reason",
            "r",
        ];
        words.extend(repo);
        assert_eq!(queue_in(ws, &db, &words).unwrap(), completed());
    };
    add("a1", &[]);
    add("b1", &["--repo", "beta"]);
    add("a2", &[]);
    (ws, db)
}

/// Write `ws` a realms map holding realm `alpha` at its root and realm
/// `beta` at `beta/`.
pub(super) fn map_two_realms(ws: &Path) {
    std::fs::create_dir(ws.join("beta")).unwrap();
    let map = serde_json::json!({"schema": "forge.realms/v4", "journal": "forge.db",
        "realms": [{"name": "alpha", "path": ".", "default_branch": "main"},
                   {"name": "beta", "path": "beta", "default_branch": "main"}]});
    std::fs::write(ws.join("realms.json"), map.to_string()).unwrap();
}

/// What `brokkr queue <words>` writes on stdout and on stderr.
fn shown(ws: &Path, db: &Path, words: &[&str]) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = match parsed(db, words) {
        QueueCmd::List(args) => list(ws, args, &mut out, &mut err),
        QueueCmd::Judge(args) => judge(ws, args, &mut out, &mut err),
        QueueCmd::Move(args) => move_within(ws, args, &mut err),
        _ => unreachable!("only list, judge and move are read here"),
    };
    assert_eq!(exit.unwrap(), completed());
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(err))
}

/// Each row `--json` lists: its entry, realm and place.
fn listed(ws: &Path, db: &Path, words: &[&str]) -> Vec<(u64, Option<String>, Option<u64>)> {
    let (out, _) = shown(ws, db, words);
    let rows: Vec<Value> = serde_json::from_str(&out).unwrap();
    rows.iter()
        .map(|row| {
            let realm = row
                .get("realm")
                .map(|realm| realm.as_str().unwrap().to_string());
            (row["entry"].as_u64().unwrap(), realm, row["place"].as_u64())
        })
        .collect()
}

fn at(realm: &str) -> Option<String> {
    Some(realm.to_string())
}

/// The first `columns` words of each line of a printed table.
fn leading(table: &str, columns: usize) -> Vec<Vec<&str>> {
    table
        .lines()
        .map(|line| line.split_whitespace().take(columns).collect())
        .collect()
}

#[test]
fn a_listing_covers_the_active_realm_unless_told_otherwise() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = two_realms(&dir);
    let alpha = [(1, at("alpha"), Some(1)), (3, at("alpha"), Some(2))];
    let beta = [(2, at("beta"), Some(1))];
    let every = [alpha[0].clone(), beta[0].clone(), alpha[1].clone()];
    assert_eq!(listed(ws, &db, &["list", "--json"]), alpha);
    assert_eq!(
        listed(ws, &db, &["list", "--json", "--realm", "beta"]),
        beta
    );
    assert_eq!(listed(ws, &db, &["list", "--json", "--repo", "beta"]), beta);
    assert_eq!(listed(ws, &db, &["list", "--json", "--all-realms"]), every);
    // A repository the map places in no realm resolves none: every realm.
    assert_eq!(
        listed(ws, &db, &["list", "--json", "--repo", "elsewhere"]),
        every
    );
    let reason = ["judge", "--reason", "r", "--json"];
    assert_eq!(listed(ws, &db, &reason), alpha);

    let (_, said) = shown(ws, &db, &["list", "--realm", "beta"]);
    assert_eq!(
        said,
        "realm beta's queue; --all-realms lists every realm's\n"
    );
    let (_, said) = shown(ws, &db, &["list", "--all-realms"]);
    assert_eq!(said, "");
}

#[test]
fn every_realm_is_labelled_where_a_listing_covers_more_than_one() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = two_realms(&dir);
    let (one, _) = shown(ws, &db, &["list"]);
    assert_eq!(
        leading(&one, 3),
        [
            ["PLACE", "ENTRY", "STATE"],
            ["1", "1", "queued"],
            ["2", "3", "queued"]
        ]
    );
    let labelled = [
        ["PLACE", "ENTRY", "REALM", "STATE"],
        ["1", "1", "alpha", "queued"],
        ["1", "2", "beta", "queued"],
        ["2", "3", "alpha", "queued"],
    ];
    for words in [
        &["list", "--all-realms"][..],
        &["list", "--repo", "elsewhere"],
    ] {
        let (every, _) = shown(ws, &db, words);
        assert_eq!(leading(&every, 4), labelled, "{words:?}");
    }
}

#[test]
fn a_move_stays_within_its_realm_and_refuses_another_realms_entry() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = two_realms(&dir);
    assert_eq!(
        refused_in(ws, &db, &["move", "2", "--to", "1", "--reason", "r"]),
        failed(
            "error: queue entry 2 waits in realm beta's queue, not realm alpha's; name its \
             realm with --realm, or pass --all-realms"
        )
    );
    let moved = |words: &[&str]| shown(ws, &db, words).1;
    assert_eq!(
        moved(&["move", "3", "--to", "1", "--reason", "r"]),
        format!(
            "moved queue entry 3 to place 1 in sqlite:{}\n",
            db.display()
        )
    );
    for scope in [&["--realm", "beta"][..], &["--all-realms"]] {
        let words = [&["move", "2", "--to", "1", "--reason", "r"][..], scope].concat();
        assert_eq!(
            moved(&words),
            format!(
                "moved queue entry 2 to place 1 in sqlite:{}\n",
                db.display()
            )
        );
    }
    assert_eq!(
        listed(ws, &db, &["list", "--json", "--all-realms"]),
        [
            (3, at("alpha"), Some(1)),
            (2, at("beta"), Some(1)),
            (1, at("alpha"), Some(2))
        ]
    );
}

#[test]
fn a_move_out_of_scope_names_the_queue_of_entries_with_no_realm() {
    let refused = RealmScope::Realm("alpha".into()).admits(EntryId(4), None);
    assert_eq!(
        refused.unwrap_err().to_string(),
        "queue entry 4 waits in the queue of entries with no realm, not realm alpha's; name \
         its realm with --realm, or pass --all-realms"
    );
    let all = RealmScope::All { fallback: None };
    assert_eq!(all.admits(EntryId(4), at("beta")), Ok(()));
    assert!(all.labels());
}

#[test]
fn an_unresolved_repository_lists_with_a_notice_and_refuses_writes() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = two_realms(&dir);
    let elsewhere = ws.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let path = elsewhere.display();
    let (rows, said) = shown(ws, &db, &["list", "--repo", "elsewhere"]);
    assert_eq!(
        said,
        format!("no realm resolved for {path}; listing every realm\n")
    );
    assert_eq!(leading(&rows, 4)[2], ["1", "2", "beta", "queued"]);
    assert_eq!(
        refused_in(
            ws,
            &db,
            &[
                "move",
                "2",
                "--to",
                "1",
                "--reason",
                "r",
                "--repo",
                "elsewhere"
            ]
        ),
        failed(&format!("error: no realm resolved for {path}"))
    );
    let (_, said) = shown(
        &elsewhere,
        &db,
        &["list", "--realms", ws.join("realms.json").to_str().unwrap()],
    );
    assert_eq!(
        said,
        format!("no realm resolved for {path}; listing every realm\n")
    );
    assert_eq!(
        refused_in(ws, &db, &["judge", "--reason", "r", "--repo", "elsewhere"]),
        failed(&format!("error: no realm resolved for {path}"))
    );
}

#[test]
fn queue_scope_refuses_invalid_names() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = two_realms(&dir);
    assert_eq!(
        refused_in(ws, &db, &["list", "--realm", "ALPHA"]),
        failed("error: invalid realm name 'ALPHA'")
    );
}

#[test]
fn a_scoped_judge_names_the_realms_it_latched_outside_its_listing() {
    let _host = own_host();
    let dir = tempfile::tempdir().unwrap();
    let (ws, db) = two_realms(&dir);
    let map = ws.join("realms.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&map).unwrap()).unwrap();
    document["realms"][1]["boundary"] = serde_json::json!("harness");
    std::fs::write(&map, document.to_string()).unwrap();

    let (rows, said) = shown(ws, &db, &["judge", "--realm", "alpha", "--reason", "r"]);
    assert_eq!(
        leading(&rows, 2),
        [["PLACE", "ENTRY"], ["1", "1"], ["2", "3"]]
    );
    assert_eq!(
        said,
        format!(
            "judge checks realm drift across every realm in sqlite:{}\n\
             latched queue entry 2 in realm beta's queue\n\
             realm alpha's queue; --all-realms lists every realm's\n",
            db.display()
        )
    );
    assert!(brokkr_store::Store::open(&db)
        .unwrap()
        .queue_entry(EntryId(2))
        .unwrap()
        .latch
        .is_some());
    let (_, said) = shown(ws, &db, &["judge", "--realm", "alpha", "--reason", "again"]);
    assert_eq!(
        said,
        format!(
            "judge checks realm drift across every realm in sqlite:{}\nrealm alpha's queue; --all-realms lists every realm's\n",
            db.display()
        )
    );
}
