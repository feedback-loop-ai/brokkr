//! An absolute deadline is met at its instant (fix rounds 0106b1r6, D1,
//! and 0106b1r9, E1), and one whose monotonic instant has passed is never
//! spawned (the return of fix round 0106b1r12), including one that passes
//! while the caller's clock is read; a watchdog suspended between a wait's
//! sample and that wait kills within one 10 ms slice of its resuming, past
//! its target or short of it, for a length and an absolute deadline alike
//! (fix rounds 0106b1r13, M1, and 0106b1r15, M2).

use std::cell::Cell;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use super::{wait_until, Arm, By, Deadline, ForkDeadlineError, MonoInstant};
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
        kill: MonoInstant::now(),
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
    let base = MonoInstant::from_duration(Duration::from_secs(100));
    let kill = base.saturating_add(Duration::from_secs(1));
    let short = Ok(Deadline {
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
            Arm::By(by).at_fork_on(|| base.saturating_add(clock.get())),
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
    for signal in [Ok(()), Err(RecvTimeoutError::Disconnected)] {
        assert!(!wait_until(base, || {}, || base, |_| signal));
    }
}

/// F2 + G1 + F3:
/// - `Arm::After` samples `CLOCK_MONOTONIC` once at the fork and computes one
///   checked target (`kill`), carried verbatim to the watchdog and
///   `deadline_mono_ms` with no second addition or post-fork saturation.
/// - `Arm::By` carries `by.kill` verbatim on `CLOCK_MONOTONIC` after checking
///   representability, without re-deriving from a second clock.
#[test]
fn armed_deadline_samples_clock_once_and_matches_watchdog_kill_to_the_ms() {
    let fork_mono = MonoInstant::from_duration(Duration::from_millis(50_000));
    let calls = Cell::new(0u32);
    let mono_now = || {
        let n = calls.get();
        calls.set(n + 1);
        // Any second sample would jump 500 ms later (simulating deschedule).
        fork_mono.saturating_add(Duration::from_millis(500 * u64::from(n)))
    };
    let deadline = Arm::After(Duration::from_millis(2_500))
        .at_fork_on(mono_now)
        .expect("resolving 2.5 s at fork succeeds");
    assert_eq!(calls.get(), 1, "resolving After must sample the clock once");
    assert_eq!(deadline.mono_ms(), 52_500);
    assert_eq!(
        MonoInstant::from_millis(deadline.mono_ms()),
        deadline.kill,
        "decoded deadline must equal the watchdog instant without reading a second clock"
    );
    assert_eq!(deadline.armed(), Duration::from_millis(2_500));

    // Whether the watchdog starts immediately at fork or 400 ms later after
    // pipe setup, it kills at the exact single checked target (`52_500 ms`).
    let (killed, _, elapsed) =
        watched_through_a_pause(deadline.kill, fork_mono, (0, Duration::ZERO));
    assert!(killed);
    assert_eq!(elapsed, Duration::from_millis(2_500));
    assert_eq!(
        fork_mono.saturating_add(elapsed),
        MonoInstant::from_millis(deadline.mono_ms()),
        "encoded and decoded deadline must equal the watchdog kill instant to the millisecond"
    );
    let post_spawn_mono = fork_mono.saturating_add(Duration::from_millis(400));
    let (killed_after_delay, _, elapsed_after_delay) =
        watched_through_a_pause(deadline.kill, post_spawn_mono, (0, Duration::ZERO));
    assert!(killed_after_delay);
    assert_eq!(elapsed_after_delay, Duration::from_millis(2_100));
    assert_eq!(
        post_spawn_mono.saturating_add(elapsed_after_delay),
        MonoInstant::from_millis(deadline.mono_ms()),
        "post-fork delay must not shift or desync the checked watchdog target"
    );

    // Arm::By carries by.kill verbatim on CLOCK_MONOTONIC (one sample, no conversion).
    let by_kill = fork_mono.saturating_add(Duration::from_secs(1));
    let left = || Some(Duration::from_secs(1));
    let by = By {
        kill: by_kill,
        left: &left,
    };
    let by_calls = Cell::new(0u32);
    let armed_by = Arm::By(by)
        .at_fork_on(|| {
            by_calls.set(by_calls.get() + 1);
            fork_mono.saturating_add(Duration::from_millis(250))
        })
        .expect("arming By with 750 ms left succeeds");
    assert_eq!(
        by_calls.get(),
        1,
        "Arm::By must sample CLOCK_MONOTONIC once"
    );
    assert_eq!(
        armed_by,
        Deadline {
            kill: by_kill,
            armed: Duration::from_secs(1),
        }
    );
    assert_eq!(armed_by.armed(), Duration::from_secs(1));
    assert_eq!(armed_by.mono_ms(), 51_000);
    assert_eq!(
        MonoInstant::from_millis(armed_by.mono_ms()),
        by_kill,
        "At path must encode and decode to the exact watchdog instant from one sample"
    );
    // Past deadline yields None from remaining_with_drain.
    let past = Deadline {
        kill: MonoInstant::from_duration(Duration::ZERO),
        armed: Duration::ZERO,
    };
    if MonoInstant::now() > MonoInstant::from_duration(Duration::ZERO) {
        assert_eq!(past.remaining_with_drain(Duration::ZERO), None);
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
        Arm::After(Duration::from_secs(u64::MAX)).at_fork_on(|| base_mono),
        Err(ForkDeadlineError::Overflow { seconds: u64::MAX })
    );

    // Exact u64::MAX ms boundary on a controlled clock with a delay after validation:
    // the single checked target stays exact (`u64::MAX` ms) with no second addition
    // or silent saturation; advancing the clock by 1 ms before fork refuses before fork.
    let max_fit_from_base = Duration::from_millis(u64::MAX - 10_000);
    let clock = Cell::new(base_mono);
    let reads = Cell::new(0u32);
    let boundary = Arm::After(max_fit_from_base)
        .at_fork_on(|| {
            reads.set(reads.get() + 1);
            let now = clock.get();
            // Simulate 500 ms fork/setup delay after this sample.
            clock.set(now.saturating_add(Duration::from_millis(500)));
            now
        })
        .expect("exact u64::MAX ms boundary must succeed");
    assert_eq!(reads.get(), 1, "one checked target must sample clock once");
    assert_eq!(boundary.kill, MonoInstant::from_millis(u64::MAX));
    assert_eq!(boundary.mono_ms(), u64::MAX);
    assert_eq!(
        MonoInstant::from_millis(boundary.mono_ms()),
        boundary.kill,
        "wire ms and watchdog target must stay identical at the u64::MAX boundary"
    );
    assert_eq!(boundary.armed(), max_fit_from_base);

    // After the clock advances by 1 ms (e.g., delay between an earlier check and
    // the fork), the same timeout exceeds u64::MAX ms and refuses before fork.
    let delayed_base = base_mono.saturating_add(Duration::from_millis(1));
    assert_eq!(
        Arm::After(max_fit_from_base).at_fork_on(|| delayed_base),
        Err(ForkDeadlineError::Overflow {
            seconds: max_fit_from_base.as_secs(),
        })
    );
    let one_ms_over = max_fit_from_base + Duration::from_millis(1);
    assert_eq!(
        Arm::After(one_ms_over).at_fork_on(|| base_mono),
        Err(ForkDeadlineError::Overflow {
            seconds: one_ms_over.as_secs(),
        })
    );

    // Arm::By with an unrepresentable kill (> u64::MAX ms) also refuses before fork.
    let left_30s = || Some(Duration::from_secs(30));
    let unrepresentable_by = By {
        kill: MonoInstant::from_duration(Duration::from_secs(u64::MAX)),
        left: &left_30s,
    };
    assert_eq!(
        Arm::By(unrepresentable_by).at_fork_on(|| base_mono),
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
    use super::timespec_to_duration;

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

    let base = MonoInstant::from_millis(10_000);
    assert_eq!(
        MonoInstant::from_millis(12_500).saturating_duration_since(base),
        Duration::from_millis(2_500)
    );
    assert_eq!(
        MonoInstant::from_millis(10_000).saturating_duration_since(base),
        Duration::ZERO
    );
    assert_eq!(
        MonoInstant::from_millis(9_500).saturating_duration_since(base),
        Duration::ZERO
    );
    assert_eq!(
        base.saturating_sub(Duration::from_millis(500)),
        MonoInstant::from_millis(9_500)
    );
    assert_eq!(
        base.saturating_sub(Duration::from_millis(20_000)),
        MonoInstant::from_millis(0)
    );

    // G2: No 7-day clamp on decode; an 8-day authored timeout decodes to the
    // exact watchdog instant, and u64::MAX ms decodes verbatim.
    let eight_days = Duration::from_secs(8 * 24 * 60 * 60);
    let armed = Arm::After(eight_days)
        .at_fork_on(|| base)
        .expect("8-day timeout must be representable");
    assert_eq!(
        MonoInstant::from_millis(armed.mono_ms()),
        base.saturating_add(eight_days),
        "8-day timeout must decode to the exact watchdog instant without clamping"
    );
    assert_eq!(MonoInstant::from_millis(u64::MAX).as_millis(), u64::MAX);

    // Live round-trip recovers the exact same CLOCK_MONOTONIC instant even
    // across a pause between reads.
    let target_ms = MonoInstant::now().as_millis() + 3_000;
    let first = MonoInstant::from_millis(target_ms);
    std::thread::sleep(Duration::from_millis(40));
    let second = MonoInstant::from_millis(target_ms);
    assert_eq!(first, second);
    assert_eq!(first.as_millis(), target_ms);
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

    let kill = MonoInstant::now().saturating_add(Duration::from_secs(4));
    let left = || Some(Duration::from_secs(4));
    let with_by = DriverProcess::spawn_by(
        &command("true"),
        dir.path(),
        By { kill, left: &left },
        &SpawnEnv::Inherit,
    )
    .unwrap();
    let dl_by = with_by.deadline_mono_ms().expect("armed By deadline");
    assert_eq!(dl_by, kill.as_millis());
    // Reading deadline_mono_ms() again after a pause returns the exact same instant.
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(with_by.deadline_mono_ms(), Some(kill.as_millis()));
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
