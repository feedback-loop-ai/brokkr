//! The crew columns (decision 0136, ruling 7): each append keeps the crew
//! label and stamp its fold states, ruling 4's comparison holds every column
//! of the part, a pre-crew writer (update or upsert, with or without the
//! trigger) sends its row behind so no reader trusts a missing crew label,
//! and a pre-crew table is made anew and refolded.

use brokkr_core::crew::CREW_BYTES;
use brokkr_core::envelope::EventType;
use brokkr_core::page::{Lane, Range};
use rusqlite::types::Value;
use serde_json::{json, Value as Json};

use super::PART;
use crate::summary::aggregate::tests::{
    columns_of, each_edit_named, read_whole_then_repaired, ruled_turn,
};
use crate::summary::summary_intact;
use crate::summary::tests::older_table;
use crate::test_support::{every_run_reads_as_its_fold, lags, lane, plant_envelope};
use crate::tests::envelope_builder::EnvelopeBuilder;
use crate::tests::store;
use crate::Store;

/// What a pre-crew binary writes when it updates a run's folded head: every
/// stamp from before `crew` at `head_seq`, and neither `crew` nor
/// `crew_folded_seq`.
const PRE_CREW_UPDATE: &str =
    "UPDATE run_summary SET folded_seq = head_seq, folded_hash = head_hash,
         aggregated_seq = head_seq, stop_folded_seq = head_seq,
         ending_folded_seq = head_seq, late_folded_seq = head_seq
     WHERE run_id = 'r'";

fn crew_row(store: &Store, run_id: &str) -> Vec<Value> {
    columns_of(store, run_id, PART.columns)
}

fn label_value(label: &str) -> Value {
    Value::Text(label.to_string())
}

/// Start `run_id` with an optional `crew` manifest object and drive one turn.
fn started_with_crew(store: &mut Store, run_id: &str, crew: Option<Json>) {
    store
        .create_run(run_id, "a feature", "self", &json!({}))
        .unwrap();
    let mut manifest = json!({
        "bundle_name": "self",
        "realms": {
            "source": "/work/realms.json",
            "realm": "alpha",
            "map": {"realms": [{"name": "alpha", "path": "repos/alpha"}]}
        },
    });
    if let Some(crew) = crew {
        manifest["crew"] = crew;
    }
    store
        .append_next(
            run_id,
            EventType::RunStarted,
            json!({"feature": "a feature", "manifest": manifest}),
            None,
            None,
        )
        .unwrap();
    let ruling = json!({"from": "implement", "result": "pass", "rule_id": "R", "next": "review"});
    for (event_type, payload) in ruled_turn("implement", "i1", ruling) {
        store
            .append_next(run_id, event_type, payload, None, None)
            .unwrap();
    }
}

/// A named crew manifest record with one crew-file binding and one CLI override.
fn named_crew(name: &str) -> Json {
    json!({
        "base_recipe_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "name": name,
        "bindings": {
            "implement": {"origin": "crew", "models": ["flash"]},
            "review": {"origin": "cli", "models": ["pro"]}
        }
    })
}

/// Plant the next envelope on `run_id` directly in SQLite without refolding.
fn plant_next(store: &Store, run_id: &str, event_type: EventType, payload: Json, id: &str) -> u64 {
    let (head, previous) = store.head_hash(run_id).unwrap();
    let sealed = EnvelopeBuilder::new(event_type, payload)
        .run(run_id)
        .seq(head + 1)
        .event_id(id)
        .at("2026-01-01T00:00:09Z")
        .previous(previous)
        .sealed();
    plant_envelope(&store.conn, &sealed).unwrap();
    head
}

/// Verify `r` reads `behind` on a read-only open, allow the expected lag on
/// drop, then reopen read-write and assert `r` refolded to `expected_lane`,
/// `expected_label`, and `expected_seq`.
fn reopen_and_assert_refolded(
    mut store: Store,
    expected_lane: &str,
    expected_label: &str,
    expected_seq: i64,
) -> Store {
    let path = store.path().to_path_buf();
    {
        let ro = Store::open_read_only(&path).unwrap();
        assert_eq!(lane(&ro, "r").as_deref(), Some("behind"));
    }
    lags(&mut store, &["r"]);
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert!(summary_intact(&reopened.conn).unwrap());
    assert_eq!(lane(&reopened, "r").as_deref(), Some(expected_lane));
    assert_eq!(
        crew_row(&reopened, "r"),
        [label_value(expected_label), Value::Integer(expected_seq)]
    );
    reopened
}

#[test]
fn each_append_keeps_the_crew_its_fold_states() {
    let (_dir, mut store) = store();
    started_with_crew(&mut store, "unbound", None);
    assert_eq!(
        crew_row(&store, "unbound"),
        [Value::Null, Value::Integer(6)]
    );

    started_with_crew(&mut store, "bound", Some(named_crew("fast")));
    assert_eq!(
        crew_row(&store, "bound"),
        [label_value("fast (+review)"), Value::Integer(6)]
    );

    // Over-bound multi-byte UTF-8 crew labels are cut to the exact largest
    // valid UTF-8 prefix within CREW_BYTES (both exact-fit and split-char).
    let long_name = "é".repeat(CREW_BYTES);
    let expected_even = "é".repeat(CREW_BYTES / 2);
    assert_eq!(expected_even.len(), CREW_BYTES);
    started_with_crew(&mut store, "long", Some(named_crew(&long_name)));
    assert_eq!(
        crew_row(&store, "long"),
        [label_value(&expected_even), Value::Integer(6)]
    );

    let odd_name = format!("a{}", "é".repeat(CREW_BYTES));
    let expected_odd = format!("a{}", "é".repeat((CREW_BYTES - 1) / 2));
    assert_eq!(expected_odd.len(), CREW_BYTES - 1);
    started_with_crew(&mut store, "long-odd", Some(named_crew(&odd_name)));
    assert_eq!(
        crew_row(&store, "long-odd"),
        [label_value(&expected_odd), Value::Integer(6)]
    );

    // Paged fleet reads return the stored crew label directly.
    let rows = store
        .section(
            &[Range {
                lane: Lane::Running,
                bound: None,
            }],
            None,
            10,
        )
        .unwrap();
    let by_id = |id: &str| {
        rows.iter()
            .filter_map(|row| row.as_ref().ok())
            .find(|row| row.run_id == id)
            .and_then(|row| row.crew.as_ref().map(|label| label.as_str().to_string()))
    };
    assert_eq!(by_id("unbound"), None);
    assert_eq!(by_id("bound").as_deref(), Some("fast (+review)"));
    assert_eq!(by_id("long").as_deref(), Some(expected_even.as_str()));
    assert_eq!(by_id("long-odd").as_deref(), Some(expected_odd.as_str()));
    assert_eq!(every_run_reads_as_its_fold(&store), Vec::<String>::new());
}

/// Ruling 4's comparison holds both `crew` and `crew_folded_seq` to the run's
/// fold: an edit of either column is named by that column.
#[test]
fn each_crew_column_that_is_not_its_fold_s_is_named() {
    let (_dir, mut store) = store();
    started_with_crew(&mut store, "r", Some(named_crew("fast")));
    let expected_cols: Vec<&str> = PART.columns.iter().map(|(name, _)| *name).collect();
    assert_eq!(each_edit_named(&store, PART.columns), expected_cols);
    store
        .conn
        .execute(
            "UPDATE run_summary SET crew = 'other' WHERE run_id = 'r'",
            [],
        )
        .unwrap();
    assert_eq!(
        store.summary_disagreements().unwrap()[0].to_string(),
        "run 'r': its summary row stands at its head, and its crew is not its fold's"
    );
    assert_eq!(every_run_reads_as_its_fold(&store), ["r: crew"]);
    lags(&mut store, &["r"]);
}

/// A binary from before `crew` writes every earlier stamp (`aggregated_seq`,
/// `stop_folded_seq`, `ending_folded_seq`, `late_folded_seq`) and omits
/// `crew_folded_seq`:
/// - An `UPDATE` fires `run_summary_crew`, sending the row behind;
/// - An `INSERT OR REPLACE` (`upsert`) that drops `crew` and `crew_folded_seq`
///   to `NULL` reads `behind` immediately (even read-only) so no page ever
///   hides the crew label, and the next writable open refolds it.
#[test]
fn a_writer_from_before_the_crew_sends_its_row_behind() {
    let (_dir, mut store) = store();
    started_with_crew(&mut store, "r", Some(named_crew("fast")));
    plant_next(
        &store,
        "r",
        EventType::PhaseEntered,
        json!({"phase": "review"}),
        "r-pre-crew",
    );

    // 1. Pre-crew UPDATE leaves crew_folded_seq behind: trigger sends row behind.
    store.conn.execute(PRE_CREW_UPDATE, []).unwrap();
    assert_eq!(lane(&store, "r").as_deref(), Some("behind"));
    assert_eq!(
        columns_of(
            &store,
            "r",
            &[("folded_seq", "INTEGER"), ("crew_folded_seq", "INTEGER")]
        ),
        [Value::Null, Value::Null]
    );
    let store = reopen_and_assert_refolded(store, "running", "fast (+review)", 7);

    // 2. Pre-crew upsert (`INSERT OR REPLACE` omitting `crew` and
    //    `crew_folded_seq`) resets both to NULL while setting all pre-crew
    //    stamps to `head_seq`: `lane` still reads `behind` (even read-only),
    //    never serving a silently cleared crew label, and writable open refolds.
    store
        .conn
        .execute(
            "INSERT OR REPLACE INTO run_summary
                (run_id, status, folded_seq, folded_hash, head_seq, head_hash,
                 last_recorded_at, last_at_ms,
                 aggregated_seq, stop_folded_seq, ending_folded_seq, late_folded_seq)
             SELECT run_id, status, head_seq, head_hash, head_seq, head_hash,
                 last_recorded_at, last_at_ms,
                 head_seq, head_seq, head_seq, head_seq
             FROM run_summary WHERE run_id = 'r'",
            [],
        )
        .unwrap();
    assert_eq!(crew_row(&store, "r"), [Value::Null, Value::Null]);
    assert_eq!(lane(&store, "r").as_deref(), Some("behind"));
    let store = reopen_and_assert_refolded(store, "running", "fast (+review)", 7);
    assert_eq!(every_run_reads_as_its_fold(&store), Vec::<String>::new());
}

/// A repair that restores `run_summary_crew` also sends behind rows a pre-crew
/// writer folded while the trigger was absent, so the writable open refolds
/// `crew` and `crew_folded_seq` to the new head.
#[test]
fn a_repairing_crew_trigger_refolds_the_heads_it_missed() {
    let (_dir, mut store) = store();
    started_with_crew(&mut store, "r", Some(named_crew("fast")));
    store
        .conn
        .execute_batch(&format!("DROP TRIGGER {}", PART.trigger))
        .unwrap();
    let head = plant_next(&store, "r", EventType::RunStopped, json!({}), "r-stopped");
    store.conn.execute(PRE_CREW_UPDATE, []).unwrap();
    // Advance seat_head alongside the pre-crew update so only crew_folded_seq lags.
    store
        .conn
        .execute(
            "UPDATE seat_head
             SET folded_seq = ?1, folded_hash = (SELECT head_hash FROM run_summary WHERE run_id = 'r')
             WHERE run_id = 'r'",
            [head as i64 + 1],
        )
        .unwrap();
    assert_eq!(
        crew_row(&store, "r"),
        [label_value("fast (+review)"), Value::Integer(head as i64)]
    );
    let store = reopen_and_assert_refolded(store, "finished", "fast (+review)", head as i64 + 1);
    assert_eq!(every_run_reads_as_its_fold(&store), Vec::<String>::new());
}

/// A journal whose summary a pre-crew build made (every column except `crew`
/// and `crew_folded_seq`) reads whole on read-only open, is made anew on
/// writable open, and refolds every run's crew label.
#[test]
fn a_summary_from_before_the_crew_is_made_anew_and_refolded() {
    let (_dir, mut store) = store();
    started_with_crew(&mut store, "r", Some(named_crew("fast")));
    let expected = crew_row(&store, "r");
    let path = store.path().to_path_buf();
    drop(store);

    {
        let older = rusqlite::Connection::open(&path).unwrap();
        older_table(&older, "name NOT IN ('crew', 'crew_folded_seq')");
    }
    read_whole_then_repaired(&path);
    {
        let remade = Store::open_read_only(&path).unwrap();
        assert!(summary_intact(&remade.conn).unwrap());
        assert!(!remade.pages().unwrap(), "backfill has not finished yet");
    }

    let reopened = Store::open(&path).unwrap();
    assert!(summary_intact(&reopened.conn).unwrap());
    assert!(reopened.pages().unwrap());
    assert_eq!(crew_row(&reopened, "r"), expected);
    assert_eq!(every_run_reads_as_its_fold(&reopened), Vec::<String>::new());
}
