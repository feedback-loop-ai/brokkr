//! The configuration discovery state machine (design DD9): one listing per
//! (canonical file, kernel-resolved base) pair, reader propagation, and the
//! arm's typed route candidates.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use super::super::answers::{ConfigListing, ConfigSource, ConfigValue};
use super::super::ask::{Routes, Step2Answers};
use super::super::direction::budget::{BudgetOwner, Budgets};
use super::super::env::ObservedEnv;
use super::super::refusal::{RouteCause, RouteOrigin, RouteRefusal};
use super::super::route::{
    canonical_entry, resolve, CanonicalPath, NextStepFile, Resolution, SpelledPath, Step,
};
use super::super::{GitEnvironment, GitPinError, GitPinTrust};
use super::command::command_scope_keys;
use super::judgement::extension_enabled;
use super::locations::{expand_value, global_locations, system_location};
use super::pending::PendingBudget;
use super::{
    is_hooks_key, is_include_key, is_template_key, is_worktree_key, ConfigPlan, ConfigReader,
    ConfigRoute, ExternalDir, ExternalKind, RegionSeed,
};

struct Node {
    spelling: PathBuf,
    canonical: PathBuf,
    base: PathBuf,
    readers: BTreeSet<ConfigReader>,
    listed: bool,
    entries: Vec<CachedEntry>,
    routes: Vec<PathBuf>,
    propagated: BTreeSet<ConfigReader>,
    shared_processed: bool,
    had_listing: bool,
    touched_paths: Vec<PathBuf>,
}

type CachedEntry = (Vec<u8>, ConfigValue, ConfigSource);
type ResolvedSpelling = (PathBuf, PathBuf, Vec<(PathBuf, u64)>, bool);
type CachedOwn = (PathBuf, Vec<CachedEntry>);
type CachedReport = (PathBuf, ConfigListing);

struct OwnerDerivation {
    template: Option<PathBuf>,
    shared: bool,
    held: BTreeSet<PathBuf>,
    regions: Vec<(PathBuf, PathBuf, PathBuf)>,
}

impl OwnerDerivation {
    fn owner_of(&self, canonical: &Path, listing: bool) -> BudgetOwner {
        super::super::direction::budget::owner_of(
            canonical,
            self.shared,
            if listing {
                None
            } else {
                self.template.as_deref()
            },
            &self.held,
            &self.regions,
        )
    }
}

pub(in crate::hands::git) struct Discovery<'a> {
    pub(super) git: &'a GitEnvironment,
    pub(super) observed: &'a ObservedEnv<'a>,
    pub(super) trust: GitPinTrust,
    pub(super) entry: PathBuf,
    pub(super) regions: Vec<RegionSeed>,
    pub(super) held: Vec<PathBuf>,
    nodes: BTreeMap<(PathBuf, PathBuf), Node>,
    queue: VecDeque<(PathBuf, PathBuf)>,
    pub(super) command_keys: Vec<(String, Vec<u8>)>,
    pub(super) command_rows: Vec<(Vec<u8>, ConfigValue)>,
    pub(super) plan: ConfigPlan,
    pending: PendingBudget,
    pub(super) cached_own: Option<CachedOwn>,
    pub(super) cached_report: Option<CachedReport>,
}

impl<'a> Discovery<'a> {
    fn route_for_profile(&self) -> Routes<'_> {
        Routes {
            git: self.git,
            observed: self.observed,
            entry: &self.entry,
            trust: self.trust,
        }
    }

    pub(super) fn unsupported(
        &mut self,
        path: &Path,
        cause: RouteCause,
    ) -> Result<(), GitPinError> {
        let origin = RouteOrigin::File(CanonicalPath::of(path)?);
        self.plan.unsupported.push(RouteRefusal { origin, cause });
        Ok(())
    }

    pub(super) fn unsupported_command(&mut self, variable: &str, cause: RouteCause) {
        self.plan.unsupported.push(RouteRefusal {
            origin: RouteOrigin::Command(variable.to_string()),
            cause,
        });
    }

    fn resolve_spelling(&self, spelling: &Path) -> Result<ResolvedSpelling, GitPinError> {
        let route = resolve(&SpelledPath::observed(spelling))?;
        let mut entries = Vec::new();
        for step in &route.steps {
            match step {
                Step::Dir { path, .. } | Step::Link { path, .. } => {
                    entries.push((path.as_path().to_path_buf(), 0));
                }
            }
        }
        let mut regular_file = false;
        let canonical = match &route.resolution {
            Resolution::Reached { path, kind } => {
                let bytes = if kind.is_file() {
                    regular_file = std::fs::File::open(path.as_path()).is_ok();
                    std::fs::metadata(path.as_path())
                        .map(|meta| meta.len())
                        .unwrap_or(0)
                } else {
                    0
                };
                entries.push((path.as_path().to_path_buf(), bytes));
                path.as_path().to_path_buf()
            }
            Resolution::Missing(path) | Resolution::Unreadable(path) => {
                entries.push((path.as_path().to_path_buf(), 0));
                path.as_path().to_path_buf()
            }
        };
        let parent = spelling.parent().unwrap_or(Path::new("/"));
        let base = match resolve(&SpelledPath::observed(parent))?.resolution {
            Resolution::Reached { path, .. }
            | Resolution::Missing(path)
            | Resolution::Unreadable(path) => path.into_path(),
        };
        Ok((canonical, base, entries, regular_file))
    }

    fn owner_derivation(
        &self,
        readers: &BTreeSet<ConfigReader>,
        canonical: &Path,
    ) -> OwnerDerivation {
        let template = readers.iter().find_map(|reader| match reader {
            ConfigReader::Template(root) if canonical.starts_with(root) => Some(root.clone()),
            _ => None,
        });
        let shared = readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Shared | ConfigReader::Template(_)));
        let held: BTreeSet<PathBuf> = readers
            .iter()
            .filter_map(|reader| match reader {
                ConfigReader::Held(module) => Some(module.clone()),
                _ => None,
            })
            .collect();
        let regions: Vec<(PathBuf, PathBuf, PathBuf)> = readers
            .iter()
            .filter_map(|reader| match reader {
                ConfigReader::Region(top) => self.regions.iter().find(|region| &region.top == top),
                _ => None,
            })
            .map(|region| {
                (
                    region.top.clone(),
                    region.git_dir.clone(),
                    region.common_dir.clone(),
                )
            })
            .collect();
        OwnerDerivation {
            template,
            shared,
            held,
            regions,
        }
    }

    fn primary_owner(
        &self,
        readers: &BTreeSet<ConfigReader>,
        canonical: &Path,
        listing: bool,
    ) -> BudgetOwner {
        self.owner_derivation(readers, canonical)
            .owner_of(canonical, listing)
    }

    pub(super) fn possible_owners(
        &self,
        readers: &BTreeSet<ConfigReader>,
        canonical: &Path,
        listing: bool,
    ) -> BTreeSet<BudgetOwner> {
        let primary = self.primary_owner(readers, canonical, listing);
        let mut owners = BTreeSet::from([primary]);
        owners.insert(BudgetOwner::SharedConfig);
        for reader in readers {
            match reader {
                ConfigReader::Shared => {}
                ConfigReader::Held(module) => {
                    owners.insert(BudgetOwner::GitDir(module.clone()));
                }
                ConfigReader::Region(top) => {
                    owners.insert(BudgetOwner::Repository(top.clone()));
                    if let Some(region) = self.regions.iter().find(|region| &region.top == top) {
                        owners.insert(BudgetOwner::GitDir(region.git_dir.clone()));
                    }
                }
                ConfigReader::Template(root) => {
                    if canonical.starts_with(root) {
                        owners.insert(BudgetOwner::HooksOrTemplate(root.clone()));
                    }
                }
            }
        }
        owners
    }

    pub(super) fn enqueue(
        &mut self,
        spelling: PathBuf,
        reader: ConfigReader,
    ) -> Result<(), GitPinError> {
        let (canonical, base, route_entries, _regular) = self.resolve_spelling(&spelling)?;
        let key = (canonical.clone(), base.clone());
        let mut changed = false;
        let mut introduced: Vec<PathBuf> = Vec::new();
        match self.nodes.get_mut(&key) {
            Some(node) => {
                if node.readers.insert(reader) {
                    changed = true;
                }
                if !node.routes.contains(&spelling) {
                    node.routes.push(spelling);
                }
            }
            None => {
                let readers = BTreeSet::from([reader]);
                let record_owners = self.possible_owners(&readers, &canonical, false);
                for (path, bytes) in route_entries {
                    if self.pending.is_definite(&path) {
                        continue;
                    }
                    if !introduced.contains(&path) {
                        introduced.push(path.clone());
                    }
                    self.pending
                        .add_record(path, bytes, record_owners.clone())?;
                }
                let cached = self
                    .cached_own
                    .as_ref()
                    .filter(|(path, _)| *path == canonical)
                    .map(|(_, entries)| entries.clone());
                let (listed, had_listing, entries) = match cached {
                    Some(entries) => (true, true, entries),
                    None => (false, false, Vec::new()),
                };
                self.nodes.insert(
                    key.clone(),
                    Node {
                        spelling: spelling.clone(),
                        canonical,
                        base,
                        readers,
                        listed,
                        entries,
                        routes: vec![spelling],
                        propagated: BTreeSet::new(),
                        shared_processed: false,
                        had_listing,
                        touched_paths: introduced,
                    },
                );
                changed = true;
                self.pending.check()?;
            }
        }
        if changed {
            let node = self.nodes.get(&key).unwrap();
            let listing = self.possible_owners(&node.readers, &node.canonical, true);
            let record = self.possible_owners(&node.readers, &node.canonical, false);
            let touched = node.touched_paths.clone();
            let canonical = node.canonical.clone();
            let base = node.base.clone();
            self.pending
                .refresh_route(&touched, &canonical, &base, &record, &listing);
            self.queue.push_back(key);
        }
        Ok(())
    }

    fn queue_pending_listing(&mut self, key: &(PathBuf, PathBuf)) -> Result<(), GitPinError> {
        let node = self.nodes.get(key).unwrap();
        let pair = (node.canonical.clone(), node.base.clone());
        let owners = self.possible_owners(&node.readers, &node.canonical, true);
        self.pending.add_listing(pair, owners);
        self.pending.check()
    }

    pub(super) fn process_queue(&mut self) -> Result<(), GitPinError> {
        while let Some(key) = self.queue.pop_front() {
            self.process_node(&key)?;
        }
        Ok(())
    }

    fn process_node(&mut self, key: &(PathBuf, PathBuf)) -> Result<(), GitPinError> {
        let node = self.nodes.get(key).unwrap();
        let (spelling, canonical, listed, readers) = (
            node.spelling.clone(),
            node.canonical.clone(),
            node.listed,
            node.readers.clone(),
        );
        if !listed {
            let regular = match resolve(&SpelledPath::observed(&spelling))?.resolution {
                Resolution::Reached { ref path, ref kind } if kind.is_file() => {
                    std::fs::File::open(path.as_path()).is_ok()
                }
                _ => false,
            };
            if regular {
                self.queue_pending_listing(key)?;
                self.list_node(key, &canonical)?;
            } else {
                self.nodes.get_mut(key).unwrap().listed = true;
            }
        }
        let node = self.nodes.get(key).unwrap();
        let (entries, propagated) = (node.entries.clone(), node.propagated.clone());
        let new_readers: BTreeSet<ConfigReader> =
            readers.difference(&propagated).cloned().collect();
        if !new_readers.is_empty() {
            self.nodes.get_mut(key).unwrap().propagated = readers.clone();
            self.discover_includes(&spelling, &readers, &new_readers, &entries)?;
        }
        self.maybe_process_templates(key)
    }

    fn list_node(&mut self, key: &(PathBuf, PathBuf), canonical: &Path) -> Result<(), GitPinError> {
        let profile = self.route_for_profile();
        let canonical_path = CanonicalPath::of(canonical)?;
        let listing = profile.file_listing(&canonical_path)?;
        let parsed: Vec<_> = listing
            .entries()
            .iter()
            .map(|entry| (entry.key.clone(), entry.value.clone(), entry.source.clone()))
            .collect();
        let node = self.nodes.get_mut(key).unwrap();
        node.listed = true;
        node.had_listing = true;
        node.entries = parsed;
        Ok(())
    }

    fn maybe_process_templates(&mut self, key: &(PathBuf, PathBuf)) -> Result<(), GitPinError> {
        let node = self.nodes.get(key).unwrap();
        let shared = node
            .readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Shared));
        if !shared || node.shared_processed {
            return Ok(());
        }
        let spelling = node.spelling.clone();
        let entries = node.entries.clone();
        self.nodes.get_mut(key).unwrap().shared_processed = true;
        self.process_templates(&spelling, &entries)
    }

    fn discover_includes(
        &mut self,
        spelling: &Path,
        readers: &BTreeSet<ConfigReader>,
        new_readers: &BTreeSet<ConfigReader>,
        entries: &[(Vec<u8>, ConfigValue, ConfigSource)],
    ) -> Result<(), GitPinError> {
        for (key, value, _) in entries {
            if !is_include_key(key) {
                continue;
            }
            let Some(target) = self.include_target(spelling, readers, value)? else {
                continue;
            };
            for reader in new_readers {
                self.enqueue(target.clone(), reader.clone())?;
            }
        }
        Ok(())
    }

    pub(super) fn include_target(
        &mut self,
        spelling: &Path,
        readers: &BTreeSet<ConfigReader>,
        value: &ConfigValue,
    ) -> Result<Option<PathBuf>, GitPinError> {
        let bytes = match value {
            ConfigValue::Bare => {
                self.unsupported(spelling, RouteCause::BareInclude)?;
                return Ok(None);
            }
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {
                self.unsupported(spelling, RouteCause::EmptyInclude)?;
                return Ok(None);
            }
            ConfigValue::Explicit(bytes) => bytes,
        };
        if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/")) || bytes.starts_with(b"%(prefix)")
        {
            self.unsupported(spelling, RouteCause::UnsupportedForm)?;
            return Ok(None);
        }
        if bytes.starts_with(b"~") || bytes.starts_with(b"/") {
            let Some(path) = expand_value(self.observed, bytes) else {
                self.unsupported(spelling, RouteCause::UnsupportedForm)?;
                return Ok(None);
            };
            return Ok(Some(path));
        }
        if readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Template(_)))
        {
            self.unsupported(spelling, RouteCause::TemplateRelativeInclude)?;
            return Ok(None);
        }
        Ok(Some(NextStepFile::Include.target(spelling, bytes)))
    }

    fn process_templates(
        &mut self,
        spelling: &Path,
        entries: &[(Vec<u8>, ConfigValue, ConfigSource)],
    ) -> Result<(), GitPinError> {
        for (key, value, _) in entries {
            if !is_template_key(key) {
                continue;
            }
            match value {
                ConfigValue::Bare => {}
                ConfigValue::Explicit(bytes) if bytes.is_empty() => {}
                ConfigValue::Explicit(bytes) => {
                    self.template_value(spelling, bytes)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn template_value(
        &mut self,
        spelling: &Path,
        bytes: &[u8],
    ) -> Result<(), GitPinError> {
        if bytes.starts_with(b":(optional)") {
            self.unsupported(spelling, RouteCause::OptionalPath)?;
            return Ok(());
        }
        if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/")) || bytes.starts_with(b"%(prefix)")
        {
            self.unsupported(spelling, RouteCause::UnsupportedForm)?;
            return Ok(());
        }
        let Some(template) = expand_value(self.observed, bytes) else {
            self.unsupported(spelling, RouteCause::RelativeTemplate)?;
            return Ok(());
        };
        if !template.is_absolute() {
            self.unsupported(spelling, RouteCause::RelativeTemplate)?;
            return Ok(());
        }
        self.enqueue_template_dir(template)
    }

    pub(super) fn enqueue_template_dir(&mut self, template: PathBuf) -> Result<(), GitPinError> {
        let canonical = canonical_entry(&template);
        self.plan.external_dirs.push(ExternalDir {
            spelling: template.clone(),
            route_owner: BudgetOwner::SharedConfig,
            content_owner: BudgetOwner::HooksOrTemplate(canonical.clone()),
            phase: 1,
            repository: 0,
            kind: ExternalKind::Template,
        });
        let reader = ConfigReader::Template(canonical);
        self.enqueue(template.join("config"), reader.clone())?;
        self.enqueue(template.join("config.worktree"), reader)
    }

    fn node_record_owner(&self, node: &Node) -> BudgetOwner {
        self.primary_owner(&node.readers, &node.canonical, false)
    }

    fn node_listing_owner(&self, node: &Node) -> BudgetOwner {
        self.primary_owner(&node.readers, &node.canonical, true)
    }

    fn owner_place(&self, owner: &BudgetOwner) -> (u8, usize) {
        match owner {
            BudgetOwner::SharedConfig => (1, 0),
            BudgetOwner::Repository(top) => {
                let order = self
                    .regions
                    .iter()
                    .find(|region| &region.top == top)
                    .map(|region| region.order)
                    .unwrap_or(0);
                (0, order)
            }
            BudgetOwner::GitDir(git_dir) => {
                let order = self
                    .regions
                    .iter()
                    .find(|region| &region.git_dir == git_dir)
                    .map(|region| region.order)
                    .unwrap_or(0);
                (0, order)
            }
            BudgetOwner::HooksOrTemplate(_) => (0, 0),
        }
    }

    pub(super) fn finish_nodes(&mut self) -> Result<(), GitPinError> {
        let keys: Vec<_> = self.nodes.keys().cloned().collect();
        for key in keys {
            let (spelling, canonical, readers, routes, entries) = {
                let node = self.nodes.get(&key).unwrap();
                (
                    node.spelling.clone(),
                    node.canonical.clone(),
                    node.readers.clone(),
                    node.routes.clone(),
                    node.entries.clone(),
                )
            };
            let node = self.nodes.get(&key).unwrap();
            let owner = self.node_record_owner(node);
            let listing_owner = self.node_listing_owner(node);
            let (had_listing, base) = (node.had_listing, node.base.clone());
            if had_listing {
                self.plan
                    .listings
                    .push((listing_owner, canonical.clone(), base));
            }
            let (phase, repository) = self.owner_place(&owner);
            let is_other_own_config = self.regions.iter().any(|region| {
                region.order != 0 && canonical == canonical_entry(&region.common_dir.join("config"))
            }) || self
                .held
                .iter()
                .any(|module| canonical == canonical_entry(&module.join("config")));
            if is_other_own_config && extension_enabled(&entries) {
                self.plan.worktree_enabled.push(canonical.clone());
            }
            for route_spelling in routes {
                self.plan.routes.push(ConfigRoute {
                    spelling: route_spelling,
                    owner: owner.clone(),
                    phase,
                    repository,
                    class: super::super::direction::record::RecordClass::Content,
                    config_location: true,
                });
            }
            for (k, value, _) in &entries {
                if is_hooks_key(k) {
                    self.process_hooks(&spelling, &readers, value)?;
                } else if is_worktree_key(k) {
                    self.process_worktree(&canonical, &readers, value)?;
                }
            }
        }
        Ok(())
    }

    fn process_hooks(
        &mut self,
        spelling: &Path,
        readers: &BTreeSet<ConfigReader>,
        value: &ConfigValue,
    ) -> Result<(), GitPinError> {
        let outcomes =
            super::hooks::decide_hooks(readers, value, self.observed, &self.regions, &self.held);
        for outcome in outcomes {
            match outcome {
                super::hooks::HookOutcome::Refuse(cause) => self.unsupported(spelling, cause)?,
                super::hooks::HookOutcome::Target(dir) => self.plan.external_dirs.push(dir),
            }
        }
        Ok(())
    }

    pub(super) fn process_worktree(
        &mut self,
        node_canonical: &Path,
        readers: &BTreeSet<ConfigReader>,
        value: &ConfigValue,
    ) -> Result<(), GitPinError> {
        if readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Template(_)))
        {
            self.unsupported(node_canonical, RouteCause::TemplateWorktree)?;
            return Ok(());
        }
        let bytes = match value {
            ConfigValue::Bare => return Ok(()),
            ConfigValue::Explicit(bytes) if bytes.is_empty() => return Ok(()),
            ConfigValue::Explicit(bytes) => bytes,
        };
        let Some(ConfigReader::Region(top)) = readers
            .iter()
            .find(|reader| matches!(reader, ConfigReader::Region(_)))
        else {
            return Ok(());
        };
        let Some(region) = self.regions.iter().find(|region| &region.top == top) else {
            return Ok(());
        };
        let own_config = canonical_entry(&region.common_dir.join("config"));
        let own_git_config = canonical_entry(&canonical_entry(&region.git_dir).join("config"));
        if node_canonical != own_config && node_canonical != own_git_config {
            return Ok(());
        }
        let read_by = region.git_dir.join("config");
        let target = NextStepFile::Worktree.target(&read_by, bytes);
        self.plan.routes.push(ConfigRoute {
            spelling: target,
            owner: BudgetOwner::Repository(region.top.clone()),
            phase: 0,
            repository: region.order,
            class: super::super::direction::record::RecordClass::Resolution,
            config_location: false,
        });
        Ok(())
    }
}

pub(in crate::hands::git) struct DiscoveryInputs<'a> {
    pub(in crate::hands::git) git: &'a GitEnvironment,
    pub(in crate::hands::git) trust: GitPinTrust,
    pub(in crate::hands::git) entry: &'a Path,
    pub(in crate::hands::git) regions: &'a [RegionSeed],
    pub(in crate::hands::git) held: &'a [PathBuf],
    pub(in crate::hands::git) definite: &'a BTreeSet<PathBuf>,
    pub(in crate::hands::git) budgets: &'a Budgets,
    pub(in crate::hands::git) step2: &'a Step2Answers,
}

pub(in crate::hands::git) fn discover(
    inputs: DiscoveryInputs<'_>,
) -> Result<ConfigPlan, GitPinError> {
    let DiscoveryInputs {
        git,
        trust,
        entry,
        regions,
        held,
        definite,
        budgets,
        step2,
    } = inputs;
    let observed = ObservedEnv::judge(&git.inherited)?;
    let mut discovery = Discovery::new(
        git,
        &observed,
        trust,
        entry.to_path_buf(),
        regions.to_vec(),
        held.to_vec(),
        PendingBudget::new(definite.clone(), budgets.clone()),
    );
    discovery.cached_own = step2.own.as_ref().map(|(path, listing)| {
        (
            path.as_path().to_path_buf(),
            listing
                .entries()
                .iter()
                .map(|entry| (entry.key.clone(), entry.value.clone(), entry.source.clone()))
                .collect(),
        )
    });
    discovery.cached_report = Some((step2.entry.clone(), step2.report.clone()));
    discovery.seed_listings()?;
    enqueue_config_roots(&mut discovery, &observed, regions, held)?;
    discovery.add_command_scope()?;
    discovery.process_queue()?;
    discovery.finish_nodes()?;
    Ok(discovery.plan)
}

fn enqueue_config_roots(
    discovery: &mut Discovery<'_>,
    observed: &ObservedEnv<'_>,
    regions: &[RegionSeed],
    held: &[PathBuf],
) -> Result<(), GitPinError> {
    for location in global_locations(observed) {
        discovery.enqueue(location, ConfigReader::Shared)?;
    }
    if let Some(system) = system_location(observed) {
        discovery.enqueue(system, ConfigReader::Shared)?;
    }
    for region in regions {
        let reader = ConfigReader::Region(region.top.clone());
        discovery.enqueue(region.common_dir.join("config"), reader.clone())?;
        let common_worktree = region.common_dir.join("config.worktree");
        if common_worktree.try_exists().unwrap_or(false) {
            discovery.enqueue(common_worktree, reader)?;
        }
    }
    for module in held {
        let canonical = canonical_entry(module);
        discovery.enqueue(module.join("config"), ConfigReader::Held(canonical.clone()))?;
        let worktree = module.join("config.worktree");
        if worktree.try_exists().unwrap_or(false) {
            discovery.enqueue(worktree, ConfigReader::Held(canonical))?;
        }
    }
    Ok(())
}

impl<'a> Discovery<'a> {
    fn new(
        git: &'a GitEnvironment,
        observed: &'a ObservedEnv<'a>,
        trust: GitPinTrust,
        entry: PathBuf,
        regions: Vec<RegionSeed>,
        held: Vec<PathBuf>,
        pending: PendingBudget,
    ) -> Self {
        let command_keys = command_scope_keys(observed);
        Self {
            git,
            observed,
            trust,
            entry,
            regions,
            held,
            nodes: BTreeMap::new(),
            queue: VecDeque::new(),
            command_keys,
            command_rows: Vec::new(),
            plan: ConfigPlan {
                routes: Vec::new(),
                listings: Vec::new(),
                external_dirs: Vec::new(),
                unsupported: Vec::new(),
                worktree_enabled: Vec::new(),
                region_listings: Vec::new(),
            },
            pending,
            cached_own: None,
            cached_report: None,
        }
    }
}

#[cfg(test)]
impl<'a> Discovery<'a> {
    pub(super) fn new_for_test(
        git: &'a GitEnvironment,
        observed: &'a ObservedEnv<'a>,
        entry: PathBuf,
        regions: Vec<RegionSeed>,
        held: Vec<PathBuf>,
    ) -> Self {
        Self::new(
            git,
            observed,
            GitPinTrust::Namespace,
            entry,
            regions,
            held,
            PendingBudget::new(BTreeSet::new(), Budgets::default()),
        )
    }
}
