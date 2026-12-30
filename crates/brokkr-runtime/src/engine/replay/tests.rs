use super::*;
use crate::engine::sequence::SequenceAt;
use crate::engine::tests::run_sequence;
use brokkr_core::envelope::EventType;
use brokkr_core::fold::{Cursor, Run, Status};
use brokkr_store::test_support::{every_run_reads_as_its_fold, lags, lane};
use brokkr_store::{Store, StoreError};
use serde_json::json;

#[path = "../../../../../tests/support/repair.rs"]
mod repair;

#[path = "../../../../../tests/support/seat_facts.rs"]
mod seat_facts;

/// What `seat_facts::disagreements` finds of the account `replay`
/// carried, held to the run view of the events it read.
fn carried_disagreements(replay: &Replay) -> Option<(Vec<String>, usize)> {
    let account = replay.account.as_ref()?;
    Some(seat_facts::disagreements(
        account.run_id(),
        &replay.events,
        account.seats(),
        account.seats_kept(),
        account.state().ok(),
    ))
}

/// After every engine scenario, the account its replay carried turn by
/// turn groups its seat rows into the participants the run view shows of
/// the events it read (#753; decision 0089 ruling 4 at the projection's
/// level), as the store's drop binding holds a run's summary row to its
/// fold. A replay that holds no account read nothing to hold. Not while a
/// test is already failing: its own panic is the one to report.
impl Drop for Replay {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        if let Some((found, _)) = carried_disagreements(self) {
            assert_eq!(found, Vec::<String>::new(), "a carried seat row disagrees");
        }
    }
}

/// A run started and entered into `intake`: two events.
fn started(store: &mut Store, run_id: &str) {
    store
        .create_run(run_id, "feat", "self", &json!({}))
        .unwrap();
    let opened = json!({"feature": "feat", "manifest": {}});
    store
        .append_next(run_id, EventType::RunStarted, opened, None, None)
        .unwrap();
    let entered = json!({"phase": "intake"});
    store
        .append_next(run_id, EventType::PhaseEntered, entered, None, None)
        .unwrap();
}

fn requested(store: &mut Store, run_id: &str) {
    let payload = json!({"effect_id": "fx", "seat": "intake"});
    store
        .append_next(run_id, EventType::EffectRequested, payload, None, None)
        .unwrap();
}

#[test]
fn fresh_engine_does_not_pin_the_second_turn() {
    let body = super::super::tests::single_body(vec!["missing-driver".into()]);
    let (_dir, mut engine) = super::super::tests::engine(body);
    assert!(engine.pin_resume_history().is_none());
    assert!(engine.drive_once().unwrap().is_none());
    let mut peer = Store::open(engine.store.path()).unwrap();
    peer.carry(Account::whole(
        &engine.run_id,
        &peer.load(&engine.run_id).unwrap(),
    ));
    let stop = peer
        .append_next(
            &engine.run_id,
            EventType::RunStopped,
            json!({"reason": "stop"}),
            None,
            None,
        )
        .unwrap();
    let end = engine.drive_once().unwrap().unwrap();
    assert_eq!(end.state.run, Run::Stopped);
    assert_eq!(end.state.last_hash, stop.event_hash);
}

/// A later turn reads, verifies and folds only what landed since the
/// last: a prefix spoiled after it was read goes unread, where a whole
/// load refuses it.
#[test]
fn a_turn_reads_only_what_landed_since_the_last() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = EngineStore::sqlite(Store::open(&dir.path().join("forge.db")).unwrap());
    started(&mut store, "r1");
    let mut replay = Replay::default();
    assert_eq!(replay.caught_up(&mut store, "r1").unwrap().seq, 2);

    let raw = rusqlite::Connection::open(store.path()).unwrap();
    raw.execute_batch(
        "DROP TRIGGER events_append_only_update;
         UPDATE events SET envelope = replace(envelope, '\"feat\"', '\"spoiled\"') WHERE seq = 1;",
    )
    .unwrap();
    requested(&mut store, "r1");

    let state = replay.caught_up(&mut store, "r1").unwrap();
    assert_eq!(state.seq, 3);
    assert_eq!(
        state.run,
        Run::Running(Cursor::ExecuteEffect {
            effect_id: "fx".into(),
            seat: "intake".into(),
            failed_attempts: 0,
        })
    );
    assert_eq!(replay.events.len(), 3);
    let whole = store.load("r1").unwrap_err();
    assert!(
        matches!(
            whole,
            StoreError::Chain(brokkr_core::envelope::ChainError::BadHash { seq: 1 })
        ),
        "{whole}"
    );
    lags(&mut store, &["r1"]);
}

/// Plant `events` after `run_id`'s head, behind the store.
fn plant(store: &Store, run_id: &str, events: &[(EventType, serde_json::Value)]) {
    let head = store.load(run_id).unwrap().pop().unwrap();
    let connection = rusqlite::Connection::open(store.path()).unwrap();
    brokkr_store::test_support::plant_chained(&connection, run_id, &head, events).unwrap();
}

/// L7 and M1: the replay carries at the lawful classify (seq 6, applied,
/// closing Withdrawn), then reads the break and the repair as one suffix.
/// The repair names the carried classify late, so the replay answers
/// `Carried::Refold` and its whole journal closes Unclassified. The
/// removal control maps the signal to the carried account, whose closing
/// stays Withdrawn, and this test fails.
#[test]
fn a_suffix_repair_that_names_a_carried_classify_refolds_the_replay_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = EngineStore::sqlite(Store::open(&dir.path().join("forge.db")).unwrap());
    started(&mut store, "r1");
    requested(&mut store, "r1");
    for (event_type, payload) in [
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        ),
        (EventType::RunStopped, json!({"reason": "concluded"})),
    ] {
        store
            .append_next("r1", event_type, payload, None, None)
            .unwrap();
    }
    plant(&store, "r1", &[crate::late::classified()]);

    let mut replay = Replay::default();
    let first = replay.caught_up(&mut store, "r1").unwrap();
    assert_eq!(first.seq, 6);
    assert_eq!(
        brokkr_core::ending::closing(&replay.events, &first).map(|closing| closing.ended.ending),
        Some(brokkr_core::ending::Ending::Withdrawn),
        "the carried classify is applied before the repair"
    );

    // The break and the repair land together after the carried head: the
    // suffix's repair names seq 6, which the replay already applied.
    plant(
        &store,
        "r1",
        &[
            crate::late::settlement(),
            (
                EventType::OperatorCommanded,
                json!({"command_id": "c-repair", "command": "repair",
                       "operator": "operator",
                       "args": repair::repair_args(
                           5, 6, 7,
                           &["operator/commanded", "effect/succeeded"],
                           "kept")}),
            ),
        ],
    );
    let second = replay.caught_up(&mut store, "r1").unwrap();
    assert_eq!(
        second.late_tail.as_ref().map(|tail| tail.last_seq),
        Some(7),
        "the whole refold reads the repair's tail"
    );
    assert_eq!(second.run.status(), Status::Stopped);
    // The account's own closing is what the carry would get wrong: the
    // ending reading has already applied seq 6. A whole refold reaches the
    // terminal-only closing.
    let account = replay
        .account
        .as_ref()
        .expect("the replay carried its account");
    let closing = brokkr_core::summary::Summary::of(
        account,
        brokkr_core::summary::Listing {
            feature: "",
            created_at: "",
        },
    )
    .closing
    .map(|closing| closing.ended.ending);
    assert_eq!(
        closing,
        Some(brokkr_core::ending::Ending::Unclassified),
        "the repair made the carried classify late: the whole closing stands"
    );
    lags(&mut store, &["r1"]);
}

#[test]
fn a_replay_asked_for_another_run_reads_it_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = EngineStore::sqlite(Store::open(&dir.path().join("forge.db")).unwrap());
    started(&mut store, "long");
    requested(&mut store, "long");
    started(&mut store, "short");
    let mut replay = Replay::default();
    assert_eq!(replay.caught_up(&mut store, "long").unwrap().seq, 3);

    let state = replay.caught_up(&mut store, "short").unwrap();
    assert_eq!((state.run_id.as_str(), state.seq), ("short", 2));
    assert_eq!(state.run, Run::Running(Cursor::RequestEffect));
    assert_eq!(replay.events.len(), 2);
}

/// A turn hands the store the account it caught up to, so the turn's
/// appends write the run's summary (decision 0089 ruling 3): an append
/// made with none leaves the row behind its head, one made after a turn
/// leaves it at its head. Its removal control is a replay that keeps its
/// account to itself, whose append leaves the row behind.
#[test]
fn a_turn_hands_the_store_the_account_it_caught_up_to() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    started(&mut Store::open(&path).unwrap(), "r1");
    let mut store = EngineStore::sqlite(Store::open(&path).unwrap());
    requested(&mut store, "r1");
    assert_eq!(lane(&store, "r1").as_deref(), Some("behind"));

    let mut replay = Replay::default();
    assert_eq!(replay.caught_up(&mut store, "r1").unwrap().seq, 3);
    let opened = json!({"effect_id": "fx", "attempt_id": "a1"});
    store
        .append_next("r1", EventType::EffectStarted, opened, None, None)
        .unwrap();
    assert_eq!(lane(&store, "r1").as_deref(), Some("running"));
    assert_eq!(every_run_reads_as_its_fold(&store), Vec::<String>::new());
}

/// A replay hands the store a trimmed account and keeps none of the
/// checkpoint history itself, so each turn's clone copies no earlier
/// checkpoint (decision 0089 ruling 9).
#[test]
fn a_replay_keeps_no_checkpoint_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = EngineStore::sqlite(Store::open(&dir.path().join("forge.db")).unwrap());
    started(&mut store, "r1");
    requested(&mut store, "r1");
    store
        .append_next(
            "r1",
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
            None,
            None,
        )
        .unwrap();
    let checkpoint = || {
        json!({"effect_id": "fx", "attempt_id": "a1",
            "checkpoint": {"step": "seat-turn", "total_cost_usd": 0.5}})
    };
    let mut replay = Replay::default();
    for _ in 0..2 {
        store
            .append_next(
                "r1",
                EventType::EffectCheckpointed,
                checkpoint(),
                None,
                Some("a1".into()),
            )
            .unwrap();
        replay.caught_up(&mut store, "r1").unwrap();
        assert!(
            replay
                .account
                .as_ref()
                .unwrap()
                .checkpoint_rows()
                .is_empty(),
            "the replay keeps no checkpoint it handed the store"
        );
    }
}

/// A driven seat's turns, one repeating the other's message and each
/// priced, reach the account the engine carried turn by turn, which
/// groups its seat rows into the participants its run view shows: what
/// the drop check above holds every engine scenario to.
#[test]
fn a_driven_seat_s_carried_rows_read_as_its_run_view_s_participants() {
    let script = r#"
read -r hello
printf '%s\n' '{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"test","version":"1","supports":[]}'
read -r start
effect_id=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
attempt_id=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '{"proto":"forge-driver/v1","msg_id":"accepted","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}\n' "$effect_id" "$attempt_id"
for turn in 1 2; do
printf '{"proto":"forge-driver/v1","msg_id":"t%s","type":"checkpoint","effect_id":"%s","attempt_id":"%s","data":{"step":"seat-turn","turn":%s,"model":"m","input_tokens":100,"output_tokens":10,"total_cost_usd":0.%s}}\n' "$turn" "$effect_id" "$attempt_id" "$turn" "$turn"
done
printf '{"proto":"forge-driver/v1","msg_id":"result","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{"result":"complete"},"error":null}\n' "$effect_id" "$attempt_id"
read -r done
"#;
    let body = super::super::tests::single_body(vec!["sh".into(), "-c".into(), script.into()]);
    let (_dir, mut engine) = super::super::tests::engine(body);
    engine
        .append(EventType::PhaseEntered, json!({"phase": "work"}), None)
        .unwrap();
    // Turn by turn, to the first whose carried account holds a priced row.
    let facts = loop {
        let turn = engine.drive_once().unwrap();
        assert!(turn.is_none(), "the run concluded before its seat ran");
        let account = engine.replay.account.as_ref().unwrap();
        let facts = brokkr_core::seat::row::facts(account.seats());
        if facts.iter().any(|facts| facts.cost.is_some()) {
            break facts;
        }
    };
    let spent: Vec<_> = facts
        .iter()
        .map(|facts| (facts.cost, facts.usage.clone()))
        .collect();
    assert_eq!(
        spent,
        [(
            Some(0.30000000000000004),
            Some(brokkr_core::seat::TokenUsage {
                input_tokens: Some(100),
                output_tokens: Some(10),
                total_tokens: Some(110),
                ..Default::default()
            })
        )]
    );
    // Its one participant, its one phase and its one visit.
    assert_eq!(carried_disagreements(&engine.replay), Some((Vec::new(), 3)));
}

/// The engine runs a sequence's steps inside one turn, so the drop check
/// above reads none of them: a three-step sequence's journal read whole
/// lists the steps it finished, the members its steps tag and the models
/// its steps reported as its run view's rail and path show them (#753,
/// decision 0089 slice 2b).
#[test]
fn an_engine_sequence_s_rows_list_its_steps_tags_and_models_as_its_view() {
    use super::super::tests::{draft_then_finish, driver_command, engine, member, state};
    use super::super::{AttemptOutcome, SeatBody, Selection, SequenceStep};
    let done = |result: &str| {
        let result = json!({"result": result, "model": format!("m-{result}")});
        driver_command("seq", "a1", AttemptOutcome::Succeeded { result })
    };
    let members = vec![member("final", done("pass")), member("peer", done("pass"))];
    let mut steps = draft_then_finish("role.md", done("drafted"), &["drafted"], members);
    let redraft = SequenceStep {
        name: "redraft".into(),
        ..steps[0].clone()
    };
    steps.insert(1, redraft);
    let body = SeatBody::Sequence {
        steps: steps.clone(),
    };
    let (_dir, mut engine) = engine(body);
    let seat = engine.bundle.seats.get_mut("work").unwrap();
    seat.results = vec!["pass".into(), "fail".into()];
    for (event_type, payload) in [
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "seq", "seat": "work", "phase": "work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "seq", "attempt_id": "a1"}),
        ),
    ] {
        engine.append(event_type, payload, None).unwrap();
    }
    let asking = state(Some("work"), Cursor::RequestEffect);
    let input = engine.seat_input(&asking, "work", "seq").unwrap();
    let deadline = std::time::Duration::from_secs(10);
    let selection = Selection::new();
    run_sequence(
        &mut engine,
        &SequenceAt::new("seq", "a1", "work"),
        &steps,
        &input,
        deadline.as_secs(),
        &selection,
    )
    .unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let account = brokkr_core::summary::Account::whole(&engine.run_id, &events);
    let rows = account.seats();
    let view = brokkr_view::run_view(&events, None);
    let work = view.phases.iter().find(|phase| phase.name == "work");
    let columns = &work.unwrap().columns;
    // The rail draws each finished step as a node of its own, and the final
    // step, whose result is the effect's and so finishes no step, as its
    // members under its label.
    let labels: Vec<Option<&str>> = columns.iter().map(|at| at.label.as_deref()).collect();
    assert_eq!(labels, [None, None, Some("finish")]);
    // Each node is keyed by its effect and its tag. The members run on
    // threads of their own, so the journal takes their records in either
    // order, and the rows list their tags as the view orders them.
    let tags = |finished: bool| -> Vec<String> {
        let drawn = columns.iter().filter(|at| !finished || at.label.is_none());
        let tag = |node: &brokkr_view::Node| node.key.strip_prefix("seq:").unwrap().to_string();
        drawn.flat_map(|at| &at.nodes).map(tag).collect()
    };
    assert_eq!(
        brokkr_core::seat::row::inner(rows, "seq"),
        (tags(true), tags(false))
    );
    let models = brokkr_core::seat::row::models(rows, 0, u64::MAX);
    let models: Vec<String> = models.into_iter().collect();
    assert_eq!(view.dashboard.path.len(), 1);
    assert_eq!(Some(models.join(", ")), view.dashboard.path[0].model);
    let found = seat_facts::disagreements(
        &engine.run_id,
        &events,
        rows,
        account.seats_kept(),
        account.state().ok(),
    );
    // Its seat, its two steps', its final panel step's, which its success
    // names (fix round 0109a1r4, K6), and that panel's two members, its
    // one phase and its one visit.
    assert_eq!(found, (Vec::new(), 8));
}

/// An engine driven to its conclusion leaves its run's summary at the
/// head it concluded on, so every engine scenario's drop check compares
/// the row with the fold rather than passing a row behind.
#[test]
fn a_driven_run_leaves_its_summary_at_its_head() {
    let body = super::super::tests::single_body(vec!["driver".into()]);
    let (_dir, mut engine) = super::super::tests::engine(body);
    for (event_type, payload) in [
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (EventType::RunCompleted, json!({})),
    ] {
        engine.append(event_type, payload, None).unwrap();
    }
    let end = engine.drive().unwrap();
    assert_eq!(end.state.seq, 3);
    assert_eq!(
        lane(&engine.store, &engine.run_id).as_deref(),
        Some("finished")
    );
}
