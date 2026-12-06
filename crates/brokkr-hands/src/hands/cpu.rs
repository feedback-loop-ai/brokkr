//! Cgroup v2 `cpu.max` and affinity-aware CPU budget detection, Linux CPU
//! affinity narrowing, and bounded concurrency environment hints (#1572).
//!
//! Observing the host (`detect_affinity_cpus`, `detect_host_cpus`,
//! `detect_cgroup_cpu_max`) is split from deciding the effective budget
//! (`CpuBudget`), so every parsing and combining rule is tested hermetically
//! (decision 0071 ruling 10). Linux affinity calls use `rustix::thread`'s safe
//! wrappers with zero `unsafe` code.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
#[cfg(any(target_os = "linux", test))]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(any(target_os = "linux", test))]
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use thiserror::Error;

#[cfg(test)]
mod tests;

/// Exported to capped seat processes with the effective CPU budget.
pub(crate) const EFFECTIVE_CPUS_ENV: &str = "BROKKR_EFFECTIVE_CPUS";
/// Optional environment-level CPU cap combined into every detected budget.
pub(crate) const MAX_CPUS_ENV: &str = "BROKKR_MAX_CPUS";
/// Rust test harness thread hint exported when unset under a CPU cap.
pub(crate) const RUST_TEST_THREADS_ENV: &str = "RUST_TEST_THREADS";
/// Cargo parallel build job hint exported when unset under a CPU cap.
pub(crate) const CARGO_BUILD_JOBS_ENV: &str = "CARGO_BUILD_JOBS";
/// Pytest-xdist auto worker hint exported when unset under a CPU cap.
pub(crate) const PYTEST_XDIST_AUTO_NUM_WORKERS_ENV: &str = "PYTEST_XDIST_AUTO_NUM_WORKERS";

/// Why a seat's [`CpuBudget`] could not be resolved or enforced.
#[derive(Debug, Error)]
pub enum CpuBudgetError {
    /// `BROKKR_MAX_CPUS` was present in the environment with a value other
    /// than a positive integer (`>= 1`).
    #[error("{MAX_CPUS_ENV} must be an integer >= 1, got '{value}'")]
    InvalidMaxCpusEnv { value: String },
    /// Reading the current Linux CPU affinity mask failed while an explicit
    /// `max_cpus` cap was configured, so affinity narrowing cannot be verified
    /// or safely applied.
    #[error("could not read current Linux CPU affinity mask: {source}")]
    ReadAffinity {
        #[source]
        source: std::io::Error,
    },
    /// Narrowing Linux CPU affinity to the resolved CPU subset failed.
    #[error("could not bind CPU affinity to CPUs {}: {source}", format_cpus(cpus))]
    Affinity {
        cpus: Vec<usize>,
        #[source]
        source: std::io::Error,
    },
}

fn format_cpus(cpus: &[usize]) -> String {
    cpus.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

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
    ///
    /// Fails closed with [`CpuBudgetError::InvalidMaxCpusEnv`] if
    /// `BROKKR_MAX_CPUS` is present and not a positive integer (`>= 1`), or
    /// with [`CpuBudgetError::ReadAffinity`] on Linux when an explicit
    /// `max_cpus` cap is active and the current affinity mask cannot be read.
    pub fn detect(max_cpus: Option<usize>) -> Result<CpuBudget, CpuBudgetError> {
        Self::detect_with_env(max_cpus, |key| std::env::var_os(key))
    }

    pub(crate) fn detect_with_env(
        max_cpus: Option<usize>,
        read_env: impl FnOnce(&str) -> Option<OsString>,
    ) -> Result<CpuBudget, CpuBudgetError> {
        let env_cap = parse_max_cpus_env(read_env(MAX_CPUS_ENV).as_deref())?;
        let cap = min_option(max_cpus, env_cap);
        let affinity_cpus = detect_affinity_cpus(cap)?;
        let host_cpus = detect_host_cpus(affinity_cpus.len())
            .max(affinity_cpus.len())
            .max(1);
        let cgroup_quota = detect_cgroup_cpu_max();
        Ok(CpuBudget {
            affinity_cpus,
            host_cpus,
            cgroup_quota,
            max_cpus: cap,
        })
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

    /// Select an `effective`-sized subset of `affinity_cpus` rotated by `seed`
    /// in `effective`-sized strides (`seed.wrapping_mul(effective) % total`),
    /// wrapping cleanly around `affinity_cpus`, or `None` when no explicit
    /// `max_cpus` cap is active and the child already inherits the desired
    /// mask.
    ///
    /// When an explicit `max_cpus` cap is configured, always returns `Some` so
    /// Linux `sched_setaffinity` is never skipped on an equal-length or stale
    /// mask.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn affinity_subset_for(&self, seed: usize) -> Option<Vec<usize>> {
        let effective = self.effective_cpus();
        let total = self.affinity_cpus.len();
        if self.max_cpus.is_none() && effective >= total {
            return None;
        }
        if total == 0 {
            return Some(Vec::new());
        }
        let count = effective.min(total);
        let start = seed.wrapping_mul(count) % total;
        Some(
            (0..count)
                .map(|idx| self.affinity_cpus[(start + idx) % total])
                .collect(),
        )
    }

    /// The CPU IDs to bind a child process to on Linux, rotated
    /// deterministically by the current process id, or `None` when no explicit
    /// `max_cpus` cap is active and the child already inherits the desired
    /// mask.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn affinity_subset(&self) -> Option<Vec<usize>> {
        self.affinity_subset_for(std::process::id() as usize)
    }

    /// Bounded concurrency hints to export when this budget is capped:
    /// `BROKKR_EFFECTIVE_CPUS` always, plus `RUST_TEST_THREADS`,
    /// `CARGO_BUILD_JOBS`, and `PYTEST_XDIST_AUTO_NUM_WORKERS` whenever
    /// `current` reports them unset, empty, or set to a positive numeric
    /// integer (including values that overflow `usize`) above
    /// `effective_cpus()`, never leaving numeric overrides higher than
    /// `BROKKR_EFFECTIVE_CPUS` while preserving numeric values at or below the
    /// budget and non-numeric symbolic tokens such as `"auto"`.
    pub(crate) fn concurrency_env_hints(
        &self,
        current: impl Fn(&str) -> Option<OsString>,
    ) -> Vec<(&'static str, String)> {
        if !self.is_capped() {
            return Vec::new();
        }
        let effective = self.effective_cpus();
        let effective_str = effective.to_string();
        let mut hints = Vec::with_capacity(4);
        hints.push((EFFECTIVE_CPUS_ENV, effective_str.clone()));
        for name in [
            RUST_TEST_THREADS_ENV,
            CARGO_BUILD_JOBS_ENV,
            PYTEST_XDIST_AUTO_NUM_WORKERS_ENV,
        ] {
            if hint_exceeds_budget(current(name).as_deref(), effective) {
                hints.push((name, effective_str.clone()));
            }
        }
        hints
    }

    /// Apply bounded concurrency hints to `command` when this budget is capped,
    /// clamping any `RUST_TEST_THREADS`, `CARGO_BUILD_JOBS`, or
    /// `PYTEST_XDIST_AUTO_NUM_WORKERS` that is unset, empty, or set to a
    /// positive numeric integer (including `usize`-overflowing values) higher
    /// than the effective CPU budget while preserving numeric overrides at or
    /// below the budget and non-numeric symbolic tokens such as `"auto"`.
    pub fn apply_env_to_command(&self, command: &mut Command, inherits_parent_env: bool) {
        let hints = self.concurrency_env_hints(|name| {
            command_env_value_with(command, name, inherits_parent_env, |key| {
                std::env::var_os(key)
            })
        });
        for (key, value) in hints {
            command.env(key, value);
        }
    }

    /// Apply bounded concurrency hints (and the effective `BROKKR_MAX_CPUS`
    /// cap when an explicit cap is configured) to an explicit child
    /// environment map such as an unboxed `exec` dispatch's `SpawnEnv::Exactly`
    /// table.
    pub fn apply_to_env_map(&self, env: &mut BTreeMap<String, String>) {
        if self.max_cpus.is_some() {
            env.insert(MAX_CPUS_ENV.to_string(), self.effective_cpus().to_string());
        }
        let hints = self.concurrency_env_hints(|name| env.get(name).map(OsString::from));
        for (key, value) in hints {
            env.insert(key.to_string(), value);
        }
    }

    /// Build an environment overlay for a child that inherits the current
    /// process environment (such as a non-exec model seat under the `harness`
    /// or `open` boundary), carrying `BROKKR_MAX_CPUS` when an explicit cap is
    /// configured plus every bounded concurrency hint that is unset or exceeds
    /// the effective CPU budget in the inherited environment.
    pub fn inherited_env_overlay(&self) -> BTreeMap<String, String> {
        self.inherited_env_overlay_with(|key| std::env::var_os(key))
    }

    pub(crate) fn inherited_env_overlay_with(
        &self,
        inherited: impl Fn(&str) -> Option<OsString>,
    ) -> BTreeMap<String, String> {
        let mut overlay = BTreeMap::new();
        if self.max_cpus.is_some() {
            overlay.insert(MAX_CPUS_ENV.to_string(), self.effective_cpus().to_string());
        }
        for (key, value) in self.concurrency_env_hints(inherited) {
            overlay.insert(key.to_string(), value);
        }
        overlay
    }

    /// Run `spawn` while narrowing the calling thread's Linux CPU affinity to
    /// [`Self::affinity_subset`], restoring the previous affinity mask on
    /// return or unwind. Children spawned inside `spawn` inherit the narrowed
    /// mask atomically at `fork`/`clone` time on the calling thread, preserving
    /// `bwrap --die-with-parent` without `unsafe`.
    ///
    /// Fails closed with [`CpuBudgetError::Affinity`] without invoking `spawn`
    /// whenever narrowing Linux CPU affinity fails.
    pub fn with_affinity<R>(&self, spawn: impl FnOnce() -> R) -> Result<R, CpuBudgetError> {
        #[cfg(target_os = "linux")]
        {
            self.with_affinity_with(spawn, narrow_thread_affinity)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(spawn())
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn with_affinity_with<R>(
        &self,
        spawn: impl FnOnce() -> R,
        narrow: impl FnOnce(&[usize]) -> Result<AffinityGuard, CpuBudgetError>,
    ) -> Result<R, CpuBudgetError> {
        let _guard = self.affinity_subset().as_deref().map(narrow).transpose()?;
        Ok(spawn())
    }
}

/// Whether an optional concurrency hint value must be replaced by `effective`:
/// `true` when unset, empty/whitespace, or a positive unsigned integer (all
/// ASCII digits with optional leading `+`, including values that overflow
/// `usize`) above `effective`; `false` for integers `<= effective` and
/// non-numeric tokens such as `"auto"` or malformed digit-prefixed tokens like
/// `"999999999999999999999999999999auto"`.
fn hint_exceeds_budget(raw: Option<&OsStr>, effective: usize) -> bool {
    let Some(raw) = raw else {
        return true;
    };
    let text = raw.to_string_lossy();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let digits = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match digits.parse::<usize>() {
        Ok(value) => value > effective,
        Err(_) => true,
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

/// Parse an optional `BROKKR_MAX_CPUS` environment value: absent yields
/// `Ok(None)`, a positive integer (`>= 1`) yields `Ok(Some(n))`, and any other
/// present value fails closed with [`CpuBudgetError::InvalidMaxCpusEnv`].
pub(crate) fn parse_max_cpus_env(raw: Option<&OsStr>) -> Result<Option<usize>, CpuBudgetError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let text = raw.to_string_lossy();
    match text.trim().parse::<usize>() {
        Ok(n) if n >= 1 => Ok(Some(n)),
        _ => Err(CpuBudgetError::InvalidMaxCpusEnv {
            value: text.into_owned(),
        }),
    }
}

/// Parse a Linux cgroup v2 `cpu.max` file (`"<quota> <period>"` or
/// `"max <period>"`), returning `ceil(quota / period)` floored at `1`, or
/// `None` when unlimited (`"max"`) or malformed/non-positive.
#[cfg(any(target_os = "linux", test))]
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

/// Extract the unified cgroup v2 relative path from Linux `/proc/self/cgroup`
/// raw bytes (the line prefixed by `b"0::"`), stripping only `\r`/`\n` so legal
/// trailing spaces and non-UTF-8 bytes in cgroup directory names are preserved
/// and an unrelated non-UTF-8 line never discards the cgroup v2 quota.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_cgroup_v2_path(proc_cgroup: &[u8]) -> Option<&Path> {
    proc_cgroup
        .split(|&b| b == b'\n')
        .find_map(|line| line.strip_prefix(b"0::"))
        .map(|mut path| {
            while let Some(stripped) = path.strip_suffix(b"\r") {
                path = stripped;
            }
            Path::new(OsStr::from_bytes(path))
        })
}

/// One `cgroup2` mount parsed from Linux `/proc/self/mountinfo`.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CgroupV2Mount {
    pub(crate) root: PathBuf,
    pub(crate) mount_point: PathBuf,
}

/// Unescape octal `\ooo` sequences emitted by Linux `show_mountinfo`
/// (e.g. `\040` for space, `\011` for tab, `\012` for newline, `\134` for `\`)
/// directly on raw bytes so non-UTF-8 mount paths are preserved losslessly.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn unescape_mountinfo_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            if let Some(decoded) = parse_octal_escape(&bytes[i + 1..i + 4]) {
                out.push(decoded);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(any(target_os = "linux", test))]
fn parse_octal_escape(digits: &[u8]) -> Option<u8> {
    let mut value: u16 = 0;
    for &b in digits {
        if !(b'0'..=b'7').contains(&b) {
            return None;
        }
        value = value * 8 + u16::from(b - b'0');
    }
    u8::try_from(value).ok()
}

#[cfg(any(target_os = "linux", test))]
fn split_mountinfo_separator(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let sep = b" - ";
    let pos = line.windows(sep.len()).position(|window| window == sep)?;
    Some((&line[..pos], &line[pos + sep.len()..]))
}

#[cfg(any(target_os = "linux", test))]
fn parse_mountinfo_cgroup_v2_line(line: &[u8]) -> Option<CgroupV2Mount> {
    let (before, after) = split_mountinfo_separator(line)?;
    let fields: Vec<&[u8]> = before.split(|&b| b == b' ').collect();
    if fields.len() < 6 || after.split(|&b| b == b' ').next() != Some(b"cgroup2".as_slice()) {
        return None;
    }
    Some(CgroupV2Mount {
        root: PathBuf::from(OsString::from_vec(unescape_mountinfo_bytes(fields[3]))),
        mount_point: PathBuf::from(OsString::from_vec(unescape_mountinfo_bytes(fields[4]))),
    })
}

/// Extract all `cgroup2` mounts from Linux `/proc/self/mountinfo` raw bytes so
/// an unrelated mount line containing non-UTF-8 bytes never discards valid
/// `cgroup2` mounts.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_cgroup_v2_mounts(mountinfo: &[u8]) -> Vec<CgroupV2Mount> {
    mountinfo
        .split(|&b| b == b'\n')
        .filter_map(parse_mountinfo_cgroup_v2_line)
        .collect()
}

/// Collect normal path segments, rejecting any `..` or Windows-style prefix so
/// untrusted paths cannot escape a cgroup mount point.
#[cfg(any(target_os = "linux", test))]
fn normal_segments(path: &Path) -> Option<Vec<&OsStr>> {
    let mut segments = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(seg) => segments.push(seg),
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some(segments)
}

#[cfg(any(target_os = "linux", test))]
fn paths_from_segments(cgroup_root: &Path, segments: &[&OsStr]) -> Vec<PathBuf> {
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

#[cfg(any(target_os = "linux", test))]
fn mount_relative_paths(mount: &CgroupV2Mount, cgroup_segments: &[&OsStr]) -> Option<Vec<PathBuf>> {
    let root_segments = normal_segments(&mount.root)?;
    let rel_segments = cgroup_segments.strip_prefix(root_segments.as_slice())?;
    Some(paths_from_segments(&mount.mount_point, rel_segments))
}

/// Build the leaf-to-root sequence of `cpu.max` paths for `cgroup_rel` across
/// every matching `cgroup2` mount (starting with `default_root` mounts and
/// continuing through all other mounts, deduplicated) so a bind-mounted leaf
/// at `/sys/fs/cgroup` never hides a tighter ancestor quota visible on another
/// mount such as `/cg`. When `mounts` is `None`, falls back to `default_root`.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn resolve_cgroup_cpu_max_paths(
    default_root: &Path,
    cgroup_rel: &Path,
    mounts: Option<&[CgroupV2Mount]>,
) -> Vec<PathBuf> {
    let Some(cgroup_segments) = normal_segments(cgroup_rel) else {
        return Vec::new();
    };
    let Some(mounts) = mounts else {
        return paths_from_segments(default_root, &cgroup_segments);
    };
    let mut paths = Vec::new();
    for mount in mounts
        .iter()
        .filter(|m| m.mount_point == default_root)
        .chain(mounts.iter().filter(|m| m.mount_point != default_root))
    {
        if let Some(mount_paths) = mount_relative_paths(mount, &cgroup_segments) {
            for path in mount_paths {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
    }
    paths
}

/// Read and parse a single cgroup v2 `cpu.max` file, returning `None` when
/// missing, unreadable, unlimited, or malformed.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn read_cgroup_cpu_max_file(path: &Path) -> Option<usize> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|content| parse_cpu_max(&content))
}

/// Walk from the process's cgroup v2 directory up to its cgroup mount point,
/// returning the tightest finite `cpu.max` CPU count across all readable
/// ancestors.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn read_cgroup_cpu_max_in(
    default_root: &Path,
    proc_cgroup: &Path,
    proc_mountinfo: &Path,
) -> Option<usize> {
    let raw = std::fs::read(proc_cgroup).ok()?;
    let rel = parse_cgroup_v2_path(&raw)?;
    let mounts = std::fs::read(proc_mountinfo)
        .ok()
        .map(|bytes| parse_cgroup_v2_mounts(&bytes));
    resolve_cgroup_cpu_max_paths(default_root, rel, mounts.as_deref())
        .iter()
        .filter_map(|path| read_cgroup_cpu_max_file(path))
        .min()
}

/// Detect this process's Linux cgroup v2 `cpu.max` CPU quota, if any.
fn detect_cgroup_cpu_max() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        read_cgroup_cpu_max_in(
            Path::new("/sys/fs/cgroup"),
            Path::new("/proc/self/cgroup"),
            Path::new("/proc/self/mountinfo"),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Parse a Linux sysfs CPU list such as `"0-127"` or `"0-3,8-11"` into its
/// total CPU count.
#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(target_os = "linux", test))]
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

#[cfg(any(target_os = "linux", test))]
fn detect_affinity_cpus_with(
    cap: Option<usize>,
    read_affinity: impl FnOnce() -> Result<Vec<usize>, std::io::Error>,
    fallback: impl FnOnce() -> usize,
) -> Result<Vec<usize>, CpuBudgetError> {
    match read_affinity() {
        Ok(cpus) if !cpus.is_empty() => Ok(cpus),
        Ok(_) if cap.is_some() => Err(CpuBudgetError::ReadAffinity {
            source: std::io::Error::other("current Linux CPU affinity mask is empty"),
        }),
        Err(source) if cap.is_some() => Err(CpuBudgetError::ReadAffinity { source }),
        Ok(_) | Err(_) => Ok((0..fallback().max(1)).collect()),
    }
}

/// Detect the ordered list of CPU IDs permitted to the calling thread.
/// When an explicit `max_cpus` cap is configured on Linux, fails closed if
/// reading the current affinity mask fails instead of falling back.
fn detect_affinity_cpus(cap: Option<usize>) -> Result<Vec<usize>, CpuBudgetError> {
    #[cfg(target_os = "linux")]
    {
        detect_affinity_cpus_with(cap, linux_affinity_cpus, available_parallelism_count)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cap;
        Ok((0..available_parallelism_count()).collect())
    }
}

#[cfg(target_os = "linux")]
fn cpus_from_set(set: rustix::thread::CpuSet) -> Vec<usize> {
    (0..rustix::thread::CpuSet::MAX_CPU)
        .filter(|&cpu| set.is_set(cpu))
        .collect()
}

#[cfg(target_os = "linux")]
fn linux_affinity_cpus() -> Result<Vec<usize>, std::io::Error> {
    rustix::thread::sched_getaffinity(None)
        .map(cpus_from_set)
        .map_err(std::io::Error::from)
}

fn command_env_value_with(
    command: &Command,
    name: &str,
    inherits_parent_env: bool,
    inherited: impl FnOnce(&str) -> Option<OsString>,
) -> Option<OsString> {
    let target = OsStr::new(name);
    for (key, value) in command.get_envs() {
        if key == target {
            return value.map(OsStr::to_os_string);
        }
    }
    if inherits_parent_env {
        inherited(name)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct AffinityGuard {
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
fn narrow_thread_affinity(cpus: &[usize]) -> Result<AffinityGuard, CpuBudgetError> {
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
) -> Result<AffinityGuard, CpuBudgetError> {
    let target = cpu_set_for(cpus).ok_or_else(|| CpuBudgetError::Affinity {
        cpus: cpus.to_vec(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "requested CPU set contains no valid Linux CPU id",
        ),
    })?;
    let saved = get().map_err(|errno| CpuBudgetError::Affinity {
        cpus: cpus.to_vec(),
        source: std::io::Error::from(errno),
    })?;
    set(&target).map_err(|errno| CpuBudgetError::Affinity {
        cpus: cpus.to_vec(),
        source: std::io::Error::from(errno),
    })?;
    Ok(AffinityGuard { saved })
}
