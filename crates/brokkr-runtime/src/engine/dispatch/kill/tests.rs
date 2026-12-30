//! A probe's kill is its deadline's own instant (fix round 0106b1r9, E1).

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use brokkr_protocol::process::MonoInstant;
use time::OffsetDateTime;

use super::{ProbeDeadline, Unbounded};

/// Fix round 0106b1r10, H4: a timeout the monotonic clock cannot carry is
/// refused in its own words, where the unchecked add panicked.
#[test]
fn a_timeout_past_the_clock_is_refused_by_name_not_added() {
    let start = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1_000);
    let length = Duration::from_secs(u64::MAX);
    let refused = ProbeDeadline::begun(MonoInstant::now(), start, length).unwrap_err();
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
    let began = MonoInstant::now();
    let start = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1_000);
    let deadline = ProbeDeadline::begun(began, start, Duration::from_secs(2)).unwrap();
    assert_eq!(deadline.ends, start + time::Duration::seconds(2));
    assert_eq!(deadline.kill, began.saturating_add(Duration::from_secs(2)));
    // Each reading of the engine's clock comes 700 ms after the last.
    let reads = AtomicI64::new(0);
    let now = || start + time::Duration::milliseconds(700 * reads.fetch_add(1, Ordering::SeqCst));
    let left = || deadline.left(now());
    let by = deadline.watched(&left);
    assert_eq!((by.left)(), Some(Duration::from_secs(2)));
    assert_eq!((by.left)(), Some(Duration::from_millis(1_300)));
    assert_eq!(by.kill, began.saturating_add(Duration::from_secs(2)));
    assert_eq!((by.left)(), Some(Duration::from_millis(600)));
    assert_eq!((by.left)(), None);
    assert_eq!(by.kill, deadline.kill);
}

#[test]
fn only_opencode_driver_spawns_match_attempt_deadline_delivery() {
    use brokkr_protocol::adapter_data::ATTEMPT_DEADLINE_MONO_MS;
    use brokkr_protocol::native_controls::{Origin, Segment};
    use brokkr_protocol::process::SpawnEnv;
    use serde_json::json;

    use super::{attach_attempt_deadline, receives_attempt_deadline};
    use crate::engine::SiteSpawn;

    let opencode = SiteSpawn::inherit(
        ["brokkr", "driver", "opencode", "--", "-m", "m"]
            .map(str::to_owned)
            .to_vec(),
    );
    assert!(receives_attempt_deadline(&opencode));

    let prefixed = hands_prefixed(&["bwrap", "--"], &["brokkr", "driver", "opencode"]);
    assert!(receives_attempt_deadline(&prefixed));
    assert_eq!(
        prefixed.driver_launch(),
        &[
            "brokkr".to_owned(),
            "driver".to_owned(),
            "opencode".to_owned()
        ]
    );

    // Truncated argv shorter than its leading Hands prefix returns an empty launch slice safely.
    let truncated = SiteSpawn {
        argv: vec!["bwrap".into()],
        env: SpawnEnv::Inherit,
        rewalk: None,
        refusal: None,
        segments: vec![Segment::new(
            Origin::Hands,
            &["bwrap".into(), "--".into(), "extra".into()],
        )],
        record: None,
        serving: None,
        class: None,
        charter: None,
        egress: None,
    };
    assert!(truncated.driver_launch().is_empty());
    assert!(!receives_attempt_deadline(&truncated));
    assert!(prefixed.extras().is_empty());

    for argv in [
        ["brokkr", "driver", "claude"].map(str::to_owned).to_vec(),
        ["brokkr", "driver", "codex"].map(str::to_owned).to_vec(),
        ["brokkr", "driver", "dsh"].map(str::to_owned).to_vec(),
        ["brokkr", "driver", "agy"].map(str::to_owned).to_vec(),
        ["brokkr", "driver", "pi"].map(str::to_owned).to_vec(),
        ["brokkr", "driver", "qoder"].map(str::to_owned).to_vec(),
        ["brokkr", "driver", "exec", "--", "true"]
            .map(str::to_owned)
            .to_vec(),
        ["/bin/true"].map(str::to_owned).to_vec(),
    ] {
        let other = SiteSpawn::inherit(argv);
        assert!(
            !receives_attempt_deadline(&other),
            "only opencode may receive the attempt deadline: {:?}",
            other.argv
        );
    }

    let mut input = json!({"prompt": "hi"});
    attach_attempt_deadline(&mut input, Some(42_500));
    assert_eq!(input[ATTEMPT_DEADLINE_MONO_MS].as_u64(), Some(42_500));

    let mut untouched = json!({"prompt": "hi"});
    attach_attempt_deadline(&mut untouched, None);
    assert!(untouched.get(ATTEMPT_DEADLINE_MONO_MS).is_none());

    let mut non_object = json!(null);
    attach_attempt_deadline(&mut non_object, Some(42_500));
    assert_eq!(non_object, json!(null));
}

fn fake_driver_script(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("fake-brokkr");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn driver_spawn(script: &std::path::Path, driver: &str) -> crate::engine::SiteSpawn {
    crate::engine::SiteSpawn::inherit(vec![
        script.display().to_string(),
        "driver".into(),
        driver.into(),
    ])
}

fn hands_prefixed(prefix: &[&str], launch: &[&str]) -> crate::engine::SiteSpawn {
    use brokkr_protocol::native_controls::{Origin, Segment};

    let words = |items: &[&str]| {
        items
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    crate::engine::SiteSpawn::of(vec![
        Segment::new(Origin::Hands, &words(prefix)),
        Segment::new(Origin::Authored, &words(launch)),
    ])
}

#[test]
fn spawn_site_delivers_deadline_only_in_opencode_start_input_and_never_in_child_env() {
    use brokkr_protocol::adapter_data::ATTEMPT_DEADLINE_MONO_MS;
    use serde_json::json;

    use super::SpawnDeadline;
    use crate::engine::{
        dispatch::spawn_site_by,
        tests::{bundle, single_body},
    };

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("budget-env.txt");
    let fake_brokkr = fake_driver_script(
        dir.path(),
        &format!(
            "printf '%s' \"${{BROKKR_ATTEMPT_BUDGET_MS:-unset}}\" > '{}'",
            out.display()
        ),
    );
    let bundle = bundle(dir.path(), single_body(vec![]));

    for (driver, expects_input_deadline) in [("opencode", true), ("claude", false), ("exec", false)]
    {
        let spawn = driver_spawn(&fake_brokkr, driver);
        let (proc, input) = spawn_site_by(
            &bundle,
            &spawn,
            &json!({"prompt": "go"}),
            dir.path(),
            SpawnDeadline::After(Duration::from_millis(3200)),
            None,
        )
        .unwrap();
        let watchdog_ms = proc.deadline_mono_ms().expect("armed watchdog deadline");
        if expects_input_deadline {
            let encoded = input[ATTEMPT_DEADLINE_MONO_MS]
                .as_u64()
                .expect("opencode Start input must carry attempt_deadline_mono_ms");
            assert_eq!(
                encoded, watchdog_ms,
                "opencode Start input deadline must equal watchdog instant to the millisecond"
            );
        } else {
            assert!(
                input.get(ATTEMPT_DEADLINE_MONO_MS).is_none(),
                "{driver} Start input must not carry attempt_deadline_mono_ms"
            );
        }
        let _ = proc.run_attempt("test", "e", "a", "work", input, |_| {});
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "unset",
            "{driver} child environment must never carry BROKKR_ATTEMPT_BUDGET_MS"
        );
    }
}

/// F3: An authored `limits.timeout_seconds: 18446744073709551615` (`u64::MAX`)
/// reaching `spawn_site` through `Deadline::bound()` returns a typed refusal
/// and forks no child.
#[test]
fn spawn_site_refuses_overflowing_timeout_before_any_fork() {
    use serde_json::json;

    use crate::engine::{
        dispatch::{deadline::Deadline, spawn_site},
        tests::{bundle, single_body},
    };

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("forked");
    let fake_brokkr = fake_driver_script(dir.path(), &format!("touch '{}'", marker.display()));
    let bundle = bundle(dir.path(), single_body(vec![]));
    let spawn = driver_spawn(&fake_brokkr, "opencode");
    let bound = Deadline::seat(u64::MAX).bound();
    let err = spawn_site(
        &bundle,
        &spawn,
        &json!({"prompt": "go"}),
        dir.path(),
        bound,
        None,
    )
    .err()
    .expect("overflowing timeout must refuse before fork");
    assert!(
        err.contains("18446744073709551615s timeout puts its deadline past what this host's clock can represent"),
        "unexpected refusal: {err}"
    );
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !marker.exists(),
        "overflowing timeout must not fork a child"
    );
}

#[test]
fn the_muse_lock_deadline_precedes_the_attempt_watchdog() {
    use brokkr_protocol::adapter_data::MUSE_LOCK_DEADLINE;
    use serde_json::json;
    use std::time::UNIX_EPOCH;

    use super::SpawnDeadline;

    let launch = |name| {
        crate::engine::SiteSpawn::inherit(
            ["brokkr", "driver", name, "--"].map(str::to_owned).to_vec(),
        )
    };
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

#[test]
fn seal_lock_reads_the_driver_launch_behind_a_hands_prefix() {
    use brokkr_protocol::adapter_data::MUSE_LOCK_DEADLINE;
    use serde_json::json;
    use std::time::UNIX_EPOCH;

    use super::SpawnDeadline;

    let prefixed = hands_prefixed(&["bwrap", "--"], &["brokkr", "driver", "muse"]);
    let before = UNIX_EPOCH.elapsed().unwrap().as_millis();
    let mut input = json!({});
    SpawnDeadline::After(Duration::from_secs(2)).seal_lock(&prefixed, &mut input);
    let after = UNIX_EPOCH.elapsed().unwrap().as_millis();
    let sealed = u128::from(
        input[MUSE_LOCK_DEADLINE]
            .as_u64()
            .expect("prefixed muse launch must seal the lock deadline"),
    );
    assert!((before + 1_900..=after + 1_900).contains(&sealed));
}

#[test]
fn spawn_site_delivers_the_muse_lock_deadline_into_start_input() {
    use brokkr_protocol::adapter_data::MUSE_LOCK_DEADLINE;
    use serde_json::json;
    use std::time::UNIX_EPOCH;

    use super::SpawnDeadline;
    use crate::engine::{
        dispatch::spawn_site_by,
        tests::{bundle, single_body},
    };

    let dir = tempfile::tempdir().unwrap();
    let fake_brokkr = fake_driver_script(dir.path(), "exit 0");
    let bundle = bundle(dir.path(), single_body(vec![]));
    let spawn = driver_spawn(&fake_brokkr, "muse");
    let before = UNIX_EPOCH.elapsed().unwrap().as_millis();
    let (proc, input) = spawn_site_by(
        &bundle,
        &spawn,
        &json!({"prompt": "go"}),
        dir.path(),
        SpawnDeadline::After(Duration::from_secs(2)),
        None,
    )
    .unwrap();
    let after = UNIX_EPOCH.elapsed().unwrap().as_millis();
    let sealed = u128::from(
        input[MUSE_LOCK_DEADLINE]
            .as_u64()
            .expect("muse Start input must carry muse_lock_deadline"),
    );
    assert!((before + 1_900..=after + 1_900).contains(&sealed));
    let _ = proc.run_attempt("test", "e", "a", "work", input, |_| {});
}
