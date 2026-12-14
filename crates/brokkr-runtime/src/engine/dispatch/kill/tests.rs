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
fn spawn_deadline_overlays_attempt_budget_only_for_model_driver_inherited_envs() {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;

    use brokkr_protocol::process::{SpawnEnv, ATTEMPT_BUDGET_MS_ENV};

    use super::SpawnDeadline;
    use crate::engine::SiteSpawn;

    let opencode_argv = ["brokkr", "driver", "opencode", "--", "-m", "m"].map(str::to_owned);
    let mut opencode = SiteSpawn::inherit(opencode_argv.to_vec());
    let after = SpawnDeadline::After(Duration::from_millis(4500));

    // Inherit -> InheritWith with BROKKR_ATTEMPT_BUDGET_MS.
    assert_eq!(
        after.env_for(&opencode),
        Some(SpawnEnv::InheritWith(BTreeMap::from([(
            ATTEMPT_BUDGET_MS_ENV.to_owned(),
            "4500".to_owned(),
        )])))
    );

    // InheritWith preserves existing keys and overwrites any stale budget.
    opencode.env = SpawnEnv::InheritWith(BTreeMap::from([
        ("BROKKR_MAX_CPUS".to_owned(), "2".to_owned()),
        (ATTEMPT_BUDGET_MS_ENV.to_owned(), "999999".to_owned()),
    ]));
    assert_eq!(
        after.env_for(&opencode),
        Some(SpawnEnv::InheritWith(BTreeMap::from([
            ("BROKKR_MAX_CPUS".to_owned(), "2".to_owned()),
            (ATTEMPT_BUDGET_MS_ENV.to_owned(), "4500".to_owned()),
        ])))
    );

    // InheritOverlay preserves non-UTF-8 entries alongside BROKKR_ATTEMPT_BUDGET_MS.
    let raw = OsStr::from_bytes(b"raw-\xff-val").to_os_string();
    opencode.env = SpawnEnv::InheritOverlay(BTreeMap::from([(OsString::from("RAW"), raw.clone())]));
    assert_eq!(
        after.env_for(&opencode),
        Some(SpawnEnv::InheritOverlay(BTreeMap::from([
            (OsString::from("RAW"), raw),
            (
                OsString::from(ATTEMPT_BUDGET_MS_ENV),
                OsString::from("4500"),
            ),
        ])))
    );

    // Exact environments are never mutated.
    opencode.env = SpawnEnv::Exactly(BTreeMap::new());
    assert_eq!(after.env_for(&opencode), None);
    opencode.env = SpawnEnv::ExactlyOs(BTreeMap::new());
    assert_eq!(after.env_for(&opencode), None);
}

#[test]
fn spawn_deadline_by_and_dispatch_filtering_gate_attempt_budget() {
    use brokkr_protocol::native_controls::{Origin, Segment};
    use brokkr_protocol::process::{SpawnEnv, ATTEMPT_BUDGET_MS_ENV};
    use std::collections::BTreeMap;

    use super::SpawnDeadline;
    use crate::engine::SiteSpawn;

    let after = SpawnDeadline::After(Duration::from_millis(4500));

    // Prefixed opencode spawn (leading Origin::Hands segment) still matches.
    let prefixed = SiteSpawn {
        argv: ["bwrap", "--", "brokkr", "driver", "opencode"]
            .map(str::to_owned)
            .to_vec(),
        env: SpawnEnv::Inherit,
        rewalk: None,
        refusal: None,
        segments: vec![
            Segment::new(Origin::Hands, &["bwrap".into(), "--".into()]),
            Segment::new(
                Origin::Authored,
                &["brokkr".into(), "driver".into(), "opencode".into()],
            ),
        ],
        record: None,
        serving: None,
        class: None,
        charter: None,
    };
    assert!(matches!(
        after.env_for(&prefixed),
        Some(SpawnEnv::InheritWith(map)) if map.get(ATTEMPT_BUDGET_MS_ENV).map(String::as_str) == Some("4500")
    ));

    // SpawnDeadline::By uses the shorter of engine-clock left and monotonic remaining, and None once past.
    let began = Instant::now();
    let start = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1_000);
    let probe = ProbeDeadline::begun(began, start, Duration::from_secs(10)).unwrap();
    let active_now = || start + time::Duration::seconds(7);
    let by_active = SpawnDeadline::By {
        deadline: probe,
        now: &active_now,
    };
    let Some(SpawnEnv::InheritWith(map)) = by_active.env_for(&prefixed) else {
        panic!("active By deadline must supply opencode attempt budget");
    };
    let ms: u64 = map[ATTEMPT_BUDGET_MS_ENV].parse().unwrap();
    assert!(ms > 0 && ms <= 3000, "expected <= 3000ms, got {ms}");

    let late_now = || start + time::Duration::seconds(11);
    let by_late = SpawnDeadline::By {
        deadline: probe,
        now: &late_now,
    };
    assert_eq!(by_late.env_for(&prefixed), None);

    // Other model drivers also receive the attempt budget; exec and raw commands receive none.
    let claude = SiteSpawn::inherit(["brokkr", "driver", "claude"].map(str::to_owned).to_vec());
    assert_eq!(
        after.env_for(&claude),
        Some(SpawnEnv::InheritWith(BTreeMap::from([(
            ATTEMPT_BUDGET_MS_ENV.to_owned(),
            "4500".to_owned(),
        )])))
    );
    for argv in [
        ["brokkr", "driver", "exec", "--", "true"]
            .map(str::to_owned)
            .to_vec(),
        ["/bin/true"].map(str::to_owned).to_vec(),
    ] {
        let other = SiteSpawn::inherit(argv);
        assert_eq!(after.env_for(&other), None);
    }
}

#[test]
fn spawned_delivers_attempt_budget_env_to_model_drivers_and_not_to_exec() {
    use std::os::unix::fs::PermissionsExt;

    use brokkr_protocol::process::ATTEMPT_BUDGET_MS_ENV;

    use super::SpawnDeadline;
    use crate::engine::SiteSpawn;

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("budget.txt");
    let fake_brokkr = dir.path().join("fake-brokkr");
    std::fs::write(
        &fake_brokkr,
        format!(
            "#!/bin/sh\nprintf '%s' \"${{{ATTEMPT_BUDGET_MS_ENV}:-unset}}\" > '{}'\n",
            out.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake_brokkr, std::fs::Permissions::from_mode(0o755)).unwrap();

    for (driver, expected) in [("opencode", "3200"), ("exec", "unset")] {
        let spawn = SiteSpawn::inherit(vec![
            fake_brokkr.display().to_string(),
            "driver".into(),
            driver.into(),
        ]);
        let proc = crate::engine::dispatch::spawned_for_test(
            &spawn,
            dir.path(),
            SpawnDeadline::After(Duration::from_millis(3200)),
        )
        .unwrap();
        let _ = proc.run_attempt("test", "e", "a", "work", serde_json::json!({}), |_| {});
        assert_eq!(std::fs::read_to_string(&out).unwrap(), expected, "{driver}");
    }
}
