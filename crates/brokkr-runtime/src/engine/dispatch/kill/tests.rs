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
    assert!(receives_attempt_deadline(&prefixed));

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

    let target = Instant::now() + Duration::from_secs(4);
    let mut input = json!({"prompt": "hi"});
    attach_attempt_deadline(&mut input, Some(target));
    assert!(input[ATTEMPT_DEADLINE_MONO_MS].as_u64().is_some());

    let mut untouched = json!({"prompt": "hi"});
    attach_attempt_deadline(&mut untouched, None);
    assert!(untouched.get(ATTEMPT_DEADLINE_MONO_MS).is_none());

    let mut non_object = json!(null);
    attach_attempt_deadline(&mut non_object, Some(target));
    assert_eq!(non_object, json!(null));
}

#[test]
fn spawn_site_delivers_deadline_only_in_opencode_start_input_and_never_in_child_env() {
    use std::os::unix::fs::PermissionsExt;

    use brokkr_protocol::adapter_data::ATTEMPT_DEADLINE_MONO_MS;
    use brokkr_protocol::process::instant_from_monotonic_ms;
    use serde_json::json;

    use super::SpawnDeadline;
    use crate::engine::{
        dispatch::spawn_site_by,
        tests::{bundle, single_body},
        SiteSpawn,
    };

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("budget-env.txt");
    let fake_brokkr = dir.path().join("fake-brokkr");
    std::fs::write(
        &fake_brokkr,
        format!(
            "#!/bin/sh\nprintf '%s' \"${{BROKKR_ATTEMPT_BUDGET_MS:-unset}}\" > '{}'\n",
            out.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake_brokkr, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bundle = bundle(dir.path(), single_body(vec![]));

    for (driver, expects_input_deadline) in [("opencode", true), ("claude", false), ("exec", false)]
    {
        let spawn = SiteSpawn::inherit(vec![
            fake_brokkr.display().to_string(),
            "driver".into(),
            driver.into(),
        ]);
        let (proc, input) = spawn_site_by(
            &bundle,
            &spawn,
            &json!({"prompt": "go"}),
            dir.path(),
            SpawnDeadline::After(Duration::from_millis(3200)),
            None,
        )
        .unwrap();
        let watchdog = proc.deadline().expect("armed watchdog deadline");
        if expects_input_deadline {
            let encoded = input[ATTEMPT_DEADLINE_MONO_MS]
                .as_u64()
                .expect("opencode Start input must carry attempt_deadline_mono_ms");
            let decoded = instant_from_monotonic_ms(encoded);
            let drift = watchdog
                .max(decoded)
                .saturating_duration_since(watchdog.min(decoded));
            assert!(
                drift < Duration::from_millis(50),
                "opencode Start input deadline must match watchdog instant (drift {drift:?})"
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
