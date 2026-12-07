//! Decision 0138 ruling 2: `brokkr doctor` validates each per-realm worktree
//! root declared in the machine's host configuration (and default roots for
//! realms in the loaded realms map without an override, even when no host file
//! is present), refusing any root on `tmpfs`, under `/tmp`, or inside any Git
//! worktree by name.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use brokkr_runtime::admission::{declared_worktree_roots, host_file, HostWorktreeRoots};
use brokkr_runtime::realms::World;
use brokkr_runtime::worktree::{
    default_worktree_root, probe_fs_kind, validate_worktree_root_with, FsKind,
};

use super::{safe, Report};

/// Validate declared per-realm worktree roots (and default roots for mapped
/// realms) using the process's XDG/HOME environment and host filesystem probe.
pub(super) fn report(report: &mut Report, world: Option<&World>) {
    report_from(
        report,
        world,
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
        probe_fs_kind,
    );
}

/// [`report`] with explicit XDG/HOME directories and an injectable filesystem
/// probe for hermetic tests.
pub(super) fn report_from(
    report: &mut Report,
    world: Option<&World>,
    xdg_config: Option<OsString>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    probe: impl Fn(&Path) -> io::Result<FsKind>,
) {
    match host_file(xdg_config, home.clone()) {
        Ok(file) => report_at(report, &file, world, xdg_state, home, probe),
        Err(_) => report_defaults(report, world, &BTreeMap::new(), xdg_state, home, &probe),
    }
}

/// Validate declared and default worktree roots against the host file at `file`.
pub(super) fn report_at(
    report: &mut Report,
    file: &Path,
    world: Option<&World>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    probe: impl Fn(&Path) -> io::Result<FsKind>,
) {
    let roots = match declared_worktree_roots(file) {
        Ok(HostWorktreeRoots::Declared(roots)) => roots,
        Ok(HostWorktreeRoots::Absent) => BTreeMap::new(),
        Ok(HostWorktreeRoots::Unreadable(_)) | Err(_) => return,
    };
    for (realm, root) in &roots {
        match validate_worktree_root_with(root, &probe) {
            Ok(validated) => report.ok(
                "worktree-root",
                format!(
                    "realm '{}' -> {}",
                    safe(realm),
                    safe(&validated.display().to_string())
                ),
            ),
            Err(refusal) => report.missing(
                "worktree-root",
                format!("realm '{}': {}", safe(realm), safe(&refusal.to_string())),
            ),
        }
    }
    report_defaults(report, world, &roots, xdg_state, home, &probe);
}

fn report_defaults(
    report: &mut Report,
    world: Option<&World>,
    roots: &BTreeMap<String, PathBuf>,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
    probe: &impl Fn(&Path) -> io::Result<FsKind>,
) {
    let Some(world) = world else {
        return;
    };
    for realm in &world.map.realms {
        if roots.contains_key(&realm.name) {
            continue;
        }
        let result = default_worktree_root(xdg_state.clone(), home.clone(), &realm.name)
            .and_then(|root| validate_worktree_root_with(&root, probe));
        match result {
            Ok(validated) => report.ok(
                "worktree-root",
                format!(
                    "realm '{}' (default) -> {}",
                    safe(&realm.name),
                    safe(&validated.display().to_string())
                ),
            ),
            Err(refusal) => report.missing(
                "worktree-root",
                format!(
                    "realm '{}' (default): {}",
                    safe(&realm.name),
                    safe(&refusal.to_string())
                ),
            ),
        }
    }
}

#[cfg(test)]
mod tests;
