//! Step-scoped isolated verification temporary directory and lossless
//! environment overlay helpers (decision 0139, #1571).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use brokkr_core::realms::Boundary;
use brokkr_protocol::native_controls::Origin;
use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use serde_json::Value;
use uuid::Uuid;

use crate::bundle::Bundle;
use crate::engine::{egress, spawn_site, Door, SiteSpawn};
use crate::phase_name;

/// Environment variables pointed at the isolated verification scratch directory.
const TEMP_ENV_VARS: [&str; 3] = ["TMPDIR", "TMP", "TEMP"];

/// An isolated temporary directory created strictly outside a deliverable
/// worktree and removed automatically on drop (#1571).
#[derive(Debug)]
pub(crate) struct VerifyTempDir(PathBuf);

impl Drop for VerifyTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn temp_dir_candidates() -> [PathBuf; 3] {
    [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
    ]
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

/// Re-check canonical containment immediately after creating `created` so a
/// parent swapped to a symlink pointing into `resolved_workdir` between the
/// pre-check and `mkdir` is removed and rejected (#1571).
pub(super) fn verify_post_create(created: &Path, resolved_workdir: &Path) -> io::Result<PathBuf> {
    let canonical = match std::fs::canonicalize(created) {
        Ok(canonical) => canonical,
        Err(err) => {
            let _ = std::fs::remove_dir(created);
            return Err(err);
        }
    };
    if is_inside(&canonical, resolved_workdir) {
        let _ = std::fs::remove_dir(created);
        return Err(io::Error::other(
            "created temporary directory resolved inside the deliverable worktree",
        ));
    }
    Ok(canonical)
}

impl VerifyTempDir {
    /// Create a fresh isolated temporary directory outside `workdir`, trying
    /// `candidates` in order, absolutizing relative candidates against the
    /// current working directory, preserving non-UTF-8 Unix paths losslessly,
    /// skipping any candidate that lies at or below `workdir`, and verifying
    /// post-create canonical containment outside `workdir`.
    pub(crate) fn create_outside_from(workdir: &Path, candidates: &[PathBuf]) -> io::Result<Self> {
        Self::create_outside_with(workdir, candidates, &mut create_private_dir)
    }

    pub(super) fn create_outside_with(
        workdir: &Path,
        candidates: &[PathBuf],
        create_dir: &mut dyn FnMut(&Path) -> io::Result<()>,
    ) -> io::Result<Self> {
        let resolved_workdir = canonical_or_abs(workdir);
        let mut last_error: Option<io::Error> = None;
        for root in candidates {
            if !root.is_dir() {
                continue;
            }
            let abs_root = canonical_or_abs(root);
            if is_inside(&abs_root, &resolved_workdir) {
                continue;
            }
            let path = abs_root.join(format!("brokkr-verify-{}", Uuid::new_v4()));
            match create_dir(&path) {
                Ok(()) => match verify_post_create(&path, &resolved_workdir) {
                    Ok(canonical) => return Ok(Self(canonical)),
                    Err(err) => last_error = Some(err),
                },
                Err(err) => last_error = Some(err),
            }
        }
        Err(last_error.unwrap_or_else(|| {
            io::Error::other(
                "no temporary directory root available outside the deliverable worktree",
            )
        }))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

pub(super) fn canonical_or_abs(path: &Path) -> PathBuf {
    canonical_or_abs_with(path, std::path::absolute)
}

pub(super) fn canonical_or_abs_with<'a>(
    path: &'a Path,
    absolute: impl FnOnce(&'a Path) -> io::Result<PathBuf>,
) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

fn is_inside(candidate: &Path, container: &Path) -> bool {
    candidate == container || candidate.starts_with(container)
}

/// Whether `driver_seat` belongs to the `verify` phase (the seat itself, a
/// selector case, a sequence step, or a panel member under `verify`).
pub(crate) fn is_verify_seat(driver_seat: &str) -> bool {
    driver_seat == phase_name::VERIFY
        || driver_seat
            .strip_prefix(phase_name::VERIFY)
            .is_some_and(|rest| rest.starts_with(':'))
}

fn merge_utf8_env(
    table: &BTreeMap<String, String>,
    overrides: BTreeMap<OsString, OsString>,
) -> BTreeMap<OsString, OsString> {
    let mut merged: BTreeMap<OsString, OsString> = table
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
    merged.extend(overrides);
    merged
}

fn overlay_temp_env(env: &SpawnEnv, temp_dir: &Path) -> SpawnEnv {
    let temp = temp_dir.as_os_str().to_os_string();
    let overrides: BTreeMap<OsString, OsString> = TEMP_ENV_VARS
        .into_iter()
        .map(|key| (OsString::from(key), temp.clone()))
        .collect();
    match env {
        SpawnEnv::Inherit => SpawnEnv::InheritOverlay(overrides),
        SpawnEnv::InheritWith(existing) => {
            SpawnEnv::InheritOverlay(merge_utf8_env(existing, overrides))
        }
        SpawnEnv::InheritOverlay(existing) => {
            let mut merged = existing.clone();
            merged.extend(overrides);
            SpawnEnv::InheritOverlay(merged)
        }
        SpawnEnv::Exactly(table) => SpawnEnv::ExactlyOs(merge_utf8_env(table, overrides)),
        SpawnEnv::ExactlyOs(table) => {
            let mut merged = table.clone();
            merged.extend(overrides);
            SpawnEnv::ExactlyOs(merged)
        }
    }
}

/// When `driver_seat` is an unboxed `verify` step, provision a step-scoped
/// [`VerifyTempDir`] outside `workdir` and return a cloned [`SiteSpawn`] whose
/// `TMPDIR`, `TMP`, and `TEMP` point to it without dropping unrelated non-UTF-8
/// ambient environment variables. Dropping the returned guard cleans up the
/// directory when the step finishes. Namespace-boxed sites already mount a
/// private ephemeral tmpfs `/tmp` outside the worktree.
pub(crate) fn prepare_verify_spawn<'a>(
    driver_seat: &str,
    boundary: Boundary,
    spawn: &'a SiteSpawn,
    workdir: &Path,
) -> Result<(Option<VerifyTempDir>, Cow<'a, SiteSpawn>), String> {
    let candidates = temp_dir_candidates();
    prepare_verify_spawn_in(driver_seat, boundary, spawn, workdir, &candidates)
}

pub(super) fn prepare_verify_spawn_in<'a>(
    driver_seat: &str,
    boundary: Boundary,
    spawn: &'a SiteSpawn,
    workdir: &Path,
    candidates: &[PathBuf],
) -> Result<(Option<VerifyTempDir>, Cow<'a, SiteSpawn>), String> {
    let boxed =
        boundary.is_boxed() && spawn.segments.first().map(|seg| seg.origin) == Some(Origin::Hands);
    if !is_verify_seat(driver_seat) || boxed {
        return Ok((None, Cow::Borrowed(spawn)));
    }
    let dir = VerifyTempDir::create_outside_from(workdir, candidates)
        .map_err(|err| format!("isolated verify TMPDIR could not be created: {err}"))?;
    let mut isolated = spawn.clone();
    isolated.env = overlay_temp_env(&spawn.env, dir.path());
    Ok((Some(dir), Cow::Owned(isolated)))
}

/// Spawn a site through [`spawn_site`], provisioning a step-scoped isolated
/// [`VerifyTempDir`] outside `workdir` whenever `driver_seat` is an unboxed
/// `verify` step. The caller holds the returned guard until the step ends so
/// dropping it removes the temporary directory cleanly (#1571).
pub(crate) struct IsolatedSite {
    pub(crate) process: DriverProcess,
    pub(crate) input: Value,
    pub(crate) _verify_tmp: Option<VerifyTempDir>,
    pub(crate) proxy: Option<brokkr_hands::egress::EgressProxy>,
}

pub(crate) fn spawn_site_isolated(
    (bundle, driver_seat): (&Bundle, &str),
    spawn: &SiteSpawn,
    input: &Value,
    workdir: &Path,
    deadline: std::time::Duration,
    door: Option<Door<'_>>,
) -> Result<IsolatedSite, String> {
    let (guard, mut effective) =
        prepare_verify_spawn(driver_seat, bundle.boundary, spawn, workdir)?;
    let egress =
        egress::prepare(bundle, driver_seat, &effective).map_err(|error| error.to_string())?;
    let proxy = egress.map(|(proxy, env)| {
        effective.to_mut().env = env;
        proxy
    });
    let (process, input) = spawn_site(bundle, &effective, input, workdir, deadline, door)?;
    Ok(IsolatedSite {
        process,
        input,
        _verify_tmp: guard,
        proxy,
    })
}
