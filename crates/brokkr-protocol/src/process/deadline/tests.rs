//! An absolute deadline is met at its instant (fix rounds 0106b1r6, D1,
//! and 0106b1r9, E1), and one whose monotonic instant has passed is never
//! spawned (the return of fix round 0106b1r12), including one that passes
//! while the caller's clock is read; a watchdog suspended between a wait's
//! sample and that wait kills within one 10 ms slice of its resuming, past
//! its target or short of it, for a length and an absolute deadline alike
//! (fix rounds 0106b1r13, M1, and 0106b1r15, M2).

use std::cell::Cell;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use super::{
    instant_to_mono_ms_at, wait_until, Arm, By, Deadline, ForkDeadlineError, ForkedDeadline,
    MonoInstant,
};
use crate::process::tests::command;
use crate::process::{DriverProcess, SpawnEnv, SpawnError};

/// A driver whose monotonic instant had already passed at the fork is not
/// spawned, though the caller's clock still finds thirty seconds left: the
/// fork reads the instant its kill is carried on as well as the caller's
/// clock, and refuses once either has passed.
#[test]
fn a_driver_whose_instant_passed_before_the_fork_is_never_spawned() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let left = || Some(Duration::from_secs(30));
    let by = By {
        kill: Instant::now(),
        left: &left,
    };
    let refused = DriverProcess::spawn_by(
        &command(&format!("touch {}", marker.display())),
        dir.path(),
        by,
        &SpawnEnv::Inherit,
    )
    .err()
    .expect("a driver past its instant was spawned");
    assert!(matches!(refused, SpawnError::Late { .. }), "{refused:?}");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!marker.exists(), "the driver ran");
}

/// The monotonic instant passes while the fork reads the caller's clock,
/// which still finds thirty seconds left: on an injected monotonic clock,
/// the callback moves it past the instant, so the fork's monotonic read,
/// taken after the callback, finds it passed and arms nothing; the same
/// callback that leaves the clock short of it arms the instant. Removal
/// control: read the monotonic clock before the callback, and the first
/// fork arms. No wall time is waited (fix round 0106b1r14, M2).
#[test]
fn an_instant_that_passes_while_the_callers_clock_is_read_arms_nothing() {
    let base_inst = Instant::now();
    let kill = base_inst + Duration::from_secs(1);
    let short = Ok(ForkedDeadline::At {
        kill,
        armed: Duration::from_secs(30),
    });
    for (read_takes, armed) in [
        (2000, Err(ForkDeadlineError::Late)),
        (1000, Err(ForkDeadlineError::Late)),
        (999, short),
    ] {
        let clock = Cell::new(Duration::ZERO);
        let left = || {
            clock.set(Duration::from_millis(read_takes));
            Some(Duration::from_secs(30))
        };
        let by = By { kill, left: &left };
        assert_eq!(
            Arm::By(by).at_fork_on(
                || base_inst + clock.get(),
                || panic!("Arm::By must not sample CLOCK_MONOTONIC at fork"),
            ),
            armed
        );
    }
}

/// A watchdog for `deadline`, armed at `base` on an injected monotonic
/// clock, suspended for `paused` once, after its `pausing`th wait's sample
/// and before that wait, whose every wait on its disarm channel times out
/// and moves the clock by the wait: whether it killed, each wait it asked
/// for, and the clock at its end.
fn watched_through_a_pause(
    target: MonoInstant,
    base: MonoInstant,
    (pausing, paused): (usize, Duration),
) -> (bool, Vec<Duration>, Duration) {
    let clock = Cell::new(Duration::ZERO);
    let mut waits = Vec::new();
    let mut pauses = 0;
    let killed = wait_until(
        target,
        MonoInstant::saturating_duration_since,
        || {
            pauses += 1;
            if pauses == pausing {
                clock.set(clock.get() + paused);
            }
        },
        || base.saturating_add(clock.get()),
        |wait| {
            waits.push(wait);
            clock.set(clock.get() + wait);
            Err(RecvTimeoutError::Timeout)
        },
    );
    (killed, waits, clock.get())
}

/// A target one second after `base`.
fn at_one_second(base: MonoInstant) -> MonoInstant {
    base.saturating_add(Duration::from_secs(1))
}

/// A thread suspended after a wait's sample and before that wait, until the
/// clock is past the target, waits out only the one slice it sampled once
/// it resumes, and kills within one 10 ms slice of the pause's end.
/// Removal control: hand the wait the whole remainder, as before, and the
/// resumed thread waits that remainder out past the target, the kill
/// landing a whole second after the pause's end.
#[test]
fn a_watchdog_suspended_after_its_sample_past_its_target_kills_within_one_slice() {
    let base = MonoInstant::from_duration(Duration::from_secs(100));
    let ms = Duration::from_millis;
    let first = watched_through_a_pause(at_one_second(base), base, (1, ms(2000)));
    assert_eq!(first, (true, vec![ms(10)], ms(2010)));
    let third = watched_through_a_pause(at_one_second(base), base, (3, ms(2000)));
    assert_eq!(third, (true, vec![ms(10), ms(10), ms(10)], ms(2030)));
}

/// A thread suspended short of the target, or a watchdog never suspended,
/// waits in slices of at most 10 ms, reading the clock on every wake, and
/// kills at the first wake at or past the target: exactly at it, or within
/// one slice of it where a suspension leaves less than a slice.
#[test]
fn a_watchdog_suspended_short_of_its_target_kills_within_one_slice_of_it() {
    let base = MonoInstant::from_duration(Duration::from_secs(100));
    let ms = Duration::from_millis;
    let paused = watched_through_a_pause(at_one_second(base), base, (1, ms(950)));
    assert_eq!(paused, (true, vec![ms(10); 5], ms(1000)));
    let paused = watched_through_a_pause(at_one_second(base), base, (1, ms(995)));
    assert_eq!(paused, (true, vec![ms(10)], ms(1005)));
    let never = watched_through_a_pause(at_one_second(base), base, (0, Duration::ZERO));
    assert_eq!(never, (true, vec![ms(10); 100], ms(1000)));
}

/// A disarm the channel holds when it is looked at ends the watch without
/// a kill, even once the target has passed.
#[test]
fn a_disarmed_watchdog_never_kills() {
    let base = MonoInstant::from_duration(Duration::from_secs(100));
    let disarmed = wait_until(
        base,
        MonoInstant::saturating_duration_since,
        || {},
        || base,
        |_| Ok(()),
    );
    assert!(!disarmed);
    let base_inst = Instant::now();
    for signal in [Ok(()), Err(RecvTimeoutError::Disconnected)] {
        assert!(!wait_until(
            base_inst,
            Instant::saturating_duration_since,
            || {},
            || base_inst,
            |_| signal,
        ));
    }
    let clock = Cell::new(Duration::ZERO);
    let killed_inst = wait_until(
        base_inst + Duration::from_millis(20),
        Instant::saturating_duration_since,
        || {},
        || base_inst + clock.get(),
        |wait| {
            clock.set(clock.get() + wait);
            Err(RecvTimeoutError::Timeout)
        },
    );
    assert!(killed_inst);
    assert_eq!(clock.get(), Duration::from_millis(20));
}

/// F2 + round-10 review:
/// - `Arm::After` checks overflow before fork without freezing the kill; it
///   arms after spawn and pipe setup with one `CLOCK_MONOTONIC` sample, so the
///   post-spawn budget is not shortened by fork/setup delay and the watchdog
///   and `deadline_mono_ms` share that exact instant to the millisecond.
/// - `Arm::By` carries `by.kill` verbatim on `Instant` without re-deriving
///   from a second clock; encoding `At` to `CLOCK_MONOTONIC` ms samples
///   `CLOCK_MONOTONIC` before `Instant::now()` so any pause never shifts the
///   child's deadline past `by.kill`.
#[test]
fn armed_deadline_samples_clock_once_and_matches_watchdog_kill_to_the_ms() {
    let fork_mono = MonoInstant::from_duration(Duration::from_millis(50_000));
    let forked = Arm::After(Duration::from_millis(2_500))
        .at_fork_on(Instant::now, || fork_mono)
        .expect("checking 2.5 s before fork succeeds");
    assert_eq!(forked, ForkedDeadline::After(Duration::from_millis(2_500)));

    // Simulate 400 ms spent in fork + pipe setup before the watchdog arms.
    let post_spawn_mono = fork_mono.saturating_add(Duration::from_millis(400));
    let arm_calls = Cell::new(0u32);
    let mono_now = || {
        let n = arm_calls.get();
        arm_calls.set(n + 1);
        // Any second sample would jump 500 ms later (simulating deschedule).
        post_spawn_mono.saturating_add(Duration::from_millis(500 * u64::from(n)))
    };
    let deadline = forked.arm_on(mono_now);
    assert_eq!(
        arm_calls.get(),
        1,
        "arming After must sample the clock once"
    );
    assert_eq!(deadline.mono_ms(), 52_900);
    let Deadline::Mono { kill, armed } = deadline else {
        panic!("expected Deadline::Mono");
    };
    assert_eq!(armed, Duration::from_millis(2_500));
    assert_eq!(deadline.armed(), Duration::from_millis(2_500));

    // Run the watchdog on a ticking clock from post-spawn arming and verify it
    // gets the full 2.5 s post-spawn budget and kills at the exact encoded ms.
    let (killed, _, elapsed) = watched_through_a_pause(kill, post_spawn_mono, (0, Duration::ZERO));
    assert!(killed);
    assert_eq!(elapsed, Duration::from_millis(2_500));
    assert_eq!(
        post_spawn_mono.saturating_add(elapsed).as_millis(),
        deadline.mono_ms(),
        "encoded deadline must equal the watchdog kill instant to the millisecond"
    );

    // Arm::By carries by.kill verbatim (never re-derived from a second clock).
    let base_inst = Instant::now();
    let by_kill = base_inst + Duration::from_secs(1);
    let left = || Some(Duration::from_secs(1));
    let by = By {
        kill: by_kill,
        left: &left,
    };
    let forked_by = Arm::By(by)
        .at_fork_on(
            || base_inst + Duration::from_millis(250),
            || panic!("Arm::By must not sample CLOCK_MONOTONIC at fork"),
        )
        .expect("arming By with 750 ms left succeeds");
    let armed_by = forked_by.arm_on(|| panic!("arming By must not sample CLOCK_MONOTONIC"));
    assert_eq!(
        armed_by,
        Deadline::At {
            kill: by_kill,
            armed: Duration::from_secs(1),
        }
    );
    assert_eq!(armed_by.armed(), Duration::from_secs(1));
    assert_eq!(instant_to_mono_ms_at(by_kill, fork_mono, base_inst), 51_000);
    assert_eq!(
        instant_to_mono_ms_at(by_kill, fork_mono, base_inst + Duration::from_millis(250)),
        50_750,
        "a pause between mono and instant reads must never push the encoded deadline past by.kill"
    );
    // Past At deadline yields None from remaining_with_drain.
    let past_at = Deadline::At {
        kill: base_inst
            .checked_sub(Duration::from_secs(1))
            .unwrap_or(base_inst),
        armed: Duration::ZERO,
    };
    if base_inst.checked_sub(Duration::from_secs(1)).is_some() {
        assert_eq!(past_at.remaining_with_drain(Duration::ZERO), None);
    }
}

/// F3: A timeout whose sum overflows the host monotonic clock (including
/// `limits.timeout_seconds: u64::MAX`) is refused as a typed `SpawnError`
/// before any child is forked.
#[test]
fn overflowing_timeout_is_refused_before_any_fork() {
    let base_mono = MonoInstant::from_duration(Duration::from_secs(10));
    // Exact u64::MAX ms boundary succeeds; +1 ms overflows; u64::MAX s overflows.
    let max_ms = Duration::from_millis(u64::MAX);
    let at_zero = MonoInstant::from_duration(Duration::ZERO);
    assert_eq!(
        at_zero.checked_add(max_ms).map(MonoInstant::as_millis),
        Some(u64::MAX)
    );
    assert_eq!(
        MonoInstant::from_duration(Duration::from_millis(1)).checked_add(max_ms),
        None
    );
    assert_eq!(base_mono.checked_add(Duration::from_secs(u64::MAX)), None);

    assert_eq!(
        Arm::After(Duration::from_secs(u64::MAX)).at_fork_on(Instant::now, || base_mono),
        Err(ForkDeadlineError::Overflow { seconds: u64::MAX })
    );

    // Live spawn refuses with typed SpawnError::DeadlineOverflow and forks no child.
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("forked");
    let cmd = command(&format!("touch {}", marker.display()));
    let refused = DriverProcess::spawn(
        &cmd,
        dir.path(),
        Some(Duration::from_secs(u64::MAX)),
        &SpawnEnv::Inherit,
    )
    .err()
    .expect("overflowing timeout must be refused");
    assert!(
        matches!(
            &refused,
            SpawnError::DeadlineOverflow { command: named, seconds }
                if *named == cmd.join(" ") && *seconds == u64::MAX
        ),
        "unexpected error: {refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "refused to spawn driver {}: its 18446744073709551615s timeout puts its deadline past what this host's clock can represent",
            cmd.join(" ")
        )
    );
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !marker.exists(),
        "overflowing timeout must not fork a child"
    );
}

#[test]
fn monotonic_deadline_decoding_preserves_instant_and_bounds() {
    use super::{
        instant_from_monotonic_ms, instant_from_monotonic_ms_at, timespec_to_duration,
        MAX_DEADLINE_HORIZON_MS,
    };

    assert_eq!(timespec_to_duration(-5, -1), Duration::ZERO);
    assert_eq!(
        timespec_to_duration(0, 999_999),
        Duration::from_nanos(999_999)
    );
    assert_eq!(
        timespec_to_duration(0, 1_500_000_000),
        Duration::from_nanos(999_999_999)
    );
    assert_eq!(
        MonoInstant::from_duration(timespec_to_duration(12, 345_678_901)).as_millis(),
        12_345
    );
    assert_eq!(
        MonoInstant::from_duration(timespec_to_duration(i64::MAX, 0)).as_millis(),
        u64::MAX
    );

    let now = Instant::now();
    assert_eq!(
        instant_from_monotonic_ms_at(12_500, now, 10_000),
        now + Duration::from_millis(2_500)
    );
    assert_eq!(instant_from_monotonic_ms_at(10_000, now, 10_000), now);
    assert_eq!(instant_from_monotonic_ms_at(9_500, now, 10_000), now);
    assert_eq!(
        instant_from_monotonic_ms_at(u64::MAX, now, 10_000),
        now + Duration::from_millis(MAX_DEADLINE_HORIZON_MS)
    );

    // Live round-trip recovers the same monotonic instant even after a delay.
    let target_ms = MonoInstant::now().as_millis() + 3_000;
    let expected = Instant::now() + Duration::from_secs(3);
    std::thread::sleep(Duration::from_millis(40));
    let decoded = instant_from_monotonic_ms(target_ms);
    let drift = expected
        .max(decoded)
        .saturating_duration_since(expected.min(decoded));
    assert!(
        drift < Duration::from_millis(50),
        "round-trip monotonic deadline drifted by {drift:?}"
    );
}

#[test]
fn driver_process_exposes_its_watchdog_deadline_mono_ms() {
    let dir = tempfile::tempdir().unwrap();
    let without =
        DriverProcess::spawn(&command("true"), dir.path(), None, &SpawnEnv::Inherit).unwrap();
    assert_eq!(without.deadline_mono_ms(), None);
    drop(without.run_attempt("test", "e", "a", "work", serde_json::json!({}), |_| {}));

    let before = MonoInstant::now().as_millis();
    let with_after = DriverProcess::spawn(
        &command("true"),
        dir.path(),
        Some(Duration::from_secs(5)),
        &SpawnEnv::Inherit,
    )
    .unwrap();
    let after_spawn = MonoInstant::now().as_millis();
    let dl = with_after.deadline_mono_ms().expect("armed deadline");
    assert!(dl >= before + 5_000);
    assert!(dl <= after_spawn + 5_000);
    // Reading deadline_mono_ms() again after a pause returns the exact same sample.
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(with_after.deadline_mono_ms(), Some(dl));
    drop(with_after.run_attempt("test", "e", "a", "work", serde_json::json!({}), |_| {}));

    let before_by = MonoInstant::now().as_millis();
    let kill = Instant::now() + Duration::from_secs(4);
    let left = || Some(Duration::from_secs(4));
    let with_by = DriverProcess::spawn_by(
        &command("true"),
        dir.path(),
        By { kill, left: &left },
        &SpawnEnv::Inherit,
    )
    .unwrap();
    let after_by = MonoInstant::now().as_millis();
    let dl_by = with_by.deadline_mono_ms().expect("armed By deadline");
    assert!(dl_by >= before_by + 3_900);
    assert!(dl_by <= after_by + 4_050);
    drop(with_by.run_attempt("test", "e", "a", "work", serde_json::json!({}), |_| {}));
}

#[test]
fn only_opencode_adapter_kind_receives_attempt_deadline() {
    use crate::adapter_data::AdapterKind;

    for kind in AdapterKind::ALL {
        assert_eq!(
            kind.receives_attempt_deadline(),
            *kind == AdapterKind::Opencode,
            "{kind:?}"
        );
    }
}
