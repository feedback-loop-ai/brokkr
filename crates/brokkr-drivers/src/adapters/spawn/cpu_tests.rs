//! Hermetic spawn tests verifying that `brokkr-drivers` propagates bounded
//! concurrency hints, enforces Linux CPU affinity caps, and fails closed on
//! invalid `BROKKR_MAX_CPUS` or affinity errors (#1572).

use std::io::Read;
use std::process::{Command, Stdio};

use crate::env_guard::EnvGuard;
use crate::hands::cpu::{CpuBudget, CpuBudgetError};

use super::{spawn_harness, spawned_with, Unstarted};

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

    // Pre-set RUST_TEST_THREADS and PYTEST_XDIST_AUTO_NUM_WORKERS are preserved
    // while unset CARGO_BUILD_JOBS is capped.
    let mut child = spawn_harness(
        &command,
        ".",
        Stdio::null(),
        Stdio::piped(),
        &[
            ("RUST_TEST_THREADS", "5"),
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
    assert_eq!(overridden, "1|5|1|3");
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
        cmd.args(["-c", &format!("touch '{}'", marker.display())]);
        cmd
    };

    // Invalid BROKKR_MAX_CPUS refuses spawn via Unstarted::CpuBudget.
    let invalid = spawned_with(
        make_cmd(),
        Stdio::null(),
        Stdio::piped(),
        |_| {
            Err(CpuBudgetError::InvalidMaxCpusEnv {
                value: "0".to_string(),
            })
        },
        |budget, spawn| budget.with_affinity(spawn),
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
    let affinity_err = spawned_with(
        make_cmd(),
        Stdio::null(),
        Stdio::piped(),
        |_| Ok(budget),
        |_, _| {
            Err(CpuBudgetError::Affinity {
                cpus: vec![0],
                source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, "EPERM"),
            })
        },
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
