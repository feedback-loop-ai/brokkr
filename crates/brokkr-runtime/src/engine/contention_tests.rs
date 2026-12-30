//! An engine must never exit on Busy.
//!
//! The bug these fence: two `brokkr run` processes on one shared realm
//! journal, one mid-review and one freshly started, and the second one
//! gone 2.5 minutes in with `sqlite: database is locked` after
//! `run/started` and eighteen more events had already landed cleanly. It
//! reached the CLI's bare `?` as an anonymous `StoreError::Sqlite`,
//! `main` printed `error: {e:#}` and returned 1, and the run was
//! indistinguishable from a defect.
//!
//! Contention is not a defect and it is not a refusal. It is an accident
//! of timing on a lock, it writes nothing, and the store now says so in
//! a type. What is proved here is the other half: that the ENGINE turns
//! that type into an ending. Where `brokkr_core::fold` admits a
//! `run/parked`, the run parks with the lock it lost named in its own
//! journal; where the fold does not, the engine hands the typed
//! contention back rather than forging an event the fold would refuse.
//! Both endings leave a journal that folds.

use super::tests::{bundle, run_panel, single_body};
use super::*;
use brokkr_core::fold::Status;
use brokkr_store::StoreError;

/// A driver that streams no checkpoint, then the outcome's terminal
/// message. A checkpoint a panel member streamed after a peer's refusal
/// latched would be counted against it and settle it indeterminate
/// (#464), so a member whose outcome must not turn on the members' order
/// streams none.
pub(super) fn quiet_command(
    effect_id: &str,
    attempt_id: &str,
    outcome: AttemptOutcome,
) -> Vec<String> {
    super::tests::checkpointing_command(effect_id, attempt_id, &[], outcome)
}

/// A store and an engine sharing one journal file, the engine started
/// and its `run/started` landed — the state the production engine was in
/// when it met the lock.
fn started_with(dir: &Path, compiled: Bundle) -> Engine {
    std::fs::create_dir_all(dir.join("work")).unwrap();
    let store = Store::open(&dir.join("realm.db")).unwrap();
    Engine::start(
        store,
        compiled,
        "Feature: contention",
        Some(dir.join("work")),
    )
    .unwrap()
}

fn started(dir: &Path) -> Engine {
    started_with(dir, bundle(dir, single_body(vec!["missing-driver".into()])))
}

/// The contention the store hands up, built without having to lose a
/// lock race to get one: the mapping under test is the engine's, and it
/// reads the type, never a clock.
fn contended(operation: &'static str) -> EngineError {
    EngineError::Store(contention(operation))
}

fn contention(operation: &'static str) -> StoreError {
    StoreError::Contended {
        operation,
        waited_ms: 30_000,
    }
}

/// A peer connection holding this journal's write lock until it is told
/// to let go.
pub(super) fn write_lock_on(db: &Path) -> rusqlite::Connection {
    let holder = rusqlite::Connection::open(db).unwrap();
    holder
        .busy_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    brokkr_store::test_support::plant_run(&holder, "peer", "{}").unwrap();
    holder
}

/// The reproduction, end to end and deterministic: a real engine driving
/// a real run against a peer that holds the write lock and does not let
/// go. Before the fix this came back as `StoreError::Sqlite` carrying
/// `database is locked` — the shape that reached `main()` as an
/// anonymous exit 1. It is typed contention now, the engine's own
/// journal is untouched, and what it wrote before the lock still folds.
#[test]
fn an_engine_driving_into_a_held_lock_ends_typed_and_never_on_a_bare_sqlite_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = started(dir.path());
    let run_id = engine.run_id.clone();
    let db = dir.path().join("realm.db");
    engine
        .store
        .set_patience(std::time::Duration::from_millis(150))
        .unwrap();

    let holder = write_lock_on(&db);
    let ended = engine
        .drive()
        .expect_err("a held lock cannot be driven past");
    let EngineError::Store(store_error) = &ended else {
        panic!("contention arrived as something other than a store error: {ended:?}");
    };
    assert!(
        store_error.is_contention(),
        "the engine met the lock as an anonymous sqlite failure: {store_error:?}"
    );
    holder.execute_batch("ROLLBACK").unwrap();

    // Nothing of the failed turn landed, and the run folds.
    let events = engine.store.load(&run_id).unwrap();
    assert_eq!(events.len(), 1, "a contended turn wrote something anyway");
    let state = fold(&events).unwrap();
    assert_eq!(state.run.status(), Status::Running);
}

/// Where the fold admits a park, contention is SAID. The journal carries
/// the reason in the run's own words, the drive ends as an ending rather
/// than an error, and the folded state is a park an operator can act on.
#[test]
fn contention_where_a_park_is_lawful_parks_with_the_lock_it_lost_named() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = started(dir.path());
    let run_id = engine.run_id.clone();
    // Walk the journal to `ExecuteEffect`, one of the two cursors
    // `fold` admits a `run/parked` at.
    engine
        .store
        .append_next(
            &run_id,
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    engine
        .store
        .append_next(
            &run_id,
            EventType::EffectRequested,
            json!({"effect_id": "effect-1", "seat": "work"}),
            None,
            None,
        )
        .unwrap();

    let end = engine
        .lawful_end_under_contention(contended("append"))
        .expect("a lawful park is an ending, not an error")
        .expect("a park ends the drive");
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    let reason = end.state.run.park_reason().unwrap().as_str();
    assert!(
        reason.contains("journal contention") && reason.contains("nothing was written"),
        "the park does not name the contention: {reason}"
    );

    let events = engine.store.load(&run_id).unwrap();
    assert_eq!(events.last().unwrap().event_type, EventType::RunParked);
    fold(&events).expect("a journal that parked on contention still folds");
}

/// The same park met through `drive()`: at a `Park` cursor the engine's
/// own `run/parked` meets a peer's lock and hands the contention up, and
/// the lock lets go within the lawful end's patience. The drive ends in
/// the lawful end's park, naming the lock, and the cursor's own reason is
/// never written.
// On macos-latest the peer's lock did not refuse this test's first park
// append in two CI runs, although the file's other lock tests pass there;
// #473 investigates. The arm it covers is counted by the Linux-only
// exact-coverage gate.
#[cfg(target_os = "linux")]
#[test]
fn a_drive_that_meets_the_lock_at_a_park_ends_in_the_lawful_ends_park() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let run_id = engine.run_id.clone();
    let settled = json!({"effect_id": "effect-1", "attempt_id": "attempt-1", "reason": "gone"});
    engine
        .store
        .append_next(&run_id, EventType::EffectIndeterminate, settled, None, None)
        .unwrap();
    let before = engine.store.load(&run_id).unwrap().len();
    // The clock starts before `drive` reaches its append, so the release
    // must come after the engine's setup plus the park's one patience and
    // before the lawful end's park spends one more: at one and a half
    // patiences, any setup under half a patience (1 s here) is covered.
    // A 200 ms patience left a slow macOS runner 100 ms, and it missed.
    let patience = std::time::Duration::from_secs(2);
    engine.store.set_patience(patience).unwrap();

    let holder = write_lock_on(&dir.path().join("realm.db"));
    let end = drive_beside(&mut engine, move || {
        std::thread::sleep(patience * 3 / 2);
        drop(holder);
    })
    .expect("a park the lock lets go of in time is an ending");

    let reason = end.state.run.park_reason().unwrap().as_str();
    let waited = reason
        .strip_prefix(
            "journal contention: contended: a peer still held the journal's write lock after ",
        )
        .and_then(|rest| rest.strip_suffix("ms of append; nothing was written"))
        .and_then(|ms| ms.parse::<u128>().ok());
    assert!(waited >= Some(patience.as_millis()), "{reason}");
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    let events = engine.store.load(&run_id).unwrap();
    assert_eq!(events.len(), before + 1);
    let last = events.last().unwrap();
    assert_eq!(
        (last.event_type, &last.payload),
        (
            EventType::RunParked,
            &json!({"reason": reason, "evidence": {},
                    "cause": {"kind": "infrastructure", "retryable": false, "detail": reason}})
        )
    );
}

/// Where the fold does NOT admit a park, the engine says so by handing
/// the typed contention back — it does not forge a `run/parked` the fold
/// would refuse. An engine that ends on contention must leave a journal
/// that still folds, and at this cursor the only way to keep that
/// promise is to write nothing.
#[test]
fn contention_where_a_park_is_unlawful_returns_the_type_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = started(dir.path());
    let run_id = engine.run_id.clone();
    engine
        .store
        .append_next(
            &run_id,
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    let before = engine.store.load(&run_id).unwrap().len();

    let handed_back = engine
        .lawful_end_under_contention(contended("append"))
        .expect_err("a park the fold refuses is not an ending");
    assert!(
        matches!(&handed_back, EngineError::Store(e) if e.is_contention()),
        "the type was lost on the way back: {handed_back:?}"
    );
    assert_eq!(engine.store.load(&run_id).unwrap().len(), before);
    fold(&engine.store.load(&run_id).unwrap()).expect("an untouched journal folds");
}

/// Everything that is not contention leaves exactly as it arrived —
/// including the fenced-append refusal that lives next door. A
/// `HeadMoved` is a verdict about content: a peer legitimately moved the
/// head. Turning one into a park would be retrying a refusal into place
/// by another route, and it is not done here either.
#[test]
fn a_refusal_and_a_defect_both_pass_through_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = started(dir.path());
    let run_id = engine.run_id.clone();
    // At `ExecuteEffect`, where a park WOULD be lawful — so what stops
    // these is their type and nothing else.
    engine
        .store
        .append_next(
            &run_id,
            EventType::PhaseEntered,
            json!({"phase": "work"}),
            None,
            None,
        )
        .unwrap();
    engine
        .store
        .append_next(
            &run_id,
            EventType::EffectRequested,
            json!({"effect_id": "effect-1", "seat": "work"}),
            None,
            None,
        )
        .unwrap();
    let before = engine.store.load(&run_id).unwrap().len();

    let moved = engine
        .lawful_end_under_contention(EngineError::Store(StoreError::HeadMoved {
            expected_seq: 2,
            found_seq: 3,
        }))
        .expect_err("a moved head is not an ending to park on");
    assert!(
        matches!(&moved, EngineError::Store(StoreError::HeadMoved { .. })),
        "a fenced refusal was converted into something else: {moved:?}"
    );

    let defect = engine
        .lawful_end_under_contention(EngineError::Invariant("a test", "a real defect".into()))
        .expect_err("a defect is not an ending to park on");
    assert!(
        matches!(&defect, EngineError::Invariant("a test", detail) if detail == "a real defect")
    );

    assert_eq!(
        engine.store.load(&run_id).unwrap().len(),
        before,
        "a pass-through wrote to the journal"
    );
}

// ---------------------------------------------------------------------
// While an effect is in flight (#394). A seat's checkpoints are telemetry
// until its terminal event, so a peer's lock delays them and never ends
// the attempt; only its settlement keeps patience-then-park, with three
// patiences, and the park it ends in leaves the attempt settled.
// ---------------------------------------------------------------------

/// A started engine walked to `EffectInFlight`: its attempt is open and
/// its checkpoints would stream in now.
pub(super) fn in_flight(dir: &Path) -> Engine {
    in_flight_engine(started(dir))
}

fn in_flight_engine(mut engine: Engine) -> Engine {
    let run_id = engine.run_id.clone();
    for (event_type, payload) in [
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "effect-1", "seat": "work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "effect-1", "attempt_id": "attempt-1"}),
        ),
    ] {
        engine
            .store
            .append_next(&run_id, event_type, payload, None, None)
            .unwrap();
    }
    engine
        .store
        .set_patience(std::time::Duration::from_millis(25))
        .unwrap();
    engine
}

/// The attempt's sink, calling `between` before every append it tries.
fn sink<B: FnMut(&mut EngineStore)>(engine: &mut Engine, between: B) -> Checkpoints<'_, B> {
    let attempt = checkpoints::Attempt {
        run_id: &engine.run_id,
        effect_id: "effect-1",
        attempt_id: "attempt-1",
    };
    Checkpoints::holding(
        &mut engine.store,
        &mut engine.fence.current_cause,
        attempt,
        between,
    )
}

/// The `step` of every checkpoint journaled, in journal order.
fn landed(engine: &Engine) -> Vec<String> {
    engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .iter()
        .filter(|event| event.event_type == EventType::EffectCheckpointed)
        .map(|event| {
            event.payload["checkpoint"]["step"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn step(name: &str) -> Value {
    json!({"step": name})
}

fn succeeded() -> AttemptOutcome {
    AttemptOutcome::Succeeded {
        result: json!({"result": "complete"}),
    }
}

/// The fenced-race seam: `between` runs at the instant before each
/// append, and a peer takes the lock there again just after letting it
/// go. What is held drains in one transaction, not one per row (#464), so
/// the retaken lock keeps all of it. Nothing is lost, nothing reorders,
/// and the terminal event's cause is the last checkpoint that landed.
#[test]
fn checkpoints_held_behind_a_peers_lock_land_in_order_once_it_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("realm.db");
    let mut engine = in_flight(dir.path());
    let peer = std::rc::Rc::new(std::cell::RefCell::new(Some(write_lock_on(&db))));
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let retake = {
        let (peer, calls, db) = (peer.clone(), calls.clone(), db.clone());
        move |_: &mut EngineStore| {
            calls.set(calls.get() + 1);
            // The fourth append: `d` rides behind the three held.
            if calls.get() == 4 {
                *peer.borrow_mut() = Some(write_lock_on(&db));
            }
        }
    };
    let let_go = || drop(peer.borrow_mut().take().unwrap());
    let mut checkpoints = sink(&mut engine, retake);

    for name in ["a", "b", "c"] {
        checkpoints.offer("", step(name), Ok(None));
    }
    let_go();
    checkpoints.offer("", step("d"), Ok(None));
    let_go();
    let settled = checkpoints.settle().expect("the lock was released");

    assert_eq!(
        calls.get(),
        5,
        "three held, then four held, then all four at once"
    );
    assert_eq!(landed(&engine), ["a", "b", "c", "d"]);
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        engine.fence.current_cause.as_deref(),
        Some(events.last().unwrap().event_id.as_str())
    );
    assert!(matches!(
        settled.outcome("", succeeded()),
        AttemptOutcome::Succeeded { result } if result == json!({"result": "complete"})
    ));
}

/// `a` and `b` offered behind a peer's lock, then the seat stops. The
/// peer lets go just before the `release`th append the sink tries (never,
/// at 0). Returns the engine, the appends tried, and what settled.
fn two_held_then_settled(
    release: usize,
) -> (tempfile::TempDir, Engine, usize, checkpoints::Settled) {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let calls = std::cell::Cell::new(0);
    let mut holder = Some(write_lock_on(&dir.path().join("realm.db")));
    let between = |_: &mut EngineStore| {
        calls.set(calls.get() + 1);
        if calls.get() == release {
            holder.take();
        }
    };
    let mut checkpoints = sink(&mut engine, between);
    checkpoints.offer("", step("a"), Ok(None));
    checkpoints.offer("", step("b"), Ok(None));
    let settled = checkpoints.settle().expect("contention is not a failure");
    (dir, engine, calls.get(), settled)
}

/// Once the seat stops, held checkpoints get the settlement's patiences:
/// a lock that lets go within them lands every held row, in order, in one
/// transaction, and the attempt keeps its driver's outcome.
#[test]
fn held_checkpoints_land_when_the_lock_lets_go_within_the_settlement() {
    let (_dir, engine, calls, settled) = two_held_then_settled(4);
    assert_eq!(
        calls, 4,
        "a, then a and b, then a patience, then a and b at once"
    );
    assert_eq!(landed(&engine), ["a", "b"]);
    assert!(matches!(
        settled.outcome("", succeeded()),
        AttemptOutcome::Succeeded { .. }
    ));
}

/// A lock that outlasts every patience of the settlement strands what is
/// held: nothing was written, and the attempt is indeterminate with the
/// count named, never read as its driver's success.
#[test]
fn held_checkpoints_the_lock_outlasts_through_the_settlement_are_counted_not_claimed() {
    let (_dir, engine, calls, settled) = two_held_then_settled(0);
    assert_eq!(calls, 5, "a, then a and b, then three patiences");
    assert!(landed(&engine).is_empty());
    let AttemptOutcome::Indeterminate { reason } = settled.outcome("", succeeded()) else {
        panic!("an attempt with stranded checkpoints was reported as its driver's");
    };
    assert_eq!(
        reason,
        "2 checkpoint(s) were not journaled: a peer still held the journal's write lock \
         3 patiences after the seat stopped"
    );
}

/// An engine in flight whose store waits a patience long enough that an
/// append that waited on a peer's lock shows, and that patience.
fn patient_in_flight(dir: &Path) -> (Engine, std::time::Duration) {
    let mut engine = in_flight(dir);
    let patience = std::time::Duration::from_millis(400);
    engine.store.set_patience(patience).unwrap();
    (engine, patience)
}

/// While the seat works, no append waits on a peer's lock, not even the
/// one that finds the hold empty, so a burst behind the lock costs the
/// reader nothing: the seat is not stalled on its pipe.
#[test]
fn a_burst_behind_a_held_lock_never_waits_on_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, patience) = patient_in_flight(dir.path());
    let holder = write_lock_on(&dir.path().join("realm.db"));
    let mut checkpoints = sink(&mut engine, |_| {});
    let burst = std::time::Instant::now();
    for name in ["a", "b", "c", "d", "e"] {
        checkpoints.offer("", step(name), Ok(None));
    }
    assert!(burst.elapsed() < patience, "{:?}", burst.elapsed());
    drop(holder);
    checkpoints.settle().expect("the lock was released");
    assert_eq!(landed(&engine), ["a", "b", "c", "d", "e"]);
}

/// The transport's checkpoint limit bounds the hold, which keeps no limit
/// of its own (decision 0029's #433 addendum). A flood past the 16 MiB the
/// hold once kept, offered behind a peer's lock, stays held whole, and
/// lands complete and in order once the lock lets go: the attempt keeps its
/// driver's outcome.
#[test]
fn a_flood_past_the_old_hold_lands_complete_and_in_order_once_the_lock_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let field = "x".repeat(80);
    let (mut flood, mut bytes) = (Vec::new(), 0);
    while bytes <= 16 * 1024 * 1024 {
        // As wide a row as the seat-record fence admits.
        let row = json!({
            "step": format!("{:0>80}", flood.len()),
            "target": field, "session_id": field, "harness": field, "tool": field, "turn": 1,
        });
        bytes += row.to_string().len();
        flood.push(row);
    }
    let names: Vec<&str> = flood
        .iter()
        .map(|row| row["step"].as_str().unwrap())
        .collect();
    let holder = write_lock_on(&dir.path().join("realm.db"));
    let mut checkpoints = sink(&mut engine, |_| {});
    for row in &flood {
        checkpoints.offer("", row.clone(), Ok(None));
    }
    drop(holder);
    let settled = checkpoints.settle().expect("the lock was released");

    assert_eq!(landed(&engine), names);
    assert_eq!(settled.outcome("", succeeded()), succeeded());
}

/// A quiet seat's held checkpoint does not wait for the seat's next one
/// or its stop: the sink tries the hold again whenever the seat is quiet
/// for the interval given, here none (#464). The retry still never waits
/// on the lock: the store's patience here outlasts the peer, who lets go
/// only when the sink's third append tells it to, so a retry that waited
/// would land only once the peer's bound ran out, and on the second append.
#[test]
fn a_quiet_seats_held_checkpoint_lands_on_the_retry_timer_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    engine
        .store
        .set_patience(std::time::Duration::from_secs(3600))
        .unwrap();
    // Only ends a test whose sink waited on the lock: never a measure.
    let bound = std::time::Duration::from_secs(30);
    let holder = write_lock_on(&dir.path().join("realm.db"));
    let (release, told) = std::sync::mpsc::channel::<()>();
    let (let_go, released) = std::sync::mpsc::channel::<()>();
    let peer = std::thread::spawn(move || {
        let outlasted = told.recv_timeout(bound).is_err();
        drop(holder);
        let_go.send(()).unwrap();
        outlasted
    });
    let (sender, arrivals) = std::sync::mpsc::channel();
    let (retried, quiet) = std::sync::mpsc::channel::<()>();
    // The seat sends one checkpoint, then is quiet until the sink has
    // retried it.
    let seat = std::thread::spawn(move || {
        sender.send(step("a")).unwrap();
        let _ = quiet.recv_timeout(bound);
    });
    let calls = std::cell::Cell::new(0);
    let between = |_: &mut EngineStore| {
        calls.set(calls.get() + 1);
        // The offer, then one retry the lock refuses, then the one it lets in.
        if calls.get() == 3 {
            let _ = release.send(());
            released.recv().unwrap();
            let _ = retried.send(());
        }
    };
    let mut checkpoints = sink(&mut engine, between).retrying(std::time::Duration::ZERO);
    checkpoints.take(&arrivals, |sink, checkpoint| {
        sink.offer("", checkpoint, Ok(None));
    });
    drop(checkpoints);
    seat.join().unwrap();

    assert_eq!(
        calls.get(),
        3,
        "a offered, then retried twice while the seat was quiet"
    );
    assert!(!peer.join().unwrap(), "a retry waited out the peer's lock");
    assert_eq!(landed(&engine), ["a"]);
}

/// A driver that outruns its sink waits on the handoff: it hands over
/// [`checkpoints::ARRIVALS`] checkpoints beyond the one the sink is still
/// taking, and no more, so what the sink has not taken backs the driver
/// up instead of growing beside the bounded hold (#464). Every checkpoint
/// still lands, in order.
#[test]
fn a_driver_that_outruns_its_sink_waits_on_the_handoff() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let names: Vec<String> = (0..checkpoints::ARRIVALS + 2)
        .map(|at| at.to_string())
        .collect();
    let (handed, progress) = std::sync::mpsc::channel::<()>();
    let mut ahead = None;
    let driven = names.clone();
    let report = sink(&mut engine, |_| {})
        .drive(
            move |forward| {
                for name in &driven {
                    forward(&step(name));
                    handed.send(()).unwrap();
                }
                super::tests::report(succeeded(), "")
            },
            |sink, checkpoint| {
                if ahead.is_none() {
                    // The first checkpoint, then a full handoff behind it.
                    for _ in 0..=checkpoints::ARRIVALS {
                        progress.recv().unwrap();
                    }
                    // A driver the handoff did not bound would be further on.
                    let further = progress.recv_timeout(std::time::Duration::from_millis(200));
                    ahead = Some(further);
                }
                sink.offer("", checkpoint, Ok(None));
            },
        )
        .expect("nothing contends");

    assert_eq!(ahead, Some(Err(std::sync::mpsc::RecvTimeoutError::Timeout)));
    assert_eq!(landed(&engine), names);
    assert_eq!((report.outcome, report.refused), (succeeded(), None));
}

/// A checkpoint a member offers: the member, the record, and the engine's
/// reading of the call observed on it.
type Offer = (
    &'static str,
    Value,
    Result<Option<super::capability_calls::Stamp>, super::capability_calls::Refusal>,
);

/// `(member, record)` offered with no call observed on it.
fn uncalled((member, record): (&'static str, Value)) -> Offer {
    (member, record, Ok(None))
}

/// A sink offered `held` behind a peer's lock, then `after` once the lock
/// let go, and what `end` made of it.
fn ended_around_a_lock<R>(
    held: impl IntoIterator<Item = Offer>,
    after: impl IntoIterator<Item = Offer>,
    end: impl FnOnce(Checkpoints<'_, fn(&mut EngineStore)>) -> R,
) -> (tempfile::TempDir, Engine, R) {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let holder = write_lock_on(&dir.path().join("realm.db"));
    let quiet: fn(&mut EngineStore) = |_| {};
    let mut checkpoints = sink(&mut engine, quiet);
    for (member, record, call) in held {
        checkpoints.offer(member, record, call);
    }
    drop(holder);
    for (member, record, call) in after {
        checkpoints.offer(member, record, call);
    }
    let ended = end(checkpoints);
    (dir, engine, ended)
}

/// The settlement of a sink offered `held` behind a peer's lock, then
/// `after` once the lock let go.
fn offered_around_a_lock(
    held: impl IntoIterator<Item = Offer>,
    after: impl IntoIterator<Item = Offer>,
) -> (tempfile::TempDir, Engine, checkpoints::Settled) {
    ended_around_a_lock(held, after, |checkpoints| {
        checkpoints.settle().expect("a refusal is an outcome")
    })
}

/// A checkpoint the fence refuses for one member keeps every checkpoint
/// held behind it out of the journal. Those of other members are counted,
/// and those members settle indeterminate, never as their drivers'
/// success; the refused member fails on the refusal itself (#464). One
/// offered once the refusal has latched is not journaled either, and is
/// counted the same way, so a member's outcome does not turn on whether
/// its checkpoint met the lock before the refusal or came just after it.
#[test]
fn a_refusal_counts_what_was_held_behind_it_against_the_other_members() {
    let refused_row = json!({"step": "seat-turn", "turn": "one"});
    let held = [
        ("one", step("a")),
        ("two", refused_row),
        ("three", step("c")),
    ];
    // `d` rides behind the hold the fence refuses; `e` comes after.
    let after = [("one", step("d")), ("four", step("e"))];
    let (_dir, engine, settled) = offered_around_a_lock(held.map(uncalled), after.map(uncalled));

    assert_eq!(landed(&engine), ["a"]);
    let came_after = AttemptOutcome::Indeterminate {
        reason: "1 checkpoint(s) were not journaled: they came after the refused \
                 checkpoint of 'two'"
            .into(),
    };
    let refused = AttemptOutcome::Failed {
        error: "seat record at journal seq 6 violates contracts/seat-record.v10.schema.json at /"
            .into(),
    };
    let members = ["one", "two", "three", "four"];
    assert_eq!(
        members.map(|member| settled.outcome(member, succeeded())),
        [came_after.clone(), refused, came_after.clone(), came_after]
    );
}

/// A refused call latches with what was held before it still to land.
/// Another member streaming on past the latch tries that hold again with
/// each checkpoint it offers, so the rows land while the seats work, not
/// only at settlement (#464).
#[test]
fn a_member_streaming_past_a_refused_call_lands_what_was_held_before_it() {
    let unattributable = Err(super::capability_calls::Refusal::Unattributable);
    let held = [
        uncalled(("one", step("a"))),
        ("two", step("b"), unattributable),
    ];
    // The seat is still working: nothing settles the hold.
    let (_dir, engine, ()) =
        ended_around_a_lock(held, [uncalled(("three", step("c")))], |sink| drop(sink));

    assert_eq!(landed(&engine), ["a"]);
}

/// A refusal already latched keeps its site: a held checkpoint of another
/// member that the fence then refuses is counted against that member as
/// kept out, and the first refusal still fails its own site.
#[test]
fn a_fence_refusal_behind_a_refused_call_is_counted_not_latched_over() {
    let refused_row = json!({"step": "seat-turn", "turn": "one"});
    let unattributable = Err(super::capability_calls::Refusal::Unattributable);
    let held = [
        uncalled(("two", refused_row)),
        ("one", step("a"), unattributable),
    ];
    let (_dir, engine, settled) = offered_around_a_lock(held, []);

    assert!(landed(&engine).is_empty());
    assert_eq!(
        ["one", "two"].map(|member| settled.outcome(member, succeeded())),
        [
            AttemptOutcome::Failed {
                error: "capability telemetry cannot be attributed".into()
            },
            AttemptOutcome::Indeterminate {
                reason: "1 checkpoint(s) were not journaled: they came after the \
                         refused checkpoint of 'one'"
                    .into()
            },
        ]
    );
}

/// The driver's line that checkpoints `{"step": name}`.
fn checkpoint_line(name: &str) -> String {
    data_line(name, &format!("{{\"step\":\"{name}\"}}"))
}

/// The driver's line that checkpoints `data`, a JSON object with neither
/// `'` nor `%` in it, as the message `msg_id`.
fn data_line(msg_id: &str, data: &str) -> String {
    let line = format!(
        "{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"{msg_id}\",\"type\":\"checkpoint\",\
         \"effect_id\":\"%s\",\"attempt_id\":\"%s\",\"data\":{data}}}"
    );
    format!("printf '{line}\\n' \"$effect_id\" \"$attempt_id\"")
}

/// The driver's line that raises the signal `name`, a file in `dir`.
fn signal_line(dir: &Path, name: &str) -> String {
    format!(": > '{}'", dir.join(name).display())
}

/// The driver's line that waits for the signal `name`, a file in `dir`.
fn wait_line(dir: &Path, name: &str) -> String {
    let signal = dir.join(name);
    format!("while [ ! -e '{}' ]; do sleep 0.01; done", signal.display())
}

/// The test's side of a signal: wait until `name` exists in `dir`.
fn arrive(dir: &Path, name: &str) {
    while !dir.join(name).exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The peer's side: once the driver raises `signal`, take `dir`'s journal
/// lock and raise `locked`.
fn lock_at(dir: &Path, signal: &str) -> rusqlite::Connection {
    arrive(dir, signal);
    let holder = write_lock_on(&dir.join("realm.db"));
    std::fs::write(dir.join("locked"), "").unwrap();
    holder
}

/// Drive `engine` while `peer` runs beside it on another thread.
fn drive_beside(engine: &mut Engine, peer: impl FnOnce() + Send) -> Result<DriveEnd, EngineError> {
    std::thread::scope(|scope| {
        scope.spawn(peer);
        engine.drive()
    })
}

/// A driver that accepts its effect, runs `middle`, succeeds, and runs
/// `after` once the engine is done with it.
fn signalling_driver(middle: &[String], after: &[String]) -> SeatBody {
    single_body(signalling_command(middle, after))
}

/// [`signalling_driver`]'s command.
fn signalling_command(middle: &[String], after: &[String]) -> Vec<String> {
    let head = r#"read -r hello
printf '%s\n' '{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"test","version":"1","supports":[]}'
read -r start
effect_id=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
attempt_id=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '{"proto":"forge-driver/v1","msg_id":"accepted","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}\n' "$effect_id" "$attempt_id""#;
    let tail = r#"printf '{"proto":"forge-driver/v1","msg_id":"result","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{"result":"complete"},"error":null}\n' "$effect_id" "$attempt_id"
read -r done"#;
    let script = std::iter::once(head.to_string())
        .chain(middle.iter().cloned())
        .chain([tail.to_string()])
        .chain(after.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n");
    vec!["sh".into(), "-c".into(), script]
}

/// A seat's deadline where the deadline is not what is under test.
const UNHURRIED_SECONDS: u64 = 60;

/// The bundle that seats `body`; the seat's deadline is not what is under
/// test.
fn seating(dir: &Path, body: SeatBody) -> Bundle {
    seating_within(dir, body, UNHURRIED_SECONDS)
}

/// The bundle that seats `body` with a deadline of `timeout_seconds`.
fn seating_within(dir: &Path, body: SeatBody, timeout_seconds: u64) -> Bundle {
    let mut compiled = bundle(dir, body);
    if let Some(seat) = compiled.seats.get_mut("work") {
        seat.limits.timeout_seconds = timeout_seconds;
    }
    compiled
}

/// A real engine on `dir`'s journal, about to drive `body` with the
/// store's `patience`.
fn driving(dir: &Path, body: SeatBody, patience: std::time::Duration) -> Engine {
    driving_within(dir, body, patience, UNHURRIED_SECONDS)
}

/// [`driving`], with the seat's deadline `timeout_seconds`.
fn driving_within(
    dir: &Path,
    body: SeatBody,
    patience: std::time::Duration,
    timeout_seconds: u64,
) -> Engine {
    std::fs::create_dir_all(dir.join("work")).unwrap();
    let compiled = seating_within(dir, body, timeout_seconds);
    let store = Store::open(&dir.join("realm.db")).unwrap();
    let work = Some(dir.join("work"));
    let mut engine = Engine::start(store, compiled, "Feature: contention", work).unwrap();
    engine.store.set_patience(patience).unwrap();
    engine
}

/// The event types the run's one effect journaled, in order.
fn work_events(engine: &Engine) -> Vec<EventType> {
    let events = engine.store.load(&engine.run_id).unwrap();
    fold(&events).expect("the journal folds");
    events
        .iter()
        .filter(|event| event.payload["effect_id"] == events[2].payload["effect_id"])
        .map(|event| event.event_type)
        .collect()
}

/// The acceptance, end to end: a real engine drives a real seat, and a
/// peer takes the journal's write lock while the seat is working and
/// holds it well past the engine's patience while the seat streams a
/// burst of checkpoints. The seat is never stopped; its checkpoints land,
/// in order, after the lock is released; its attempt succeeds; and no
/// `effect/indeterminate` is written.
#[test]
fn a_seat_working_through_a_peers_lock_keeps_its_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let (signal, wait) = (
        |name| signal_line(dir.path(), name),
        |name| wait_line(dir.path(), name),
    );
    let middle = [
        checkpoint_line("first"),
        signal("working"),
        wait("locked"),
        checkpoint_line("burst-1"),
        checkpoint_line("burst-2"),
        checkpoint_line("burst-3"),
        signal("burst"),
        wait("released"),
        checkpoint_line("after"),
    ];
    let patience = std::time::Duration::from_millis(25);
    let mut engine = driving(dir.path(), signalling_driver(&middle, &[]), patience);

    let ended = drive_beside(&mut engine, || {
        let holder = lock_at(dir.path(), "working");
        arrive(dir.path(), "burst");
        // Well past the patience of every append the burst tries.
        std::thread::sleep(patience * 20);
        drop(holder);
        std::fs::write(dir.path().join("released"), "").unwrap();
    })
    .expect("a peer's lock on a checkpoint does not end the engine");

    assert_eq!(
        landed(&engine),
        ["first", "burst-1", "burst-2", "burst-3", "after"]
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        work_events(&engine),
        [
            EventType::EffectRequested,
            EventType::EffectStarted,
            EventType::EffectCheckpointed,
            EventType::EffectCheckpointed,
            EventType::EffectCheckpointed,
            EventType::EffectCheckpointed,
            EventType::EffectCheckpointed,
            EventType::EffectSucceeded,
        ]
    );
    assert!(!events
        .iter()
        .any(|event| event.event_type == EventType::EffectIndeterminate));
    fold(&events).expect("the journal folds");
    assert_eq!(ended.state.run.status(), Status::AwaitingOperator);
}

/// The driver's line that writes more blank bytes than a pipe holds. The
/// engine skips a blank line, and the seat moves past it only once the
/// engine has read it all.
fn pipe_filling_line() -> String {
    "head -c 262144 /dev/zero | tr '\\0' ' '; echo".to_string()
}

/// The seat's deadline, end to end: a peer takes the lock as the seat
/// checkpoints and then writes more than its pipe holds. A reader that
/// waited out the lock on that checkpoint would leave the seat blocked on
/// its pipe past its deadline, where the watchdog kills it. The reader
/// never waits, so the seat finishes within its deadline, and its held
/// checkpoint lands once the lock lets go.
#[test]
fn a_seat_writing_behind_a_peers_lock_is_never_held_past_its_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path();
    let middle = [
        signal_line(at, "working"),
        wait_line(at, "locked"),
        checkpoint_line("held"),
        pipe_filling_line(),
        signal_line(at, "drained"),
        wait_line(at, "released"),
    ];
    let deadline = 3;
    // A patience that outlasts the seat's deadline many times over.
    let patience = std::time::Duration::from_secs(deadline * 10);
    let body = signalling_driver(&middle, &[]);
    let mut engine = driving_within(dir.path(), body, patience, deadline);

    let ended = drive_beside(&mut engine, || {
        let holder = lock_at(dir.path(), "working");
        // Once the seat has drained, or, had the reader stalled so that
        // it never could, once its deadline has passed.
        let given_up = std::time::Instant::now() + std::time::Duration::from_secs(deadline + 2);
        while !dir.path().join("drained").exists() && std::time::Instant::now() < given_up {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(holder);
        std::fs::write(dir.path().join("released"), "").unwrap();
    })
    .expect("a peer's lock on a checkpoint does not end the engine");

    assert_eq!(landed(&engine), ["held"]);
    assert_eq!(
        work_events(&engine),
        [
            EventType::EffectRequested,
            EventType::EffectStarted,
            EventType::EffectCheckpointed,
            EventType::EffectSucceeded,
        ]
    );
    assert_eq!(ended.state.run.status(), Status::AwaitingOperator);
}

/// A panel member's refusal, end to end: the other member checkpoints
/// only once the sink has taken the refused checkpoint, so its checkpoint
/// is not journaled, and it settles indeterminate rather than as its
/// driver's success (#464). The panel parks instead of failing retryable
/// on the refused member alone, the consequence decision 0029's #464
/// addendum asks the operator to rule on.
#[test]
fn a_member_checkpointing_after_a_peers_refusal_parks_the_panel() {
    let (dir, mut engine) = super::tests::engine(single_body(vec!["unused".into()]));
    let at = dir.path();
    // Past more of its own checkpoints than the driver's reader and the
    // handoff hold, and more bytes than its pipe holds, the refused member
    // knows the sink has been handed its refused checkpoint.
    let prose = r#"{"step":"seat-turn","turn":1,"content":"private prose"}"#;
    let refused: Vec<String> = std::iter::once(data_line("prose", prose))
        .chain((0..=2 * checkpoints::ARRIVALS).map(|n| checkpoint_line(&format!("own-{n}"))))
        .chain([pipe_filling_line(), signal_line(at, "refused")])
        .collect();
    let clean = [wait_line(at, "refused"), checkpoint_line("after")];
    let members = [
        super::tests::member("refused", signalling_command(&refused, &[])),
        super::tests::member("clean", signalling_command(&clean, &[])),
    ];
    let input = super::tests::panel_input(&["refused", "clean"]);
    let deadline = std::time::Duration::from_secs(UNHURRIED_SECONDS);
    run_panel(
        &mut engine,
        &PanelAt::new("effect", "attempt", "work", false),
        &members,
        Aggregate::UnanimousPass,
        &input,
        deadline.as_secs(),
        &Selection::new(),
    )
    .unwrap();

    let events = engine.store.load(&engine.run_id).unwrap();
    let finished: Vec<(&Value, &Value)> = events
        .iter()
        .filter(|event| event.event_type == EventType::EffectCheckpointed)
        .map(|event| {
            let checkpoint = &event.payload["checkpoint"];
            assert_eq!(checkpoint["step"], "panel-member-finished");
            (&checkpoint["member"], &checkpoint["outcome"])
        })
        .collect();
    assert_eq!(
        finished,
        [
            (&json!("refused"), &json!("failed")),
            (&json!("clean"), &json!("indeterminate")),
        ]
    );
    let ending = events.last().unwrap();
    assert_eq!(ending.event_type, EventType::EffectIndeterminate);
    assert_eq!(
        ending.payload["reason"],
        r#"panel members ["clean"] could not establish completion"#
    );
}

/// The settlement, end to end: the seat has done its work when a peer
/// takes the lock, and holds it past the first patience of the terminal
/// event but not past all of them. The attempt's real outcome lands once
/// the lock lets go; nothing settles it as indeterminate.
#[test]
fn a_finished_seats_terminal_event_waits_out_a_peers_lock_and_lands_its_real_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let middle = [
        signal_line(dir.path(), "finishing"),
        wait_line(dir.path(), "locked"),
    ];
    let patience = std::time::Duration::from_millis(200);
    let mut engine = driving(dir.path(), signalling_driver(&middle, &[]), patience);

    let ended = drive_beside(&mut engine, || {
        let holder = lock_at(dir.path(), "finishing");
        std::thread::sleep(patience * 3 / 2);
        drop(holder);
    })
    .expect("a peer's lock on a terminal event that lets go in time does not end the engine");

    assert_eq!(
        work_events(&engine),
        [
            EventType::EffectRequested,
            EventType::EffectStarted,
            EventType::EffectSucceeded,
        ]
    );
    assert_eq!(ended.state.run.status(), Status::AwaitingOperator);
}

/// A seat that finishes behind a peer's lock: the peer takes the lock as
/// the seat finishes, and lets it go when told to.
fn finishing_behind_a_lock(dir: &Path) -> SeatBody {
    let middle = [signal_line(dir, "finishing"), wait_line(dir, "locked")];
    signalling_driver(&middle, &[signal_line(dir, "exited")])
}

/// The lawful end, end to end: the peer holds the lock from before the
/// seat's result until the drive meets it, past every patience of the
/// terminal event, and lets go only as the lawful end begins. The
/// attempt's real outcome can land nowhere else: it lands there, once,
/// nothing names the lock, and the drive goes on to the run's own ending.
/// A clock never decides the route, however slowly the seat's tree ends.
#[test]
fn a_terminal_event_the_lock_outlasts_lands_its_real_outcome_in_the_lawful_end() {
    let dir = tempfile::tempdir().unwrap();
    let body = finishing_behind_a_lock(dir.path());
    let mut engine = driving(dir.path(), body, std::time::Duration::from_millis(50));
    let (ended, lawful_ends) = drive_unlocking_at_lawful_end(&mut engine, dir.path());

    assert_eq!(lawful_ends, [true]);
    assert_eq!(
        work_events(&engine),
        [
            EventType::EffectRequested,
            EventType::EffectStarted,
            EventType::EffectSucceeded,
        ]
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    assert!(!events
        .iter()
        .any(|event| event.payload.to_string().contains("journal contention")));
    assert_eq!(ended.state.run.status(), Status::AwaitingOperator);
}

fn drive_unlocking_at_lawful_end(engine: &mut Engine, dir: &Path) -> (DriveEnd, Vec<bool>) {
    let peer = std::sync::Mutex::new(None);
    let mut lawful_ends = Vec::new();
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            arrive(dir, "finishing");
            *peer.lock().unwrap() = Some(write_lock_on(&dir.join("realm.db")));
            std::fs::write(dir.join("locked"), "").unwrap();
        });
        engine.drive_racing(|error| {
            lawful_ends.push(matches!(
                error,
                EngineError::Store(StoreError::Contended {
                    operation: "append",
                    ..
                })
            ));
            drop(peer.lock().unwrap().take());
        })
    })
    .expect("a held outcome that lands in the lawful end does not end the engine");
    (ended, lawful_ends)
}

#[test]
fn a_held_terminal_event_parks_then_tells_its_stderr_once() {
    use super::tests::driver_stderr::Watch;
    let dir = tempfile::tempdir().unwrap();
    let said = "held terminal stderr";
    let middle = [
        signal_line(dir.path(), "finishing"),
        wait_line(dir.path(), "locked"),
        format!("printf '%s\n' '{said}' >&2; exit 0"),
    ];
    let body = signalling_driver(&middle, &[]);
    let mut engine = driving(dir.path(), body, std::time::Duration::from_millis(50));
    let watch = Watch::on_db(dir.path().join("realm.db"), &mut engine);
    let (ended, lawful_ends) = drive_unlocking_at_lawful_end(&mut engine, dir.path());

    assert_eq!(lawful_ends, [true]);
    assert_eq!(ended.state.run.status(), Status::AwaitingOperator);
    let events = engine.store.load(&engine.run_id).unwrap();
    let (outcome, park) = (&events[events.len() - 2], events.last().unwrap());
    assert_eq!(outcome.event_type, EventType::EffectIndeterminate);
    assert_eq!(park.event_type, EventType::RunParked);
    let id = outcome.attempt_id.as_deref().unwrap();
    let (told, held) = watch.told_and_held();
    assert_eq!(told, format!("{id}: driver stderr: {said}\n"));
    assert_eq!(
        &held[held.len() - 2..],
        [EventType::EffectIndeterminate, EventType::RunParked]
    );
}

const FAILURE_STDERR: &str = "stderr from a failed attempt";

fn failing_with_cap(dir: &Path, max_attempts: u64) -> (Engine, super::tests::driver_stderr::Watch) {
    let failed = AttemptOutcome::Failed {
        error: "driver failed".into(),
    };
    let mut command = super::tests::driver_command("effect-1", "attempt-1", failed);
    command[2] = format!("printf '%s\n' '{FAILURE_STDERR}' >&2; {}", command[2]);
    let patience = std::time::Duration::from_millis(25);
    let compiled = super::effect_replay::tests::with_worktree_reach(
        seating_within(dir, single_body(command), UNHURRIED_SECONDS),
        &["work"],
    );
    let mut engine = started_with(dir, compiled);
    engine.store.set_patience(patience).unwrap();
    engine
        .bundle
        .seats
        .get_mut("work")
        .unwrap()
        .limits
        .max_attempts = max_attempts;
    engine.drive_once().unwrap();
    super::effect_replay::tests::request_work_effect(&mut engine, "effect-1");
    let watch = super::tests::driver_stderr::Watch::on_db(dir.join("realm.db"), &mut engine);
    (engine, watch)
}

type WriteLock = std::rc::Rc<std::cell::RefCell<Option<rusqlite::Connection>>>;

/// Take the peer's lock before the engine's next append after `skip` writes.
/// The fence hook runs once per append, before any of its settling retries.
fn lock_before_append(db: PathBuf, peer: WriteLock, skip: usize) {
    super::fence::tests::after_the_fold(Box::new(move || {
        if skip == 0 {
            *peer.borrow_mut() = Some(write_lock_on(&db));
        } else {
            lock_before_append(db, peer, skip - 1);
        }
    }));
}

#[test]
fn pinned_first_turn_recovers_a_contended_terminal_append() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("realm.db");
    let (started, _) = failing_with_cap(dir.path(), 1);
    let run = started.run_id.clone();
    let bundle = started.bundle.clone();
    drop(started);
    let mut engine = Engine::resume(
        Store::open(&db).unwrap(),
        bundle,
        &run,
        Some(dir.path().join("work")),
    )
    .unwrap();
    engine
        .store
        .set_patience(std::time::Duration::from_millis(25))
        .unwrap();
    let seq = engine.pin_resume_history().unwrap().last().unwrap().seq;
    let peer = WriteLock::default();
    lock_before_append(db, peer.clone(), 2);
    let end = engine
        .drive_racing(|error| {
            assert!(matches!(
                error,
                EngineError::Store(StoreError::Contended {
                    operation: "append",
                    ..
                })
            ));
            drop(peer.borrow_mut().take().unwrap());
        })
        .unwrap();
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    let events = engine.store.load(&run).unwrap();
    let suffix: Vec<_> = events[seq as usize..]
        .iter()
        .map(|event| event.event_type)
        .collect();
    assert_eq!(
        suffix,
        [
            EventType::EffectStarted,
            EventType::EffectCheckpointed,
            EventType::EffectFailed,
            EventType::RunParked
        ]
    );
    assert_eq!(fold(&events).unwrap().last_hash, end.state.last_hash);
}

#[test]
fn a_held_outcomes_contended_park_reaches_the_lawful_end_again() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("realm.db");
    let (mut engine, watch) = failing_with_cap(dir.path(), 1);
    let peer = WriteLock::default();
    // Let the attempt start, then hold its terminal append.
    lock_before_append(db.clone(), peer.clone(), 1);
    let mut contentions = Vec::new();

    let ended = engine.drive_racing(|error| {
        assert!(
            matches!(
                error,
                EngineError::Store(StoreError::Contended {
                    operation: "append",
                    ..
                })
            ),
            "{error:?}"
        );
        contentions.push(format!("journal contention: {error}"));
        drop(
            peer.borrow_mut()
                .take()
                .expect("the peer holds the write lock"),
        );
        if contentions.len() == 1 {
            // Let the held failure land, then take the lock at its owed park.
            lock_before_append(db.clone(), peer.clone(), 1);
        }
    });

    assert_eq!(contentions.len(), 2, "{contentions:?}");
    let end = ended.expect("the second lawful end parks");
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    assert_eq!(
        end.state.run.park_reason().unwrap().as_str(),
        contentions[1]
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let (failed, park) = (&events[events.len() - 2], events.last().unwrap());
    assert_eq!(failed.event_type, EventType::EffectFailed);
    assert_eq!(park.event_type, EventType::RunParked);
    assert_eq!(park.payload["reason"], contentions[1]);
    let id = failed.attempt_id.as_deref().unwrap();
    let (told, held) = watch.told_and_held();
    assert_eq!(told, format!("{id}: driver stderr: {FAILURE_STDERR}\n"));
    assert_eq!(
        &held[held.len() - 2..],
        [EventType::EffectFailed, EventType::RunParked]
    );
}

#[test]
fn a_drive_that_hands_back_contention_tells_the_queued_tail_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, watch) = failing_with_cap(dir.path(), 1);
    let peer = WriteLock::default();
    // Let both EffectStarted and EffectFailed land. The same peer holds
    // the lock across the owed park and the lawful end's park.
    lock_before_append(dir.path().join("realm.db"), peer.clone(), 2);
    let handed_back = engine.drive().expect_err("neither park can land");
    drop(
        peer.borrow_mut()
            .take()
            .expect("the peer still holds the lock"),
    );
    assert!(
        matches!(
            handed_back,
            EngineError::Store(StoreError::Contended {
                operation: "append",
                ..
            })
        ),
        "{handed_back:?}"
    );

    let events = engine.store.load(&engine.run_id).unwrap();
    let failed = events.last().unwrap();
    assert_eq!(failed.event_type, EventType::EffectFailed);
    let id = failed.attempt_id.as_deref().unwrap();
    let (told, held) = watch.told_and_held();
    assert_eq!(told, format!("{id}: driver stderr: {FAILURE_STDERR}\n"));
    let journal: Vec<_> = events.iter().map(|event| event.event_type).collect();
    assert_eq!(held, journal);
}

#[test]
fn a_held_failure_tells_its_stderr_before_the_retry_starts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, watch) = failing_with_cap(dir.path(), 2);
    let peer = WriteLock::default();
    lock_before_append(dir.path().join("realm.db"), peer.clone(), 1);
    let mut append_contentions = Vec::new();
    let end = engine
        .drive_racing(|error| {
            append_contentions.push(matches!(
                error,
                EngineError::Store(StoreError::Contended {
                    operation: "append",
                    ..
                })
            ));
            drop(peer.borrow_mut().take().expect("the peer holds the lock"));
        })
        .unwrap();
    assert_eq!(append_contentions, [true]);
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);

    let events = engine.store.load(&engine.run_id).unwrap();
    let (retry_index, retry) = events
        .iter()
        .enumerate()
        .filter(|(_, event)| event.event_type == EventType::EffectStarted)
        .nth(1)
        .expect("the failure below the cap is retried");
    let failed = &events[retry_index - 1];
    assert_eq!(failed.event_type, EventType::EffectFailed);
    let before_retry: Vec<_> = events[..retry_index]
        .iter()
        .map(|event| event.event_type)
        .collect();
    let (told, held) = watch.told_and_held();
    assert_eq!(held, before_retry);
    let first = failed.attempt_id.as_deref().unwrap();
    let second = retry.attempt_id.as_deref().unwrap();
    assert_eq!(
        told,
        format!(
            "{first}: driver stderr: {FAILURE_STDERR}\n{second}: driver stderr: {FAILURE_STDERR}\n"
        )
    );
}

/// A lock that outlasts both windows, end to end: nothing is writable, so
/// the drive hands the typed contention back with nothing written after
/// the attempt started, and the next resume settles the attempt as
/// restarted and parks.
#[test]
fn a_lock_that_outlasts_both_windows_hands_the_contention_back_with_the_attempt_open() {
    let dir = tempfile::tempdir().unwrap();
    let patience = std::time::Duration::from_millis(50);
    let mut engine = driving(dir.path(), finishing_behind_a_lock(dir.path()), patience);
    let run_id = engine.run_id.clone();

    let (release, released) = std::sync::mpsc::channel::<()>();
    let peer = dir.path();
    let ended = std::thread::scope(|scope| {
        scope.spawn(move || {
            let holder = lock_at(peer, "finishing");
            released.recv().unwrap();
            drop(holder);
        });
        let ended = engine.drive();
        release.send(()).unwrap();
        ended
    });
    let handed_back = ended.expect_err("nothing is writable behind the lock");
    assert!(
        matches!(
            &handed_back,
            EngineError::Store(StoreError::Contended {
                operation: "append",
                ..
            })
        ),
        "{handed_back:?}"
    );
    assert_eq!(
        work_events(&engine),
        [EventType::EffectRequested, EventType::EffectStarted]
    );

    engine.release_run_lock();
    let store = Store::open(&dir.path().join("realm.db")).unwrap();
    let bundle = seating(dir.path(), finishing_behind_a_lock(dir.path()));
    let mut resumed = Engine::resume(store, bundle, &run_id, Some(dir.path().join("work")))
        .expect("the pinned bundle resumes");
    let again = resumed.drive().unwrap();
    assert_eq!(again.state.run.status(), Status::AwaitingOperator);
    let events = resumed.store.load(&run_id).unwrap();
    let settled = &events[events.len() - 2];
    assert_eq!(
        (settled.event_type, &settled.payload["reason"]),
        (
            EventType::EffectIndeterminate,
            &json!(
                "engine restarted while the attempt was in flight; completion cannot be \
                 established"
            )
        )
    );
}

/// A terminal event the lock outlasts: the drive ends lawfully, the
/// attempt settled as `effect/indeterminate` naming the lock and the run
/// parked with `run/parked` naming it too — so the next resume finds no
/// open attempt to call "engine restarted", and writes nothing.
#[test]
fn an_indeterminate_park_is_not_retryable() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let end = engine
        .lawful_end_under_contention(contended("append"))
        .expect("a settled attempt parks lawfully")
        .expect("the park ends the drive");
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    let parked = engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == EventType::RunParked)
        .expect("the contention parked");
    assert_eq!(
        parked.payload["cause"],
        json!({"kind": "infrastructure", "retryable": false,
               "detail": parked.payload["reason"]})
    );
}

#[test]
fn a_terminal_event_the_lock_outlasts_settles_the_attempt_and_parks() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let run_id = engine.run_id.clone();
    let expected = "journal contention: contended: a peer still held the journal's write \
                    lock after 30000ms of append; nothing was written";

    let end = engine
        .lawful_end_under_contention(contended("append"))
        .expect("a settled attempt parks lawfully")
        .expect("with no outcome held, the park ends the drive");
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    assert_eq!(
        end.state.run.park_reason().map(ParkReason::as_str),
        Some(expected)
    );
    let events = engine.store.load(&run_id).unwrap();
    let tail: Vec<_> = events[events.len() - 2..]
        .iter()
        .map(|event| (event.event_type, event.payload.clone()))
        .collect();
    assert_eq!(
        tail,
        [
            (
                EventType::EffectIndeterminate,
                json!({"effect_id": "effect-1", "attempt_id": "attempt-1", "reason": expected})
            ),
            (
                EventType::RunParked,
                json!({"reason": expected, "evidence": {},
                        "cause": {"kind": "infrastructure", "retryable": false, "detail": expected}})
            ),
        ]
    );
    assert_eq!(
        events[events.len() - 2].attempt_id.as_deref(),
        Some("attempt-1")
    );

    let written = events.len();
    engine.release_run_lock();
    let mut resumed = resumed(dir.path(), &run_id);
    let again = resumed.drive().unwrap();
    assert_eq!(
        again.state.run.park_reason().map(ParkReason::as_str),
        Some(expected)
    );
    assert_eq!(resumed.store.load(&run_id).unwrap().len(), written);
}

/// A fresh engine resuming `run_id` on `dir`'s journal, as the next
/// `brokkr resume` would.
fn resumed(dir: &Path, run_id: &str) -> Engine {
    let store = Store::open(&dir.join("realm.db")).unwrap();
    let body = single_body(vec!["missing-driver".into()]);
    Engine::resume(store, bundle(dir, body), run_id, Some(dir.join("work"))).unwrap()
}

/// `append`, or the lawful end, met the lock for all three of the
/// settlement's patiences and handed the typed contention up.
fn assert_outlasted(started: std::time::Instant, handed_up: &EngineError) {
    let three_patiences = std::time::Duration::from_millis(75);
    assert!(
        started.elapsed() >= three_patiences,
        "{:?}",
        started.elapsed()
    );
    assert!(
        matches!(
            handed_up,
            EngineError::Store(StoreError::Contended {
                operation: "append",
                ..
            })
        ),
        "{handed_up:?}"
    );
}

/// The same ending met for real: the engine's own terminal append spends
/// all three of the settlement's patiences on the attempt's real outcome
/// before it hands the contention up, and holds that outcome. The lawful
/// end spends its patiences on the same outcome: while the lock holds it
/// writes nothing, and once the lock is gone the real outcome lands, no
/// indeterminate is written, and the drive goes on.
#[test]
fn a_terminal_event_behind_a_held_lock_gets_every_settling_patience_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let holder = write_lock_on(&dir.path().join("realm.db"));
    let result = json!({
        "effect_id": "effect-1",
        "attempt_id": "attempt-1",
        "result": {"result": "complete"},
    });
    let started = std::time::Instant::now();
    let unlanded = engine
        .append(
            EventType::EffectSucceeded,
            result.clone(),
            Some("attempt-1".into()),
        )
        .expect_err("a lock held throughout cannot be appended past");
    assert_outlasted(started, &unlanded);
    let before = engine.store.load(&engine.run_id).unwrap().len();

    let started = std::time::Instant::now();
    let outlasted = engine
        .lawful_end_under_contention(unlanded)
        .expect_err("nothing is writable behind the lock");
    assert_outlasted(started, &outlasted);
    assert_eq!(engine.store.load(&engine.run_id).unwrap().len(), before);

    drop(holder);
    let end = engine
        .lawful_end_under_contention(outlasted)
        .expect("the held outcome lands once the lock lets go");
    assert!(end.is_none(), "the drive ended instead of going on");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(events.len(), before + 1);
    let last = events.last().unwrap();
    // The held row is the success the engine stamped, its mark included
    // (fix round 0109a1r6, W6).
    let mut landed = result;
    landed["authored"] = json!("engine");
    assert_eq!(
        (last.event_type, &last.payload, last.attempt_id.as_deref()),
        (EventType::EffectSucceeded, &landed, Some("attempt-1"))
    );
}

/// `result`, held as `attempt_id`'s success of effect-1.
fn held_success(attempt_id: &str, result: Value) -> contention::HeldOutcome {
    contention::HeldOutcome {
        event_type: EventType::EffectSucceeded,
        payload: json!({"effect_id": "effect-1", "attempt_id": attempt_id, "result": result}),
        attempt_id: Some(attempt_id.into()),
        stderr: None,
        executed_sites: Vec::new(),
    }
}

fn land_refused_held(mut engine: Engine, held: contention::HeldOutcome) -> EventEnvelope {
    engine.attempt.held_outcome = Some(held);
    let end = engine
        .lawful_end_under_contention(contended("append"))
        .expect("a refusal of a held result is an outcome, not an error");
    assert!(end.is_none(), "the drive ended instead of going on");
    engine.store.load(&engine.run_id).unwrap().pop().unwrap()
}

/// A held result the seat-record fence refuses once the lock lets go is
/// not a success and does not end the engine: the attempt settles
/// indeterminate with the refusal named, and the drive goes on to park.
#[test]
fn a_held_result_the_fence_refuses_settles_the_attempt_indeterminate() {
    let dir = tempfile::tempdir().unwrap();
    let last = land_refused_held(in_flight(dir.path()), held_success("attempt-1", json!({})));
    assert_eq!(
        (last.event_type, &last.payload),
        (
            EventType::EffectIndeterminate,
            &json!({
                "effect_id": "effect-1",
                "attempt_id": "attempt-1",
                "reason": "the journal refused the result a peer's lock had held back: seat \
                           record at journal seq 5 violates contracts/seat-record.v10.schema.json \
                           at /; seat reach is not proven to be its worktree (seat has no boxed \
                           hands in the pinned manifest), so automatic retry is refused to avoid \
                           repeating external side effects",
                "replay": {
                    "basis": "partial_side_effect_beyond_worktree",
                    "gap": {"kind": "unboxed"}
                }
            })
        )
    );
}

/// Decision 0140 (#434): when a worktree-only single seat's held
/// result is refused by the seat-record fence after lock contention clears,
/// `land_held_outcome` preserves the bounded retry as `effect/failed` with
/// `replay.basis = "worktree_only_failure"` instead of dropping it to an
/// indeterminate park.
#[test]
fn a_held_result_the_fence_refuses_preserves_retryable_failed_for_worktree_only_seat() {
    let dir = tempfile::tempdir().unwrap();
    let compiled = crate::engine::effect_replay::tests::with_worktree_reach(
        bundle(dir.path(), single_body(vec!["missing-driver".into()])),
        &["work"],
    );
    let last = land_refused_held(
        in_flight_engine(started_with(dir.path(), compiled)),
        held_success("attempt-1", json!({})),
    );
    assert_eq!(
        (last.event_type, &last.payload),
        (
            EventType::EffectFailed,
            &json!({
                "effect_id": "effect-1",
                "attempt_id": "attempt-1",
                "error": "the journal refused the result a peer's lock had held back: seat \
                          record at journal seq 5 violates contracts/seat-record.v10.schema.json \
                          at /",
                "replay": {
                    "basis": "worktree_only_failure"
                }
            })
        )
    );
}

/// Decision 0140 (#434): a held succeeded result that fails the fence
/// on an unboxed pinned `deduplicates` single `exec` gets bounded
/// `deduplicated_replay` retry (`received.status = "refused"`) when the held
/// payload carries the attempt's `deduplicated_succeeded` echo, and parks
/// `identity_not_delivered` when the echo is absent or from another attempt.
#[test]
fn a_held_refused_result_on_deduplicates_exec_matches_uncontended_retry_rules() {
    let run_case = |req_key: Option<&str>, stamped_attempt: Option<&str>| -> EventEnvelope {
        let dir = tempfile::tempdir().unwrap();
        let mut compiled = bundle(dir.path(), single_body(vec!["missing-driver".into()]));
        compiled.manifest["replay"] = json!({"work": "deduplicates"});
        let mut engine = started_with(dir.path(), compiled);
        let run_id = engine.run_id.clone();
        let mut requested = json!({"effect_id": "effect-1", "seat": "work"});
        if let Some(key) = req_key {
            requested["idempotency_key"] = json!(key);
        }
        for (kind, payload) in [
            (EventType::PhaseEntered, json!({"phase": "work"})),
            (EventType::EffectRequested, requested),
            (
                EventType::EffectStarted,
                json!({"effect_id": "effect-1", "attempt_id": "attempt-1"}),
            ),
        ] {
            engine
                .store
                .append_next(&run_id, kind, payload, None, None)
                .unwrap();
        }
        let mut held = held_success("attempt-1", json!({}));
        if let Some(delivering) = stamped_attempt {
            held.payload["replay"] = json!({
                "basis": "deduplicated_succeeded",
                "declaration": "deduplicates",
                "idempotency_key": req_key.unwrap_or("run:3"),
                "delivering_attempt_id": delivering,
            });
        }
        land_refused_held(engine, held)
    };

    let retried = run_case(Some("run:3"), Some("attempt-1"));
    assert_eq!(retried.event_type, EventType::EffectFailed, "{retried:?}");
    assert_eq!(retried.payload["replay"]["basis"], "deduplicated_replay");
    assert_eq!(retried.payload["replay"]["declaration"], "deduplicates");
    assert_eq!(retried.payload["replay"]["idempotency_key"], "run:3");
    assert_eq!(
        retried.payload["replay"]["delivering_attempt_id"],
        "attempt-1"
    );
    assert_eq!(retried.payload["replay"]["received"]["status"], "refused");
    assert_eq!(
        retried.payload["replay"]["received"]["reason"],
        retried.payload["error"]
    );

    for bad in [None, Some("attempt-0")] {
        let parked = run_case(Some("run:3"), bad);
        assert_eq!(
            parked.event_type,
            EventType::EffectIndeterminate,
            "{parked:?}"
        );
        assert_eq!(parked.payload["replay"]["basis"], "identity_not_delivered");
    }

    let missing_key = run_case(None, Some("attempt-1"));
    assert_eq!(missing_key.event_type, EventType::EffectIndeterminate);
    assert_eq!(
        missing_key.payload["replay"],
        json!({
            "basis": "partial_side_effect_beyond_worktree",
            "gap": {"kind": "unboxed"}
        })
    );
}

/// Decision 0140 (#434): a held final record for a sequence or panel
/// evaluates reach across the actual executed sites (`work:first`, `work:last`),
/// never the enclosing parent seat `work` (which holds no `hands` entry).
#[test]
fn a_held_refused_composite_result_evaluates_actual_executed_sites() {
    let run_case = |boxed_sites: &[&str], executed: &[&str]| -> EventEnvelope {
        let dir = tempfile::tempdir().unwrap();
        let compiled = crate::engine::effect_replay::tests::with_worktree_reach(
            bundle(dir.path(), single_body(vec!["missing-driver".into()])),
            boxed_sites,
        );
        let engine = in_flight_engine(started_with(dir.path(), compiled));
        let mut held = held_success("attempt-1", json!({}));
        held.executed_sites = executed.iter().map(|s| (*s).to_string()).collect();
        land_refused_held(engine, held)
    };

    // Parent `work` has no `hands`, yet both executed sequence sites are boxed -> retries.
    let boxed_seq = run_case(&["work:first", "work:last"], &["work:first", "work:last"]);
    assert_eq!(
        boxed_seq.event_type,
        EventType::EffectFailed,
        "{boxed_seq:?}"
    );
    assert_eq!(
        boxed_seq.payload["replay"],
        json!({"basis": "worktree_only_failure"})
    );

    // One executed site unboxed -> parks naming that exact executed site and reach clause.
    let unboxed_last = run_case(&["work:first"], &["work:first", "work:last"]);
    assert_eq!(
        unboxed_last.event_type,
        EventType::EffectIndeterminate,
        "{unboxed_last:?}"
    );
    assert_eq!(
        unboxed_last.payload["replay"],
        json!({
            "basis": "partial_side_effect_beyond_worktree",
            "gap": {"kind": "unboxed"}
        })
    );
    let reason = unboxed_last.payload["reason"].as_str().unwrap();
    assert!(
        reason.contains("site 'work:last' reach is not proven to be its worktree"),
        "expected executed site name in reason: {reason}"
    );
    assert!(
        !reason.contains("  "),
        "expected no collapsed double space in reason: {reason}"
    );
}

/// A held outcome is spent only on its own attempt. One held for another
/// attempt is dropped, and the attempt in flight is settled naming the
/// lock.
#[test]
fn an_outcome_held_for_another_attempt_is_never_journaled_for_this_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    engine.attempt.held_outcome = Some(held_success("attempt-0", json!({"result": "complete"})));
    let end = engine
        .lawful_end_under_contention(contended("append"))
        .expect("a settled attempt parks lawfully")
        .expect("with no outcome held for this attempt, the park ends the drive");
    assert_eq!(end.state.run.status(), Status::AwaitingOperator);
    assert!(engine.attempt.held_outcome.is_none());
    let events = engine.store.load(&engine.run_id).unwrap();
    let tail: Vec<_> = events[events.len() - 2..]
        .iter()
        .map(|event| (event.event_type, event.payload["attempt_id"].clone()))
        .collect();
    assert_eq!(
        tail,
        [
            (EventType::EffectIndeterminate, json!("attempt-1")),
            (EventType::RunParked, Value::Null),
        ]
    );
}

/// A lock that outlasts the settlement too leaves nothing writable. The
/// engine hands the contention back with the attempt open and a held
/// checkpoint dies with it; the next resume settles the attempt as
/// restarted and parks, and never claims what was not journaled.
#[test]
fn a_lock_that_outlasts_the_settlement_leaves_the_attempt_to_the_next_resume() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let run_id = engine.run_id.clone();
    let holder = write_lock_on(&dir.path().join("realm.db"));
    sink(&mut engine, |_| {}).offer("", step("a"), Ok(None));
    let before = engine.store.load(&run_id).unwrap().len();
    let handed_back = engine
        .lawful_end_under_contention(contended("append"))
        .expect_err("nothing is writable behind the lock");
    assert!(
        matches!(
            &handed_back,
            EngineError::Store(StoreError::Contended {
                operation: "append",
                ..
            })
        ),
        "{handed_back:?}"
    );
    assert_eq!(engine.store.load(&run_id).unwrap().len(), before);

    drop(holder);
    engine.release_run_lock();
    let mut resumed = resumed(dir.path(), &run_id);
    let again = resumed.drive().unwrap();
    assert_eq!(again.state.run.status(), Status::AwaitingOperator);
    assert!(landed(&resumed).is_empty());
    let events = resumed.store.load(&run_id).unwrap();
    let tail: Vec<_> = events[events.len() - 2..]
        .iter()
        .map(|event| (event.event_type, event.payload["reason"].clone()))
        .collect();
    let restarted = "engine restarted while the attempt was in flight; completion cannot be \
                     established";
    assert_eq!(
        tail,
        [
            (EventType::EffectIndeterminate, json!(restarted)),
            (
                EventType::RunParked,
                json!(format!("effect effect-1 indeterminate: {restarted}"))
            ),
        ]
    );
}

/// The settlement's retry: contention is tried again up to the patiences
/// given, and anything else returns at once.
#[test]
fn a_settlement_retries_contention_and_nothing_else() {
    let mut tries = 0;
    let landed = checkpoints::within_patiences(3, || {
        tries += 1;
        if tries < 3 {
            Err(contention("append"))
        } else {
            Ok(tries)
        }
    });
    assert_eq!(landed.unwrap(), 3);

    let mut tries = 0;
    let outlasted = checkpoints::within_patiences(3, || {
        tries += 1;
        Err::<(), _>(contention("append"))
    });
    assert!(matches!(
        outlasted,
        Err(StoreError::Contended {
            operation: "append",
            waited_ms: 30_000
        })
    ));
    assert_eq!(tries, 3);

    let mut tries = 0;
    let refused = checkpoints::within_patiences(3, || {
        tries += 1;
        Err::<(), _>(StoreError::RunNotFound("r".into()))
    });
    assert!(matches!(refused, Err(StoreError::RunNotFound(run)) if run == "r"));
    assert_eq!(tries, 1);
}

/// A site that lost a checkpoint to a lock that outlasted the settlement
/// and met the engine's refusal of a call is indeterminate, and its reason
/// names both: the refusal's text is not dropped behind the count.
#[test]
fn a_site_that_lost_checkpoints_and_met_a_refusal_names_both() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let settled = stranded_then_refused(&mut engine, dir.path());

    let AttemptOutcome::Indeterminate { reason } = settled.outcome("", succeeded()) else {
        panic!("a site with lost checkpoints was reported as its driver's");
    };
    assert_eq!(reason, STRANDED_THEN_REFUSED);
    assert!(landed(&engine).is_empty());
}

/// Why the site [`stranded_then_refused`] settles is indeterminate.
const STRANDED_THEN_REFUSED: &str = "1 checkpoint(s) were not journaled: a peer still held the \
     journal's write lock 3 patiences after the seat stopped; capability telemetry cannot be \
     attributed";

/// The settlement of a site that held a checkpoint behind a peer's lock,
/// then had a call refused by the engine, and stopped while the lock still
/// held.
fn stranded_then_refused(engine: &mut Engine, dir: &Path) -> checkpoints::Settled {
    let _holder = write_lock_on(&dir.join("realm.db"));
    let mut checkpoints = sink(engine, |_| {});
    checkpoints.offer("", step("a"), Ok(None));
    let unattributable = Err(super::capability_calls::Refusal::Unattributable);
    checkpoints.offer("", step("b"), unattributable);
    checkpoints
        .settle()
        .expect("a refusal is an outcome, not a failure")
}

/// #394 meets #403: a site that lost checkpoints and met a refusal, on an
/// attempt not proven over. The report keeps the result
/// its driver sent, carries what the checkpoints left of it as its
/// refusal, and keeps its unresolved cleanup; the outcome acted on parks
/// and names both. A site whose checkpoints all landed carries no
/// refusal.
#[test]
fn lost_and_refused_checkpoints_ride_beside_the_received_result_and_an_unresolved_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let settled = stranded_then_refused(&mut engine, dir.path());
    let cleanup = Cleanup::Unresolved {
        reason: brokkr_protocol::process::Unsettled::Group { group: 7 },
    };
    let mut report = AttemptReport {
        cleanup: cleanup.clone(),
        ..super::tests::report(succeeded(), "")
    };
    settled.carry("", &mut report);

    let refused = AttemptOutcome::Indeterminate {
        reason: STRANDED_THEN_REFUSED.into(),
    };
    assert_eq!(
        (&report.outcome, &report.refused, &report.cleanup),
        (&succeeded(), &Some(refused), &cleanup)
    );
    assert_eq!(
        report.settled_outcome(),
        AttemptOutcome::Indeterminate {
            reason: format!(
                "{STRANDED_THEN_REFUSED}; the attempt is not proven over: its process group 7 \
                 still had members after the kill"
            ),
        }
    );
    let mut member = super::tests::report(succeeded(), "");
    settled.carry("member", &mut member);
    assert_eq!((&member.outcome, &member.refused), (&succeeded(), &None));
}

/// A stop riding the attempt keeps its own ending. The attempt is still
/// settled, but the fold concludes it into the stop, where a park would
/// be refused — so no `run/parked` is forged, the typed contention is
/// handed back, and the next resume stops the run.
#[test]
fn a_riding_stop_keeps_its_ending_once_the_attempt_is_settled() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = in_flight(dir.path());
    let run_id = engine.run_id.clone();
    for (event_type, payload) in [
        (
            EventType::OperatorCommanded,
            json!({"command_id":"ride","command":"stop","args":{},"operator":"operator"}),
        ),
        (
            EventType::OperatorAccepted,
            json!({"command_id":"ride","operator":"operator","reason":"enough"}),
        ),
    ] {
        engine
            .store
            .append_next(&run_id, event_type, payload, None, None)
            .unwrap();
    }

    let handed_back = engine
        .lawful_end_under_contention(contended("append"))
        .expect_err("a park the riding stop forbids is not an ending");
    assert!(
        matches!(&handed_back, EngineError::Store(e) if e.is_contention()),
        "{handed_back:?}"
    );
    let events = engine.store.load(&run_id).unwrap();
    assert_eq!(
        events.last().unwrap().event_type,
        EventType::EffectIndeterminate
    );
    assert_eq!(fold(&events).unwrap().run, Run::Running(Cursor::Stop));
}

mod retryable;
mod stderr;
