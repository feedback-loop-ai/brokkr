//! The arm's typed Git report and its pure destination comparison (design
//! DD7, DD10, DD15; refusal 5 and refusal 9).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::super::answers::{
    ConfigListing, ConfigOrigin, ConfigSource, CountObjects, GitVersion, WorktreeList,
};
use super::super::ask::{DiscoveryAnswers, Invocation, Limits, Ran, RouteQuestion, Routes};
use super::super::config_record;
use super::super::env::{GitEnvironment, ObservedEnv};
use super::super::refusal::ArmRefusal;
use super::super::route::{self, CanonicalPath, NextStepFile};
use super::super::{GitPinError, GitPinTrust};
use super::observe::{Observer, RegionArm};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::hands::git) enum DestinationKind {
    GitDir,
    CommonDir,
    Worktree,
    Hooks,
    ConfigFile,
    Alternate,
    GlobalLocation,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::hands::git) struct Destinations {
    pairs: BTreeSet<(CanonicalPath, DestinationKind)>,
}

impl Destinations {
    pub(in crate::hands::git) fn insert(&mut self, path: CanonicalPath, kind: DestinationKind) {
        self.pairs.insert((path, kind));
    }

    fn contains(&self, pair: &(CanonicalPath, DestinationKind)) -> bool {
        self.pairs.contains(pair)
    }

    #[cfg(test)]
    pub(in crate::hands::git) fn remove(
        &mut self,
        path: &CanonicalPath,
        kind: DestinationKind,
    ) -> bool {
        self.pairs.remove(&(path.clone(), kind))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RegionReport {
    entry: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    worktree: Option<PathBuf>,
    hooks: PathBuf,
    config: ConfigListing,
    objects: CountObjects,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands::git) enum GlobalReport {
    Asked(Vec<PathBuf>),
    Unasked { version: GitVersion },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::hands::git) struct GitReport {
    regions: Vec<RegionReport>,
    worktrees: WorktreeList,
    global: GlobalReport,
    reported: BTreeSet<(CanonicalPath, DestinationKind)>,
}

fn canonical(path: &Path) -> Result<CanonicalPath, GitPinError> {
    CanonicalPath::of(path)
}

/// Canonicalize a `file:` origin against the directory Git ran in.
pub(super) fn origin_path(entry: &Path, origin: &Path) -> PathBuf {
    if origin.is_absolute() {
        origin.to_path_buf()
    } else {
        entry.join(origin)
    }
}

impl GitReport {
    fn new(
        regions: Vec<RegionReport>,
        worktrees: WorktreeList,
        global: GlobalReport,
    ) -> Result<Self, GitPinError> {
        let mut reported = BTreeSet::new();
        for region in &regions {
            reported.insert((canonical(&region.git_dir)?, DestinationKind::GitDir));
            reported.insert((canonical(&region.common_dir)?, DestinationKind::CommonDir));
            if let Some(worktree) = &region.worktree {
                reported.insert((canonical(worktree)?, DestinationKind::Worktree));
            }
            reported.insert((canonical(&region.hooks)?, DestinationKind::Hooks));
            for entry in region.config.entries() {
                if let ConfigSource::Report(_, ConfigOrigin::File(origin)) = &entry.source {
                    let path = origin_path(&region.entry, origin.path());
                    reported.insert((canonical(&path)?, DestinationKind::ConfigFile));
                }
            }
            for alternate in &region.objects.0 {
                reported.insert((canonical(alternate)?, DestinationKind::Alternate));
            }
        }
        if let GlobalReport::Asked(paths) = &global {
            for path in paths {
                reported.insert((canonical(path)?, DestinationKind::GlobalLocation));
            }
        }
        Ok(Self {
            regions,
            worktrees,
            global,
            reported,
        })
    }

    #[cfg(test)]
    pub(in crate::hands::git) fn reported_only(
        reported: BTreeSet<(CanonicalPath, DestinationKind)>,
    ) -> Self {
        Self {
            regions: Vec::new(),
            worktrees: WorktreeList(Vec::new()),
            global: GlobalReport::Asked(Vec::new()),
            reported,
        }
    }

    #[cfg(test)]
    pub(in crate::hands::git) fn global(&self) -> &GlobalReport {
        &self.global
    }

    #[cfg(test)]
    pub(in crate::hands::git) fn reported_kinds(&self) -> Vec<(PathBuf, DestinationKind)> {
        self.reported
            .iter()
            .map(|(path, kind)| (path.as_path().to_path_buf(), *kind))
            .collect()
    }
}

/// Refusal 9: subtract every reported `(canonical path, kind)` pair from
/// the manifest's recorded destinations, then name the least missing path.
pub(in crate::hands::git) fn decide_reported(
    destinations: &Destinations,
    report: &GitReport,
) -> Result<(), ArmRefusal> {
    report
        .reported
        .iter()
        .filter(|pair| !destinations.contains(pair))
        .min_by(|left, right| left.0.cmp(&right.0))
        .map_or(Ok(()), |(path, _)| {
            Err(ArmRefusal::MissingDestination { path: path.clone() })
        })
}

/// Collect the typed report for every region from the answers already asked
/// during discovery and step 2, reusing each region's cached listing.
pub(in crate::hands::git) fn collect_report_with(
    git: &GitEnvironment,
    observed: &ObservedEnv<'_>,
    trust: GitPinTrust,
    discovery: &DiscoveryAnswers,
    regions: &[RegionArm],
    listings: &[(PathBuf, ConfigListing)],
    launch: &impl Fn(&Invocation<'_>, Limits) -> Ran,
) -> Result<GitReport, GitPinError> {
    let mut reports = Vec::with_capacity(listings.len());
    for (index, (entry, config)) in listings.iter().enumerate() {
        let routes = Routes {
            git,
            observed,
            entry,
            trust,
        };
        let (git_dir, common_dir, worktree) = if index == 0 {
            (
                discovery.git_dir.clone(),
                discovery.common_dir.clone(),
                discovery.toplevel.clone(),
            )
        } else {
            let git_dir = routes.directory_with(RouteQuestion::GitDir, launch)?;
            let common_dir = routes.directory_with(RouteQuestion::CommonDir, launch)?;
            let worktree = regions
                .iter()
                .find(|region| &region.top == entry)
                .map(|region| Some(region.worktree.clone()))
                .unwrap_or_else(|| Some(entry.clone()));
            (git_dir, common_dir, worktree)
        };
        let hooks = routes.directory_with(RouteQuestion::HooksPath, launch)?;
        let objects = routes.count_objects_with(launch)?;
        reports.push(RegionReport {
            entry: entry.clone(),
            git_dir,
            common_dir,
            worktree,
            hooks,
            config: config.clone(),
            objects,
        });
    }
    let Some(operated_entry) = listings.first().map(|(entry, _)| entry.clone()) else {
        return Err(GitPinError::Arm(ArmRefusal::MissingDestination {
            path: canonical(Path::new("/"))?,
        }));
    };
    let routes = Routes {
        git,
        observed,
        entry: &operated_entry,
        trust,
    };
    let worktrees = routes.worktree_list_with(launch)?;
    let version = routes.version_with(launch)?;
    let global = if version.reports_global() {
        GlobalReport::Asked(routes.var_global_with(launch)?)
    } else {
        GlobalReport::Unasked { version }
    };
    GitReport::new(reports, worktrees, global)
}

fn canonical_or(path: &Path) -> PathBuf {
    canonical(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

enum WorktreeCandidate {
    InCheckout(CanonicalPath),
    MainUnnamed(CanonicalPath),
    MainConfig(CanonicalPath),
}

fn inside_checkout(path: &Path, top: &Path, git_dirs: &BTreeSet<PathBuf>) -> bool {
    path.starts_with(top) || git_dirs.iter().any(|dir| path.starts_with(dir))
}

fn admin_gitdirs(observer: &Observer<'_>, exempt: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
    let modules: BTreeSet<PathBuf> = observer
        .module_roots
        .iter()
        .map(|path| canonical_or(path))
        .collect();
    observer
        .content_roots
        .iter()
        .filter(|root| root.is_root_git)
        .map(|root| canonical_or(&root.root))
        .filter(|root| !modules.contains(root) && !exempt.contains(root))
        .collect()
}

fn collect_git_dirs(observer: &Observer<'_>, regions: &[RegionArm]) -> BTreeSet<PathBuf> {
    let mut git_dirs: BTreeSet<PathBuf> = observer
        .content_roots
        .iter()
        .filter(|root| root.is_root_git)
        .map(|root| canonical_or(&root.root))
        .collect();
    for region in regions {
        git_dirs.insert(canonical_or(&region.git_dir));
        git_dirs.insert(canonical_or(&region.common_dir));
    }
    git_dirs
}

struct MainWorktreeEntry {
    bare: bool,
    in_scope: bool,
}

fn report_worktree_candidates(
    report: &GitReport,
    git_dirs: &BTreeSet<PathBuf>,
    top: &Path,
) -> Result<(Vec<WorktreeCandidate>, Option<MainWorktreeEntry>), GitPinError> {
    let mut candidates = Vec::new();
    let mut main_entry = None;
    for (index, entry) in report.worktrees.0.iter().enumerate() {
        let path = canonical(&entry.path)?;
        let in_scope = git_dirs.contains(path.as_path());
        if index == 0 {
            main_entry = Some(MainWorktreeEntry {
                bare: entry.bare,
                in_scope,
            });
        }
        if in_scope || path.as_path() == top {
            continue;
        }
        if inside_checkout(path.as_path(), top, git_dirs) {
            candidates.push(WorktreeCandidate::InCheckout(path));
        }
    }
    Ok((candidates, main_entry))
}

fn admin_worktree_candidates(
    observer: &Observer<'_>,
    regions: &[RegionArm],
    git_dirs: &BTreeSet<PathBuf>,
    top: &Path,
) -> Result<Vec<WorktreeCandidate>, GitPinError> {
    let exempt: BTreeSet<PathBuf> = regions
        .iter()
        .flat_map(|region| {
            [
                canonical_or(&region.git_dir),
                canonical_or(&region.common_dir),
            ]
        })
        .collect();
    let mut candidates = Vec::new();
    for admin in admin_gitdirs(observer, &exempt) {
        let gitdir = admin.join("gitdir");
        let bytes = route::destination(&gitdir)
            .ok()
            .flatten()
            .filter(|(_, kind)| kind.is_file())
            .and_then(|(path, _)| route::read_small_line(&path).ok().flatten());
        let Some(bytes) = bytes else {
            continue;
        };
        let target = NextStepFile::AdminGitdir.target(&gitdir, &bytes);
        let worktree = target.parent().map(Path::to_path_buf).unwrap_or(target);
        let path = canonical(&worktree)?;
        if git_dirs.contains(path.as_path()) || path.as_path() == top {
            continue;
        }
        if inside_checkout(path.as_path(), top, git_dirs) {
            candidates.push(WorktreeCandidate::InCheckout(path));
        }
    }
    Ok(candidates)
}

fn named_worktrees(
    observer: &Observer<'_>,
    regions: &[RegionArm],
    report: &GitReport,
    operated_top: &Path,
    operated_git: &Path,
    operated_common: &Path,
) -> Result<Vec<WorktreeCandidate>, GitPinError> {
    let git_dirs = collect_git_dirs(observer, regions);
    let top = canonical_or(operated_top);
    let common = canonical_or(operated_common);
    let linked = canonical_or(operated_git) != common;
    let (mut candidates, main_entry) = report_worktree_candidates(report, &git_dirs, &top)?;
    candidates.extend(admin_worktree_candidates(
        observer, regions, &git_dirs, &top,
    )?);
    if linked {
        if let Some(main) = main_entry {
            if main.in_scope && !main.bare {
                candidates.push(WorktreeCandidate::MainUnnamed(canonical(&common)?));
            }
        }
        let common_config = canonical(&common.join("config"))?;
        if common_config_places_worktree(report, &common_config)? {
            candidates.push(WorktreeCandidate::MainConfig(common_config));
        }
    }
    Ok(candidates)
}

/// Whether the operated common `config` sets `core.worktree`, found by its
/// configuration listing origin alone (design DD10, Q57).
fn common_config_places_worktree(
    report: &GitReport,
    common_config: &CanonicalPath,
) -> Result<bool, GitPinError> {
    let Some(region) = report.regions.first() else {
        return Ok(false);
    };
    for entry in region.config.entries() {
        if !entry.key.eq_ignore_ascii_case(b"core.worktree") {
            continue;
        }
        let ConfigSource::Report(_, ConfigOrigin::File(origin)) = &entry.source else {
            continue;
        };
        let path = origin_path(&region.entry, origin.path());
        if canonical(&path)? == *common_config {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Refusal 5: worktrees named inside the checkout and unnamed or
/// configuration-placed main worktrees (design DD10).
pub(super) fn decide_worktrees(
    observer: &Observer<'_>,
    regions: &[RegionArm],
    report: &GitReport,
    operated_top: &Path,
    operated_git: &Path,
    operated_common: &Path,
) -> Result<(), GitPinError> {
    let mut candidates = named_worktrees(
        observer,
        regions,
        report,
        operated_top,
        operated_git,
        operated_common,
    )?;
    candidates.sort_by(|left, right| {
        let path = |candidate: &WorktreeCandidate| match candidate {
            WorktreeCandidate::InCheckout(path)
            | WorktreeCandidate::MainUnnamed(path)
            | WorktreeCandidate::MainConfig(path) => path.clone(),
        };
        path(left).cmp(&path(right))
    });
    let Some(candidate) = candidates.into_iter().next() else {
        return Ok(());
    };
    let refusal = match candidate {
        WorktreeCandidate::InCheckout(path) => ArmRefusal::WorktreeInCheckout { path },
        WorktreeCandidate::MainUnnamed(path) => ArmRefusal::MainWorktreeUnnamed { path },
        WorktreeCandidate::MainConfig(path) => ArmRefusal::MainWorktreeConfig { path },
    };
    Err(refusal.into())
}

pub(super) fn add_global_destinations(
    destinations: &mut Destinations,
    observed: &ObservedEnv<'_>,
) -> Result<(), GitPinError> {
    for location in config_record::global_locations(observed) {
        destinations.insert(canonical(&location)?, DestinationKind::GlobalLocation);
    }
    Ok(())
}
