//! Unit and hermetic spawn tests for cgroup v2 `cpu.max`, affinity-aware CPU
//! budget detection, Linux CPU affinity narrowing, and concurrency hints (#1572).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::hands::environment::box_environment;
use crate::hands::HandsSpec;

#[test]
fn parse_cpu_max_handles_exact_fractional_max_and_malformed_inputs() {
    // Exact ratios.
    assert_eq!(parse_cpu_max("100000 100000\n"), Some(1));
    assert_eq!(parse_cpu_max("200000 100000\n"), Some(2));
    assert_eq!(parse_cpu_max("400000 100000"), Some(4));
    assert_eq!(parse_cpu_max("50000 50000"), Some(1));
    // Fractional ratios round up (ceil) and floor at 1.
    assert_eq!(parse_cpu_max("250000 100000\n"), Some(3));
    assert_eq!(parse_cpu_max("100001 100000"), Some(2));
    assert_eq!(parse_cpu_max("50000 100000\n"), Some(1));
    assert_eq!(parse_cpu_max("1 100000"), Some(1));
    // Unlimited ("max") and malformed / zero / missing values yield None.
    for raw in [
        "max 100000\n",
        "max 100000",
        "max",
        "",
        "   \n",
        "0 100000",
        "100000 0",
        "0 0",
        "-100 100000",
        "100000 -100",
        "abc 100000",
        "100000 xyz",
        "100000",
        "100000 100000 extra",
    ] {
        assert_eq!(parse_cpu_max(raw), None, "input: {raw:?}");
    }
}

#[test]
fn cgroup_v2_path_and_hierarchy_walk_take_tightest_ancestor() {
    assert_eq!(parse_cgroup_v2_path("0::/\n"), Some("/"));
    assert_eq!(
        parse_cgroup_v2_path("12:pids:/kubepods\n0::/kubepods/pod1\n"),
        Some("/kubepods/pod1")
    );
    assert_eq!(parse_cgroup_v2_path("12:pids:/v1-only\n"), None);

    let root = Path::new("/sys/fs/cgroup");
    assert_eq!(
        cgroup_cpu_max_paths(root, "/a/b"),
        vec![
            PathBuf::from("/sys/fs/cgroup/a/b/cpu.max"),
            PathBuf::from("/sys/fs/cgroup/a/cpu.max"),
            PathBuf::from("/sys/fs/cgroup/cpu.max"),
        ]
    );
    assert_eq!(
        cgroup_cpu_max_paths(root, "/"),
        vec![PathBuf::from("/sys/fs/cgroup/cpu.max")]
    );
    assert_eq!(
        cgroup_cpu_max_paths(root, "/a/../escape"),
        Vec::<PathBuf>::new()
    );

    let dir = tempfile::tempdir().unwrap();
    let cg_root = dir.path().join("cgroup");
    let leaf = cg_root.join("slice/scope");
    std::fs::create_dir_all(&leaf).unwrap();
    let proc_cg = dir.path().join("proc_cgroup");
    std::fs::write(&proc_cg, "0::/slice/scope\n").unwrap();

    // Missing cpu.max files -> None.
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &proc_cg), None);
    // Missing proc_cgroup or v1-only proc_cgroup -> None.
    assert_eq!(
        read_cgroup_cpu_max_in(&cg_root, &dir.path().join("absent")),
        None
    );
    let v1_cg = dir.path().join("proc_cgroup_v1");
    std::fs::write(&v1_cg, "12:pids:/v1-only\n").unwrap();
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &v1_cg), None);
    // Ancestor caps to 4 while leaf is unlimited ("max").
    std::fs::write(cg_root.join("slice/cpu.max"), "400000 100000\n").unwrap();
    std::fs::write(leaf.join("cpu.max"), "max 100000\n").unwrap();
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &proc_cg), Some(4));
    // Tighter leaf overrides looser ancestor.
    std::fs::write(leaf.join("cpu.max"), "150000 100000\n").unwrap();
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &proc_cg), Some(2));
    // Root cgroup tighter still (e.g. container root mount).
    std::fs::write(cg_root.join("cpu.max"), "100000 100000\n").unwrap();
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &proc_cg), Some(1));
}

#[test]
fn host_cpu_parsers_and_fallbacks_are_exact() {
    assert_eq!(parse_cpu_list("0\n"), Some(1));
    assert_eq!(parse_cpu_list("0-127\n"), Some(128));
    assert_eq!(parse_cpu_list("0-3,8-11\n"), Some(8));
    assert_eq!(parse_cpu_list("0,2,4-5"), Some(4));
    for bad in [
        "",
        "  ",
        "3-1",
        "abc",
        "abc-4",
        "0-abc",
        "0-18446744073709551615",
        "0-18446744073709551614,0",
    ] {
        assert_eq!(parse_cpu_list(bad), None, "input: {bad:?}");
    }

    let stat = "cpu  10 20 30\ncpu0 1 2 3\ncpu1 4 5 6\ncpu10 7 8 9\ncpuX 0\nintr 99\n";
    assert_eq!(parse_proc_stat_cpus(stat), Some(3));
    assert_eq!(parse_proc_stat_cpus("cpu  10 20\nintr 1\n"), None);

    let dir = tempfile::tempdir().unwrap();
    let online = dir.path().join("online");
    let proc_stat = dir.path().join("stat");
    assert_eq!(detect_host_cpus_in(&online, &proc_stat, 6), 6);
    assert_eq!(detect_host_cpus_in(&online, &proc_stat, 0), 1);
    std::fs::write(&proc_stat, stat).unwrap();
    assert_eq!(detect_host_cpus_in(&online, &proc_stat, 6), 3);
    std::fs::write(&online, "0-15\n").unwrap();
    assert_eq!(detect_host_cpus_in(&online, &proc_stat, 6), 16);
}

#[test]
fn env_cap_and_affinity_fallback_helpers_combine_cleanly() {
    assert_eq!(parse_max_cpus_env(Some("4")), Some(4));
    assert_eq!(parse_max_cpus_env(Some(" 2\n")), Some(2));
    for raw in [None, Some(""), Some("0"), Some("-2"), Some("abc")] {
        assert_eq!(parse_max_cpus_env(raw), None, "raw: {raw:?}");
    }

    assert_eq!(min_option(None, None), None);
    assert_eq!(min_option(Some(4), None), Some(4));
    assert_eq!(min_option(None, Some(3)), Some(3));
    assert_eq!(min_option(Some(4), Some(2)), Some(2));
    assert_eq!(min_option(Some(2), Some(5)), Some(2));

    assert!(available_parallelism_count() >= 1);
    assert_eq!(
        detect_affinity_cpus_with(|| Some(vec![4, 5]), || 8),
        vec![4, 5]
    );
    assert_eq!(
        detect_affinity_cpus_with(|| Some(Vec::new()), || 3),
        vec![0, 1, 2]
    );
    assert_eq!(detect_affinity_cpus_with(|| None, || 2), vec![0, 1]);
    assert_eq!(detect_affinity_cpus_with(|| None, || 0), vec![0]);
}

#[test]
fn cpu_budget_combines_affinity_cgroup_and_max_cpus_and_builds_hints() {
    // Uncapped host: effective == host, not capped, no hints, no subset.
    let uncapped = CpuBudget::new(vec![0, 1, 2, 3], 4, None, None);
    assert_eq!(uncapped.effective_cpus(), 4);
    assert!(!uncapped.is_capped());
    assert_eq!(uncapped.affinity_subset(), None);
    assert_eq!(uncapped.concurrency_env_hints(|_| false), Vec::new());

    // Cgroup quota smaller than affinity: narrows to subset of allowed CPUs.
    let cgroup_capped = CpuBudget::new(vec![4, 5, 6, 7], 16, Some(2), None);
    assert_eq!(cgroup_capped.effective_cpus(), 2);
    assert!(cgroup_capped.is_capped());
    assert_eq!(cgroup_capped.affinity_subset(), Some(&[4, 5][..]));
    assert_eq!(
        cgroup_capped.concurrency_env_hints(|_| false),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (RUST_TEST_THREADS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
        ]
    );

    // Explicit max_cpus wins when tighter than both affinity and cgroup.
    let max_capped = CpuBudget::new(vec![0, 1, 2, 3], 16, Some(3), Some(1));
    assert_eq!(max_capped.effective_cpus(), 1);
    assert!(max_capped.is_capped());
    assert_eq!(max_capped.affinity_subset(), Some(&[0][..]));

    // Affinity smaller than host (e.g. 24 pinned on 128-core host): capped,
    // exports hints, does not need narrower affinity mask.
    let pinned = CpuBudget::new(vec![8, 9], 128, None, None);
    assert_eq!(pinned.effective_cpus(), 2);
    assert!(pinned.is_capped());
    assert_eq!(pinned.affinity_subset(), None);

    // Explicit max_cpus above affinity still caps to affinity and marks capped.
    let loose_cap = CpuBudget::new(vec![0, 1], 2, None, Some(8));
    assert_eq!(loose_cap.effective_cpus(), 2);
    assert!(loose_cap.is_capped());
    assert_eq!(loose_cap.affinity_subset(), None);

    // Zero inputs floor at 1.
    let floored = CpuBudget::new(Vec::new(), 0, Some(0), Some(0));
    assert_eq!(floored.effective_cpus(), 1);
    assert!(floored.is_capped());

    // Concurrency hints preserve already-set RUST_TEST_THREADS / CARGO_BUILD_JOBS.
    assert_eq!(
        cgroup_capped.concurrency_env_hints(|k| k == RUST_TEST_THREADS_ENV),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
        ]
    );
    assert_eq!(
        cgroup_capped.concurrency_env_hints(|k| k == CARGO_BUILD_JOBS_ENV),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (RUST_TEST_THREADS_ENV, "2".to_string()),
        ]
    );
}

#[test]
fn command_env_detection_and_box_environment_respect_existing_overrides() {
    let mut cmd = Command::new("true");
    assert!(!command_has_env_with(&cmd, RUST_TEST_THREADS_ENV, |_| None));
    assert!(command_has_env_with(&cmd, RUST_TEST_THREADS_ENV, |_| {
        Some(OsString::from("4"))
    }));
    assert!(!command_has_env_with(&cmd, RUST_TEST_THREADS_ENV, |_| {
        Some(OsString::new())
    }));

    cmd.env(RUST_TEST_THREADS_ENV, "9");
    assert!(command_has_env_with(&cmd, RUST_TEST_THREADS_ENV, |_| None));
    cmd.env_remove(RUST_TEST_THREADS_ENV);
    assert!(!command_has_env_with(&cmd, RUST_TEST_THREADS_ENV, |_| {
        Some(OsString::from("4"))
    }));

    let budget = CpuBudget::new(vec![0, 1, 2, 3], 4, None, Some(2));
    let mut inherited_target = Command::new("true");
    budget.apply_env_to_command(&mut inherited_target);
    let inherited_envs: std::collections::BTreeMap<OsString, Option<OsString>> = inherited_target
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(OsStr::to_os_string)))
        .collect();
    assert_eq!(
        inherited_envs[OsStr::new(EFFECTIVE_CPUS_ENV)],
        Some(OsString::from("2"))
    );

    let mut target = Command::new("true");
    target.env(RUST_TEST_THREADS_ENV, "7");
    target.env_remove(CARGO_BUILD_JOBS_ENV);
    budget.apply_env_to_command(&mut target);
    let envs: std::collections::BTreeMap<OsString, Option<OsString>> = target
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(OsStr::to_os_string)))
        .collect();
    assert_eq!(
        envs[OsStr::new(EFFECTIVE_CPUS_ENV)],
        Some(OsString::from("2"))
    );
    assert_eq!(
        envs[OsStr::new(RUST_TEST_THREADS_ENV)],
        Some(OsString::from("7"))
    );
    assert_eq!(
        envs[OsStr::new(CARGO_BUILD_JOBS_ENV)],
        Some(OsString::from("2"))
    );

    let spec = HandsSpec::default();
    let home = Path::new("/tmp/home");
    let boxed_capped = box_environment(&spec, home, &budget);
    assert!(boxed_capped.contains(&(EFFECTIVE_CPUS_ENV, "2".to_string())));
    assert!(boxed_capped.contains(&(RUST_TEST_THREADS_ENV, "2".to_string())));
    assert!(boxed_capped.contains(&(CARGO_BUILD_JOBS_ENV, "2".to_string())));

    let uncapped = CpuBudget::new(vec![0, 1], 2, None, None);
    let boxed_uncapped = box_environment(&spec, home, &uncapped);
    assert!(!boxed_uncapped.iter().any(|(k, _)| *k == EFFECTIVE_CPUS_ENV));
}

#[test]
fn detect_returns_valid_budget_and_combines_max_cpus() {
    let detected = CpuBudget::detect(Some(1));
    assert_eq!(detected.effective_cpus(), 1);
    assert!(detected.is_capped());
    let default = CpuBudget::detect(None);
    assert!(default.effective_cpus() >= 1);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_affinity_narrowing_binds_child_and_restores_parent_on_return_and_unwind() {
    // Error and empty paths of narrow_thread_affinity_with.
    assert!(cpu_set_for(&[]).is_none());
    assert!(cpu_set_for(&[rustix::thread::CpuSet::MAX_CPU + 1]).is_none());
    assert!(
        narrow_thread_affinity_with(&[], || Err(rustix::io::Errno::PERM), |_| Ok(())).is_none()
    );
    assert!(
        narrow_thread_affinity_with(&[0], || Err(rustix::io::Errno::PERM), |_| Ok(())).is_none()
    );
    let before = rustix::thread::sched_getaffinity(None).unwrap();
    assert!(
        narrow_thread_affinity_with(&[0], || Ok(before), |_| Err(rustix::io::Errno::INVAL))
            .is_none()
    );

    let allowed = detect_affinity_cpus();
    assert!(!allowed.is_empty());
    let host = detect_host_cpus(allowed.len()).max(allowed.len());
    let capped = CpuBudget::new(allowed.clone(), host, None, Some(1));

    // Spawn a real child inside with_affinity + apply_env_to_command and verify
    // both its inherited kernel CPU affinity mask and concurrency env vars.
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r#"printf '%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$(grep '^Cpus_allowed_list:' /proc/self/status | awk '{print $2}')""#,
    ]);
    cmd.env_remove(RUST_TEST_THREADS_ENV);
    cmd.env_remove(CARGO_BUILD_JOBS_ENV);
    capped.apply_env_to_command(&mut cmd);
    let out = capped.with_affinity(|| cmd.output().unwrap());
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let expected_cpu = allowed[0].to_string();
    assert_eq!(stdout, format!("1|1|1|{expected_cpu}"));

    // Parent thread's affinity is restored after normal return.
    assert_eq!(rustix::thread::sched_getaffinity(None).unwrap(), before);

    // Parent thread's affinity is restored even if the spawn closure panics.
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        capped.with_affinity(|| -> () {
            let narrowed = rustix::thread::sched_getaffinity(None).unwrap();
            assert_eq!(narrowed.count(), 1);
            assert!(narrowed.is_set(allowed[0]));
            panic!("simulated spawn unwind");
        });
    }));
    assert!(panicked.is_err());
    assert_eq!(rustix::thread::sched_getaffinity(None).unwrap(), before);
}

#[cfg(target_os = "linux")]
#[test]
fn boxed_execute_in_exports_max_cpus_hints_and_binds_affinity() {
    use std::time::Duration;

    use crate::executable;
    use crate::hands::{execute_in, git_facts, seal};

    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let artifacts = work.join(".forge/artifacts");
    let scratch = dir.path().join("scratch");
    let session = dir.path().join("session");
    let home = dir.path().join("home");
    for path in [&work, &artifacts, &scratch, &session, &home] {
        std::fs::create_dir_all(path).unwrap();
    }
    let record = dir.path().join("argv.txt");
    let cpus_file = dir.path().join("cpus.txt");
    let fake_bwrap = executable::install(
        dir.path(),
        "bwrap",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nawk '/^Cpus_allowed_list:/ {{ print $2 }}' /proc/self/status > '{}'\n",
            record.display(),
            cpus_file.display()
        ),
    );

    let spec = HandsSpec {
        network: false,
        binds: Vec::new(),
        max_cpus: Some(1),
    };
    let facts = git_facts(&work);
    let reach = seal(&spec, &home, &work, &facts, None);
    crate::hands::tests::allow_boxed_without_sysfs();
    let ran = execute_in(
        &fake_bwrap,
        &spec,
        &work,
        &artifacts,
        &reach,
        &scratch,
        &session,
        &[],
        "true",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(ran.exit_code, 0);

    let argv: Vec<String> = std::fs::read_to_string(&record)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    for (key, value) in [
        (EFFECTIVE_CPUS_ENV, "1"),
        (RUST_TEST_THREADS_ENV, "1"),
        (CARGO_BUILD_JOBS_ENV, "1"),
    ] {
        assert!(
            argv.windows(3)
                .any(|w| w[0] == "--setenv" && w[1] == key && w[2] == value),
            "missing --setenv {key} {value} in {argv:?}"
        );
    }
    let cpu_list = std::fs::read_to_string(&cpus_file).unwrap();
    assert!(
        cpu_list.trim().parse::<usize>().is_ok(),
        "expected bwrap child pinned to 1 CPU, got {cpu_list:?}"
    );
}
