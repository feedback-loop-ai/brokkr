//! Fix round 0106c3ar1, S1: end-to-end proof at a protected coordination root
//! that re-admitting a lifted probe's token after a contended first hold
//! removes it from `reservation.settled`. If the engine is killed while that
//! probe's tree still lives, `brokkr resume`, `Store::settle_probe_holds` via
//! `reap_probe_holds`, and `operator_settle` all keep its hold standing until
//! the tree is proven settled.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brokkr_store::{CooldownAggregate, QueueRefusal, Store, StoreError};
use time::{Duration, OffsetDateTime};

use super::super::crash::{
    left_probe, own_engine as rooted_engine, reservation_after, spawn_live, wait_for_probe,
};
use super::super::held_instance::{stop_run, unended_attempts};
use super::super::held_wait::{effect_of, held_until, standing};
use super::super::probe_rounds::second_run;
use super::super::*;
use super::{
    claude_first_hold, clock_on_slice, end_saved_hold, plant_grant, plant_peer_lifted_hold,
};
use crate::engine::broker::admission::tests::{acknowledge, reservation_path, Coordinated};
use crate::engine::{operator_settle, EngineError, Settle, SettleRefusal};

const REJOIN_DIR: &str = "BROKKR_1035_REJOIN_DIR";
const REJOIN_RUN: &str = "BROKKR_1035_REJOIN_RUN";

/// The hanging-probe driver bundle shared by parent and child.
fn hanging_lift_bundle(dir: &Path) -> crate::bundle::Bundle {
    let command = driver(
        dir,
        "work",
        &["refuse", "succeed"],
        Probed::HangThenAnswer,
        Some(60),
        "claude",
        "first",
    );
    let mut compiled = compiled(dir, single_body(command));
    compiled.seats.get_mut("work").unwrap().limits = Limits {
        max_attempts: 2,
        timeout_seconds: 30,
    };
    compiled
}

/// Engine child: contends once against run B's standing hold (settling
/// `tok-rejoin`), releases run B's hold on the next slice, re-admits
/// `tok-rejoin`, takes the lifted hold, and hangs inside the probe until
/// killed by the parent.
fn rejoin_engine_child(dir: &Path, run_id: &str) -> ! {
    let _stand = Coordinated::at(&dir.join("home"));
    let compiled = hanging_lift_bundle(dir);
    let mut engine = resume_engine(dir, compiled, run_id);
    engine.cooldown.host = Some(host(dir, 1, 2));
    let journal = engine.store.path().to_path_buf();
    let until = held_until(&engine);
    let t0 = base();
    let now = Arc::new(Mutex::new(t0));
    let peer_run = second_run(dir);

    let res_at = reservation_path(&dir.join("home"), &dir.join("work"), run_id);
    let contended_marker = dir.join("contended.ok");
    let peer_hold: Arc<Mutex<Option<brokkr_store::ProbeHoldId>>> = Arc::new(Mutex::new(None));
    let hold_calls = Arc::new(AtomicUsize::new(0));
    let (slot, calls, db, marker_check) = (
        Arc::clone(&peer_hold),
        Arc::clone(&hold_calls),
        journal.clone(),
        contended_marker.clone(),
    );
    super::super::super::probe::before_hold_here(Some(Box::new(move || {
        let call = calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            let held = plant_peer_lifted_hold(&db, &peer_run, t0, until);
            *slot.lock().unwrap() = Some(held.hold());
        } else {
            assert!(
                marker_check.exists(),
                "second lifted hold reached without proven first-hold contention"
            );
        }
    })));

    let (release_slot, release_db, slice_calls) = (
        Arc::clone(&peer_hold),
        journal.clone(),
        Arc::clone(&hold_calls),
    );
    engine.cooldown.clock = clock_on_slice(&now, true, move |_| {
        assert_eq!(
            slice_calls.load(Ordering::SeqCst),
            1,
            "first lifted hold must have contended before the wait slice"
        );
        let (standing_count, settled) = reservation_after(&res_at);
        assert_eq!(standing_count, 0, "contended hold must release tok-rejoin");
        assert!(
            settled.iter().any(|a| a == "tok-rejoin"),
            "contended first lifted hold must place tok-rejoin in settled: {settled:?}"
        );
        std::fs::write(&contended_marker, b"contended").unwrap();
        end_saved_hold(&release_slot, &release_db, t0 + Duration::seconds(1));
    })
    .0;

    engine.drive().unwrap();
    panic!("the engine child was not killed while its lifted probe lived");
}

/// Assert that another run's probe hold on `claude/first` is refused by A's
/// standing hold, and that `Store::cooldown` reports `CooldownAggregate::Held`.
fn assert_route_held_for_peer(journal: &Path, peer_run: &str, at: OffsetDateTime) {
    let mut store = Store::open(journal).unwrap();
    let agg = store.cooldown("claude", "first", at).unwrap();
    assert!(
        matches!(agg, Some(CooldownAggregate::Held { .. })),
        "expected standing probe hold on claude/first, got {agg:?}"
    );
    let peer_hold = claude_first_hold(peer_run, "peer-check", "peer-probe-1", at);
    let err = store.hold_probe(&peer_hold, at).unwrap_err();
    assert!(
        matches!(err, StoreError::Queue(QueueRefusal::ProbeHoldContended(_))),
        "another run's probe must be refused while A's hold stands, got {err:?}"
    );
}

/// Stop, drive to `run/stopped`, and acknowledge `run_id` so `operator_settle`
/// reaches its live-tree proof check.
fn stop_and_acknowledge(journal: &Path, resumed: &mut Engine) {
    let run_id = resumed.run_id.clone();
    stop_run(journal, &run_id, "stop to test operator settle");
    resumed.drive().unwrap();
    assert_eq!(standing(resumed).0, Status::Stopped);
    let mut store = Store::open(journal).unwrap();
    acknowledge(&mut store, &run_id);
}

#[test]
fn a_readmitted_lifted_probe_killed_while_live_keeps_its_hold_until_settled() {
    let test = "engine::cooldown::tests::lift::lift_rejoin::a_readmitted_lifted_probe_killed_while_live_keeps_its_hold_until_settled";
    if let (Some(dir), Some(run)) = (std::env::var_os(REJOIN_DIR), std::env::var_os(REJOIN_RUN)) {
        rejoin_engine_child(Path::new(&dir), &run.to_string_lossy());
    }
    let Some((dir, home, _stand)) = rooted_engine(test) else {
        return;
    };

    // Run A writes a held wait and receives grant G (token `tok-rejoin`).
    let compiled = hanging_lift_bundle(dir.path());
    let mut seed = super::super::panel::starting_engine(dir.path(), compiled.clone());
    seed.cooldown.host = Some(host(dir.path(), 1, 2));
    let (mut seed, _now) = with_clock(seed);
    seed.drive().unwrap();
    assert_eq!(standing(&seed), (Status::Running, 0));
    let journal = seed.store.path().to_path_buf();
    let run_a = seed.run_id.clone();
    let effect_id = effect_of(&seed);
    let until = held_until(&seed);
    drop(seed);
    plant_grant(&journal, &run_a, &effect_id, 1, "tok-rejoin", until);

    // Child contends with B, re-admits `tok-rejoin`, takes the lifted hold,
    // and dispatches the hanging probe; parent kills it while the probe lives.
    let done = dir.path().join("work.done");
    let pid = dir.path().join("work.pid");
    let mut child = spawn_live(test, dir.path(), &run_a, REJOIN_DIR, REJOIN_RUN);
    wait_for_probe(&mut child, &done, &pid, "the lifted probe");
    assert!(
        dir.path().join("contended.ok").exists(),
        "child must have contended on its first lifted hold before re-admitting"
    );
    child.kill().unwrap();
    child.wait().unwrap();
    let live = left_probe(&pid, "lifted probe");

    assert_eq!(unended_attempts(&journal), ["tok-rejoin"]);

    // Resume A before `until` while the probe tree lives: reap_at_start runs
    // first and must leave A's hold standing; then resume at `until` parks on
    // the unproven probe tree and still leaves A's hold standing.
    let mut resumed = resume_engine(dir.path(), compiled, &run_a);
    resumed.cooldown.host = Some(host(dir.path(), 1, 2));
    resumed.cooldown.clock = Clock::advancing(base() + Duration::seconds(5)).0;
    assert!(matches!(resumed.drive(), Err(EngineError::HeldWait(_))));
    assert_eq!(unended_attempts(&journal), ["tok-rejoin"]);
    let res_at = reservation_path(&home, &dir.path().join("work"), &run_a);
    let (standing_count, settled) = reservation_after(&res_at);
    assert_eq!(standing_count, 1, "tok-rejoin must stand in attempts");
    assert!(
        !settled.iter().any(|a| a == "tok-rejoin"),
        "re-admitted tok-rejoin must not remain in settled: {settled:?}"
    );
    resumed.cooldown.clock = Clock::advancing(until + Duration::seconds(1)).0;
    resumed.drive().unwrap();
    assert!(
        park_reason(&resumed).contains("did not prove its process tree gone"),
        "unexpected park: {}",
        park_reason(&resumed)
    );
    assert_eq!(unended_attempts(&journal), ["tok-rejoin"]);

    // Direct reaper pass (`settle_probe_holds` via `reap_probe_holds`) leaves
    // the hold standing, and another run's probe sees the route held.
    let observed = crate::engine::broker::observed();
    resumed.reap_probe_holds(&observed).unwrap();
    assert_eq!(unended_attempts(&journal), ["tok-rejoin"]);
    let peer_check = second_run(dir.path());
    assert_route_held_for_peer(&journal, &peer_check, base() + Duration::seconds(5));
    // Operator's settle refuses while X's tree lives and leaves the hold standing.
    stop_and_acknowledge(&journal, &mut resumed);
    drop(resumed);
    let ask = Settle {
        reason: "verify live probe refused",
        operator: "operator",
    };
    let mut store = Store::open(&journal).unwrap();
    let err = operator_settle(&mut store, &run_a, &ask).unwrap_err();
    assert!(
        matches!(err, EngineError::SettleRefused(SettleRefusal::Live(_))),
        "operator_settle must refuse live probe tree, got {err:?}"
    );
    assert_eq!(unended_attempts(&journal), ["tok-rejoin"]);

    // Once X's probe tree dies and is proven settled, operator_settle ends the hold.
    drop(live);
    operator_settle(&mut store, &run_a, &ask).expect("dead probe tree settles");
    assert!(unended_attempts(&journal).is_empty());
    let after = until + Duration::seconds(60);
    assert_eq!(store.cooldown("claude", "first", after).unwrap(), None);
}
