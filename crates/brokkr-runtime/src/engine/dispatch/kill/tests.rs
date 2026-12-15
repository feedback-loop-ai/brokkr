//! A probe's kill is its deadline's own instant (fix round 0106b1r9, E1).

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use time::OffsetDateTime;

use super::{ProbeDeadline, Unbounded};

/// Fix round 0106b1r10, H4: a timeout the monotonic clock cannot carry is
/// refused in its own words, where the unchecked add panicked.
#[test]
fn a_timeout_past_the_clock_is_refused_by_name_not_added() {
    let start = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1_000);
    let length = Duration::from_secs(u64::MAX);
    let refused = ProbeDeadline::begun(Instant::now(), start, length).unwrap_err();
    assert_eq!(refused, Unbounded { seconds: u64::MAX });
    assert_eq!(
        refused.to_string(),
        "its 18446744073709551615s timeout puts its deadline past what this host's clock can \
         represent, so nothing was held or dispatched"
    );
}

/// A pause between the fork's reading of the engine's clock and the
/// watchdog's arming moves nothing: the kill is the instant the probe took
/// as it began, whatever the clock read since, and only what the fork
/// found left, the length the kill's words name, shrinks with it.
#[test]
fn a_pause_between_the_clock_samples_leaves_the_kill_at_the_deadline() {
    let began = Instant::now();
    let start = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1_000);
    let deadline = ProbeDeadline::begun(began, start, Duration::from_secs(2)).unwrap();
    assert_eq!(deadline.ends, start + time::Duration::seconds(2));
    assert_eq!(deadline.kill, began + Duration::from_secs(2));
    // Each reading of the engine's clock comes 700 ms after the last.
    let reads = AtomicI64::new(0);
    let now = || start + time::Duration::milliseconds(700 * reads.fetch_add(1, Ordering::SeqCst));
    let left = || deadline.left(now());
    let by = deadline.watched(&left);
    assert_eq!((by.left)(), Some(Duration::from_secs(2)));
    assert_eq!((by.left)(), Some(Duration::from_millis(1_300)));
    assert_eq!(by.kill, began + Duration::from_secs(2));
    assert_eq!((by.left)(), Some(Duration::from_millis(600)));
    assert_eq!((by.left)(), None);
    assert_eq!(by.kill, deadline.kill);
}

#[test]
fn the_muse_lock_deadline_precedes_the_attempt_watchdog() {
    use brokkr_protocol::adapter_data::MUSE_LOCK_DEADLINE;
    use serde_json::json;
    use std::time::UNIX_EPOCH;

    use super::SpawnDeadline;

    let launch = |name| ["brokkr", "driver", name, "--"].map(str::to_string);
    let elapsed_ms = || UNIX_EPOCH.elapsed().unwrap().as_millis();
    let mut input = json!({});
    let timeout = SpawnDeadline::After(Duration::from_secs(2));
    timeout.seal_lock(&launch("pi"), &mut input);
    assert_eq!(input, json!({}));

    let before = elapsed_ms();
    timeout.seal_lock(&launch("muse"), &mut input);
    let after = elapsed_ms();
    let sealed = u128::from(input[MUSE_LOCK_DEADLINE].as_u64().unwrap());
    assert!((before + 1_900..=after + 1_900).contains(&sealed));
}
