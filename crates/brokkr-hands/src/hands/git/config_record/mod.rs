//! Configuration discovery and route decisions (design DD9): one Git
//! listing per (canonical file, kernel-resolved base) pair, reader
//! propagation, and the arm's typed route candidates.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::direction::budget::BudgetOwner;

mod command;
mod discovery;
mod hooks;
mod judgement;
mod locations;
mod pending;

use super::refusal::RouteRefusal;
use super::route::CanonicalPath;
pub(super) use discovery::{discover, Discovery, DiscoveryInputs};
pub(super) use judgement::decide_template;
use locations::expand_value;
pub(super) use locations::global_locations;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::hands) enum ConfigReader {
    Shared,
    Region(PathBuf),
    Held(PathBuf),
    Template(PathBuf),
}

#[derive(Clone, Debug)]
pub(super) struct ConfigRoute {
    pub(super) spelling: PathBuf,
    pub(super) owner: BudgetOwner,
    pub(super) phase: u8,
    pub(super) repository: usize,
    pub(super) class: super::direction::record::RecordClass,
    pub(super) config_location: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ExternalKind {
    Hooks,
    Template,
}

#[derive(Clone, Debug)]
pub(super) struct ExternalDir {
    pub(super) spelling: PathBuf,
    pub(super) route_owner: BudgetOwner,
    pub(super) content_owner: BudgetOwner,
    pub(super) phase: u8,
    pub(super) repository: usize,
    pub(super) kind: ExternalKind,
}

pub(super) struct ConfigPlan {
    pub(super) routes: Vec<ConfigRoute>,
    pub(super) listings: Vec<(BudgetOwner, PathBuf, PathBuf)>,
    pub(super) external_dirs: Vec<ExternalDir>,
    pub(super) unsupported: Vec<RouteRefusal>,
    pub(super) worktree_enabled: Vec<PathBuf>,
    pub(super) region_listings: Vec<(PathBuf, super::answers::ConfigListing)>,
}

#[derive(Clone)]
pub(super) struct RegionSeed {
    pub(super) top: PathBuf,
    pub(super) git_dir: PathBuf,
    pub(super) common_dir: PathBuf,
    pub(super) order: usize,
}

fn bytes_os(bytes: &[u8]) -> &OsStr {
    OsStr::from_bytes(bytes)
}

fn normalize_key(key: &[u8]) -> Vec<u8> {
    let dots: Vec<usize> = key
        .iter()
        .enumerate()
        .filter_map(|(at, &byte)| (byte == b'.').then_some(at))
        .collect();
    let subsection = dots
        .first()
        .zip(dots.last())
        .filter(|(first, last)| first != last)
        .map(|(first, last)| (first + 1, *last));
    key.iter()
        .enumerate()
        .map(|(at, &byte)| {
            if subsection.is_some_and(|(start, end)| at >= start && at < end) {
                byte
            } else {
                byte.to_ascii_lowercase()
            }
        })
        .collect()
}

fn is_include_key(key: &[u8]) -> bool {
    let norm = key.to_ascii_lowercase();
    norm == b"include.path" || (norm.starts_with(b"includeif.") && norm.ends_with(b".path"))
}

fn is_hooks_key(key: &[u8]) -> bool {
    key.eq_ignore_ascii_case(b"core.hookspath")
}

fn is_template_key(key: &[u8]) -> bool {
    key.eq_ignore_ascii_case(b"init.templatedir")
}

fn is_worktree_key(key: &[u8]) -> bool {
    key.eq_ignore_ascii_case(b"core.worktree")
}

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}
