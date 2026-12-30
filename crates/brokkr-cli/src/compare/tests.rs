use super::*;
use crate::tests::envelope_builder;
use brokkr_view::resolutions_at;

#[path = "../../../../tests/support/seat_journal.rs"]
mod seat_journal;
use seat_journal::boxed_seat;

/// The view's divergence as `brokkr runs compare` prints it.
fn printed_divergence(a: &BTreeMap<String, Resolution>, b: &BTreeMap<String, Resolution>) -> Value {
    serde_json::to_value(resolution_divergence(a, b)).unwrap()
}

/// A run's resolution map as `brokkr runs compare` prints it.
fn printed(resolution: &BTreeMap<String, Resolution>) -> Value {
    serde_json::to_value(resolution).unwrap()
}

/// A printed document, read back as a value.
fn value(document: impl Serialize) -> Value {
    serde_json::to_value(document).unwrap()
}

/// A journal holding each of `runs`, stopped at its sixth event after one
/// attempt: its directory, where it is, and the stopped head of the first.
fn stopped_runs(runs: &[&str]) -> (tempfile::TempDir, std::path::PathBuf, EventEnvelope) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let prefix = [
        (
            EventType::RunStarted,
            json!({"feature": "f", "manifest": {}}),
        ),
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e", "seat": "work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "e", "attempt_id": "a1",
                   "checkpoint": {"step": "turn", "total_cost_usd": 1.5}}),
        ),
        (EventType::RunStopped, json!({"reason": "concluded"})),
    ];
    for run in runs {
        store
            .create_run(run, run, "bundle", &json!({"bundle_name": "bundle"}))
            .unwrap();
        for (event_type, payload) in &prefix {
            store
                .append_next(run, *event_type, payload.clone(), None, None)
                .unwrap();
        }
    }
    let head = store.load(runs[0]).unwrap().pop().unwrap();
    let db = store.path().to_path_buf();
    (dir, db, head)
}

#[test]
fn a_repaired_runs_compare_facts_are_the_terminal_cuts() {
    let (_dir, db, head) = stopped_runs(&["repaired", "cut"]);
    let connection = rusqlite::Connection::open(&db).unwrap();
    plant_late_tail(&connection, &head, true);
    drop(connection);
    let stale = run_facts(&Store::open_read_only(&db).unwrap(), "repaired").unwrap();
    let repaired_cost = costs(&Store::open_read_only(&db).unwrap(), "repaired").unwrap();
    let store = Store::open(&db).unwrap();

    let full = run_facts(&store, "repaired").unwrap();
    let cut = run_facts(&store, "cut").unwrap();
    assert_eq!(full.attempts, cut.attempts, "no late attempt is counted");
    assert_eq!(
        value(&full.summary)["total_cost_usd"],
        value(&cut.summary)["total_cost_usd"],
        "no late cost is counted"
    );
    assert_eq!(
        value(&full.summary)["phases_visited"],
        value(&cut.summary)["phases_visited"]
    );
    assert_eq!(
        value(&full.summary)["decision_trail"],
        value(&cut.summary)["decision_trail"]
    );
    assert_eq!(
        serde_json::to_value(&full.resolution).unwrap(),
        serde_json::to_value(&cut.resolution).unwrap(),
        "no late invocation site resolves"
    );

    assert_stale_read_is_current(
        &stale,
        &full,
        &repaired_cost,
        &costs(&store, "cut").unwrap(),
    );
}

/// Plant the late tail `a_repaired_runs_compare_facts_are_the_terminal_cuts`
/// repairs onto `head`: a started attempt, its checkpoint, a failed
/// attempt carrying one wait, and, where `repaired`, the repair that names
/// all three. Left unrepaired, the journal's fold refuses at the first.
fn plant_late_tail(connection: &rusqlite::Connection, head: &EventEnvelope, repaired: bool) {
    let mut events = vec![
        (
            EventType::EffectStarted,
            json!({"effect_id": "late", "attempt_id": "late"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "late", "attempt_id": "late",
                   "checkpoint": {"step": "turn", "total_cost_usd": 100.0}}),
        ),
        (
            EventType::EffectFailed,
            json!({"effect_id": "late", "attempt_id": "late",
            "error": "rate_limit",
            "waits": [{
                "site": "a", "provider": "claude", "route": "anthropic",
                "words": "rate_limit (HTTP 429)", "seconds": 600,
                "until": "2099-01-01T00:30:00Z", "rounds": 1
            }]}),
        ),
    ];
    if repaired {
        events.push((
            EventType::OperatorCommanded,
            json!({"command_id": "c-repair", "command": "repair",
                   "operator": "operator",
                   "args": {"first_seq": 7, "last_seq": 9, "terminal_seq": 6,
                            "event_types": ["effect/started", "effect/checkpointed",
                                            "effect/failed"],
                            "reason": "kept"}}),
        ));
    }
    brokkr_store::test_support::plant_chained(connection, "repaired", head, &events).unwrap();
}

/// The same late tail with NO repair: the fold refuses it, so `compare`
/// refuses the run by name and reads no applied trail to paint a wait from
/// (decision 0108 ruling 4; decision 0103 slice 4f). `compare` prints no
/// wait of its own: its composed read is the view's, which
/// `composed::tests::a_refused_fold_stands_no_wait_in_the_composed_view`
/// binds, and this is the reachable journal it is read at.
#[test]
fn compare_refuses_an_unrepaired_late_wait_by_name() {
    let (_dir, db, head) = stopped_runs(&["repaired"]);
    let connection = rusqlite::Connection::open(&db).unwrap();
    plant_late_tail(&connection, &head, false);
    drop(connection);
    let store = Store::open_read_only(&db).unwrap();
    let refused = run_facts(&store, "repaired")
        .err()
        .expect("the fold refuses");
    assert_eq!(
        format!("{refused:#}"),
        "folding run 'repaired': event 7: event after terminal status",
        "the run's fold refuses at the late tail"
    );
}

/// L11: the kept path (stale rows) reads the same document and the same
/// facts as the current path, and its cost refuses the late checkpoint.
fn assert_stale_read_is_current(
    stale: &RunFacts,
    full: &RunFacts,
    repaired_cost: &Costs,
    cut_cost: &Costs,
) {
    assert_eq!(stale.attempts, full.attempts);
    assert_eq!(
        value(&stale.summary),
        value(&full.summary),
        "the stale read is the current read"
    );
    assert_eq!(
        serde_json::to_value(&stale.resolution).unwrap(),
        serde_json::to_value(&full.resolution).unwrap()
    );
    assert_eq!(
        value(repaired_cost)["total_cost_usd"],
        value(cut_cost)["total_cost_usd"],
        "the stale cost scan applies no late checkpoint"
    );
}

#[test]
fn run_facts_ignores_missing_display_only_phase_join() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("compare-missing-join.db");
    let mut store = Store::open(&db).unwrap();
    store
        .create_run(
            "run-1",
            "feature",
            "bundle",
            &json!({"bundle_name":"bundle"}),
        )
        .unwrap();
    for (event_type, payload) in [
        (EventType::RunStarted, json!({"feature":"feature"})),
        (EventType::PhaseEntered, json!({"phase":"work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id":"effect", "seat":"work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id":"effect", "attempt_id":"attempt"}),
        ),
    ] {
        store
            .append_next("run-1", event_type, payload, None, None)
            .unwrap();
    }
    let facts = run_facts(&store, "run-1").unwrap();
    assert_eq!(facts.attempts, 1);
    assert_eq!(value(&facts.summary)["phases_visited"], json!({}));
}

/// #376's two-attempt fixture: attempt one finished at $0.25 and was
/// retried, attempt two finished at $0.50. `brokkr stats costs --run latest`
/// resolves, and it and the view every other surface reads report the
/// same spend — every attempt's, summed.
#[test]
fn costs_resolve_latest_and_agree_with_the_view_on_a_retried_seat() {
    let (_dir, store) = retried_store();

    assert_eq!(
        value(costs(&store, "latest").unwrap()),
        json!({"run_id": "run-retried",
               "seats": {"work": {"attempts": 2, "turns": 0, "cost_usd": 0.75,
                                  "input_tokens": "not reported",
                                  "output_tokens": "not reported",
                                  "model": "not reported", "boundary": "not recorded",
                                  "effort": "not reported"}},
               "total_cost_usd": 0.75})
    );
    assert_eq!(
        value(costs(&store, "run-re").unwrap())["run_id"],
        "run-retried"
    );
    assert_eq!(
        costs(&store, "nope").map(value).unwrap_err().to_string(),
        "no run matching 'nope' in this workspace database"
    );

    let view = brokkr_view::run_view(&store.load("run-retried").unwrap(), None);
    let part = &view.participants[0];
    assert_eq!(part.cost, Some(0.75));
    assert_eq!(part.last_attempt_cost, Some(0.5));
    assert_eq!(part.cost_cell.text, "$0.7500 over 2 attempts");
}

/// A journal holding #376's two-attempt fixture, `run-retried`.
fn retried_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    store
        .create_run(
            "run-retried",
            "feature",
            "bundle",
            &json!({"bundle_name":"bundle"}),
        )
        .unwrap();
    let finished = |attempt: &str, cost: f64| {
        json!({"effect_id":"effect", "attempt_id":attempt, "checkpoint":{
            "step":"claude-session-finished", "total_cost_usd":cost}})
    };
    for (event_type, payload) in [
        (EventType::RunStarted, json!({"feature":"feature"})),
        (EventType::PhaseEntered, json!({"phase":"work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id":"effect", "seat":"work", "phase":"work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id":"effect", "attempt_id":"a1"}),
        ),
        (EventType::EffectCheckpointed, finished("a1", 0.25)),
        (
            EventType::EffectStarted,
            json!({"effect_id":"effect", "attempt_id":"a2"}),
        ),
        (EventType::EffectCheckpointed, finished("a2", 0.5)),
    ] {
        store
            .append_next("run-retried", event_type, payload, None, None)
            .unwrap();
    }
    (dir, store)
}

/// `text` with each run's first and last `recorded_at` written in for
/// its placeholders: the store stamps them at append, so the pins below
/// spell them `<run>.first` and `<run>.last`.
fn stamped(store: &Store, text: &str, runs: &[&str]) -> String {
    let mut text = text.to_string();
    for run in runs {
        let events = store.load(run).unwrap();
        for (mark, event) in [("first", events.first()), ("last", events.last())] {
            text = text.replace(&format!("{run}.{mark}"), &event.unwrap().recorded_at);
        }
    }
    text
}

/// The exact bytes `brokkr stats costs` prints (#346), LaneTally's join
/// surface: a value comparison ignores key order, so it is pinned as a
/// string.
#[test]
fn costs_print_these_bytes() {
    let (_dir, store) = retried_store();
    assert_eq!(
        serde_json::to_string_pretty(&costs(&store, "latest").unwrap()).unwrap(),
        r#"{
  "run_id": "run-retried",
  "seats": {
    "work": {
      "attempts": 2,
      "boundary": "not recorded",
      "cost_usd": 0.75,
      "effort": "not reported",
      "input_tokens": "not reported",
      "model": "not reported",
      "output_tokens": "not reported",
      "turns": 0
    }
  },
  "total_cost_usd": 0.75
}"#
    );
}

/// The journal `forge.db` under `dir` copied beside it and unmigrated, as
/// a binary from before the projections left it, opened read-only.
fn unmigrated(dir: &std::path::Path) -> Store {
    let kept = dir.join("kept.db");
    let conn = rusqlite::Connection::open(dir.join("forge.db")).unwrap();
    conn.execute("VACUUM INTO ?1", [kept.to_str().unwrap()])
        .unwrap();
    brokkr_store::test_support::unmigrate(&rusqlite::Connection::open(&kept).unwrap()).unwrap();
    Store::open_read_only(&kept).unwrap()
}

/// `costs` and `compare` read a writer's run from its seat rows and its
/// trail at the head its opening verified (#753), and a journal without
/// the rows whole, as before them: the same bytes either way.
#[test]
fn costs_and_compare_read_the_rows_or_the_run_whole_alike() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let completed = (EventType::RunCompleted, json!({}));
    one_seat_run(&mut store, "run", 0.25, json!("WORK-OK"), completed);
    let opened = store.open_run("run").unwrap();
    let seats = |store: &Store| match store.seat_rows_at("run", &opened).unwrap() {
        SeatRows::Current(rows) => Some(brokkr_core::seat::row::costs(&rows).1),
        SeatRows::Stale => None,
    };
    let read = current(&store, "run", &opened).unwrap();
    assert_eq!(
        read.map(|read| (read.events, read.seats.1)),
        Some((8, 0.25))
    );
    assert_eq!(seats(&store), Some(0.25));
    let whole = unmigrated(dir.path());
    assert_eq!(seats(&whole), None);
    let read = current(&whole, "run", &opened).unwrap();
    assert_eq!(read.map(|read| read.events), None);
    let printed = |store: &Store| {
        let costs = serde_json::to_string_pretty(&costs(store, "run").unwrap());
        let (a, b) = (run_facts(store, "run"), run_facts(store, "run"));
        let compared = document("run", a.unwrap(), "b", b.unwrap());
        (
            costs.unwrap(),
            serde_json::to_string_pretty(&compared).unwrap(),
        )
    };
    assert_eq!(printed(&store), printed(&whole));
}

/// A run whose rows compose no view, an effect named `e:m` beside effect
/// `e`'s member `m`, which only a hand-built journal's ids can, is read
/// whole, and `compare` resolves its sites as the whole read does.
#[test]
fn a_run_whose_rows_compose_no_view_is_compared_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    store.create_run("run", "a", "b", &json!({})).unwrap();
    let ids = |effect: &str, attempt: &str| json!({"effect_id": effect, "attempt_id": attempt});
    let asked = |effect: &str, seat: &str| json!({"effect_id": effect, "seat": seat, "phase": "w"});
    let (mut done, mut turn) = (ids("e:m", "a1"), ids("e", "a2"));
    done["result"] = json!({"result": "done"});
    turn["checkpoint"] = json!({"member": "m", "step": "seat-turn", "turn": 1});
    let decided = json!({"from": "w", "result": "done", "rule_id": "AGAIN", "next": "w",
                         "severity": null, "inputs": {}, "problem": null});
    let entered = json!({"phase": "w"});
    let events = [
        (EventType::RunStarted, json!({"feature": "a"})),
        (EventType::PhaseEntered, entered.clone()),
        (EventType::EffectRequested, asked("e:m", "other")),
        (EventType::EffectStarted, ids("e:m", "a1")),
        (EventType::EffectSucceeded, done),
        (EventType::TransitionDecided, decided),
        (EventType::PhaseEntered, entered),
        (EventType::EffectRequested, asked("e", "work")),
        (EventType::EffectStarted, ids("e", "a2")),
        (EventType::EffectCheckpointed, turn),
    ];
    for (event_type, payload) in events {
        let appended = store.append_next("run", event_type, payload, None, None);
        appended.unwrap();
    }
    let opened = store.open_run("run").unwrap();
    let rows = store.run_read("run", &opened, opened.seq).unwrap();
    let folded = matches!(rows, RunRead::Current { state: Some(_), .. });
    assert!(folded, "the run is read from its rows and folds");
    let read = current(&store, "run", &opened).unwrap();
    assert_eq!(read.map(|read| read.events), None);
    let facts = run_facts(&store, "run").unwrap();
    let whole = resolutions_at(&store.load("run").unwrap(), None);
    assert_eq!(value(&facts.summary)["resolution"], printed(&whole));
    assert_eq!(value(&facts.summary)["events"], 10);
}

/// A run of one `work` seat that cost `cost` and whose result `rule`
/// decided, ended by `ending`.
fn one_seat_run(store: &mut Store, run: &str, cost: f64, rule: Value, ending: (EventType, Value)) {
    let next = if rule.is_null() {
        json!(null)
    } else {
        json!("done")
    };
    store
        .create_run(run, run, "bundle", &json!({"bundle_name": "bundle"}))
        .unwrap();
    for (event_type, payload) in [
        (EventType::RunStarted, json!({"feature": run})),
        (EventType::PhaseEntered, json!({"phase":"work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id":"e", "seat":"work", "phase":"work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id":"e", "attempt_id":"a"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id":"e", "attempt_id":"a", "checkpoint":{
                "step":"claude-session-finished", "total_cost_usd":cost}}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id":"e", "attempt_id":"a", "result":{"result":"done"}}),
        ),
        (
            EventType::TransitionDecided,
            json!({"from":"work", "result":"done", "rule_id":rule, "next":next,
                   "severity":null, "inputs":{}, "problem":null}),
        ),
        ending,
    ] {
        store
            .append_next(run, event_type, payload, None, None)
            .unwrap();
    }
}

/// The exact bytes `brokkr runs compare` prints (#346), both runs' summaries
/// keyed by run id and the comparison: one run parked by a decision with
/// no rule, the other completed by a rule.
#[test]
fn compare_prints_these_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let parked = (EventType::RunParked, json!({"reason":"no rule matched"}));
    one_seat_run(&mut store, "run-parked", 0.5, json!(null), parked);
    let completed = (EventType::RunCompleted, json!({}));
    one_seat_run(&mut store, "run-shipped", 0.25, json!("WORK-OK"), completed);
    let a = run_facts(&store, "run-parked").unwrap();
    let b = run_facts(&store, "run-shipped").unwrap();
    assert_eq!(
        serde_json::to_string_pretty(&document("run-parked", a, "run-shipped", b)).unwrap(),
        stamped(&store, COMPARED, &["run-parked", "run-shipped"])
    );
}

/// Decision 0064 ruling 7: `compare` prints each run's ending beside the
/// fold's word, and reads the pair as every comparison reads its runs. A
/// superseded run is no outcome of the work: the pair's rate counts the
/// shipped run alone, and the superseded one is counted as excluded.
#[test]
fn compare_prints_each_ending_and_counts_what_the_rate_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let parked = (EventType::RunParked, json!({"reason": "no rule matched"}));
    one_seat_run(&mut store, "run-replaced", 0.5, json!(null), parked);
    let cause = json!({"cause": "superseded", "by": {"realm": null, "run_id": "run-shipped"}});
    for (event_type, payload) in [
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c", "command": "stop", "operator": "o", "args": cause}),
        ),
        (
            EventType::OperatorAccepted,
            json!({"command_id": "c", "operator": "o", "reason": "r"}),
        ),
        (EventType::RunStopped, json!({"reason": "OPERATOR-STOP"})),
    ] {
        store
            .append_next("run-replaced", event_type, payload, None, None)
            .unwrap();
    }
    let completed = (EventType::RunCompleted, json!({}));
    one_seat_run(&mut store, "run-shipped", 0.25, json!("WORK-OK"), completed);
    let a = run_facts(&store, "run-replaced").unwrap();
    let b = run_facts(&store, "run-shipped").unwrap();
    let document = value(document("run-replaced", a, "run-shipped", b));
    let comparison = &document["comparison"];
    assert_eq!(comparison["status_pair"], json!(["stopped", "completed"]));
    assert_eq!(comparison["ending_pair"], json!(["superseded", "shipped"]));
    assert_eq!(document["runs"]["run-replaced"]["ending"], "superseded");
    assert_eq!(document["runs"]["run-replaced"]["status"], "stopped");
    assert_eq!(
        comparison["ledger"],
        json!({"judged": 1, "shipped": 1, "rate_percent": 100, "unclassified": 0,
               "excluded": {"blocked": 0, "superseded": 1, "infrastructure": 0,
                            "delivered-elsewhere": 0, "withdrawn": 0, "operator-stopped": 0},
               "text": "1 of 1 shipped (100%) · 1 excluded: 1 superseded · 0 unclassified"})
    );
}

/// `compare_prints_these_bytes`'s document, its timestamps placeholders.
const COMPARED: &str = r#"{
  "comparison": {
    "attempts_delta": 0,
    "cost_delta_usd": -0.25,
    "ending_pair": [
      null,
      "shipped"
    ],
    "first_divergence": {
      "a": "park",
      "b": "WORK-OK",
      "index": 0
    },
    "ledger": {
      "excluded": {
        "blocked": 0,
        "delivered-elsewhere": 0,
        "infrastructure": 0,
        "operator-stopped": 0,
        "superseded": 0,
        "withdrawn": 0
      },
      "judged": 1,
      "rate_percent": 100,
      "shipped": 1,
      "text": "1 of 1 shipped (100%) · 0 excluded · 0 unclassified",
      "unclassified": 0
    },
    "resolution_divergence": {},
    "same_feature": false,
    "same_recipe": true,
    "status_pair": [
      "awaiting_operator",
      "completed"
    ]
  },
  "runs": {
    "run-parked": {
      "bundle_name": "bundle",
      "decision_trail": [
        "park"
      ],
      "ending": null,
      "events": 8,
      "feature": "run-parked",
      "first_recorded_at": "run-parked.first",
      "last_recorded_at": "run-parked.last",
      "manifest": {
        "sha256": "2da169fab6fd75d1ea8b36a382f23040181d24a31df91ffce5224caf6897a5ed"
      },
      "park_reason": "no rule matched",
      "phase": "work",
      "phases_visited": {
        "work": 1
      },
      "resolution": {
        "work": {
          "boundary": "—",
          "model": "—",
          "selected": null
        }
      },
      "seats": {
        "work": {
          "attempts": 1,
          "boundary": "not recorded",
          "cost_usd": 0.5,
          "effort": "not reported",
          "input_tokens": "not reported",
          "model": "not reported",
          "output_tokens": "not reported",
          "turns": 0
        }
      },
      "status": "awaiting_operator",
      "total_cost_usd": 0.5
    },
    "run-shipped": {
      "bundle_name": "bundle",
      "decision_trail": [
        "WORK-OK"
      ],
      "ending": "shipped",
      "events": 8,
      "feature": "run-shipped",
      "first_recorded_at": "run-shipped.first",
      "last_recorded_at": "run-shipped.last",
      "manifest": {
        "sha256": "2da169fab6fd75d1ea8b36a382f23040181d24a31df91ffce5224caf6897a5ed"
      },
      "park_reason": null,
      "phase": "work",
      "phases_visited": {
        "work": 1
      },
      "resolution": {
        "work": {
          "boundary": "—",
          "model": "—",
          "selected": null
        }
      },
      "seats": {
        "work": {
          "attempts": 1,
          "boundary": "not recorded",
          "cost_usd": 0.25,
          "effort": "not reported",
          "input_tokens": "not reported",
          "model": "not reported",
          "output_tokens": "not reported",
          "turns": 0
        }
      },
      "status": "completed",
      "total_cost_usd": 0.25
    }
  }
}"#;

/// `compare`'s resolution map carries the pair per participant as
/// siblings, and the structural divergence names a boundary difference
/// exactly as it names a model difference.
#[test]
fn the_resolution_map_carries_the_pair_and_diverges_on_the_boundary() {
    let harness = resolutions_at(&boxed_seat("verify", "harness"), None);
    let namespace = resolutions_at(&boxed_seat("verify", "namespace"), None);
    assert_eq!(
        printed(&harness),
        json!({"verify": {"model": "claude-fable-5-1", "boundary": "harness",
                          "selected": null}})
    );
    let divergence = printed_divergence(&harness, &namespace);
    assert_eq!(divergence["verify"]["a"]["boundary"], "harness");
    assert_eq!(divergence["verify"]["b"]["boundary"], "namespace");
    assert_eq!(divergence["verify"]["a"]["model"], "claude-fable-5-1");
    assert_eq!(printed_divergence(&harness, &harness), json!({}));

    // A pre-0046 seat reads the absence mark, which is itself a divergence.
    let mut old = boxed_seat("verify", "namespace");
    old[1].payload.as_object_mut().unwrap().remove("boundary");
    old[2].payload["checkpoint"]["boundary"] = Value::Null;
    old[3].payload["result"]["boundary"] = Value::Null;
    let old = resolutions_at(&old, None);
    assert_eq!(printed(&old)["verify"]["boundary"], brokkr_view::ABSENT);
    assert_eq!(
        printed_divergence(&namespace, &old)["verify"]["b"]["boundary"],
        brokkr_view::ABSENT
    );
}

#[test]
fn costs_round_trips_v9_cache_write_tiers_and_model_usage_through_rows_and_journal_alike() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let run = "run-v9-accounting";
    let manifest = json!({"engine": "0.17.0", "bundle_name": "self"});
    store
        .create_run(run, "accounting", "self", &manifest)
        .unwrap();
    let checkpoint = json!({
        "step": "claude-code-session-finished",
        "model": "claude-opus-5-5",
        "effort": "high",
        "num_turns": 12,
        "input_tokens": 900_050,
        "output_tokens": 14_200,
        "cache_read_tokens": 900_000,
        "cache_write_tokens": 82_500,
        "cache_write_5m_tokens": 2_500,
        "cache_write_1h_tokens": 80_000,
        "total_cost_usd": 2.15,
        "model_usage": {
            "claude-opus-5-5": {"input_tokens": 900_050, "output_tokens": 14_200, "cost_usd": 2.00},
            "claude-sonnet-5-5": {"input_tokens": 35_000, "output_tokens": 800, "cost_usd": 0.15}
        }
    });
    for (kind, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "accounting", "manifest": manifest}),
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e1", "phase": "work", "seat": "work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e1", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({"effect_id": "e1", "attempt_id": "a1", "checkpoint": checkpoint}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e1", "attempt_id": "a1", "result": {"result": "complete", "model": "claude-opus-5-5"}}),
        ),
        (EventType::RunCompleted, json!({})),
    ] {
        store.append_next(run, kind, payload, None, None).unwrap();
    }

    let opened = store.open_run(run).unwrap();
    assert!(matches!(
        store.seat_rows_at(run, &opened).unwrap(),
        SeatRows::Current(_)
    ));
    let from_rows = serde_json::to_string_pretty(&costs(&store, run).unwrap()).unwrap();
    let kept_store = unmigrated(dir.path());
    assert!(matches!(
        kept_store.seat_rows_at(run, &opened).unwrap(),
        SeatRows::Stale
    ));
    let from_journal = serde_json::to_string_pretty(&costs(&kept_store, run).unwrap()).unwrap();
    assert_eq!(from_rows, from_journal);

    let parsed: Value = serde_json::from_str(&from_rows).unwrap();
    let seat = &parsed["seats"]["work"];
    assert_eq!(seat["cache_write_tokens"], 82_500);
    assert_eq!(seat["cache_write_5m_tokens"], 2_500);
    assert_eq!(seat["cache_write_1h_tokens"], 80_000);
    assert_eq!(
        seat["model_usage"]["claude-opus-5-5"]["input_tokens"],
        900_050
    );
    assert_eq!(
        seat["model_usage"]["claude-sonnet-5-5"]["input_tokens"],
        35_000
    );
}

/// A journal of `run-credits`, whose two seats bill in credits and price
/// nothing, beside `run-dollars`, whose one is priced.
fn credits_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let manifest = json!({"engine": "0.20.0", "bundle_name": "bundle"});
    let credited = |credits: f64, ratio: f64, models: Value| {
        json!({"step": "qoder-cli-session-finished", "total_credits": credits,
               "billed_requests": 2, "context_usage_ratio": ratio, "model_usage": models})
    };
    let both = json!({"fast": {"credits": 0.25}, "qmodel_latest": {"credits": 0.5}});
    let one = json!({"fast": {"credits": 0.5}});
    let priced = json!({"step": "claude-code-session-finished", "total_cost_usd": 1.5,
                        "input_tokens": 7, "output_tokens": 3});
    let credits = vec![
        ("gate", credited(0.75, 0.25, both)),
        ("work", credited(0.5, 0.103575, one)),
    ];
    for (run, seats) in [
        ("run-credits", credits),
        ("run-dollars", vec![("work", priced)]),
    ] {
        store.create_run(run, run, "bundle", &manifest).unwrap();
        let started = json!({"feature": run, "manifest": manifest});
        let mut said = vec![(EventType::RunStarted, started)];
        let phases: Vec<&str> = seats.iter().map(|(seat, _)| *seat).collect();
        let mut next = phases.into_iter().skip(1);
        for (seat, checkpoint) in seats {
            let of = |mut more: Value| {
                more["effect_id"] = json!(seat);
                more["attempt_id"] = json!("a1");
                more
            };
            said.push((EventType::PhaseEntered, json!({"phase": seat})));
            said.push((
                EventType::EffectRequested,
                json!({"effect_id": seat, "seat": seat, "phase": seat}),
            ));
            said.push((EventType::EffectStarted, of(json!({}))));
            said.push((
                EventType::EffectCheckpointed,
                of(json!({"checkpoint": checkpoint})),
            ));
            said.push((
                EventType::EffectSucceeded,
                of(json!({"result": {"result": "done"}})),
            ));
            said.push((
                EventType::TransitionDecided,
                json!({"from": seat, "result": "done", "rule_id": "OK",
                       "next": next.next().unwrap_or("done"),
                       "severity": null, "inputs": {}, "problem": null}),
            ));
        }
        for (kind, payload) in said {
            store.append_next(run, kind, payload, None, None).unwrap();
        }
    }
    (dir, store)
}

/// #1266 and #1267: the exact bytes of a run that bills in credits, by its
/// seat rows and by its journal alike. Its credits are per seat, per model
/// and over the run, and no dollar or token it never reported is a zero.
#[test]
fn costs_of_a_run_billed_in_credits_print_these_bytes() {
    let (dir, store) = credits_store();
    for store in [&store, &unmigrated(dir.path())] {
        assert_eq!(
            serde_json::to_string_pretty(&costs(store, "run-credits").unwrap()).unwrap(),
            r#"{
  "credits_by_model": {
    "fast": 0.75,
    "qmodel_latest": 0.5
  },
  "run_id": "run-credits",
  "seats": {
    "gate": {
      "attempts": 1,
      "billed_requests": 2,
      "boundary": "not recorded",
      "context_usage_ratio": 0.25,
      "cost_usd": "not reported",
      "credits": 0.75,
      "effort": "not reported",
      "input_tokens": "not reported",
      "model": "not reported",
      "model_usage": {
        "fast": {
          "credits": 0.25
        },
        "qmodel_latest": {
          "credits": 0.5
        }
      },
      "output_tokens": "not reported",
      "turns": 0
    },
    "work": {
      "attempts": 1,
      "billed_requests": 2,
      "boundary": "not recorded",
      "context_usage_ratio": 0.103575,
      "cost_usd": "not reported",
      "credits": 0.5,
      "effort": "not reported",
      "input_tokens": "not reported",
      "model": "not reported",
      "model_usage": {
        "fast": {
          "credits": 0.5
        }
      },
      "output_tokens": "not reported",
      "turns": 0
    }
  },
  "total_cost_usd": "not reported",
  "total_credits": 1.25
}"#
        );
    }
}

/// `brokkr runs compare` states each run's credits beside its dollars, and
/// no dollar difference where either run was not priced.
#[test]
fn compare_states_credits_and_no_delta_from_an_unpriced_run() {
    let (_dir, store) = credits_store();
    let compared = |a: &str, b: &str| {
        let facts = |run: &str| run_facts(&store, run).unwrap();
        value(document(a, facts(a), b, facts(b)))
    };
    let printed = compared("run-credits", "run-dollars");
    let figures = |run: &str| {
        let run = &printed["runs"][run];
        ["total_cost_usd", "total_credits", "credits_by_model"].map(|key| run.get(key).cloned())
    };
    assert_eq!(
        figures("run-credits"),
        [
            Some(json!("not reported")),
            Some(json!(1.25)),
            Some(json!({"fast": 0.75, "qmodel_latest": 0.5}))
        ]
    );
    assert_eq!(figures("run-dollars"), [Some(json!(1.5)), None, None]);
    assert_eq!(printed["comparison"]["cost_delta_usd"], "not reported");
    let reversed = compared("run-dollars", "run-credits");
    assert_eq!(reversed["comparison"]["cost_delta_usd"], "not reported");
    let same = compared("run-dollars", "run-dollars");
    assert_eq!(same["comparison"]["cost_delta_usd"], 0.0);
}

fn seed_model_run(store: &mut Store, run: &str, manifest: Value, served: &str, alias: &str) {
    store
        .create_run(run, "eval-feature", "eval-demo", &manifest)
        .unwrap();
    for (event_type, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "eval-feature", "manifest": manifest}),
        ),
        (EventType::PhaseEntered, json!({"phase": "implement"})),
        (
            EventType::EffectRequested,
            json!({
                "effect_id": "e1",
                "seat": "implement",
                "phase": "implement",
                "provenance": {
                    "agent": "multi-worker",
                    "model": alias,
                    "provider": "claude",
                    "chain_index": 0,
                    "fallback": false
                }
            }),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e1", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "e1",
                "attempt_id": "a1",
                "checkpoint": {
                    "step": "claude-session-finished",
                    "model": served,
                    "total_cost_usd": 0.1
                }
            }),
        ),
        (
            EventType::EffectSucceeded,
            json!({
                "effect_id": "e1",
                "attempt_id": "a1",
                "result": {"result": "complete", "model": served}
            }),
        ),
        (
            EventType::TransitionDecided,
            json!({
                "from": "implement",
                "result": "complete",
                "rule_id": "IMP-OK",
                "next": "done",
                "severity": null,
                "inputs": {},
                "problem": null
            }),
        ),
        (EventType::RunCompleted, json!({})),
    ] {
        store
            .append_next(run, event_type, payload, None, None)
            .unwrap();
    }
}

/// Decision 0181: two runs of the same base recipe under different `--model`
/// overrides (and against an unbound run of that recipe) compare with
/// `same_recipe: true`, carry distinct `manifest.sha256` digests, surface
/// each run's `crew` override, and report the model difference in
/// `resolution_divergence`. A different base recipe reports `same_recipe: false`.
fn eval_demo_manifest(file_hash: &str) -> Value {
    json!({
        "engine": "0.20.0",
        "event_schema": 1,
        "database_schema": 1,
        "driver_protocol": 1,
        "bundle_name": "eval-demo",
        "files": {"bundle.json": file_hash}
    })
}

fn eval_bound_manifest(model: &str, effort: &str, file_hash: &str) -> Value {
    let mut m = eval_demo_manifest(file_hash);
    let d = brokkr_core::crew::base_recipe_digest(&m, None);
    m["crew"] = json!({
        "base_recipe_digest": d,
        "bindings": {
            "implement": {"origin": "model", "models": [model], "efforts": {model: effort}}
        }
    });
    m
}

fn compare_runs_json(store: &Store, a: &str, b: &str) -> Value {
    let fa = run_facts(store, a).unwrap();
    let fb = run_facts(store, b).unwrap();
    value(document(a, fa, b, fb))
}

#[test]
fn compare_treats_model_overridden_runs_of_one_recipe_as_same_recipe_with_crew_and_divergence() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();

    let unbound_manifest = eval_demo_manifest(&"a".repeat(64));
    let base_digest = brokkr_core::crew::base_recipe_digest(&unbound_manifest, None);

    seed_model_run(
        &mut store,
        "run-opus",
        eval_bound_manifest("opus", "high", &"a".repeat(64)),
        "claude-opus-5-5",
        "opus",
    );
    seed_model_run(
        &mut store,
        "run-sonnet",
        eval_bound_manifest("sonnet", "low", &"a".repeat(64)),
        "claude-sonnet-5-5",
        "sonnet",
    );
    seed_model_run(
        &mut store,
        "run-unbound",
        unbound_manifest,
        "claude-fable-5-2",
        "fable",
    );
    seed_model_run(
        &mut store,
        "run-other",
        eval_bound_manifest("opus", "high", &"b".repeat(64)),
        "claude-opus-5-5",
        "opus",
    );

    let pair = compare_runs_json(&store, "run-opus", "run-sonnet");
    assert_eq!(pair["comparison"]["same_recipe"], true);
    assert_eq!(pair["comparison"]["same_feature"], true);
    assert_ne!(
        pair["runs"]["run-opus"]["manifest"]["sha256"],
        pair["runs"]["run-sonnet"]["manifest"]["sha256"]
    );
    assert_eq!(pair["runs"]["run-opus"]["crew"]["label"], "implement=opus");
    assert_eq!(
        pair["runs"]["run-opus"]["crew"]["base_recipe_digest"],
        base_digest
    );
    assert_eq!(
        pair["runs"]["run-opus"]["crew"]["bindings"]["implement"]["origin"],
        "model"
    );
    assert_eq!(
        pair["runs"]["run-sonnet"]["crew"]["label"],
        "implement=sonnet"
    );
    assert_eq!(
        pair["comparison"]["resolution_divergence"]["implement"]["a"]["model"],
        "claude-opus-5-5"
    );
    assert_eq!(
        pair["comparison"]["resolution_divergence"]["implement"]["b"]["model"],
        "claude-sonnet-5-5"
    );

    let vs_unbound = compare_runs_json(&store, "run-opus", "run-unbound");
    assert_eq!(vs_unbound["comparison"]["same_recipe"], true);
    assert!(vs_unbound["runs"]["run-unbound"].get("crew").is_none());

    let vs_other = compare_runs_json(&store, "run-opus", "run-other");
    assert_eq!(vs_other["comparison"]["same_recipe"], false);
}

#[test]
fn compare_fails_closed_when_pinned_crew_base_recipe_digest_is_stale() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();

    let fresh = eval_bound_manifest("opus", "high", &"a".repeat(64));
    let mut stale_a = eval_bound_manifest("opus", "high", &"a".repeat(64));
    stale_a["files"]["@container/profile"] = json!("1".repeat(64));
    let mut stale_b = eval_bound_manifest("sonnet", "low", &"a".repeat(64));
    stale_b["files"]["@container/profile"] = json!("2".repeat(64));

    seed_model_run(&mut store, "run-fresh", fresh, "claude-opus-5-5", "opus");
    seed_model_run(
        &mut store,
        "run-stale-a",
        stale_a,
        "claude-opus-5-5",
        "opus",
    );
    seed_model_run(
        &mut store,
        "run-stale-b",
        stale_b,
        "claude-sonnet-5-5",
        "sonnet",
    );

    assert_eq!(
        compare_runs_json(&store, "run-fresh", "run-stale-a")["comparison"]["same_recipe"],
        false
    );
    assert_eq!(
        compare_runs_json(&store, "run-stale-a", "run-stale-b")["comparison"]["same_recipe"],
        false
    );
}
