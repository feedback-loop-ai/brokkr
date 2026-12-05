//! Hermetic spawn tests verifying that `brokkr-drivers` propagates bounded
//! concurrency hints and Linux CPU affinity caps to spawned seat processes
//! (#1572).

use std::io::Read;
use std::process::Stdio;

use crate::env_guard::EnvGuard;
use crate::hands::cpu::{
    CARGO_BUILD_JOBS_ENV, EFFECTIVE_CPUS_ENV, MAX_CPUS_ENV, RUST_TEST_THREADS_ENV,
};

use super::spawn_harness;

#[test]
fn spawn_harness_propagates_bounded_concurrency_hints_and_respects_overrides() {
    let mut env = EnvGuard::lock();
    env.set(MAX_CPUS_ENV, "1");
    env.remove(RUST_TEST_THREADS_ENV);
    env.remove(CARGO_BUILD_JOBS_ENV);

    let script =
        r#"printf '%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS""#;
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];

    // Unset RUST_TEST_THREADS / CARGO_BUILD_JOBS receive the bounded cap.
    let mut child = spawn_harness(&command, ".", Stdio::null(), Stdio::piped(), &[], &[]).unwrap();
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(stdout, "1|1|1");

    // Pre-set RUST_TEST_THREADS is preserved while unset CARGO_BUILD_JOBS is capped.
    let mut child = spawn_harness(
        &command,
        ".",
        Stdio::null(),
        Stdio::piped(),
        &[(RUST_TEST_THREADS_ENV, "5")],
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
    assert_eq!(overridden, "1|5|1");
}

#[cfg(target_os = "linux")]
#[test]
fn spawn_harness_narrows_linux_child_cpu_affinity_under_max_cpus() {
    let mut env = EnvGuard::lock();
    env.set(MAX_CPUS_ENV, "1");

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
    assert_eq!(EFFECTIVE_CPUS_ENV, "BROKKR_EFFECTIVE_CPUS");
}
