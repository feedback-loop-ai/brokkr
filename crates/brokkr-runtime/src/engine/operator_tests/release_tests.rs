//! U8e3 (MB5, CR2; operator ruling 2026-10-21, "A"): `brokkr runs operator
//! release`, settlement's one exception to positive proof. A run whose
//! engine was killed while its driver ran keeps its reservation, refusing
//! a conflicting run, once its attempt ended indeterminate; the operator's
//! release, journaled with its reason, releases it and the conflicting run
//! admits, nothing folded or replayed and the attempt left as it ended. A
//! running attempt, a recoverable one and a run with no reservation are
//! each refused by name, nothing journaled and nothing released.

use std::path::{Path, PathBuf};

use brokkr_protocol::Cleanup;

use super::*;
use crate::engine::broker::admission::tests::{
    broken, conflicting, in_flight, isolated, protecting_refused, unboxed_lease, unstaked_lease,
    Coordinated, LiveGroup,
};
use crate::engine::broker::admission::{Conflict, Unadmitted, Unknown};
use crate::engine::broker::settlement::{ended, spawning, Refused, Unreleased};
use crate::engine::operator::{conclude_as, released_racing, stop_as};
use crate::engine::tests::{engine, single_body};

/// The attempt the engine was killed in.
const ATTEMPT: &str = "a1";

/// What the operator attests.
const REASON: &str = "every process the attempt owned has ended";

/// A run whose engine was killed while its driver at `work` ran, in the
/// attempt `a1` its lease admitted: its directories, the engine, and the
/// run's directory in the coordination root.
struct Killed {
    dirs: [tempfile::TempDir; 2],
    engine: Engine,
    at: PathBuf,
}

impl Killed {
    /// The run driven to its attempt in flight, the driver's record written
    /// Settling by the door before it spawned, and sealed Settled by the
    /// barrier where `settled`; then the engine gone, its lease neither
    /// settled nor released.
    fn new(settled: bool) -> Killed {
        Killed::with_group(settled, None)
    }

    /// [`Killed::new`], its driver's own process group recorded before the
    /// engine goes: what a release meets where the group still runs.
    fn with_group(settled: bool, group: Option<u32>) -> Killed {
        let (dir, mut engine) = engine(single_body(Vec::new()));
        let (home, at) = unstaked_lease(&mut engine, ATTEMPT);
        in_flight(&mut engine, ATTEMPT);
        let held = engine.held.as_ref().unwrap();
        assert_eq!(spawning(held, "work", None), Ok(()));
        if let Some(group) = group {
            crate::engine::broker::settlement::release::spawned(held, "work", group);
        }
        if settled {
            ended(&mut engine.held, "work", &Cleanup::Settled);
        }
        engine.held = None;
        Killed {
            dirs: [dir, home],
            engine,
            at,
        }
    }

    /// The HOME its lease was admitted under.
    fn home(&self) -> PathBuf {
        self.dirs[1].path().join("home")
    }

    fn run(&self) -> String {
        self.engine.run_id.clone()
    }

    fn events(&self) -> Vec<EventEnvelope> {
        self.engine.store.load(&self.engine.run_id).unwrap()
    }

    /// The run's reservation as it stands: its standing attempts, and its
    /// settled ones.
    fn reservation(&self) -> (Vec<String>, Value) {
        let bytes = std::fs::read(self.at.join("reservation.json")).unwrap();
        let held: Value = serde_json::from_slice(&bytes).unwrap();
        let standing = held["attempts"].as_object().unwrap().keys().cloned();
        (standing.collect(), held["settled"].clone())
    }

    /// Whether the run's attempt still stands in its reservation.
    fn standing(&self) -> bool {
        self.reservation().0 == [ATTEMPT]
    }

    /// The run restarted in a fresh process, which ends the attempt
    /// indeterminate, its driver never proven settled, and drives on.
    fn restarted(&mut self) {
        let _stood = Coordinated::at(&self.home());
        assert!(self.engine.drive_once().unwrap().is_none());
        let last = self.events().pop().unwrap();
        assert_eq!(last.event_type, EventType::EffectIndeterminate);
    }

    /// The run concluded from its journal, which closes the attempt
    /// indeterminate.
    fn concluded(&mut self) {
        let run = self.run();
        self.engine.release_run_lock();
        conclude_as(&mut self.engine.store, &run, "operator", "its engine died").unwrap();
    }

    /// The attempt ended by a terminal event of `kind`, as an engine that
    /// proved its tree over journals one.
    fn ended_as(&mut self, kind: EventType, payload: Value) {
        let started = self.events().pop().unwrap();
        let mut payload = payload;
        payload["effect_id"] = started.payload["effect_id"].clone();
        let engine = &mut self.engine;
        engine.append(kind, payload, Some(ATTEMPT.into())).unwrap();
    }

    /// The operator's release, `between` run before each fenced append.
    fn released_with(
        &mut self,
        between: impl FnMut(&mut Store),
    ) -> Result<FencedCommandOutcome, EngineError> {
        let _stood = Coordinated::at(&self.home());
        let run = self.run();
        let store = &mut self.engine.store;
        released_racing(store, &run, ["operator", REASON], between)
    }

    /// The operator's release, as `brokkr runs operator` asks it.
    fn released(&mut self) -> Result<FencedCommandOutcome, EngineError> {
        let _stood = Coordinated::at(&self.home());
        let run = self.run();
        let release = OperatorCommand::Release;
        operator_command(&mut self.engine.store, &run, release, "operator", REASON)
    }

    /// A conflicting run's admission on the worktree.
    fn conflicting(&self) -> Result<(), Unadmitted> {
        conflicting(&self.home(), &self.engine).map(drop)
    }

    /// The refusal of a conflicting run while this one holds the worktree.
    fn held(&self) -> Result<(), Unadmitted> {
        Err(Unadmitted::Evidence(Conflict::Held(self.run())))
    }

    /// A run whose standing attempt `a1` holds an unboxed (`Reach::Unbounded`)
    /// writer, with `group` recorded on its driver if given, then the engine
    /// gone before settling.
    fn unboxed(group: Option<u32>) -> Killed {
        let (dir, mut engine) = engine(single_body(Vec::new()));
        let (home, at) = unboxed_lease(&mut engine, ATTEMPT);
        in_flight(&mut engine, ATTEMPT);
        let held = engine.held.as_ref().unwrap();
        assert_eq!(spawning(held, "work", None), Ok(()));
        if let Some(group) = group {
            crate::engine::broker::settlement::release::spawned(held, "work", group);
        }
        engine.held = None;
        Killed {
            dirs: [dir, home],
            engine,
            at,
        }
    }

    /// Close `a1` indeterminate, park the run at `Idle`, and append a late
    /// `effect/checkpointed` event — the exact lanetally shape (#897) whose
    /// fold refuses with `EffectCheckpointed is impossible at cursor Idle`.
    fn quarantine_late_checkpoint(&mut self) {
        let started = self.events().pop().unwrap();
        let effect_id = started.payload["effect_id"].clone();
        let run = self.run();
        self.engine
            .store
            .append_next(
                &run,
                EventType::EffectIndeterminate,
                json!({"effect_id": effect_id, "attempt_id": ATTEMPT}),
                None,
                Some(ATTEMPT.into()),
            )
            .unwrap();
        self.engine
            .store
            .append_next(
                &run,
                EventType::RunParked,
                json!({"reason": "attempt indeterminate"}),
                None,
                None,
            )
            .unwrap();
        self.engine
            .store
            .append_next(
                &run,
                EventType::EffectCheckpointed,
                json!({"effect_id": effect_id, "attempt_id": ATTEMPT, "message": "late driver"}),
                None,
                Some(ATTEMPT.into()),
            )
            .unwrap();
    }
}

/// The settlement refusal `released` failed with.
fn unreleased(released: Result<FencedCommandOutcome, EngineError>) -> Unreleased {
    match released {
        Err(EngineError::Unreleased(unreleased)) => unreleased,
        other => panic!("not a settlement refusal: {other:?}"),
    }
}

/// MB5, CR2: an engine killed while its driver ran leaves its reservation
/// standing once its attempt ended indeterminate, by a restart (the run
/// drives on) or a conclusion (it is stopped), refusing a conflicting run.
/// The operator's release journals its command with its reason, and on the
/// live run the acceptance that disposes of it; only then is the
/// reservation released, and the conflicting run admits. Nothing else is
/// journaled, so nothing is folded or replayed, and the run and its
/// attempt stand as they ended.
#[test]
fn the_operators_release_lets_a_conflicting_run_admit_and_moves_nothing() {
    for concluded in [false, true] {
        let mut killed = Killed::new(false);
        assert_eq!(killed.conflicting(), killed.held(), "{concluded}");
        match concluded {
            true => killed.concluded(),
            false => killed.restarted(),
        }
        assert_eq!(killed.conflicting(), killed.held(), "{concluded}");
        let before = killed.events();
        let released = killed.released().unwrap();
        let events = killed.events();
        let head = events.last().unwrap();
        let at_head = FencedCommandOutcome::Accepted {
            head_seq: head.seq,
            head_hash: head.event_hash.clone(),
        };
        assert_eq!(released, at_head, "{concluded}");
        let tail = &events[before.len()..];
        let commanded = &tail[0];
        assert_eq!(commanded.event_type, EventType::OperatorCommanded);
        let command_id = commanded.payload["command_id"].clone();
        let asked = json!({"command_id": command_id, "command": "release",
                           "args": {"reason": REASON}, "operator": "operator"});
        assert_eq!(commanded.payload, asked, "{concluded}");
        let accepted = json!({"command_id": command_id, "operator": "operator", "reason": REASON});
        let accepted = (EventType::OperatorAccepted, accepted);
        let disposed: Vec<_> = (tail[1..].iter())
            .map(|event| (event.event_type, event.payload.clone()))
            .collect();
        let expected = if concluded { vec![] } else { vec![accepted] };
        assert_eq!(disposed, expected, "{concluded}");
        let (was, now) = (fold(&before).unwrap(), fold(&events).unwrap());
        assert_eq!((now.run, now.phase), (was.run, was.phase), "{concluded}");
        let released = (Vec::<String>::new(), json!([ATTEMPT]));
        assert_eq!(killed.reservation(), released, "{concluded}");
        assert_eq!(killed.conflicting(), Ok(()), "{concluded}");
    }
}

/// `operator release` asks the host about every process group a driver
/// recorded and refuses a live one: the operator's attestation may not admit
/// a claim while a recorded writer lives (S1; decision 0108 ruling 3). Once
/// the group is gone the same attestation releases, and a driver that
/// recorded no group is not asked — the v0.13.0 shape's route.
#[test]
fn a_release_refuses_a_live_recorded_group() {
    if !isolated("engine::operator_tests::release_tests::a_release_refuses_a_live_recorded_group") {
        return;
    }
    let live = LiveGroup::new();
    let mut killed = Killed::with_group(false, Some(live.group()));
    killed.concluded();
    assert_eq!(
        killed.conflicting(),
        killed.held(),
        "the recorded group still runs, so the automatic proof holds the worktree"
    );
    let refused = unreleased(killed.released());
    assert_eq!(
        refused,
        Unreleased::refused(Refused::Alive {
            attempt: ATTEMPT.into(),
            group: live.group(),
        }),
        "the release names the live group and writes nothing"
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "the operator's release was refused, and the run's writer lease stands: attempt 'a1' \
             stands, and its process group {} still has members on this host; release only once \
             every process it owned has ended",
            live.group()
        ),
        "the refusal names the live group, not a missing record"
    );
    assert!(killed.standing(), "the refused release sealed nothing");
    assert_eq!(killed.conflicting(), killed.held());
    drop(live);
    killed
        .released()
        .expect("once the group is gone, the operator's release attests");
    assert_eq!(
        killed.reservation(),
        (Vec::<String>::new(), json!([ATTEMPT])),
        "the released attempt is settled, its group no longer consulted"
    );
    assert_eq!(
        killed.conflicting(),
        Ok(()),
        "the operator's attestation releases the worktree"
    );
}

/// 440d's one group slot is asked for a multi-driver record too: the slot is
/// the attempt's, not a driver's, and a live one keeps the worktree held
/// even where every driver recorded no group (S1; decision 0108 ruling 3).
#[test]
fn a_release_asks_440d_s_one_slot_for_a_multi_driver_record() {
    if !isolated(
        "engine::operator_tests::release_tests::a_release_asks_440d_s_one_slot_for_a_multi_driver_record",
    ) {
        return;
    }
    let live = LiveGroup::new();
    let mut killed = Killed::with_group(false, Some(live.group()));
    killed.concluded();
    let reservation = killed.at.join("reservation.json");
    let mut held: Value = serde_json::from_slice(&std::fs::read(&reservation).unwrap()).unwrap();
    let attempt = &mut held["attempts"][ATTEMPT];
    for driver in attempt["drivers"].as_array_mut().unwrap() {
        driver.as_object_mut().unwrap().remove("group");
    }
    attempt["drivers"][0]["site"] = json!("m1");
    attempt["drivers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"site": "m2", "cleanup": "settling"}));
    attempt["group"] = json!(live.group());
    std::fs::write(&reservation, serde_json::to_vec(&held).unwrap()).unwrap();
    let refused = unreleased(killed.released());
    assert_eq!(
        refused,
        Unreleased::refused(Refused::Alive {
            attempt: ATTEMPT.into(),
            group: live.group(),
        }),
        "the recorded slot still runs, so release names it and writes nothing"
    );
    assert!(killed.standing(), "the refused release sealed nothing");
    assert_eq!(killed.conflicting(), killed.held());
    drop(live);
    killed
        .released()
        .expect("once the slot's group is gone, the operator's release attests");
    assert_eq!(killed.conflicting(), Ok(()));
}

/// U8e3's refusals, each by its own cause, nothing journaled and nothing
/// released: an attempt not yet ended, its driver possibly running; one
/// whose every driver is sealed Settled, which a restart recovers; a run
/// whose reservation holds no attempt standing, once released or never
/// reserved; and a host with no protected coordination root.
#[test]
fn a_release_is_refused_by_name_and_releases_nothing() {
    let mut running = Killed::new(false);
    let (refused, length) = (running.released(), running.events().len());
    let not_ended = Unreleased::refused(Refused::Running(ATTEMPT.into()));
    assert_eq!(unreleased(refused), not_ended);
    assert_eq!(
        not_ended.to_string(),
        "the operator's release was refused, and the run's writer lease stands: attempt 'a1' \
         has not ended; release only an attempt that ended, once every process it owned has"
    );
    assert_eq!((running.events().len(), running.standing()), (length, true));
    assert_eq!(running.conflicting(), running.held());

    let mut recoverable = Killed::new(true);
    let refused = unreleased(recoverable.released());
    let recovers = Refused::Recoverable(ATTEMPT.into());
    assert_eq!(refused, Unreleased::refused(recovers));
    assert_eq!(recoverable.events().len(), length);
    assert!(recoverable.standing());

    let mut released = Killed::new(false);
    released.restarted();
    released.released().unwrap();
    let length = released.events().len();
    let unreserved = Refused::Unreserved(released.run());
    assert_eq!(
        unreleased(released.released()),
        Unreleased::refused(unreserved.clone())
    );
    assert_eq!(released.events().len(), length);
    let (_dir, mut never) = engine(single_body(Vec::new()));
    let (run, home) = (never.run_id.clone(), released.home());
    let _stood = Coordinated::at(&home);
    let release = OperatorCommand::Release;
    let refused = operator_command(&mut never.store, &run, release, "operator", REASON);
    let unreserved = Unreleased::refused(Refused::Unreserved(run.clone()));
    assert_eq!(unreleased(refused), unreserved);

    let _stood = Coordinated::unrooted(&home);
    let refused = operator_command(&mut never.store, &run, release, "operator", REASON);
    let unrooted = Unreleased::standing(Unadmitted::Identity(Unknown::Root));
    assert_eq!(unreleased(refused), unrooted);
}

/// Only an attempt that ended indeterminate is the operator's to release.
/// One that ended a success or a failure is refused as certified, and one
/// whose every driver is sealed Settled, once ended, as no restart's to
/// recover either; each by its own words, nothing journaled and nothing
/// released.
#[test]
fn a_release_refuses_a_certified_ending_and_an_ended_settled_attempt() {
    let endings = [
        (
            EventType::EffectSucceeded,
            json!({"result": {"result": "pass"}}),
        ),
        (EventType::EffectFailed, json!({"error": "it failed"})),
    ];
    for (kind, payload) in endings {
        let mut certified = Killed::new(false);
        certified.ended_as(kind, payload);
        let length = certified.events().len();
        let refused = unreleased(certified.released());
        let ended = Unreleased::refused(Refused::Certified(ATTEMPT.into()));
        assert_eq!(refused, ended, "{kind:?}");
        assert_eq!(certified.events().len(), length, "{kind:?}");
        assert!(certified.standing(), "{kind:?}");
        assert_eq!(certified.conflicting(), certified.held(), "{kind:?}");
    }
    assert_eq!(
        Refused::Certified(ATTEMPT.into()).to_string(),
        "attempt 'a1' ended a success or a failure, not indeterminate; release only an attempt \
         that ended indeterminate"
    );

    let mut settled = Killed::new(true);
    settled.concluded();
    let length = settled.events().len();
    let refused = unreleased(settled.released());
    assert_eq!(
        refused,
        Unreleased::refused(Refused::Settled(ATTEMPT.into()))
    );
    assert_eq!(
        refused.to_string(),
        "the operator's release was refused, and the run's writer lease stands: every driver \
         of attempt 'a1' is sealed Settled, so it is not the operator's to release, and it has \
         ended, so resuming the run does not recover it: its reservation stands"
    );
    assert_eq!((settled.events().len(), settled.standing()), (length, true));
}

/// A release accepted on a run the operator has already stopped is not
/// why it stopped: its conclusion cites the accepted stop, its operator
/// and reason, never the release journaled after it.
#[test]
fn a_stop_released_before_it_concludes_cites_the_stop() {
    let mut killed = Killed::new(false);
    killed.restarted();
    let run = killed.run();
    let store = &mut killed.engine.store;
    stop_as(store, &run, "stopper", "stop it").unwrap();
    let commanded = (killed.events().into_iter().rev())
        .find(|event| event.event_type == EventType::OperatorCommanded)
        .unwrap();
    let stop_id = commanded.payload["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    killed.released().unwrap();
    killed.concluded();
    let stopped = killed.events().pop().unwrap();
    assert_eq!(stopped.event_type, EventType::RunStopped);
    let cited = format!("OPERATOR-STOP: operator 'stopper' commanded stop ({stop_id}): stop it");
    assert_eq!(stopped.payload["reason"], json!(cited));
}

/// Decision 0029, U8e3: the release is journaled on the head it was judged
/// on, and released only once journaled. A peer that appends before the
/// command takes its head, and nothing of the release is written; one
/// that appends between the command and its acceptance leaves the command
/// disposed of as a run that moved. Either way the release is refused and
/// the reservation stands, refusing a conflicting run.
#[test]
fn a_peer_that_moves_the_journal_refuses_the_release() {
    for after_the_command in [false, true] {
        let mut killed = Killed::new(false);
        killed.restarted();
        let (length, run) = (killed.events().len(), killed.run());
        let mut turns = 0;
        let peer = move |store: &mut Store| {
            turns += 1;
            if turns == 1 + usize::from(after_the_command) {
                let command = json!({"command_id": "peer", "command": "stop", "args": {},
                                     "operator": "peer"});
                journal(store, &run, EventType::OperatorCommanded, command);
            }
        };
        let refused = unreleased(killed.released_with(peer));
        assert_eq!(refused, Unreleased::refused(Refused::Moved));
        let tail: Vec<_> = killed.events()[length..]
            .iter()
            .map(|event| (event.event_type, event.payload["operator"].clone()))
            .collect();
        let (commanded, rejected) = (EventType::OperatorCommanded, EventType::OperatorRejected);
        let expected = match after_the_command {
            false => vec![(commanded, json!("peer"))],
            true => vec![
                (commanded, json!("operator")),
                (commanded, json!("peer")),
                (rejected, json!("operator")),
            ],
        };
        assert_eq!(tail, expected, "{after_the_command}");
        let last = killed.events().pop().unwrap();
        if after_the_command {
            assert_eq!(last.payload["reason"], Refusal::LostFence.word());
        }
        assert!(killed.standing(), "{after_the_command}");
        assert_eq!(killed.conflicting(), killed.held());
    }
}

/// Nothing but the operator's console may release: the Looper bridge
/// refuses `release` as a command it does not take, journaling the word
/// it was sent.
#[test]
fn the_bridge_refuses_a_release() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = super::super::tests::parked_store(&dir.path().join("bridge.db"), "bridge");
    let (seq, hash) = store.head_hash("bridge").unwrap();
    let wire = super::super::tests::looper("looper-release", "release", seq, &hash);
    let refused = apply_fenced_operator_command(&mut store, "bridge", &wire).unwrap();
    let rejected = store.load("bridge").unwrap().pop().unwrap();
    let refused_by_name = FencedCommandOutcome::Rejected {
        reason: Refusal::CommandNotAllowed.word().into(),
        head_seq: rejected.seq,
        head_hash: rejected.event_hash,
    };
    assert_eq!(refused, refused_by_name);
}

/// R5: a reservation that names a field this build does not know is a newer
/// writer's, even where it also carries a driver group that may still run.
/// The release refuses it with the format advice, to use the build that
/// wrote it, and never tells the operator to re-provision a worktree that
/// newer writer may hold.
#[test]
fn a_release_of_a_newer_builds_reservation_takes_the_format_advice() {
    let live = LiveGroup::new();
    let mut killed = Killed::with_group(false, Some(live.group()));
    let reservation = killed.at.join("reservation.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&reservation).unwrap()).unwrap();
    // The newer writer's field: this build's whole `Reservation` refuses it
    // by the field it does not know, and the view reads it. The record also
    // states a driver group, so the view-only advice would be false about it.
    value["format"] = json!(1);
    std::fs::write(&reservation, serde_json::to_vec(&value).unwrap()).unwrap();
    let refused = unreleased(killed.released());
    assert_eq!(
        refused,
        Unreleased::standing(Unadmitted::Identity(Unknown::Formatted(reservation, 1))),
        "the newer writer's record takes the format advice"
    );
    let said = refused.to_string();
    assert!(
        !said.contains("names no process group"),
        "a record carrying a driver group does not claim it names none: {said}"
    );
    assert!(
        said.contains("use a build that reads it"),
        "the advice is the build that wrote it: {said}"
    );
    drop(live);
}

/// Copy `killed`'s run into a fresh `fs:` journal at `open_root`, rewrite the
/// reservation's `journal` field to its canonical path (as `admission` records
/// via `beside`), and run `OperatorCommand::Release` with `release_journal` as
/// the caller's journal path.
fn release_in_fs_journal(
    killed: &Killed,
    open_root: &Path,
    release_journal: &Path,
) -> (usize, Vec<brokkr_core::envelope::EventEnvelope>) {
    use brokkr_store::ports::EventLog;

    let sqlite_events = killed.engine.store.load(&killed.engine.run_id).unwrap();
    let run_id = killed.engine.run_id.clone();
    let fs_j = crate::engine::tests::fs_journal(open_root);
    let manifest = sqlite_events[0].payload["manifest"].clone();
    fs_j.event_log()
        .create_run_with_events(&run_id, &manifest, &sqlite_events)
        .unwrap();
    let canonical_journal = std::fs::canonicalize(open_root).unwrap();
    let res_path = killed.at.join("reservation.json");
    let mut res_val: Value = serde_json::from_slice(&std::fs::read(&res_path).unwrap()).unwrap();
    res_val["journal"] = json!(canonical_journal.to_string_lossy().as_ref());
    std::fs::write(&res_path, serde_json::to_vec(&res_val).unwrap()).unwrap();

    let outcome = {
        let _stood = Coordinated::at(&killed.home());
        crate::engine::operator::operator_command_in_journal(
            &fs_j,
            Some(release_journal),
            &run_id,
            OperatorCommand::Release,
            "operator",
            REASON,
        )
        .unwrap()
    };
    assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));
    (sqlite_events.len(), fs_j.load_verified(&run_id).unwrap())
}

#[test]
fn port_release_in_journal_attests_live_concluded_and_moved_runs() {
    // 1. Live (non-concluded) indeterminate run: appends [OperatorCommanded, OperatorAccepted].
    let mut killed = Killed::new(false);
    killed.restarted();
    let fs_root = killed.dirs[0].path().join("fs-rel");
    let (before, after) = release_in_fs_journal(&killed, &fs_root, &fs_root);
    assert_eq!(after.len(), before + 2);
    assert_eq!(
        after.last().unwrap().event_type,
        EventType::OperatorAccepted
    );

    // 2. Concluded run with a standing reservation: appends [OperatorCommanded] only.
    let mut killed2 = Killed::new(false);
    killed2.concluded();
    let fs_root2 = killed2.dirs[0].path().join("fs-rel-done");
    let (before2, after2) = release_in_fs_journal(&killed2, &fs_root2, &fs_root2);
    assert_eq!(after2.len(), before2 + 1);
    assert_eq!(
        after2.last().unwrap().event_type,
        EventType::OperatorCommanded
    );
}

/// An event log whose first append fails with `failure`.
struct FailsOnce {
    inner: brokkr_store::ports::FsEventLog,
    failure: std::sync::Mutex<Option<StoreError>>,
}

impl brokkr_store::ports::EventLog for FailsOnce {
    fn create_run(&self, r: &str, m: &Value) -> Result<(), StoreError> {
        self.inner.create_run(r, m)
    }
    fn create_run_with_events(
        &self,
        r: &str,
        m: &Value,
        e: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        self.inner.create_run_with_events(r, m, e)
    }
    fn append_envelopes(
        &self,
        r: &str,
        expected_head: (u64, &str),
        e: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        if let Some(failure) = self.failure.lock().unwrap().take() {
            return Err(failure);
        }
        self.inner.append_envelopes(r, expected_head, e)
    }
    fn head(&self, r: &str) -> Result<(u64, String), StoreError> {
        self.inner.head(r)
    }
    fn read_stream(
        &self,
        r: &str,
        from: u64,
    ) -> Result<Vec<brokkr_core::envelope::EventEnvelope>, StoreError> {
        self.inner.read_stream(r, from)
    }
    fn manifest(&self, r: &str) -> Result<Value, StoreError> {
        self.inner.manifest(r)
    }
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        self.inner.list_run_ids()
    }
    fn import_run_stream(
        &self,
        r: &str,
        m: &Value,
        e: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        self.inner.import_run_stream(r, m, e)
    }
}

/// Release `Killed`'s restarted run through a fresh `fs:` journal whose
/// first append fails with `failure`.
fn released_through(failure: StoreError) -> Result<FencedCommandOutcome, EngineError> {
    use brokkr_store::ports::{EventLog, FsEventLog};

    let mut killed = Killed::new(false);
    killed.restarted();
    let events = killed.engine.store.load(&killed.engine.run_id).unwrap();
    let run = killed.engine.run_id.clone();
    let fs_root = killed.dirs[0].path().join("fs-rel-fails");
    std::fs::create_dir_all(&fs_root).unwrap();
    let log = FsEventLog::open(fs_root.join("runs")).unwrap();
    log.create_run_with_events(&run, &events[0].payload["manifest"], &events)
        .unwrap();
    let failing = FailsOnce {
        inner: log,
        failure: std::sync::Mutex::new(Some(failure)),
    };
    let journal = crate::engine::tests::journal_over(&fs_root, Box::new(failing));
    let canonical_root = std::fs::canonicalize(&fs_root).unwrap();
    let reservation_path = killed.at.join("reservation.json");
    let mut reservation: Value =
        serde_json::from_slice(&std::fs::read(&reservation_path).unwrap()).unwrap();
    reservation["journal"] = json!(canonical_root.to_string_lossy().as_ref());
    std::fs::write(&reservation_path, serde_json::to_vec(&reservation).unwrap()).unwrap();
    let _stood = Coordinated::at(&killed.home());
    crate::engine::operator::operator_command_in_journal(
        &journal,
        Some(&fs_root),
        &run,
        OperatorCommand::Release,
        "operator",
        REASON,
    )
}

#[test]
fn port_release_in_journal_refuses_when_head_moves() {
    let moved = released_through(StoreError::HeadMoved {
        expected_seq: 1,
        found_seq: 2,
    });
    assert_eq!(unreleased(moved), Unreleased::refused(Refused::Moved));
}

#[test]
fn port_release_in_journal_surfaces_a_failed_append() {
    let failed = released_through(StoreError::Io(std::io::Error::other("disk gone")));
    assert!(
        matches!(&failed, Err(EngineError::Store(StoreError::Io(err))) if err.to_string() == "disk gone"),
        "{failed:?}"
    );
}

/// #1659: releasing through a symlink-aliased journal path (as macOS
/// `/var` -> `/private/var` produces) still matches the canonical journal
/// recorded at admission.
#[test]
fn port_release_in_journal_matches_a_symlinked_journal_path() {
    let mut killed = Killed::new(false);
    killed.restarted();
    let (tmp, link_root) = crate::run_lock::tests::symlinked_tempdir();
    let real_root = tmp.path().join("real").join("fs-rel");
    let aliased_root = link_root.join("fs-rel");
    let (before, after) = release_in_fs_journal(&killed, &real_root, &aliased_root);
    assert_ne!(aliased_root, std::fs::canonicalize(&real_root).unwrap());
    assert_eq!(after.len(), before + 2);
    assert_eq!(
        after.last().unwrap().event_type,
        EventType::OperatorAccepted
    );
}

/// #897: a quarantined run whose journal stopped folding (engine marked the
/// attempt `effect/indeterminate` and parked, then a late driver appended
/// `effect/checkpointed` at cursor `Idle`) keeps its unboxed attempt standing,
/// blocking every evidence-protecting admission on the host (#877). `operator
/// release` settles it without folding: journals one `operator/commanded`
/// (no `operator/accepted`), verifies the hash chain, reseals the reservation,
/// leaves the run unfolded, and unblocks both same-worktree and host-wide
/// evidence-protecting admissions. A peer that moves the head during release
/// still refuses with `Refused::Moved` and seals nothing.
#[test]
fn a_quarantined_run_with_late_checkpoints_is_released_and_unblocks_evidence_admission() {
    let mut killed = Killed::unboxed(None);
    killed.quarantine_late_checkpoint();
    let run = killed.run();
    let before = killed.events();
    let expected_fold_err = fold(&before).unwrap_err();
    assert!(
        matches!(
            expected_fold_err,
            brokkr_core::FoldError::OutOfPlace {
                ref event,
                ref cursor,
                ..
            } if event == "EffectCheckpointed" && cursor == "Idle"
        ),
        "must reproduce the #897 fold refusal at Idle: {expected_fold_err}"
    );
    // An acknowledged quarantine still stands until released.
    let (head_seq, head_hash) = killed.engine.store.head_hash(&run).unwrap();
    killed
        .engine
        .store
        .acknowledge_quarantine(
            &run,
            (head_seq, &head_hash),
            brokkr_store::Attribution {
                operator: "operator",
                reason: "looked at late checkpoint",
            },
        )
        .unwrap();
    let other_work = killed.dirs[1].path().join("other-worktree");
    std::fs::create_dir_all(&other_work).unwrap();
    assert_eq!(killed.conflicting(), killed.held());
    assert_eq!(
        protecting_refused(&killed.home(), &other_work),
        Err(Unadmitted::Evidence(Conflict::Unboxed {
            site: "work".into(),
            run: run.clone(),
        })),
        "the standing unboxed attempt refuses every evidence-protecting admission on the host"
    );
    // A peer moving the head before the fenced append still refuses the release.
    let peer_run = run.clone();
    let refused = unreleased(killed.released_with(|store| {
        journal(
            store,
            &peer_run,
            EventType::OperatorRejected,
            json!({"command_id": "peer", "reason": "peer"}),
        );
    }));
    assert_eq!(refused, Unreleased::refused(Refused::Moved));
    assert!(killed.standing(), "a moved head seals nothing");
    let before = killed.events();
    let released = killed.released().expect("quarantined run releases");
    let after = killed.events();
    let head = after.last().unwrap();
    assert_eq!(
        released,
        FencedCommandOutcome::Accepted {
            head_seq: head.seq,
            head_hash: head.event_hash.clone(),
        }
    );
    let tail = &after[before.len()..];
    assert_eq!(tail.len(), 1, "quarantined release appends commanded only");
    assert_eq!(tail[0].event_type, EventType::OperatorCommanded);
    let command_id = tail[0].payload["command_id"].clone();
    assert_eq!(
        tail[0].payload,
        json!({
            "command_id": command_id,
            "command": "release",
            "args": {"reason": REASON},
            "operator": "operator",
        })
    );
    assert_eq!(
        fold(&after).unwrap_err(),
        expected_fold_err,
        "release is no repair: the run remains unfolded at the same fault"
    );
    assert_eq!(
        killed.reservation(),
        (Vec::<String>::new(), json!([ATTEMPT]))
    );
    assert_eq!(protecting_refused(&killed.home(), &other_work), Ok(()));
    let same_work = std::fs::canonicalize(killed.engine.workdir()).unwrap();
    assert_eq!(protecting_refused(&killed.home(), &same_work), Ok(()));
    assert_eq!(
        unreleased(killed.released()),
        Unreleased::refused(Refused::Unreserved(run))
    );
}

/// #897: a quarantined run whose driver still has a live recorded process
/// group is still refused with `Refused::Alive` (nothing written, nothing
/// sealed), and releases once that group ends.
#[test]
fn a_quarantined_run_with_a_live_group_still_refuses_release() {
    if !isolated(
        "engine::operator_tests::release_tests::a_quarantined_run_with_a_live_group_still_refuses_release",
    ) {
        return;
    }
    let live = LiveGroup::new();
    let mut killed = Killed::unboxed(Some(live.group()));
    killed.quarantine_late_checkpoint();
    let before = killed.events().len();
    let refused = unreleased(killed.released());
    assert_eq!(
        refused,
        Unreleased::refused(Refused::Alive {
            attempt: ATTEMPT.into(),
            group: live.group(),
        })
    );
    assert_eq!(
        killed.events().len(),
        before,
        "refused release writes nothing"
    );
    assert!(killed.standing(), "refused release seals nothing");
    drop(live);
    killed
        .released()
        .expect("once the recorded group ends, quarantined release succeeds");
    assert_eq!(killed.events().len(), before + 1);
    assert_eq!(
        killed.events().last().unwrap().event_type,
        EventType::OperatorCommanded
    );
    assert_eq!(
        killed.reservation(),
        (Vec::<String>::new(), json!([ATTEMPT]))
    );
    assert_eq!(killed.conflicting(), Ok(()));
}

/// #897: a quarantined run with a post-terminal late tail (`AfterTerminal`)
/// releases directly without requiring `operator repair` first, appending one
/// `operator/commanded` only (no `operator/accepted`), settling the
/// reservation, and still allowing `operator repair` afterward so the run
/// folds cleanly as `Stopped`.
#[test]
fn a_quarantined_terminal_run_is_released_without_repair_and_can_still_be_repaired() {
    let mut killed = Killed::new(false);
    killed.concluded();
    let run = killed.run();
    let db = killed.engine.store.path().to_path_buf();
    *killed.engine.store = broken(&db, &run);
    assert!(matches!(
        fold(&killed.events()),
        Err(brokkr_core::FoldError::AfterTerminal { .. })
    ));
    let before = killed.events().len();
    killed
        .released()
        .expect("terminal quarantined run releases without prior repair");
    let after = killed.events();
    assert_eq!(after.len(), before + 1);
    assert_eq!(
        after.last().unwrap().event_type,
        EventType::OperatorCommanded
    );
    assert_eq!(
        killed.reservation(),
        (Vec::<String>::new(), json!([ATTEMPT]))
    );
    assert_eq!(killed.conflicting(), Ok(()));
    crate::engine::operator_repair(
        &mut killed.engine.store,
        &run,
        &crate::engine::operator::Repair {
            operator: "operator",
            reason: "keep late tail as evidence",
        },
    )
    .expect("the late tail including the release annotation still repairs cleanly");
    let state = fold(&killed.events()).expect("repaired run folds cleanly");
    assert_eq!(state.run, brokkr_core::fold::Run::Stopped);
}

/// #897: decoupled `DynJournal` (`fs:`) releases a quarantined run with late
/// checkpoints the same way SQLite does: one `operator/commanded` (no
/// `operator/accepted`), hash chain verified without folding, reservation
/// settled.
#[test]
fn port_release_in_journal_attests_quarantined_run() {
    let mut killed = Killed::unboxed(None);
    killed.quarantine_late_checkpoint();
    let fs_root = killed.dirs[0].path().join("fs-rel-quarantined");
    let (before, after) = release_in_fs_journal(&killed, &fs_root, &fs_root);
    assert_eq!(after.len(), before + 1);
    assert_eq!(
        after.last().unwrap().event_type,
        EventType::OperatorCommanded
    );
    assert!(matches!(
        fold(&after),
        Err(brokkr_core::FoldError::OutOfPlace {
            ref event,
            ref cursor,
            ..
        }) if event == "EffectCheckpointed" && cursor == "Idle"
    ));
    assert_eq!(
        killed.reservation(),
        (Vec::<String>::new(), json!([ATTEMPT]))
    );
}
