//! Unit and hermetic spawn tests for cgroup v2 `cpu.max`, affinity-aware CPU
//! budget detection, Linux CPU affinity narrowing, and concurrency hints (#1572).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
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

fn escape_mountinfo_path(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    for &b in path.as_os_str().as_bytes() {
        match b {
            b' ' => out.extend_from_slice(b"\\040"),
            b'\t' => out.extend_from_slice(b"\\011"),
            b'\n' => out.extend_from_slice(b"\\012"),
            b'\\' => out.extend_from_slice(b"\\134"),
            _ => out.push(b),
        }
    }
    out
}

fn mountinfo_cgroup2_line(id: u32, root: &[u8], mount_point: &Path) -> Vec<u8> {
    let mut line = format!("{id} 22 0:26 ").into_bytes();
    line.extend_from_slice(root);
    line.push(b' ');
    line.extend_from_slice(&escape_mountinfo_path(mount_point));
    line.extend_from_slice(b" rw,nosuid - cgroup2 cgroup2 rw\n");
    line
}

#[test]
fn cgroup_v2_path_mountinfo_and_hierarchy_walk_preserve_spaces_and_mount_root() {
    assert_eq!(parse_cgroup_v2_path(b"0::/\n"), Some(Path::new("/")));
    assert_eq!(
        parse_cgroup_v2_path(b"12:pids:/kubepods\n0::/kubepods/pod1\n"),
        Some(Path::new("/kubepods/pod1"))
    );
    assert_eq!(parse_cgroup_v2_path(b"12:pids:/v1-only\n"), None);
    // `/proc/self/cgroup` is LF-only; preserve exact path bytes including
    // legal trailing spaces, `\r`, and non-UTF-8 bytes.
    assert_eq!(
        parse_cgroup_v2_path(b"0::/tenant/job \n"),
        Some(Path::new("/tenant/job "))
    );
    assert_eq!(
        parse_cgroup_v2_path(b"0::/tenant/job\r\n"),
        Some(Path::new("/tenant/job\r"))
    );
    assert_eq!(
        parse_cgroup_v2_path(b"12:pids:/bad-\xff\n0::/tenant/job\n"),
        Some(Path::new("/tenant/job"))
    );
    assert_eq!(
        parse_cgroup_v2_path(b"0::/tenant\xff/job \n"),
        Some(Path::new(OsStr::from_bytes(b"/tenant\xff/job ")))
    );

    // Mountinfo octal unescaping on raw bytes (including non-UTF-8 octal \377).
    assert_eq!(unescape_mountinfo_bytes(b"/my\\040tenant"), b"/my tenant");
    assert_eq!(
        unescape_mountinfo_bytes(b"/a\\011b\\012c\\134d"),
        b"/a\tb\nc\\d"
    );
    assert_eq!(
        unescape_mountinfo_bytes(b"/bad\\xyz\\777\\"),
        b"/bad\\xyz\\777\\"
    );
    assert_eq!(unescape_mountinfo_bytes(b"/raw\\377byte"), b"/raw\xffbyte");

    // Mountinfo parsing: zero optional fields, multiple optional fields, non-cgroup2,
    // malformed, and non-UTF-8 bytes on an unrelated mount line.
    let mountinfo = b"\
28 22 0:25 / /proc rw,nosuid - proc proc rw\n\
29 22 0:26 /tenant /sys/fs/cgroup rw,nosuid,nodev - cgroup2 cgroup2 rw\n\
30 22 0:26 /my\\040tenant /alt/cg rw shared:1 master:2 - cgroup2 cgroup2 rw\n\
31 22 0:27 / /mnt/nonutf8-\xff rw - ext4 /dev/sda1 rw\n\
malformed_without_separator\n\
1 2 3 - cgroup2 cgroup2 rw\n";
    let mounts = parse_cgroup_v2_mounts(mountinfo);
    assert_eq!(
        mounts,
        vec![
            CgroupV2Mount {
                root: PathBuf::from("/tenant"),
                mount_point: PathBuf::from("/sys/fs/cgroup"),
            },
            CgroupV2Mount {
                root: PathBuf::from("/my tenant"),
                mount_point: PathBuf::from("/alt/cg"),
            },
        ]
    );

    let root = Path::new("/sys/fs/cgroup");
    // Without mountinfo, resolve relative to default_root.
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/a/b"), None),
        vec![
            PathBuf::from("/sys/fs/cgroup/a/b/cpu.max"),
            PathBuf::from("/sys/fs/cgroup/a/cpu.max"),
            PathBuf::from("/sys/fs/cgroup/cpu.max"),
        ]
    );
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/"), None),
        vec![PathBuf::from("/sys/fs/cgroup/cpu.max")]
    );
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/a/../escape"), None),
        Vec::<PathBuf>::new()
    );

    // Bind-mounted /tenant at /sys/fs/cgroup with membership /tenant/job -> /sys/fs/cgroup/job.
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/tenant/job"), Some(&mounts)),
        vec![
            PathBuf::from("/sys/fs/cgroup/job/cpu.max"),
            PathBuf::from("/sys/fs/cgroup/cpu.max"),
        ]
    );
    // Component boundary check: /tenant2/job must NOT match /tenant!
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/tenant2/job"), Some(&mounts)),
        Vec::<PathBuf>::new()
    );
    // Secondary mount matched when preferred mount root does not cover membership.
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/my tenant/work"), Some(&mounts)),
        vec![
            PathBuf::from("/alt/cg/work/cpu.max"),
            PathBuf::from("/alt/cg/cpu.max"),
        ]
    );
    // Reject mount roots containing `..`.
    let bad_mount = [CgroupV2Mount {
        root: PathBuf::from("/../escape"),
        mount_point: PathBuf::from("/sys/fs/cgroup"),
    }];
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/escape"), Some(&bad_mount)),
        Vec::<PathBuf>::new()
    );
}

#[test]
fn resolve_cgroup_cpu_max_paths_walks_every_matching_cgroup2_mount() {
    let root = Path::new("/sys/fs/cgroup");
    let multi_mounts = [
        CgroupV2Mount {
            root: PathBuf::from("/tenant/job"),
            mount_point: PathBuf::from("/sys/fs/cgroup"),
        },
        CgroupV2Mount {
            root: PathBuf::from("/"),
            mount_point: PathBuf::from("/cg"),
        },
        CgroupV2Mount {
            root: PathBuf::from("/tenant/job"),
            mount_point: PathBuf::from("/sys/fs/cgroup"),
        },
    ];
    assert_eq!(
        resolve_cgroup_cpu_max_paths(root, Path::new("/tenant/job"), Some(&multi_mounts)),
        vec![
            PathBuf::from("/sys/fs/cgroup/cpu.max"),
            PathBuf::from("/cg/tenant/job/cpu.max"),
            PathBuf::from("/cg/tenant/cpu.max"),
            PathBuf::from("/cg/cpu.max"),
        ]
    );
    assert_eq!(
        resolve_cgroup_cpu_max_paths(
            root,
            Path::new(OsStr::from_bytes(b"/tenant/job-\xff")),
            None,
        )[0],
        PathBuf::from(OsStr::from_bytes(b"/sys/fs/cgroup/tenant/job-\xff/cpu.max"))
    );
}

#[test]
fn cgroup_v2_filesystem_walk_resolves_bind_mount_and_trailing_spaces() {
    // End-to-end filesystem walk: bind-mounted /tenant + trailing space in dir name.
    let dir = tempfile::tempdir().unwrap();
    let cg_root = dir.path().join("cgroup");
    let leaf = cg_root.join("job ");
    std::fs::create_dir_all(&leaf).unwrap();
    let proc_cg = dir.path().join("proc_cgroup");
    let proc_mi = dir.path().join("proc_mountinfo");
    let absent_mi = dir.path().join("absent_mountinfo");
    std::fs::write(&proc_cg, "0::/tenant/job \n").unwrap();
    std::fs::write(&proc_mi, mountinfo_cgroup2_line(29, b"/tenant", &cg_root)).unwrap();

    // Missing cpu.max files -> None.
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &proc_cg, &proc_mi), None);
    // Missing proc_cgroup or v1-only proc_cgroup -> None.
    assert_eq!(
        read_cgroup_cpu_max_in(&cg_root, &dir.path().join("absent"), &proc_mi),
        None
    );
    let v1_cg = dir.path().join("proc_cgroup_v1");
    std::fs::write(&v1_cg, "12:pids:/v1-only\n").unwrap();
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &v1_cg, &proc_mi), None);
    // Mountinfo with no cgroup2 entry -> None.
    let no_cg2_mi = dir.path().join("no_cg2_mountinfo");
    std::fs::write(&no_cg2_mi, "28 22 0:25 / /proc rw - proc proc rw\n").unwrap();
    std::fs::write(leaf.join("cpu.max"), "200000 100000\n").unwrap();
    assert_eq!(read_cgroup_cpu_max_in(&cg_root, &proc_cg, &no_cg2_mi), None);
    // With bind-mount mountinfo, probes <cg_root>/job /cpu.max accurately!
    assert_eq!(
        read_cgroup_cpu_max_in(&cg_root, &proc_cg, &proc_mi),
        Some(2)
    );
    // Tighter root overrides looser leaf.
    std::fs::write(cg_root.join("cpu.max"), "100000 100000\n").unwrap();
    assert_eq!(
        read_cgroup_cpu_max_in(&cg_root, &proc_cg, &proc_mi),
        Some(1)
    );
    // Fallback when mountinfo is absent probes under default_root directly.
    let plain_cg = dir.path().join("plain_cgroup");
    std::fs::write(&plain_cg, "0::/job \n").unwrap();
    std::fs::remove_file(cg_root.join("cpu.max")).unwrap();
    assert_eq!(
        read_cgroup_cpu_max_in(&cg_root, &plain_cg, &absent_mi),
        Some(2)
    );

    // Multi-mount filesystem walk: leaf bind-mounted at default_root is unlimited
    // ("max 100000"), while a full hierarchy mount at full_cg has tenant/cpu.max = 2 CPUs.
    let leaf_mount = dir.path().join("leaf cg");
    let full_mount = dir.path().join("full cg");
    let full_tenant = full_mount.join("tenant");
    let full_leaf = full_tenant.join("job");
    std::fs::create_dir_all(&leaf_mount).unwrap();
    std::fs::create_dir_all(&full_leaf).unwrap();
    std::fs::write(leaf_mount.join("cpu.max"), "max 100000\n").unwrap();
    std::fs::write(full_leaf.join("cpu.max"), "max 100000\n").unwrap();
    std::fs::write(full_tenant.join("cpu.max"), "200000 100000\n").unwrap();
    let multi_cg = dir.path().join("multi_cgroup");
    let multi_mi = dir.path().join("multi_mountinfo");
    std::fs::write(&multi_cg, "0::/tenant/job\n").unwrap();
    let mut multi_mi_bytes = mountinfo_cgroup2_line(29, b"/tenant/job", &leaf_mount);
    multi_mi_bytes.extend_from_slice(&mountinfo_cgroup2_line(30, b"/", &full_mount));
    std::fs::write(&multi_mi, multi_mi_bytes).unwrap();
    assert_eq!(
        read_cgroup_cpu_max_in(&leaf_mount, &multi_cg, &multi_mi),
        Some(2)
    );
    // Tighter quota on the leaf mount still wins the minimum across both mounts.
    std::fs::write(leaf_mount.join("cpu.max"), "100000 100000\n").unwrap();
    assert_eq!(
        read_cgroup_cpu_max_in(&leaf_mount, &multi_cg, &multi_mi),
        Some(1)
    );
}

#[test]
fn mountinfo_non_utf8_unrelated_mount_does_not_drop_capped_cgroup_v2_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let leaf_mount = dir.path().join("sys_fs_cgroup");
    let cg_mount = dir.path().join("cg");
    let tenant_dir = cg_mount.join("tenant");
    let job_dir = tenant_dir.join("job");
    std::fs::create_dir_all(&leaf_mount).unwrap();
    std::fs::create_dir_all(&job_dir).unwrap();
    // Unlimited leaf mount alongside a capped ancestor on /cg/tenant/cpu.max.
    std::fs::write(leaf_mount.join("cpu.max"), "max 100000\n").unwrap();
    std::fs::write(job_dir.join("cpu.max"), "max 100000\n").unwrap();
    std::fs::write(tenant_dir.join("cpu.max"), "200000 100000\n").unwrap();

    let proc_cg = dir.path().join("proc_cgroup");
    let proc_mi = dir.path().join("proc_mountinfo");
    std::fs::write(&proc_cg, "0::/tenant/job\n").unwrap();

    let mut raw_mountinfo = Vec::new();
    raw_mountinfo
        .extend_from_slice(b"28 22 0:25 / /mnt/unrelated-\xff-mount rw - ext4 /dev/sda1 rw\n");
    raw_mountinfo.extend_from_slice(&mountinfo_cgroup2_line(29, b"/tenant/job", &leaf_mount));
    raw_mountinfo.extend_from_slice(&mountinfo_cgroup2_line(30, b"/", &cg_mount));
    std::fs::write(&proc_mi, &raw_mountinfo).unwrap();

    assert_eq!(
        read_cgroup_cpu_max_in(&leaf_mount, &proc_cg, &proc_mi),
        Some(2)
    );

    // Non-UTF-8 bytes in an unrelated cgroup v1 line OR in the cgroup v2 leaf
    // directory name itself must not discard the capped ancestor quota.
    let proc_cg_nonutf8_v1 = dir.path().join("proc_cgroup_nonutf8_v1");
    std::fs::write(&proc_cg_nonutf8_v1, b"12:pids:/bad-\xff\n0::/tenant/job\n").unwrap();
    assert_eq!(
        read_cgroup_cpu_max_in(&leaf_mount, &proc_cg_nonutf8_v1, &proc_mi),
        Some(2)
    );
    // A cgroup v2 leaf whose name ends in `\r` must keep its trailing CR so
    // its own tighter `cpu.max` (1 CPU vs ancestor 2 CPUs) is read verbatim.
    let cr_leaf = tenant_dir.join("job\r");
    std::fs::create_dir_all(&cr_leaf).unwrap();
    std::fs::write(cr_leaf.join("cpu.max"), "100000 100000\n").unwrap();
    let proc_cg_cr = dir.path().join("proc_cgroup_cr");
    std::fs::write(&proc_cg_cr, b"0::/tenant/job\r\n").unwrap();
    assert_eq!(
        read_cgroup_cpu_max_in(&leaf_mount, &proc_cg_cr, &proc_mi),
        Some(1)
    );

    // Non-UTF-8 bytes in the cgroup v2 leaf name itself: on Linux (where raw
    // non-UTF-8 directory entries are valid), bind the leaf's own tighter
    // `cpu.max` (1 CPU vs ancestor 2 CPUs) so lossy UTF-8 conversion fails.
    let proc_cg_nonutf8_v2 = dir.path().join("proc_cgroup_nonutf8_v2");
    std::fs::write(&proc_cg_nonutf8_v2, b"0::/tenant/job-\xff\n").unwrap();
    #[cfg(target_os = "linux")]
    {
        let nonutf8_leaf = tenant_dir.join(OsStr::from_bytes(b"job-\xff"));
        std::fs::create_dir_all(&nonutf8_leaf).unwrap();
        std::fs::write(nonutf8_leaf.join("cpu.max"), "100000 100000\n").unwrap();
        assert_eq!(
            read_cgroup_cpu_max_in(&leaf_mount, &proc_cg_nonutf8_v2, &proc_mi),
            Some(1)
        );
    }
    #[cfg(not(target_os = "linux"))]
    assert_eq!(
        read_cgroup_cpu_max_in(&leaf_mount, &proc_cg_nonutf8_v2, &proc_mi),
        Some(2)
    );

    // cgroup2 mount point with octal-escaped raw bytes preserves exact PathBuf bytes.
    let escaped_line = b"31 22 0:26 / /cg/raw\\377dir rw - cgroup2 cgroup2 rw\n";
    assert_eq!(
        parse_cgroup_v2_mounts(escaped_line),
        vec![CgroupV2Mount {
            root: PathBuf::from("/"),
            mount_point: PathBuf::from(OsStr::from_bytes(b"/cg/raw\xffdir")),
        }]
    );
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
fn env_cap_fails_closed_on_invalid_values_and_combines_cleanly() {
    assert_eq!(parse_max_cpus_env(None).unwrap(), None);
    assert_eq!(parse_max_cpus_env(Some(OsStr::new("4"))).unwrap(), Some(4));
    assert_eq!(
        parse_max_cpus_env(Some(OsStr::new(" 2\n"))).unwrap(),
        Some(2)
    );
    for raw in ["", "   ", "0", "-2", "abc"] {
        let err = parse_max_cpus_env(Some(OsStr::new(raw))).unwrap_err();
        assert!(
            matches!(&err, CpuBudgetError::InvalidMaxCpusEnv { value } if value == raw),
            "raw: {raw:?}, err: {err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("BROKKR_MAX_CPUS must be an integer >= 1, got '{raw}'")
        );
        assert!(std::error::Error::source(&err).is_none());
    }

    let err = CpuBudget::detect_with_env(None, |_| Some(OsString::from("0"))).unwrap_err();
    assert!(matches!(
        err,
        CpuBudgetError::InvalidMaxCpusEnv { ref value } if value == "0"
    ));

    assert_eq!(min_option(None, None), None);
    assert_eq!(min_option(Some(4), None), Some(4));
    assert_eq!(min_option(None, Some(3)), Some(3));
    assert_eq!(min_option(Some(4), Some(2)), Some(2));
    assert_eq!(min_option(Some(2), Some(5)), Some(2));

    assert!(available_parallelism_count() >= 1);
    assert_eq!(
        detect_affinity_cpus_with(Some(1), || Ok(vec![4, 5]), || 8).unwrap(),
        vec![4, 5]
    );
    assert_eq!(
        detect_affinity_cpus_with(None, || Ok(Vec::new()), || 3).unwrap(),
        vec![0, 1, 2]
    );
    assert_eq!(
        detect_affinity_cpus_with(
            None,
            || Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "EPERM"
            )),
            || 2
        )
        .unwrap(),
        vec![0, 1]
    );
    assert_eq!(
        detect_affinity_cpus_with(
            None,
            || Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "EPERM"
            )),
            || 0
        )
        .unwrap(),
        vec![0]
    );

    // Explicit max_cpus cap MUST fail closed when reading Linux affinity fails or is empty!
    let read_err = detect_affinity_cpus_with(
        Some(1),
        || {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "EPERM",
            ))
        },
        || 1,
    )
    .unwrap_err();
    assert!(matches!(
        &read_err,
        CpuBudgetError::ReadAffinity { source }
            if source.kind() == std::io::ErrorKind::PermissionDenied
    ));
    assert_eq!(
        read_err.to_string(),
        "could not read current Linux CPU affinity mask: EPERM"
    );
    assert!(std::error::Error::source(&read_err).is_some());

    let empty_err = detect_affinity_cpus_with(Some(1), || Ok(Vec::new()), || 1).unwrap_err();
    assert!(matches!(&empty_err, CpuBudgetError::ReadAffinity { .. }));
    assert_eq!(
        empty_err.to_string(),
        "could not read current Linux CPU affinity mask: current Linux CPU affinity mask is empty"
    );
}

#[test]
fn cpu_budget_combines_inputs_rotates_affinity_and_builds_hints() {
    // Uncapped host: effective == host, not capped, no hints, no subset.
    let uncapped = CpuBudget::new(vec![0, 1, 2, 3], 4, None, None);
    assert_eq!(uncapped.effective_cpus(), 4);
    assert!(!uncapped.is_capped());
    assert_eq!(uncapped.affinity_subset_for(0), None);
    assert_eq!(uncapped.affinity_subset(), None);
    assert_eq!(uncapped.concurrency_env_hints(|_| None), Vec::new());

    // Deterministic rotation spreads sibling lanes across disjoint cores instead
    // of piling onto CPUs 0..N, wrapping cleanly around the allowed CPU list.
    let sixteen = CpuBudget::new((0..16).collect(), 16, None, Some(4));
    assert_eq!(sixteen.affinity_subset_for(0), Some(vec![0, 1, 2, 3]));
    assert_eq!(sixteen.affinity_subset_for(1), Some(vec![4, 5, 6, 7]));
    assert_eq!(sixteen.affinity_subset_for(2), Some(vec![8, 9, 10, 11]));
    assert_eq!(sixteen.affinity_subset_for(3), Some(vec![12, 13, 14, 15]));
    assert_eq!(sixteen.affinity_subset_for(4), Some(vec![0, 1, 2, 3]));

    let non_contiguous = CpuBudget::new(vec![10, 20, 30, 40, 50], 64, None, Some(3));
    assert_eq!(
        non_contiguous.affinity_subset_for(0),
        Some(vec![10, 20, 30])
    );
    assert_eq!(
        non_contiguous.affinity_subset_for(1),
        Some(vec![40, 50, 10])
    );
    assert_eq!(
        non_contiguous.affinity_subset_for(2),
        Some(vec![20, 30, 40])
    );

    // Cgroup quota smaller than affinity: exports all four concurrency hints.
    let cgroup_capped = CpuBudget::new(vec![4, 5, 6, 7], 16, Some(2), None);
    assert_eq!(cgroup_capped.effective_cpus(), 2);
    assert!(cgroup_capped.is_capped());
    assert_eq!(cgroup_capped.affinity_subset_for(0), Some(vec![4, 5]));
    assert_eq!(
        cgroup_capped.concurrency_env_hints(|_| None),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (RUST_TEST_THREADS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
            (PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "2".to_string()),
        ]
    );

    // Explicit max_cpus wins when tighter than both affinity and cgroup.
    let max_capped = CpuBudget::new(vec![0, 1, 2, 3], 16, Some(3), Some(1));
    assert_eq!(max_capped.effective_cpus(), 1);
    assert!(max_capped.is_capped());
    assert_eq!(max_capped.affinity_subset_for(0), Some(vec![0]));

    // Affinity smaller than host: capped, exports hints, no narrower mask needed.
    let pinned = CpuBudget::new(vec![8, 9], 128, None, None);
    assert_eq!(pinned.effective_cpus(), 2);
    assert!(pinned.is_capped());
    assert_eq!(pinned.affinity_subset_for(1), None);

    // Explicit max_cpus ALWAYS returns Some from affinity_subset_for (no equal-length
    // shortcut) even when effective >= affinity_cpus.len().
    let loose_cap = CpuBudget::new(vec![0, 1], 2, None, Some(8));
    assert_eq!(loose_cap.effective_cpus(), 2);
    assert!(loose_cap.is_capped());
    assert_eq!(loose_cap.affinity_subset_for(0), Some(vec![0, 1]));

    let single_equal = CpuBudget::new(vec![3], 8, None, Some(1));
    assert_eq!(single_equal.effective_cpus(), 1);
    assert_eq!(single_equal.affinity_subset_for(0), Some(vec![3]));

    // Zero inputs floor at 1; explicit max_cpus with empty affinity returns Some([])
    // so narrow_thread_affinity fails closed instead of silently skipping.
    let floored = CpuBudget::new(Vec::new(), 0, Some(0), Some(0));
    assert_eq!(floored.effective_cpus(), 1);
    assert!(floored.is_capped());
    assert_eq!(floored.affinity_subset_for(0), Some(Vec::new()));

    // Concurrency hints preserve overrides <= effective and non-numeric values,
    // while clamping any numeric override > effective down to effective.
    assert_eq!(
        cgroup_capped.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("1")),
            CARGO_BUILD_JOBS_ENV => Some(OsString::from("4")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("2")),
            _ => None,
        }),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
        ]
    );
    assert_eq!(
        cgroup_capped.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("auto")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("8")),
            _ => None,
        }),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
            (PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "2".to_string()),
        ]
    );
}

#[test]
fn concurrency_env_hints_clamps_overflowing_numeric_values_and_preserves_zero_and_auto() {
    let budget = CpuBudget::new(vec![0, 1, 2, 3], 4, None, Some(2));
    // Overflowing unsigned integers (with or without surrounding whitespace)
    // must be clamped down to effective_cpus(), while "0" and symbolic "auto"
    // are preserved and valid usize values > budget are clamped.
    assert_eq!(
        budget.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("0")),
            CARGO_BUILD_JOBS_ENV => Some(OsString::from("auto")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("18446744073709551616")),
            _ => None,
        }),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "2".to_string()),
        ]
    );
    assert_eq!(
        budget.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("  18446744073709551616  ")),
            CARGO_BUILD_JOBS_ENV => Some(OsString::from("999999999999999999999999999999")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("3")),
            _ => None,
        }),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (RUST_TEST_THREADS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
            (PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "2".to_string()),
        ]
    );
    // Empty/whitespace values receive the budget while valid values <= budget stay intact.
    assert_eq!(
        budget.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("   ")),
            CARGO_BUILD_JOBS_ENV => Some(OsString::from("2")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("1")),
            _ => None,
        }),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (RUST_TEST_THREADS_ENV, "2".to_string()),
        ]
    );
    // Malformed non-numeric tokens that overflow during prefix parsing (e.g.
    // "999...9auto") or lone "+" are NOT numeric overrides and stay untouched.
    assert_eq!(
        budget.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("999999999999999999999999999999auto")),
            CARGO_BUILD_JOBS_ENV => Some(OsString::from("+999999999999999999999999999999auto")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("+")),
            _ => None,
        }),
        vec![(EFFECTIVE_CPUS_ENV, "2".to_string())]
    );
    // Optional leading '+' unsigned integers follow the same budget comparison.
    assert_eq!(
        budget.concurrency_env_hints(|k| match k {
            RUST_TEST_THREADS_ENV => Some(OsString::from("+1")),
            CARGO_BUILD_JOBS_ENV => Some(OsString::from("+16")),
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV => Some(OsString::from("+18446744073709551616")),
            _ => None,
        }),
        vec![
            (EFFECTIVE_CPUS_ENV, "2".to_string()),
            (CARGO_BUILD_JOBS_ENV, "2".to_string()),
            (PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "2".to_string()),
        ]
    );
}

#[test]
fn command_env_clear_safety_env_map_and_box_environment_respect_overrides() {
    let mut cmd = Command::new("true");
    assert_eq!(
        command_env_value_with(&cmd, RUST_TEST_THREADS_ENV, true, |_| None),
        None
    );
    assert_eq!(
        command_env_value_with(&cmd, RUST_TEST_THREADS_ENV, true, |_| {
            Some(OsString::from("4"))
        }),
        Some(OsString::from("4"))
    );
    assert_eq!(
        command_env_value_with(&cmd, RUST_TEST_THREADS_ENV, true, |_| {
            Some(OsString::new())
        }),
        Some(OsString::new())
    );
    // Cleared command (inherits_parent_env = false) ignores parent env!
    assert_eq!(
        command_env_value_with(&cmd, RUST_TEST_THREADS_ENV, false, |_| {
            Some(OsString::from("4"))
        }),
        None
    );

    cmd.env(RUST_TEST_THREADS_ENV, "9");
    assert_eq!(
        command_env_value_with(&cmd, RUST_TEST_THREADS_ENV, false, |_| None),
        Some(OsString::from("9"))
    );
    cmd.env_remove(RUST_TEST_THREADS_ENV);
    assert_eq!(
        command_env_value_with(&cmd, RUST_TEST_THREADS_ENV, true, |_| {
            Some(OsString::from("4"))
        }),
        None
    );

    let budget = CpuBudget::new(vec![0, 1, 2, 3], 4, None, Some(2));
    // Command with env_clear() receives all four hints even if parent sets them.
    let mut cleared = Command::new("true");
    cleared.env_clear();
    budget.apply_env_to_command(&mut cleared, false);
    let cleared_envs: BTreeMap<OsString, Option<OsString>> = cleared
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(OsStr::to_os_string)))
        .collect();
    for key in [
        EFFECTIVE_CPUS_ENV,
        RUST_TEST_THREADS_ENV,
        CARGO_BUILD_JOBS_ENV,
        PYTEST_XDIST_AUTO_NUM_WORKERS_ENV,
    ] {
        assert_eq!(cleared_envs[OsStr::new(key)], Some(OsString::from("2")));
    }

    // Inheriting command with no explicit env consults parent env and still sets BROKKR_EFFECTIVE_CPUS.
    let mut inherited = Command::new("true");
    budget.apply_env_to_command(&mut inherited, true);
    let inherited_envs: BTreeMap<OsString, Option<OsString>> = inherited
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(OsStr::to_os_string)))
        .collect();
    assert_eq!(
        inherited_envs[OsStr::new(EFFECTIVE_CPUS_ENV)],
        Some(OsString::from("2"))
    );

    // Inheriting command preserves stricter overrides (<= effective), clamps higher
    // numeric overrides down to effective, and populates removed ones.
    let mut target = Command::new("true");
    target.env(RUST_TEST_THREADS_ENV, "1");
    target.env(CARGO_BUILD_JOBS_ENV, "7");
    target.env_remove(PYTEST_XDIST_AUTO_NUM_WORKERS_ENV);
    budget.apply_env_to_command(&mut target, true);
    let envs: BTreeMap<OsString, Option<OsString>> = target
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(OsStr::to_os_string)))
        .collect();
    assert_eq!(
        envs[OsStr::new(EFFECTIVE_CPUS_ENV)],
        Some(OsString::from("2"))
    );
    assert_eq!(
        envs[OsStr::new(RUST_TEST_THREADS_ENV)],
        Some(OsString::from("1"))
    );
    assert_eq!(
        envs[OsStr::new(CARGO_BUILD_JOBS_ENV)],
        Some(OsString::from("2"))
    );
    assert_eq!(
        envs[OsStr::new(PYTEST_XDIST_AUTO_NUM_WORKERS_ENV)],
        Some(OsString::from("2"))
    );
}

#[test]
fn env_map_and_box_environment_apply_caps_and_preserve_overrides() {
    let budget = CpuBudget::new(vec![0, 1, 2, 3], 4, None, Some(2));
    // apply_to_env_map propagates BROKKR_MAX_CPUS + hints, clamping looser numeric
    // hints down to effective while preserving stricter overrides (<= effective).
    let mut map = BTreeMap::new();
    map.insert(RUST_TEST_THREADS_ENV.to_string(), "1".to_string());
    map.insert(CARGO_BUILD_JOBS_ENV.to_string(), "5".to_string());
    map.insert(PYTEST_XDIST_AUTO_NUM_WORKERS_ENV.to_string(), String::new());
    budget.apply_to_env_map(&mut map);
    assert_eq!(map[MAX_CPUS_ENV], "2");
    assert_eq!(map[EFFECTIVE_CPUS_ENV], "2");
    assert_eq!(map[RUST_TEST_THREADS_ENV], "1");
    assert_eq!(map[CARGO_BUILD_JOBS_ENV], "2");
    assert_eq!(map[PYTEST_XDIST_AUTO_NUM_WORKERS_ENV], "2");

    // inherited_env_overlay_with omits already-stricter parent hints while setting
    // BROKKR_MAX_CPUS, BROKKR_EFFECTIVE_CPUS, unset hints, and clamping looser hints.
    let overlay = budget.inherited_env_overlay_with(|k| match k {
        RUST_TEST_THREADS_ENV => Some(OsString::from("1")),
        CARGO_BUILD_JOBS_ENV => Some(OsString::from("6")),
        _ => None,
    });
    assert_eq!(overlay[MAX_CPUS_ENV], "2");
    assert_eq!(overlay[EFFECTIVE_CPUS_ENV], "2");
    assert!(!overlay.contains_key(RUST_TEST_THREADS_ENV));
    assert_eq!(overlay[CARGO_BUILD_JOBS_ENV], "2");
    assert_eq!(overlay[PYTEST_XDIST_AUTO_NUM_WORKERS_ENV], "2");

    // Cgroup-only cap (max_cpus: None) omits BROKKR_MAX_CPUS while still exporting hints.
    let cgroup_only = CpuBudget::new(vec![0, 1, 2, 3], 4, Some(2), None);
    let cgroup_overlay = cgroup_only.inherited_env_overlay_with(|_| None);
    assert!(!cgroup_overlay.contains_key(MAX_CPUS_ENV));
    assert_eq!(cgroup_overlay[EFFECTIVE_CPUS_ENV], "2");
    assert_eq!(cgroup_overlay[RUST_TEST_THREADS_ENV], "2");
    assert_eq!(cgroup_overlay[CARGO_BUILD_JOBS_ENV], "2");
    assert_eq!(cgroup_overlay[PYTEST_XDIST_AUTO_NUM_WORKERS_ENV], "2");

    let live_overlay = budget.inherited_env_overlay();
    assert_eq!(live_overlay[MAX_CPUS_ENV], "2");
    assert_eq!(live_overlay[EFFECTIVE_CPUS_ENV], "2");

    // Cgroup-only cap omits BROKKR_MAX_CPUS while exporting concurrency hints.
    let cgroup_only = CpuBudget::new(vec![0, 1, 2, 3], 4, Some(2), None);
    let mut cg_map = BTreeMap::new();
    cgroup_only.apply_to_env_map(&mut cg_map);
    assert!(!cg_map.contains_key(MAX_CPUS_ENV));
    assert_eq!(cg_map[EFFECTIVE_CPUS_ENV], "2");

    // Uncapped budget leaves map untouched.
    let uncapped = CpuBudget::new(vec![0, 1], 2, None, None);
    let mut empty_map = BTreeMap::new();
    uncapped.apply_to_env_map(&mut empty_map);
    assert!(empty_map.is_empty());

    let spec = HandsSpec::default();
    let home = Path::new("/tmp/home");
    let boxed_capped = box_environment(&spec, home, &budget);
    assert!(boxed_capped.contains(&(EFFECTIVE_CPUS_ENV, "2".to_string())));
    assert!(boxed_capped.contains(&(RUST_TEST_THREADS_ENV, "2".to_string())));
    assert!(boxed_capped.contains(&(CARGO_BUILD_JOBS_ENV, "2".to_string())));
    assert!(boxed_capped.contains(&(PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "2".to_string())));

    let boxed_uncapped = box_environment(&spec, home, &uncapped);
    assert!(!boxed_uncapped.iter().any(|(k, _)| *k == EFFECTIVE_CPUS_ENV));
}

#[test]
fn detect_returns_valid_budget_and_combines_max_cpus() {
    let detected = CpuBudget::detect(Some(1)).unwrap();
    assert_eq!(detected.effective_cpus(), 1);
    assert!(detected.is_capped());
    let default = CpuBudget::detect(None).unwrap();
    assert!(default.effective_cpus() >= 1);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_affinity_fails_closed_on_error_and_binds_and_restores_on_success() {
    // Error and empty paths of narrow_thread_affinity_with fail closed with typed errors.
    assert!(cpu_set_for(&[]).is_none());
    assert!(cpu_set_for(&[rustix::thread::CpuSet::MAX_CPU + 1]).is_none());

    let invalid = narrow_thread_affinity_with(&[], || Err(rustix::io::Errno::PERM), |_| Ok(()))
        .err()
        .unwrap();
    assert!(matches!(invalid, CpuBudgetError::Affinity { ref cpus, .. } if cpus.is_empty()));

    let get_err = narrow_thread_affinity_with(&[0, 1], || Err(rustix::io::Errno::PERM), |_| Ok(()))
        .err()
        .unwrap();
    assert!(matches!(
        &get_err,
        CpuBudgetError::Affinity { cpus, source }
            if cpus == &[0, 1] && source.kind() == std::io::ErrorKind::PermissionDenied
    ));
    assert!(
        get_err
            .to_string()
            .starts_with("could not bind CPU affinity to CPUs 0,1: "),
        "{get_err}"
    );
    assert!(std::error::Error::source(&get_err).is_some());

    let before = rustix::thread::sched_getaffinity(None).unwrap();
    let set_err =
        narrow_thread_affinity_with(&[0], || Ok(before), |_| Err(rustix::io::Errno::PERM))
            .err()
            .unwrap();
    assert!(matches!(
        &set_err,
        CpuBudgetError::Affinity { cpus, source }
            if cpus == &[0] && source.kind() == std::io::ErrorKind::PermissionDenied
    ));

    // with_affinity_with MUST refuse without invoking spawn when narrowing fails!
    let capped_two = CpuBudget::new(vec![0, 1, 2, 3], 4, None, Some(1));
    let mut spawned = false;
    let refused = capped_two
        .with_affinity_with(
            || {
                spawned = true;
            },
            |cpus| {
                Err(CpuBudgetError::Affinity {
                    cpus: cpus.to_vec(),
                    source: std::io::Error::from(rustix::io::Errno::PERM),
                })
            },
        )
        .unwrap_err();
    assert!(!spawned, "spawn must NOT run when affinity binding fails");
    assert!(matches!(refused, CpuBudgetError::Affinity { .. }));

    // Uncapped budget invokes spawn without calling narrow.
    let uncapped = CpuBudget::new(vec![0, 1], 2, None, None);
    let mut ran_uncapped = false;
    uncapped
        .with_affinity_with(
            || {
                ran_uncapped = true;
            },
            |_| unreachable!("no narrowing when uncapped and effective == affinity"),
        )
        .unwrap();
    assert!(ran_uncapped);

    let allowed = detect_affinity_cpus(Some(1)).unwrap();
    assert!(!allowed.is_empty());
    let host = detect_host_cpus(allowed.len()).max(allowed.len());
    let capped = CpuBudget::new(allowed.clone(), host, None, Some(1));
    let expected_cpu = capped
        .affinity_subset()
        .map_or(allowed[0], |subset| subset[0]);

    // Spawn a real child inside with_affinity + apply_env_to_command and verify
    // its inherited kernel CPU affinity mask and all four concurrency env vars.
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r#"printf '%s|%s|%s|%s|%s' "$BROKKR_EFFECTIVE_CPUS" "$RUST_TEST_THREADS" "$CARGO_BUILD_JOBS" "$PYTEST_XDIST_AUTO_NUM_WORKERS" "$(grep '^Cpus_allowed_list:' /proc/self/status | awk '{print $2}')""#,
    ]);
    cmd.env_remove(RUST_TEST_THREADS_ENV);
    cmd.env_remove(CARGO_BUILD_JOBS_ENV);
    cmd.env_remove(PYTEST_XDIST_AUTO_NUM_WORKERS_ENV);
    capped.apply_env_to_command(&mut cmd, true);
    let out = capped.with_affinity(|| cmd.output().unwrap()).unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout, format!("1|1|1|1|{expected_cpu}"));

    // Parent thread's affinity is restored after normal return.
    assert_eq!(rustix::thread::sched_getaffinity(None).unwrap(), before);

    // Parent thread's affinity is restored even if the spawn closure panics.
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = capped.with_affinity(|| -> () {
            let narrowed = rustix::thread::sched_getaffinity(None).unwrap();
            assert_eq!(narrowed.count(), 1);
            assert!(narrowed.is_set(expected_cpu));
            panic!("simulated spawn unwind");
        });
    }));
    assert!(panicked.is_err());
    assert_eq!(rustix::thread::sched_getaffinity(None).unwrap(), before);
}

#[cfg(target_os = "linux")]
#[test]
fn explicit_max_cpus_always_invokes_affinity_binding_without_equal_length_shortcut() {
    let equal_capped = CpuBudget::new(vec![0], 8, None, Some(1));
    let mut narrowed_cpus = None;
    let equal_err = equal_capped
        .with_affinity_with(
            || unreachable!("spawn must not run when narrow fails"),
            |cpus| {
                narrowed_cpus = Some(cpus.to_vec());
                Err(CpuBudgetError::Affinity {
                    cpus: cpus.to_vec(),
                    source: std::io::Error::from(rustix::io::Errno::PERM),
                })
            },
        )
        .unwrap_err();
    assert_eq!(narrowed_cpus, Some(vec![0]));
    assert!(matches!(equal_err, CpuBudgetError::Affinity { .. }));
}

#[cfg(target_os = "linux")]
struct BoxedFixture {
    dir: tempfile::TempDir,
    work: PathBuf,
    artifacts: PathBuf,
    scratch: PathBuf,
    session: PathBuf,
    spec: HandsSpec,
    reach: crate::hands::Sealed,
}

#[cfg(target_os = "linux")]
impl BoxedFixture {
    fn new(max_cpus: Option<usize>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let artifacts = work.join(".forge/artifacts");
        let scratch = dir.path().join("scratch");
        let session = dir.path().join("session");
        let home = dir.path().join("home");
        for path in [&work, &artifacts, &scratch, &session, &home] {
            std::fs::create_dir_all(path).unwrap();
        }
        let spec = HandsSpec {
            network: false,
            binds: Vec::new(),
            max_cpus,
        };
        let facts = crate::hands::git_facts(&work);
        let reach = crate::hands::seal(&spec, &home, &work, &facts, None);
        Self {
            dir,
            work,
            artifacts,
            scratch,
            session,
            spec,
            reach,
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn boxed_workspace_and_launch_io_fail_closed_on_budget_and_affinity_errors() {
    use crate::executable;
    use crate::hands::sealed::Masks;
    use crate::hands::session::Anchor;
    use crate::hands::{OverlayWrites, Workspace};

    let fx = BoxedFixture::new(Some(1));
    let fake_bwrap = executable::install(fx.dir.path(), "bwrap", "#!/bin/sh\nexit 0\n");
    let anchor = Anchor::open(&fx.scratch).unwrap();
    let writes_anchor = Anchor::open(&fx.session).unwrap();
    let ws = Workspace {
        spec: &fx.spec,
        workdir: &fx.work,
        artifacts: &fx.artifacts,
        sealed: &fx.reach,
        scratch: &anchor,
        writes: OverlayWrites::Session(&writes_anchor),
        identity: &[],
        bundle_root: None,
        masks: Masks::Named,
    };

    // Workspace::boxed_with fails closed when CPU budget detection fails.
    crate::hands::tests::allow_boxed_without_sysfs();
    let detect_err = ws
        .boxed_with(&["true".to_string()], |_| {
            Err(CpuBudgetError::InvalidMaxCpusEnv {
                value: "0".to_string(),
            })
        })
        .unwrap_err();
    assert!(
        detect_err
            .to_string()
            .contains("BROKKR_MAX_CPUS must be an integer >= 1, got '0'"),
        "{detect_err}"
    );

    // Boxed::launch_io fails closed without invoking start when affinity fails.
    let unbindable = CpuBudget::new(
        vec![
            rustix::thread::CpuSet::MAX_CPU + 1,
            rustix::thread::CpuSet::MAX_CPU + 2,
        ],
        4,
        None,
        Some(1),
    );
    crate::hands::tests::allow_boxed_without_sysfs();
    let boxed = ws
        .boxed(&["true".to_string()])
        .unwrap()
        .with_budget_for_test(unbindable);
    let mut started = false;
    let launch_err = boxed
        .launch_io(&fake_bwrap, |_| {
            started = true;
            Ok(())
        })
        .unwrap_err();
    assert!(!started, "bwrap must NOT spawn when affinity binding fails");
    assert!(
        launch_err
            .to_string()
            .contains("could not bind CPU affinity to CPUs"),
        "{launch_err}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn boxed_execute_in_exports_all_concurrency_hints_and_binds_affinity() {
    use std::time::Duration;

    use crate::executable;
    use crate::hands::execute_in;

    let fx = BoxedFixture::new(Some(1));
    let record = fx.dir.path().join("argv.txt");
    let cpus_file = fx.dir.path().join("cpus.txt");
    let fake_bwrap = executable::install(
        fx.dir.path(),
        "bwrap",
        "#!/bin/sh\ndir=${0%/*}\nprintf '%s\n' \"$@\" > \"$dir/argv.txt\"\nawk '/^Cpus_allowed_list:/ { print $2 }' /proc/self/status > \"$dir/cpus.txt\"\n",
    );

    crate::hands::tests::allow_boxed_without_sysfs();
    let ran = execute_in(
        &fake_bwrap,
        &fx.spec,
        &fx.work,
        &fx.artifacts,
        &fx.reach,
        &fx.scratch,
        &fx.session,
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
        (PYTEST_XDIST_AUTO_NUM_WORKERS_ENV, "1"),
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
