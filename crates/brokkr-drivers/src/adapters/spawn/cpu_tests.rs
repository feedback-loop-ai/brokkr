//! Hermetic spawn tests verifying that `brokkr-drivers` propagates bounded
//! concurrency hints, enforces Linux CPU affinity caps, and fails closed on
//! invalid `BROKKR_MAX_CPUS` or affinity errors (#1572).

use std::io::Read;
use std::process::{Command, Stdio};

use crate::env_guard::EnvGuard;
use crate::hands::cpu::{CpuBudget, CpuBudgetError};

use super::cpu::{budgeted_output_with, budgeted_succeeds_with};
use super::{
    budgeted_output, budgeted_succeeds, observed_version_with, run_with_cpu_budget, spawn_harness,
    Unstarted, VersionProbeCommand, VersionProbeLimits,
};

fn read_child_stdout(mut child: crate::process::spawned::Spawned) -> String {
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert!(child.wait().unwrap().success());
    stdout
}

fn lock_single_cpu_env() -> EnvGuard {
    let mut env = EnvGuard::lock();
    env.set("BROKKR_MAX_CPUS", "1");
    env.set("RUST_TEST_THREADS", "8");
    env.remove("CARGO_BUILD_JOBS");
    env.remove("PYTEST_XDIST_AUTO_NUM_WORKERS");
    env
}

fn hints_and_affinity_script() -> &'static str {
    if cfg!(target_os = "linux") {
        r#"printf '%s|%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS" "$(awk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status)""#
    } else {
        r#"printf '%s|%s|%s|%s|nonlinux' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS""#
    }
}

fn assert_single_cpu_hints_and_affinity(stdout: &str, label: &str) {
    let parts: Vec<&str> = stdout.split('|').collect();
    assert_eq!(parts.len(), 5, "unexpected {label} output: {stdout:?}");
    assert_eq!(&parts[..4], &["1", "1", "1", "1"]);
    if cfg!(target_os = "linux") {
        assert!(
            parts[4].trim().parse::<usize>().is_ok(),
            "expected {label} pinned to 1 Linux CPU, got {:?}",
            parts[4]
        );
    }
}

fn eperm_affinity_error() -> CpuBudgetError {
    CpuBudgetError::Affinity {
        cpus: vec![0],
        source: std::io::Error::new(std::io::ErrorKind::PermissionDenied, "EPERM"),
    }
}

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
    let child = spawn_harness(&command, ".", Stdio::null(), Stdio::piped(), &[], &[]).unwrap();
    assert_eq!(read_child_stdout(child), "1|1|1|1");

    // Pre-set numeric hints above BROKKR_EFFECTIVE_CPUS are clamped down to the
    // effective budget (never left higher than BROKKR_EFFECTIVE_CPUS), while
    // non-numeric overrides are preserved and unset hints receive the cap.
    let child = spawn_harness(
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
    assert_eq!(read_child_stdout(child), "1|auto|1|1");
}

#[test]
fn run_with_cpu_budget_clamps_engine_populated_hints_under_stricter_driver_budget() {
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
    let child = run_with_cpu_budget(
        cmd,
        super::Hints::Apply,
        |_| CpuBudget::detect(Some(1)),
        |budget, spawn| budget.with_affinity(spawn),
        crate::process::spawned::spawn,
    )
    .unwrap();
    assert_eq!(read_child_stdout(child), "1|1|1|1");
}

#[cfg(target_os = "linux")]
#[test]
fn spawn_harness_narrows_linux_child_cpu_affinity_under_max_cpus() {
    let mut env = EnvGuard::lock();
    env.set("BROKKR_MAX_CPUS", "1");

    let script = r#"awk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status"#;
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()];
    let child = spawn_harness(&command, ".", Stdio::null(), Stdio::piped(), &[], &[]).unwrap();
    let cpus = read_child_stdout(child);
    let list = cpus.trim();
    assert!(
        list.parse::<usize>().is_ok(),
        "expected a single pinned CPU id, got {list:?}"
    );
}

fn assert_affinity_refusal_blocks<T: std::fmt::Debug>(
    marker: &std::path::Path,
    launch: impl FnMut(&mut Command) -> std::io::Result<T>,
) {
    let budget = CpuBudget::detect(Some(1)).unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", r#"touch "$MARKER""#]).env("MARKER", marker);
    let err = run_with_cpu_budget(
        cmd,
        super::Hints::Apply,
        |_| Ok(budget),
        |_, _| Err(eperm_affinity_error()),
        launch,
    )
    .unwrap_err();
    assert!(matches!(
        &err,
        Unstarted::CpuBudget(CpuBudgetError::Affinity { cpus, source })
            if cpus == &[0] && source.kind() == std::io::ErrorKind::PermissionDenied
    ));
    assert_eq!(
        err.to_string(),
        "could not apply CPU budget: could not bind CPU affinity to CPUs 0: EPERM"
    );
    assert!(!marker.exists());
}

#[test]
fn run_with_cpu_budget_fails_closed_on_invalid_budget_or_affinity_error() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("must_not_run");
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", r#"touch "$MARKER""#])
        .env("MARKER", &marker);

    // Invalid BROKKR_MAX_CPUS refuses spawn via Unstarted::CpuBudget.
    let invalid = run_with_cpu_budget(
        cmd,
        super::Hints::Apply,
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
    assert_affinity_refusal_blocks(&marker, crate::process::spawned::spawn);

    // spawn_harness propagates run_with_cpu_budget errors through `spawned`.
    let missing = [dir
        .path()
        .join("no-such-bin")
        .to_string_lossy()
        .into_owned()];
    let spawn_err =
        spawn_harness(&missing, ".", Stdio::null(), Stdio::null(), &[], &[]).unwrap_err();
    assert!(
        spawn_err.contains("could not invoke the agent CLI"),
        "unexpected spawn error: {spawn_err}"
    );
}

#[test]
fn spawn_fed_in_model_seat_enforces_max_cpus_hints_and_affinity() {
    use super::spawn_fed_in;

    let _env = lock_single_cpu_env();
    let command = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        hints_and_affinity_script().to_string(),
    ];
    let mut fed = spawn_fed_in(&command, "", (".", &[]), &[]).unwrap();
    let mut stdout = String::new();
    fed.take_stdout().read_to_string(&mut stdout).unwrap();
    let (status, _stderr) = fed
        .conclude(super::FoldDisposition::ObservedOutcome)
        .unwrap();
    assert!(status.success());
    assert_single_cpu_hints_and_affinity(&stdout, "model child");
}

#[cfg(target_os = "linux")]
#[test]
fn observed_version_in_narrows_linux_cpu_affinity_and_fails_closed() {
    use super::observed_version_in;

    let mut env = lock_single_cpu_env();

    let dir = tempfile::tempdir().unwrap();
    let out_file = dir.path().join("probe.txt");
    // Pass paths through EnvGuard (`OsStr`) rather than `to_string_lossy()` so
    // non-UTF-8 bytes, spaces, or quotes in TMPDIR never distort the path.
    env.set("OUT", &out_file);
    let script = format!(
        r#"{} > "$OUT"; printf 'codex-cli 0.153.4\n'"#,
        hints_and_affinity_script()
    );
    let command = vec!["/bin/sh".to_string(), "-c".to_string(), script];

    let version = observed_version_in(&command, ".", &[], &[]);
    assert_eq!(version.as_deref(), Some("0.153.4"));
    let failing = ["/bin/sh".into(), "-c".into(), "exit 1".into()];
    assert_eq!(observed_version_in(&failing, ".", &[], &[]), None);

    let observed = std::fs::read_to_string(&out_file).unwrap();
    assert_single_cpu_hints_and_affinity(&observed, "version probe (spawned::output)");

    // Invalid budget or affinity failure fails closed in observed_version_with
    // without mutating process-global BROKKR_MAX_CPUS to an invalid value and
    // without running the probe child.
    let marker = dir.path().join("probe_must_not_run");
    env.set("MARKER", &marker);
    let marker_cmd = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        r#"touch "$MARKER"; printf 'codex-cli 0.153.4\n'"#.to_string(),
    ];
    assert_eq!(
        observed_version_with(
            VersionProbeCommand {
                command: &marker_cmd,
                workdir: ".",
                env: &[],
                bindings: &[],
            },
            VersionProbeLimits::DEFAULT,
            |_| Err(CpuBudgetError::InvalidMaxCpusEnv {
                value: "0".to_string(),
            }),
            |budget, spawn| budget.with_affinity(spawn),
        ),
        None
    );
    assert!(!marker.exists());
    assert_eq!(
        observed_version_with(
            VersionProbeCommand {
                command: &marker_cmd,
                workdir: ".",
                env: &[],
                bindings: &[],
            },
            VersionProbeLimits::DEFAULT,
            |_| CpuBudget::detect(Some(1)),
            |_, _| Err(eperm_affinity_error()),
        ),
        None
    );
    assert!(!marker.exists());

    // Affinity narrowing failure on spawned::output fails closed without running child.
    assert_affinity_refusal_blocks(&marker, crate::process::spawned::output);
}

#[test]
fn budgeted_output_and_succeeds_enforce_cpu_budget_and_fail_closed() {
    let _env = lock_single_cpu_env();

    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", hints_and_affinity_script()]);
    let out = budgeted_output(&mut cmd).unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_single_cpu_hints_and_affinity(&stdout, "budgeted_output");

    // budgeted_succeeds returns true on success and false on nonzero exit.
    let mut ok_cmd = Command::new("/bin/sh");
    ok_cmd.args(["-c", "exit 0"]);
    assert!(budgeted_succeeds(&mut ok_cmd));
    let mut fail_cmd = Command::new("/bin/sh");
    fail_cmd.args(["-c", "exit 1"]);
    assert!(!budgeted_succeeds(&mut fail_cmd));

    // Both doors fail closed without running the child on budget or affinity errors.
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("must_not_run");
    let mut blocked_out = Command::new("/bin/sh");
    blocked_out
        .args(["-c", r#"touch "$MARKER""#])
        .env("MARKER", &marker);
    let io_err = budgeted_output_with(
        &mut blocked_out,
        |_| {
            Err(CpuBudgetError::InvalidMaxCpusEnv {
                value: "0".to_string(),
            })
        },
        |budget, spawn| budget.with_affinity(spawn),
    )
    .unwrap_err();
    assert_eq!(
        io_err.to_string(),
        "BROKKR_MAX_CPUS must be an integer >= 1, got '0'"
    );
    assert!(!marker.exists());

    let mut blocked_ok = Command::new("/bin/sh");
    blocked_ok
        .args(["-c", r#"touch "$MARKER""#])
        .env("MARKER", &marker);
    assert!(!budgeted_succeeds_with(
        &mut blocked_ok,
        |_| CpuBudget::detect(Some(1)),
        |_, _| Err(eperm_affinity_error()),
    ));
    assert!(!marker.exists());

    // End-to-end probe caller (`dsh_sandbox::bwrap_usable`) narrows Linux CPU
    // affinity and clamps BROKKR_EFFECTIVE_CPUS under BROKKR_MAX_CPUS=1.
    #[cfg(target_os = "linux")]
    {
        let probe = crate::executable::install(
            dir.path(),
            "fake-bwrap",
            r#"#!/bin/sh
[ "$BROKKR_EFFECTIVE_CPUS" = "1" ] || exit 2
cpus=$(awk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status)
case "$cpus" in
  ''|*[!0-9]*) exit 3 ;;
  *) printf -- "- id: timer\n  name: '@deepseek-ai/cordis-plugin-timer'\n"; exit 0 ;;
esac
"#,
        );
        assert!(crate::dsh_sandbox::bwrap_usable(&probe));
        assert_eq!(
            crate::adapters::dsh_hands::composition_gate(
                Command::new(&probe),
                crate::adapters::dsh_hands::Release::V0_2_2,
                crate::adapters::dsh_hands::Mode::ReadOnly,
            ),
            Err(crate::adapters::dsh_hands::Composition::NoHands)
        );
    }
}
