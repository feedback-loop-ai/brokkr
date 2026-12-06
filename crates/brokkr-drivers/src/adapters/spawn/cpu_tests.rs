//! Hermetic spawn tests verifying that `brokkr-drivers` propagates bounded
//! concurrency hints, enforces Linux CPU affinity caps, and fails closed on
//! invalid `BROKKR_MAX_CPUS` or affinity errors (#1572).

use std::io::Read;
use std::process::{Command, Stdio};

use crate::env_guard::EnvGuard;
use crate::hands::cpu::{CpuBudget, CpuBudgetError};

use super::{run_with_cpu_budget, spawn_harness, Unstarted};

#[test]
fn spawn_harness_propagates_bounded_concurrency_hints_and_respects_overrides() {
    let mut env = EnvGuard::lock();
    env.set("BROKKR_MAX_CPUS", "1");
    env.remove("RUST_TEST_THREADS");
    env.remove("CARGO_BUILD_JOBS");
    env.remove("PYTEST_XDIST_AUTO_NUM_WORKERS");

    let script = r#"printf '%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS""#;
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];

    // Unset concurrency hints all receive the bounded cap.
    let mut child = spawn_harness(&command, ".", Stdio::null(), Stdio::piped(), &[], &[]).unwrap();
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(stdout, "1|1|1|1");

    // Pre-set numeric hints above BROKKR_EFFECTIVE_CPUS are clamped down to the
    // effective budget (never left higher than BROKKR_EFFECTIVE_CPUS), while
    // non-numeric overrides are preserved and unset hints receive the cap.
    let mut child = spawn_harness(
        &command,
        ".",
        Stdio::null(),
        Stdio::piped(),
        &[
            ("RUST_TEST_THREADS", "auto"),
            ("CARGO_BUILD_JOBS", "5"),
            ("PYTEST_XDIST_AUTO_NUM_WORKERS", "3"),
        ],
        &[],
    )
    .unwrap();
    let mut overridden = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut overridden)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(overridden, "1|auto|1|1");
}

#[test]
fn spawned_with_clamps_engine_populated_hints_under_stricter_driver_budget() {
    let mut env = EnvGuard::lock();
    // Simulate engine-populated hints for a 4-CPU seat budget.
    env.set("BROKKR_MAX_CPUS", "4");
    env.set("BROKKR_EFFECTIVE_CPUS", "4");
    env.set("RUST_TEST_THREADS", "4");
    env.set("CARGO_BUILD_JOBS", "4");
    env.set("PYTEST_XDIST_AUTO_NUM_WORKERS", "4");

    let script = r#"printf '%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS""#;
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Driver detects a stricter 1-CPU budget (e.g. tighter cgroup quota): all
    // engine-populated hints must clamp down to 1 alongside BROKKR_EFFECTIVE_CPUS.
    let mut child = run_with_cpu_budget(
        cmd,
        |_| CpuBudget::detect(Some(1)),
        |budget, spawn| budget.with_affinity(spawn),
        crate::process::spawned::spawn,
    )
    .unwrap();
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(stdout, "1|1|1|1");
}

#[cfg(target_os = "linux")]
#[test]
fn spawn_harness_narrows_linux_child_cpu_affinity_under_max_cpus() {
    let mut env = EnvGuard::lock();
    env.set("BROKKR_MAX_CPUS", "1");

    let script = r#"awk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status"#;
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];
    let mut child = spawn_harness(&command, ".", Stdio::null(), Stdio::piped(), &[], &[]).unwrap();
    let mut cpus = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut cpus)
        .unwrap();
    assert!(child.wait().unwrap().success());
    let list = cpus.trim();
    assert!(
        list.parse::<usize>().is_ok(),
        "expected a single pinned CPU id, got {list:?}"
    );
}

#[test]
fn spawned_with_fails_closed_on_invalid_budget_or_affinity_error() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("must_not_run");
    let make_cmd = || {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", r#"touch "$MARKER""#])
            .env("MARKER", &marker);
        cmd
    };

    // Invalid BROKKR_MAX_CPUS refuses spawn via Unstarted::CpuBudget.
    let invalid = run_with_cpu_budget(
        make_cmd(),
        |_| {
            Err(CpuBudgetError::InvalidMaxCpusEnv {
                value: "0".to_string(),
            })
        },
        |budget, spawn| budget.with_affinity(spawn),
        crate::process::spawned::spawn,
    )
    .unwrap_err();
    assert!(matches!(
        &invalid,
        Unstarted::CpuBudget(CpuBudgetError::InvalidMaxCpusEnv { value }) if value == "0"
    ));
    assert_eq!(
        invalid.to_string(),
        "could not apply CPU budget: BROKKR_MAX_CPUS must be an integer >= 1, got '0'"
    );
    assert!(!marker.exists());

    // Affinity failure refuses spawn via Unstarted::CpuBudget without running child.
    let budget = CpuBudget::detect(Some(1)).unwrap();
    let affinity_err = run_with_cpu_budget(
        make_cmd(),
        |_| Ok(budget.clone()),
        |_, _| {
            Err(CpuBudgetError::Affinity {
                cpus: vec![0],
                source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, "EPERM"),
            })
        },
        crate::process::spawned::spawn,
    )
    .unwrap_err();
    assert!(matches!(
        &affinity_err,
        Unstarted::CpuBudget(CpuBudgetError::Affinity { cpus, source })
            if cpus == &[0] && source.kind() == std::io::ErrorKind::PermissionDenied
    ));
    assert_eq!(
        affinity_err.to_string(),
        "could not apply CPU budget: could not bind CPU affinity to CPUs 0: EPERM"
    );
    assert!(!marker.exists());
}

#[test]
fn spawn_fed_in_model_seat_enforces_max_cpus_hints_and_affinity() {
    use super::spawn_fed_in;

    let mut env = EnvGuard::lock();
    env.set("BROKKR_MAX_CPUS", "1");
    env.set("RUST_TEST_THREADS", "8");
    env.remove("CARGO_BUILD_JOBS");
    env.remove("PYTEST_XDIST_AUTO_NUM_WORKERS");

    let script = if cfg!(target_os = "linux") {
        r#"printf '%s|%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS" "$(awk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status)""#
    } else {
        r#"printf '%s|%s|%s|%s|nonlinux' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS""#
    };
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];
    let mut fed = spawn_fed_in(&command, "", (".", &[]), &[]).unwrap();
    let mut stdout = String::new();
    fed.take_stdout().read_to_string(&mut stdout).unwrap();
    let (status, _stderr) = fed
        .conclude(super::FoldDisposition::ObservedOutcome)
        .unwrap();
    assert!(status.success());

    let parts: Vec<&str> = stdout.split('|').collect();
    assert_eq!(parts.len(), 5, "unexpected stdout: {stdout:?}");
    assert_eq!(&parts[..4], &["1", "1", "1", "1"]);
    if cfg!(target_os = "linux") {
        assert!(
            parts[4].trim().parse::<usize>().is_ok(),
            "expected model child pinned to 1 Linux CPU, got {:?}",
            parts[4]
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn observed_version_in_narrows_linux_cpu_affinity_and_fails_closed() {
    use super::observed_version_in;

    let mut env = EnvGuard::lock();
    env.set("BROKKR_MAX_CPUS", "1");
    env.set("RUST_TEST_THREADS", "8");
    env.remove("CARGO_BUILD_JOBS");
    env.remove("PYTEST_XDIST_AUTO_NUM_WORKERS");

    let dir = tempfile::tempdir().unwrap();
    let out_file = dir.path().join("probe.txt");
    let out_str = out_file.to_string_lossy().into_owned();
    let script = r#"printf '%s|%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS" "$(awk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status)" > "$OUT"; printf 'codex-cli 0.153.4\n'"#;
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];

    let version = observed_version_in(&command, ".", &[("OUT", out_str.as_str())]);
    assert_eq!(version.as_deref(), Some("0.153.4"));

    let observed = std::fs::read_to_string(&out_file).unwrap();
    let parts: Vec<&str> = observed.split('|').collect();
    assert_eq!(parts.len(), 5, "unexpected probe output: {observed:?}");
    assert_eq!(&parts[..4], &["1", "1", "1", "1"]);
    assert!(
        parts[4].trim().parse::<usize>().is_ok(),
        "expected version probe (spawned::output) pinned to 1 Linux CPU, got {:?}",
        parts[4]
    );

    // Invalid BROKKR_MAX_CPUS fails closed in observed_version_in without running the probe.
    let marker = dir.path().join("probe_must_not_run");
    let marker_str = marker.to_string_lossy().into_owned();
    let marker_cmd = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        r#"touch "$MARKER"; printf 'codex-cli 0.153.4\n'"#.to_string(),
    ];
    env.set("BROKKR_MAX_CPUS", "0");
    assert_eq!(
        observed_version_in(&marker_cmd, ".", &[("MARKER", marker_str.as_str())]),
        None
    );
    assert!(!marker.exists());

    // Affinity narrowing failure on spawned::output fails closed without running child.
    env.set("BROKKR_MAX_CPUS", "1");
    let budget = CpuBudget::detect(Some(1)).unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", r#"touch "$MARKER""#])
        .env("MARKER", &marker);
    let err = run_with_cpu_budget(
        cmd,
        |_| Ok(budget),
        |_, _| {
            Err(CpuBudgetError::Affinity {
                cpus: vec![0],
                source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, "EPERM"),
            })
        },
        crate::process::spawned::output,
    )
    .unwrap_err();
    assert!(matches!(
        &err,
        Unstarted::CpuBudget(CpuBudgetError::Affinity { cpus, source })
            if cpus == &[0] && source.kind() == std::io::ErrorKind::PermissionDenied
    ));
    assert!(!marker.exists());
}
