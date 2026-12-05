//! Cgroup v2 `cpu.max` and affinity-aware CPU budget detection, Linux CPU
//! affinity narrowing, and bounded concurrency environment hints (#1572).
//!
//! Observing the host (`detect_affinity_cpus`, `detect_host_cpus`,
//! `detect_cgroup_cpu_max`) is split from deciding the effective budget
//! (`CpuBudget`), so every parsing and combining rule is tested hermetically
//! (decision 0071 ruling 10). Linux affinity calls use `rustix::thread`'s safe
//! wrappers with zero `unsafe` code.

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[cfg(test)]
mod tests;

/// Exported to capped seat processes with the effective CPU budget.
pub const EFFECTIVE_CPUS_ENV: &str = "BROKKR_EFFECTIVE_CPUS";
/// Optional environment-level CPU cap combined into every detected budget.
pub const MAX_CPUS_ENV: &str = "BROKKR_MAX_CPUS";
/// Rust test harness thread hint exported when unset under a CPU cap.
pub const RUST_TEST_THREADS_ENV: &str = "RUST_TEST_THREADS";
/// Cargo parallel build job hint exported when unset under a CPU cap.
pub const CARGO_BUILD_JOBS_ENV: &str = "CARGO_BUILD_JOBS";

/// Observed and configured CPU inputs for one seat's effective CPU budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuBudget {
    affinity_cpus: Vec<usize>,
    host_cpus: usize,
    cgroup_quota: Option<usize>,
    max_cpus: Option<usize>,
}

impl CpuBudget {
    /// Construct a budget from explicit observations and optional caps.
    #[cfg(test)]
    pub(crate) fn new(
        affinity_cpus: Vec<usize>,
        host_cpus: usize,
        cgroup_quota: Option<usize>,
        max_cpus: Option<usize>,
    ) -> CpuBudget {
        CpuBudget {
            affinity_cpus,
            host_cpus,
            cgroup_quota,
            max_cpus,
        }
    }

    /// Observe this process's CPU affinity, host core count, Linux cgroup v2
    /// `cpu.max` quota, and optional `BROKKR_MAX_CPUS` environment cap,
    /// combined with an optional per-seat or per-recipe `max_cpus` cap.
    pub fn detect(max_cpus: Option<usize>) -> CpuBudget {
        let env_cap = parse_max_cpus_env(std::env::var(MAX_CPUS_ENV).ok().as_deref());
        let cap = min_option(max_cpus, env_cap);
        let affinity_cpus = detect_affinity_cpus();
        let host_cpus = detect_host_cpus(affinity_cpus.len())
            .max(affinity_cpus.len())
            .max(1);
        let cgroup_quota = detect_cgroup_cpu_max();
        CpuBudget {
            affinity_cpus,
            host_cpus,
            cgroup_quota,
            max_cpus: cap,
        }
    }

    /// Effective CPU budget: `min(affinity, cgroup_quota, max_cpus)`, floored
    /// at `1`.
    pub(crate) fn effective_cpus(&self) -> usize {
        let mut budget = self.affinity_cpus.len().max(1);
        if let Some(quota) = self.cgroup_quota {
            budget = budget.min(quota.max(1));
        }
        if let Some(cap) = self.max_cpus {
            budget = budget.min(cap.max(1));
        }
        budget
    }

    /// Whether a CPU cap is configured or detected below host core count.
    pub(crate) fn is_capped(&self) -> bool {
        self.max_cpus.is_some()
            || self.cgroup_quota.is_some()
            || self.effective_cpus() < self.host_cpus.max(1)
    }

    /// The strict subset of currently-allowed CPU IDs to bind a child process
    /// to on Linux, or `None` when the child already inherits the desired mask.
    pub(crate) fn affinity_subset(&self) -> Option<&[usize]> {
        let effective = self.effective_cpus();
        (effective < self.affinity_cpus.len()).then(|| &self.affinity_cpus[..effective])
    }

    /// Bounded concurrency hints to export when this budget is capped:
    /// [`EFFECTIVE_CPUS_ENV`] always, plus [`RUST_TEST_THREADS_ENV`] and
    /// [`CARGO_BUILD_JOBS_ENV`] when `is_set` reports them unset.
    pub fn concurrency_env_hints(
        &self,
        is_set: impl Fn(&str) -> bool,
    ) -> Vec<(&'static str, String)> {
        if !self.is_capped() {
            return Vec::new();
        }
        let effective = self.effective_cpus().to_string();
        let mut hints = Vec::with_capacity(3);
        hints.push((EFFECTIVE_CPUS_ENV, effective.clone()));
        if !is_set(RUST_TEST_THREADS_ENV) {
            hints.push((RUST_TEST_THREADS_ENV, effective.clone()));
        }
        if !is_set(CARGO_BUILD_JOBS_ENV) {
            hints.push((CARGO_BUILD_JOBS_ENV, effective));
        }
        hints
    }

    /// Apply bounded concurrency hints to `command` when this budget is capped,
    /// leaving any `RUST_TEST_THREADS` or `CARGO_BUILD_JOBS` already set on
    /// `command` or inherited from the parent environment untouched.
    pub fn apply_env_to_command(&self, command: &mut Command) {
        let hints = self.concurrency_env_hints(|name| command_has_env(command, name));
        for (key, value) in hints {
            command.env(key, value);
        }
    }

    /// Run `spawn` while narrowing the calling thread's Linux CPU affinity to
    /// [`Self::affinity_subset`], restoring the previous affinity mask on
    /// return or unwind. Children spawned inside `spawn` inherit the narrowed
    /// mask atomically at `fork`/`clone` time on the calling thread, preserving
    /// `bwrap --die-with-parent` without `unsafe`.
    pub fn with_affinity<R>(&self, spawn: impl FnOnce() -> R) -> R {
        #[cfg(target_os = "linux")]
        let _guard = self.affinity_subset().and_then(narrow_thread_affinity);
        spawn()
    }
}

/// Minimum of two optional caps, treating `None` as unbounded.
fn min_option(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// Parse an optional `BROKKR_MAX_CPUS` value: positive integers (`>= 1`) only.
pub(crate) fn parse_max_cpus_env(raw: Option<&str>) -> Option<usize> {
    raw?.trim().parse::<usize>().ok().filter(|&n| n >= 1)
}

/// Parse a Linux cgroup v2 `cpu.max` file (`"<quota> <period>"` or
/// `"max <period>"`), returning `ceil(quota / period)` floored at `1`, or
/// `None` when unlimited (`"max"`) or malformed/non-positive.
pub(crate) fn parse_cpu_max(content: &str) -> Option<usize> {
    let mut parts = content.split_whitespace();
    let quota_str = parts.next()?;
    let period_str = parts.next()?;
    if parts.next().is_some() || quota_str == "max" {
        return None;
    }
    let quota: u64 = quota_str.parse().ok()?;
    let period: u64 = period_str.parse().ok()?;
    if quota == 0 || period == 0 {
        return None;
    }
    let cpus = quota.div_ceil(period);
    Some(usize::try_from(cpus).unwrap_or(usize::MAX).max(1))
}

/// Extract the unified cgroup v2 relative path from `/proc/self/cgroup`
/// content (the line prefixed by `"0::"`).
pub(crate) fn parse_cgroup_v2_path(proc_cgroup: &str) -> Option<&str> {
    proc_cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(str::trim)
}

/// Build the leaf-to-root sequence of `cpu.max` paths under `cgroup_root` for
/// `cgroup_rel`. Rejects any `..` segment so untrusted input cannot escape
/// `cgroup_root`.
pub(crate) fn cgroup_cpu_max_paths(cgroup_root: &Path, cgroup_rel: &str) -> Vec<PathBuf> {
    let mut segments = Vec::new();
    for component in Path::new(cgroup_rel).components() {
        match component {
            Component::Normal(seg) => segments.push(seg),
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) => return Vec::new(),
        }
    }
    let mut paths = Vec::with_capacity(segments.len() + 1);
    for depth in (0..=segments.len()).rev() {
        let mut dir = cgroup_root.to_path_buf();
        for seg in &segments[..depth] {
            dir.push(seg);
        }
        paths.push(dir.join("cpu.max"));
    }
    paths
}

/// Read and parse a single cgroup v2 `cpu.max` file, returning `None` when
/// missing, unreadable, unlimited, or malformed.
pub(crate) fn read_cgroup_cpu_max_file(path: &Path) -> Option<usize> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|content| parse_cpu_max(&content))
}

/// Walk from the process's cgroup v2 directory up to `cgroup_root`, returning
/// the tightest finite `cpu.max` CPU count across all readable ancestors.
pub(crate) fn read_cgroup_cpu_max_in(cgroup_root: &Path, proc_cgroup: &Path) -> Option<usize> {
    let raw = std::fs::read_to_string(proc_cgroup).ok()?;
    let rel = parse_cgroup_v2_path(&raw)?;
    cgroup_cpu_max_paths(cgroup_root, rel)
        .iter()
        .filter_map(|path| read_cgroup_cpu_max_file(path))
        .min()
}

/// Detect this process's Linux cgroup v2 `cpu.max` CPU quota, if any.
fn detect_cgroup_cpu_max() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        read_cgroup_cpu_max_in(Path::new("/sys/fs/cgroup"), Path::new("/proc/self/cgroup"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Parse a Linux sysfs CPU list such as `"0-127"` or `"0-3,8-11"` into its
/// total CPU count.
pub(crate) fn parse_cpu_list(content: &str) -> Option<usize> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut total: usize = 0;
    for part in trimmed.split(',') {
        let count = match part.split_once('-') {
            Some((start, end)) => {
                let lo: usize = start.trim().parse().ok()?;
                let hi: usize = end.trim().parse().ok()?;
                hi.checked_sub(lo)?.checked_add(1)?
            }
            None => {
                let _: usize = part.trim().parse().ok()?;
                1
            }
        };
        total = total.checked_add(count)?;
    }
    (total >= 1).then_some(total)
}

/// Count per-CPU lines (`cpu0 ...`, `cpu1 ...`) in Linux `/proc/stat`, which
/// remains readable inside bubblewrap namespaces where `/sys` is absent.
pub(crate) fn parse_proc_stat_cpus(content: &str) -> Option<usize> {
    let count = content
        .lines()
        .filter(|line| {
            let Some(rest) = line.strip_prefix("cpu") else {
                return false;
            };
            let mut chars = rest.chars();
            chars.next().is_some_and(|ch| ch.is_ascii_digit())
                && chars
                    .find(|ch| !ch.is_ascii_digit())
                    .is_some_and(|ch| ch.is_ascii_whitespace())
        })
        .count();
    (count >= 1).then_some(count)
}

/// Detect the host's online CPU count from sysfs or `/proc/stat`, falling back
/// to `fallback`.
fn detect_host_cpus_in(online_path: &Path, proc_stat_path: &Path, fallback: usize) -> usize {
    std::fs::read_to_string(online_path)
        .ok()
        .and_then(|s| parse_cpu_list(&s))
        .or_else(|| {
            std::fs::read_to_string(proc_stat_path)
                .ok()
                .and_then(|s| parse_proc_stat_cpus(&s))
        })
        .unwrap_or_else(|| fallback.max(1))
}

fn detect_host_cpus(fallback: usize) -> usize {
    #[cfg(target_os = "linux")]
    {
        detect_host_cpus_in(
            Path::new("/sys/devices/system/cpu/online"),
            Path::new("/proc/stat"),
            fallback,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        available_parallelism_count().max(fallback).max(1)
    }
}

fn available_parallelism_count() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

fn detect_affinity_cpus_with(
    read_affinity: impl FnOnce() -> Option<Vec<usize>>,
    fallback: impl FnOnce() -> usize,
) -> Vec<usize> {
    match read_affinity() {
        Some(cpus) if !cpus.is_empty() => cpus,
        _ => (0..fallback().max(1)).collect(),
    }
}

/// Detect the ordered list of CPU IDs permitted to the calling thread.
fn detect_affinity_cpus() -> Vec<usize> {
    #[cfg(target_os = "linux")]
    {
        detect_affinity_cpus_with(linux_affinity_cpus, available_parallelism_count)
    }
    #[cfg(not(target_os = "linux"))]
    {
        (0..available_parallelism_count()).collect()
    }
}

#[cfg(target_os = "linux")]
fn linux_affinity_cpus() -> Option<Vec<usize>> {
    rustix::thread::sched_getaffinity(None).ok().map(|set| {
        (0..rustix::thread::CpuSet::MAX_CPU)
            .filter(|&cpu| set.is_set(cpu))
            .collect()
    })
}

fn command_has_env(command: &Command, name: &str) -> bool {
    command_has_env_with(command, name, |key| std::env::var_os(key))
}

fn command_has_env_with(
    command: &Command,
    name: &str,
    inherited: impl FnOnce(&str) -> Option<OsString>,
) -> bool {
    let target = OsStr::new(name);
    for (key, value) in command.get_envs() {
        if key == target {
            return value.is_some_and(|v| !v.is_empty());
        }
    }
    inherited(name).is_some_and(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
struct AffinityGuard {
    saved: rustix::thread::CpuSet,
}

#[cfg(target_os = "linux")]
impl Drop for AffinityGuard {
    fn drop(&mut self) {
        let _ = rustix::thread::sched_setaffinity(None, &self.saved);
    }
}

#[cfg(target_os = "linux")]
fn cpu_set_for(cpus: &[usize]) -> Option<rustix::thread::CpuSet> {
    let mut set = rustix::thread::CpuSet::new();
    for &cpu in cpus {
        if cpu < rustix::thread::CpuSet::MAX_CPU {
            set.set(cpu);
        }
    }
    (set.count() > 0).then_some(set)
}

#[cfg(target_os = "linux")]
fn narrow_thread_affinity(cpus: &[usize]) -> Option<AffinityGuard> {
    narrow_thread_affinity_with(
        cpus,
        || rustix::thread::sched_getaffinity(None),
        |set| rustix::thread::sched_setaffinity(None, set),
    )
}

#[cfg(target_os = "linux")]
fn narrow_thread_affinity_with(
    cpus: &[usize],
    get: impl FnOnce() -> rustix::io::Result<rustix::thread::CpuSet>,
    set: impl FnOnce(&rustix::thread::CpuSet) -> rustix::io::Result<()>,
) -> Option<AffinityGuard> {
    let target = cpu_set_for(cpus)?;
    let saved = get().ok()?;
    set(&target).ok().map(|()| AffinityGuard { saved })
}
