//! The arm-time direction manifest of a pinned Git repository: every route,
//! every record, the scope walk and its close-time comparison (design DD2-
//! DD14). One constructor records it; only its close compares it.

pub(super) mod budget;
mod close;
mod data;
pub(super) mod observe;
pub(super) mod record;
pub(in crate::hands::git) mod report;
mod symlink;
mod walk;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::config_record;
use super::route::{destination, read_small_file, read_small_line, CanonicalPath, NextStepFile};

use super::{ArmRefusal, GitEnvironment, GitPinError, GitPinTrust};
use budget::BudgetOwner;
use observe::{ContentRoot, Observer, Place, PruneCandidate, RegionArm};
use record::{ArmedEntry, RecordClass};
use report::DestinationKind;
use walk::WalkContext;

#[cfg(test)]
use observe::MetadataReader;
pub(in crate::hands) use observe::DIRECTION_FILE_BYTE_LIMIT;
#[cfg(test)]
pub(in crate::hands) use observe::DIRECTION_TOTAL_BYTE_LIMIT;

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeWatch {
    worktree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    trust: GitPinTrust,
    git: GitEnvironment,
}

pub(super) struct DirectionManifest {
    entries: BTreeMap<PathBuf, ArmedEntry>,
    budgets: budget::Budgets,
    content_roots: Vec<ContentRoot>,
    worktree: Option<WorktreeWatch>,
    regions: Vec<RegionArm>,
    scope: BTreeSet<PathBuf>,
    nested_entries: BTreeSet<PathBuf>,
    gitlinks: BTreeSet<PathBuf>,
    prune: Vec<PruneCandidate>,
    git_roots: Vec<PathBuf>,
    #[cfg(test)]
    git_report: report::GitReport,
    #[cfg(test)]
    destinations: report::Destinations,
}

impl Clone for DirectionManifest {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            budgets: self.budgets.clone(),
            content_roots: self.content_roots.clone(),
            worktree: self.worktree.clone(),
            regions: self.regions.clone(),
            scope: self.scope.clone(),
            nested_entries: self.nested_entries.clone(),
            gitlinks: self.gitlinks.clone(),
            prune: self.prune.clone(),
            git_roots: self.git_roots.clone(),
            #[cfg(test)]
            git_report: self.git_report.clone(),
            #[cfg(test)]
            destinations: self.destinations.clone(),
        }
    }
}

impl PartialEq for DirectionManifest {
    fn eq(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self.worktree == other.worktree
            && self.regions == other.regions
            && self.scope == other.scope
            && self.gitlinks == other.gitlinks
    }
}

impl Eq for DirectionManifest {}

impl std::fmt::Debug for DirectionManifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectionManifest")
            .field("entries", &self.entries.len())
            .field("roots", &self.content_roots.len())
            .finish()
    }
}

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn refusal_path(path: &Path) -> Result<CanonicalPath, GitPinError> {
    CanonicalPath::of(path)
}

struct PinPaths {
    git: PathBuf,
    common: PathBuf,
    top: Option<PathBuf>,
    repo_owner: BudgetOwner,
}

impl PinPaths {
    fn new(git_dir: &Path, common_dir: &Path, top: Option<PathBuf>) -> Self {
        let git = canonical_or(git_dir);
        let common = canonical_or(common_dir);
        let repo_owner = BudgetOwner::Repository(top.clone().unwrap_or_else(|| git.clone()));
        Self {
            git,
            common,
            top,
            repo_owner,
        }
    }
}

fn record_operated_routes(
    observer: &mut Observer<'_>,
    paths: &PinPaths,
) -> Result<(), GitPinError> {
    let place = Place::new(0, 0, RecordClass::Entry);
    if let Some(top) = &paths.top {
        let entry = top.join(".git");
        if std::fs::symlink_metadata(&entry).is_ok() {
            observer.record_spelling_route(&entry, paths.repo_owner.clone(), place)?;
            let bytes = destination(&entry)
                .ok()
                .flatten()
                .filter(|(_, kind)| kind.is_file())
                .and_then(|(path, _)| read_small_file(&path).ok().flatten());
            if let Some(bytes) = bytes {
                if let Some(raw) = super::route::gitfile_target(&entry, &bytes) {
                    observer.record_spelling_route(
                        &raw,
                        paths.repo_owner.clone(),
                        Place::new(0, 0, RecordClass::Component),
                    )?;
                }
            }
        }
    }
    let commondir = paths.git.join("commondir");
    let line = destination(&commondir)
        .ok()
        .flatten()
        .filter(|(_, kind)| kind.is_file())
        .and_then(|(path, _)| read_small_line(&path).ok().flatten());
    if let Some(line) = line {
        let target = NextStepFile::Commondir.target(&commondir, &line);
        observer.record_spelling_route(
            &target,
            paths.repo_owner.clone(),
            Place::new(0, 0, RecordClass::Component),
        )?;
    }
    for root in [&paths.git, &paths.common] {
        observer.record_spelling_route(
            root,
            paths.repo_owner.clone(),
            Place::new(0, 0, RecordClass::Component),
        )?;
    }
    Ok(())
}

fn start_git_root(
    observer: &mut Observer<'_>,
    root: &Path,
    order: usize,
) -> Result<(), GitPinError> {
    observer.start_content_root(
        root,
        root,
        data::Scope::Admin,
        BudgetOwner::GitDir(root.to_path_buf()),
        Place::new(0, order, RecordClass::Entry),
        true,
    )
}

fn start_nested_roots(observer: &mut Observer<'_>) -> Result<(), GitPinError> {
    let extra = observer.extra_nested_dirs.clone();
    for (git_dir, common_dir, order) in extra {
        start_git_root(observer, &git_dir, order)?;
        start_git_root(observer, &common_dir, order)?;
    }
    Ok(())
}

#[cfg(test)]
fn observe_test_roots(
    roots: &[&Path],
    read_meta: MetadataReader<'_>,
) -> Result<DirectionManifest, GitPinError> {
    let mut observer = Observer::new(Some(read_meta));
    let mut kept = Vec::new();
    for (index, root) in roots.iter().enumerate() {
        let canonical = canonical_or(root);
        if kept.contains(&canonical) {
            continue;
        }
        kept.push(canonical.clone());
        observer.start_content_root(
            &canonical,
            &canonical,
            data::Scope::Admin,
            BudgetOwner::GitDir(canonical.clone()),
            Place::new(0, index, RecordClass::Entry),
            true,
        )?;
    }
    Ok(DirectionManifest {
        entries: observer.entries,
        budgets: observer.budgets,
        content_roots: observer.content_roots,
        worktree: None,
        regions: Vec::new(),
        scope: BTreeSet::new(),
        nested_entries: BTreeSet::new(),
        gitlinks: BTreeSet::new(),
        prune: Vec::new(),
        git_roots: kept,
        #[cfg(test)]
        git_report: report::GitReport::reported_only(BTreeSet::new()),
        #[cfg(test)]
        destinations: report::Destinations::default(),
    })
}

fn resolution_path(resolution: &super::route::Resolution) -> CanonicalPath {
    match resolution {
        super::route::Resolution::Reached { path, .. }
        | super::route::Resolution::Missing(path)
        | super::route::Resolution::Unreadable(path) => path.clone(),
    }
}

fn apply_config_plan(
    observer: &mut Observer<'_>,
    plan: &config_record::ConfigPlan,
    destinations: &mut report::Destinations,
) -> Result<(), GitPinError> {
    for route in &plan.routes {
        let place = Place::new(route.phase, route.repository, route.class);
        if route.config_location {
            destinations.insert(
                CanonicalPath::of(&route.spelling)?,
                DestinationKind::ConfigFile,
            );
            observer.record_config_route(&route.spelling, route.owner.clone(), place)?;
        } else {
            observer.record_spelling_route(&route.spelling, route.owner.clone(), place)?;
        }
    }
    let mut resolved = Vec::new();
    for external in &plan.external_dirs {
        let place = Place::new(external.phase, external.repository, RecordClass::Content);
        let resolution = observer.record_spelling_route(
            &external.spelling,
            external.route_owner.clone(),
            place,
        )?;
        if matches!(external.kind, config_record::ExternalKind::Hooks) {
            destinations.insert(resolution_path(&resolution), DestinationKind::Hooks);
        }
        resolved.push((external, resolution));
    }
    for (owner, file, base) in &plan.listings {
        observer.budgets.charge_listing(owner.clone(), file, base)?;
    }
    for (external, resolution) in resolved {
        let super::route::Resolution::Reached { path, kind } = resolution else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let canonical = path.into_path();
        let scope = match external.kind {
            config_record::ExternalKind::Hooks => data::Scope::Whole,
            config_record::ExternalKind::Template => data::Scope::Template,
        };
        observer.start_content_root(
            &canonical,
            &canonical,
            scope,
            external.content_owner.clone(),
            Place::new(external.phase, external.repository, RecordClass::Content),
            false,
        )?;
    }
    Ok(())
}

fn record_default_hooks(
    observer: &mut Observer<'_>,
    regions: &[RegionArm],
    modules: &[PathBuf],
    destinations: &mut report::Destinations,
) -> Result<(), GitPinError> {
    let mut roots: Vec<(PathBuf, BudgetOwner, usize)> = Vec::new();
    let mut next = 0usize;
    for region in regions {
        roots.push((
            region.common_dir.join("hooks"),
            BudgetOwner::Repository(region.top.clone()),
            region.order,
        ));
        next = next.max(region.order + 1);
    }
    for module in modules {
        roots.push((
            module.join("hooks"),
            BudgetOwner::Repository(module.clone()),
            next,
        ));
        next += 1;
    }
    let git_roots: Vec<PathBuf> = observer
        .content_roots
        .iter()
        .filter(|root| root.is_root_git)
        .map(|root| root.root.clone())
        .collect();
    for (spelling, owner, order) in roots {
        let resolution = observer.record_spelling_route(
            &spelling,
            owner,
            Place::new(0, order, RecordClass::Content),
        )?;
        destinations.insert(resolution_path(&resolution), DestinationKind::Hooks);
        let super::route::Resolution::Reached { path, kind } = resolution else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let canonical = path.into_path();
        if git_roots.iter().any(|root| canonical.starts_with(root)) {
            continue;
        }
        let content_owner = BudgetOwner::HooksOrTemplate(canonical.clone());
        observer.start_content_root(
            &canonical,
            &canonical,
            data::Scope::Whole,
            content_owner,
            Place::new(0, order, RecordClass::Content),
            false,
        )?;
    }
    Ok(())
}

fn prune_candidates(roots: &[&Path]) -> Vec<PruneCandidate> {
    let mut prune = Vec::new();
    for root in roots {
        let worktrees = root.join("worktrees");
        let Ok(read) = std::fs::read_dir(&worktrees) else {
            continue;
        };
        let mut children = Vec::new();
        for child in read.flatten() {
            let admin = canonical_or(&child.path());
            let locked = std::fs::symlink_metadata(admin.join("locked")).is_ok();
            let gitdir = admin.join("gitdir");
            let target_missing = prune_target_missing(&gitdir);
            let eligible =
                child.file_type().is_ok_and(|kind| kind.is_dir()) && !locked && target_missing;
            children.push(eligible);
            prune.push(PruneCandidate {
                admin,
                parent: Some(worktrees.clone()),
                eligible,
            });
        }
        if children.iter().all(|eligible| *eligible) {
            prune.push(PruneCandidate {
                admin: worktrees,
                parent: None,
                eligible: true,
            });
        }
    }
    prune
}

fn prune_target_missing(gitdir: &Path) -> bool {
    let Ok(Some(bytes)) = super::route::read_regular_bounded(gitdir) else {
        return true;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return true;
    };
    let value = text.trim();
    if value.is_empty() {
        return true;
    }
    let target = NextStepFile::AdminGitdir.target(gitdir, value.as_bytes());
    std::fs::symlink_metadata(&target).is_err()
}

fn region_seeds(regions: &[RegionArm]) -> Vec<config_record::RegionSeed> {
    regions
        .iter()
        .map(|region| config_record::RegionSeed {
            top: region.top.clone(),
            git_dir: region.git_dir.clone(),
            common_dir: region.common_dir.clone(),
            order: region.order,
        })
        .collect()
}

fn held_modules(observer: &Observer<'_>, regions: &[RegionArm]) -> Vec<PathBuf> {
    observer
        .module_roots
        .iter()
        .filter(|module| {
            !regions
                .iter()
                .any(|region| region.git_dir == **module || region.common_dir == **module)
        })
        .cloned()
        .collect()
}

fn apply_plan_destinations(
    observer: &mut Observer<'_>,
    plan: &config_record::ConfigPlan,
    regions: &[RegionArm],
    modules: &[PathBuf],
) -> Result<report::Destinations, GitPinError> {
    let mut destinations = report::Destinations::default();
    apply_config_plan(observer, plan, &mut destinations)?;
    record_default_hooks(observer, regions, modules, &mut destinations)?;
    Ok(destinations)
}

fn add_region_destinations(
    destinations: &mut report::Destinations,
    regions: &[RegionArm],
) -> Result<(), GitPinError> {
    for region in regions {
        destinations.insert(CanonicalPath::of(&region.git_dir)?, DestinationKind::GitDir);
        destinations.insert(
            CanonicalPath::of(&region.common_dir)?,
            DestinationKind::CommonDir,
        );
        destinations.insert(CanonicalPath::of(&region.top)?, DestinationKind::Worktree);
    }
    Ok(())
}

impl DirectionManifest {
    #[cfg(test)]
    pub(super) fn observe_with(
        roots: &[&Path],
        read_meta: MetadataReader<'_>,
    ) -> Result<Self, GitPinError> {
        observe_test_roots(roots, read_meta)
    }

    pub(super) fn observe_for_pin(
        git_dir: &Path,
        common_dir: &Path,
        worktree: Option<&Path>,
        trust: GitPinTrust,
        git: &GitEnvironment,
        observed: &super::env::ObservedEnv<'_>,
        discovery: &super::ask::DiscoveryAnswers,
    ) -> Result<Self, GitPinError> {
        let top = worktree.map(canonical_or);
        let step2 = check_operated_step2(
            git,
            trust,
            top.as_deref().unwrap_or(git_dir),
            common_dir,
            observed,
        )?;
        let paths = PinPaths::new(git_dir, common_dir, top);
        let mut observer = Observer::new(None);
        record_operated_routes(&mut observer, &paths)?;
        start_git_root(&mut observer, &paths.git, 0)?;
        start_git_root(&mut observer, &paths.common, 0)?;
        let (regions, scope, nested_entries, gitlinks) =
            walk_worktree(&mut observer, &paths, git, trust)?;
        start_nested_roots(&mut observer)?;
        let modules = held_modules(&observer, &regions);
        let entry = paths.top.clone().unwrap_or_else(|| paths.git.clone());
        let seeds = region_seeds(&regions);
        let definite: BTreeSet<PathBuf> = observer.entries.keys().cloned().collect();
        let budgets = observer.budgets.clone();
        let plan = config_record::discover(config_record::DiscoveryInputs {
            git,
            trust,
            entry: &entry,
            regions: &seeds,
            held: &modules,
            definite: &definite,
            budgets: &budgets,
            step2: &step2,
        })?;
        let mut destinations = apply_plan_destinations(&mut observer, &plan, &regions, &modules)?;
        add_region_destinations(&mut destinations, &regions)?;
        for path in &observer.alternate_destinations {
            destinations.insert(path.clone(), DestinationKind::Alternate);
        }
        report::add_global_destinations(&mut destinations, observed)?;
        let git_report = report::collect_report_with(
            git,
            observed,
            trust,
            discovery,
            &regions,
            &plan.region_listings,
            &super::ask::launch_question,
        )?;
        decide_arm(
            &observer,
            &plan,
            &paths,
            &regions,
            &git_report,
            &destinations,
        )?;
        let prune = prune_candidates(&[&paths.git, &paths.common]);
        let manifest = Self {
            entries: observer.entries,
            budgets: observer.budgets,
            content_roots: observer.content_roots,
            worktree: paths.top.map(|worktree| WorktreeWatch {
                worktree,
                git_dir: paths.git.clone(),
                common_dir: paths.common.clone(),
                trust,
                git: git.clone(),
            }),
            regions,
            scope,
            nested_entries,
            gitlinks,
            prune,
            git_roots: vec![paths.git, paths.common],
            #[cfg(test)]
            git_report,
            #[cfg(test)]
            destinations,
        };
        Ok(manifest)
    }

    pub(super) fn verify(&self) -> Result<(), GitPinError> {
        close::verify(self)
    }

    pub(super) fn budgets_snapshot(&self) -> budget::Budgets {
        self.budgets.clone()
    }

    #[cfg(test)]
    pub(super) fn budget_used(&self, owner: &BudgetOwner) -> (usize, u64) {
        self.budgets.used(owner)
    }

    #[cfg(test)]
    pub(super) fn entries(&self) -> &BTreeMap<PathBuf, ArmedEntry> {
        &self.entries
    }

    #[cfg(test)]
    pub(super) fn scope(&self) -> &BTreeSet<PathBuf> {
        &self.scope
    }

    #[cfg(test)]
    pub(in crate::hands::git) fn git_report(&self) -> &report::GitReport {
        &self.git_report
    }

    #[cfg(test)]
    pub(in crate::hands::git) fn destinations(&self) -> &report::Destinations {
        &self.destinations
    }
}

fn decide_arm(
    observer: &Observer<'_>,
    plan: &config_record::ConfigPlan,
    paths: &PinPaths,
    regions: &[RegionArm],
    git_report: &report::GitReport,
    destinations: &report::Destinations,
) -> Result<(), GitPinError> {
    decide_walk_candidates(observer)?;
    let top = paths.top.as_deref().unwrap_or(paths.git.as_path());
    report::decide_worktrees(
        observer,
        regions,
        git_report,
        top,
        &paths.git,
        &paths.common,
    )?;
    decide_route_candidates(observer, plan)?;
    if let Some(path) = plan.worktree_enabled.iter().min() {
        return Err(GitPinError::WorktreeConfigEnabled {
            path: refusal_path(path)?,
        });
    }
    report::decide_reported(destinations, git_report)?;
    Ok(())
}

fn check_operated_step2(
    git: &GitEnvironment,
    trust: GitPinTrust,
    entry: &Path,
    common_dir: &Path,
    observed: &super::env::ObservedEnv<'_>,
) -> Result<super::ask::Step2Answers, GitPinError> {
    let routes = super::ask::Routes {
        git,
        observed,
        entry,
        trust,
    };
    routes.check_operated(common_dir)
}

type WalkedScope = (
    Vec<RegionArm>,
    BTreeSet<PathBuf>,
    BTreeSet<PathBuf>,
    BTreeSet<PathBuf>,
);

fn walk_worktree(
    observer: &mut Observer<'_>,
    paths: &PinPaths,
    git: &GitEnvironment,
    trust: GitPinTrust,
) -> Result<WalkedScope, GitPinError> {
    let Some(top) = &paths.top else {
        return Ok((
            Vec::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        ));
    };
    let ctx = WalkContext {
        git: git.clone(),
        trust,
        operated_top: top.clone(),
        operated_git: paths.git.clone(),
        operated_common: paths.common.clone(),
    };
    let walked = walk::walk_arm(observer, &ctx)?;
    Ok((
        walked.regions,
        walked.scope,
        walked.nested_entries,
        walked.gitlinks,
    ))
}

fn decide_walk_candidates(observer: &Observer<'_>) -> Result<(), GitPinError> {
    if let Some(path) = observer.invalid_nested.iter().min() {
        return Err(ArmRefusal::InvalidNestedEntry {
            path: refusal_path(path)?,
        }
        .into());
    }
    if let Some(path) = observer.alias_candidates.iter().min() {
        return Err(ArmRefusal::DotGitAlias {
            path: refusal_path(path)?,
        }
        .into());
    }
    if let Some(path) = observer.bare_candidates.iter().min() {
        return Err(ArmRefusal::BareRepository {
            path: refusal_path(path)?,
        }
        .into());
    }
    if let Some(path) = observer.symlink_refusals.iter().min() {
        return Err(ArmRefusal::EscapingLink {
            path: refusal_path(path)?,
        }
        .into());
    }
    if let Some(path) = observer.nested_worktree.iter().min() {
        return Err(ArmRefusal::NestedWorktree {
            path: refusal_path(path)?,
        }
        .into());
    }
    Ok(())
}

fn decide_route_candidates(
    observer: &Observer<'_>,
    plan: &config_record::ConfigPlan,
) -> Result<(), GitPinError> {
    let mut file_refusals: Vec<(CanonicalPath, super::refusal::RouteCause)> = Vec::new();
    let mut templates: Option<(PathBuf, super::refusal::TemplateEntry)> = None;
    for root in &observer.template_roots {
        if let Some(found) = config_record::decide_template(root, &observer.entries) {
            if templates
                .as_ref()
                .map(|current| found.0 < current.0)
                .unwrap_or(true)
            {
                templates = Some(found);
            }
        }
    }
    if let Some((path, entry)) = templates {
        file_refusals.push((
            refusal_path(&path)?,
            super::refusal::RouteCause::TemplateEntry(entry),
        ));
    }
    for refusal in &plan.unsupported {
        if let super::refusal::RouteOrigin::File(path) = &refusal.origin {
            file_refusals.push((path.clone(), refusal.cause.clone()));
        }
    }
    file_refusals.sort_by(|left, right| left.0.cmp(&right.0));
    if let Some((path, cause)) = file_refusals.into_iter().next() {
        return Err(ArmRefusal::UnsupportedRoute {
            origin: super::refusal::RouteOrigin::File(path),
            cause,
        }
        .into());
    }
    for refusal in &plan.unsupported {
        if let super::refusal::RouteOrigin::Command(_) = &refusal.origin {
            return Err(ArmRefusal::UnsupportedRoute {
                origin: refusal.origin.clone(),
                cause: refusal.cause.clone(),
            }
            .into());
        }
    }
    Ok(())
}
