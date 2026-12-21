//! Configuration discovery and route decisions (design DD9): one Git
//! listing per (canonical file, kernel-resolved base) pair, reader
//! propagation, and the arm's typed route candidates.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::answers::{ConfigOrigin, ConfigSource, ConfigValue};
use super::ask::Routes;
use super::direction::budget::BudgetOwner;
use super::env::ObservedEnv;
use super::refusal::{RouteCause, RouteOrigin, RouteRefusal};
use super::route::{resolve, CanonicalPath, NextStepFile, Resolution, SpelledPath};
use super::{GitEnvironment, GitPinError, GitPinTrust};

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
}

#[derive(Clone)]
pub(super) struct RegionSeed {
    pub(super) top: PathBuf,
    pub(super) git_dir: PathBuf,
    pub(super) common_dir: PathBuf,
    pub(super) order: usize,
}

struct Node {
    spelling: PathBuf,
    canonical: PathBuf,
    base: PathBuf,
    readers: BTreeSet<ConfigReader>,
    listed: bool,
    entries: Vec<(Vec<u8>, ConfigValue, ConfigSource)>,
    routes: Vec<PathBuf>,
    shared_processed: bool,
    had_listing: bool,
}

struct Discovery<'a> {
    git: &'a GitEnvironment,
    observed: &'a ObservedEnv<'a>,
    trust: GitPinTrust,
    entry: PathBuf,
    regions: Vec<RegionSeed>,
    held: Vec<PathBuf>,
    nodes: BTreeMap<(PathBuf, PathBuf), Node>,
    queue: VecDeque<(PathBuf, PathBuf)>,
    command_keys: Vec<(String, Vec<u8>)>,
    plan: ConfigPlan,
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

fn home_of(observed: &ObservedEnv<'_>) -> Option<PathBuf> {
    observed.value("HOME").map(PathBuf::from)
}

fn expand_value(observed: &ObservedEnv<'_>, bytes: &[u8]) -> Option<PathBuf> {
    if bytes.starts_with(b"~/") {
        let home = home_of(observed)?;
        return Some(home.join(bytes_os(&bytes[2..])));
    }
    if bytes.starts_with(b"/") {
        return Some(PathBuf::from(bytes_os(bytes)));
    }
    if bytes.starts_with(b"~") || bytes.starts_with(b"%(prefix)") {
        return None;
    }
    Some(PathBuf::from(bytes_os(bytes)))
}

pub(super) fn global_locations(observed: &ObservedEnv<'_>) -> Vec<PathBuf> {
    let mut locations = Vec::new();
    if let Some(global) = observed.value("GIT_CONFIG_GLOBAL") {
        if !global.is_empty() {
            locations.push(PathBuf::from(global));
        }
        return locations;
    }
    let home = home_of(observed);
    let xdg = observed
        .value("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    match (home.clone(), xdg) {
        (Some(_), Some(xdg)) => locations.push(xdg.join("git/config")),
        (Some(home), None) => {
            if home.as_os_str().is_empty() {
                locations.push(PathBuf::from("/.config/git/config"));
            } else {
                locations.push(home.clone().join(".config/git/config"));
            }
        }
        (None, Some(xdg)) => locations.push(xdg.join("git/config")),
        (None, None) => {}
    }
    if let Some(home) = home {
        if home.as_os_str().is_empty() {
            locations.push(PathBuf::from("/.gitconfig"));
        } else {
            locations.push(home.join(".gitconfig"));
        }
    }
    locations
}

fn system_location(observed: &ObservedEnv<'_>) -> Option<PathBuf> {
    observed
        .value("GIT_CONFIG_SYSTEM")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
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

    fn unsupported(&mut self, path: &Path, cause: RouteCause) -> Result<(), GitPinError> {
        let origin = RouteOrigin::File(CanonicalPath::of(path)?);
        self.plan.unsupported.push(RouteRefusal { origin, cause });
        Ok(())
    }

    fn unsupported_command(&mut self, variable: &str, cause: RouteCause) {
        self.plan.unsupported.push(RouteRefusal {
            origin: RouteOrigin::Command(variable.to_string()),
            cause,
        });
    }

    fn canonical_pair(&self, spelling: &Path) -> Result<(PathBuf, PathBuf), GitPinError> {
        let route = resolve(&SpelledPath::observed(spelling))?;
        let canonical = match route.resolution {
            Resolution::Reached { path, .. }
            | Resolution::Missing(path)
            | Resolution::Unreadable(path) => path.into_path(),
        };
        let parent = spelling.parent().unwrap_or(Path::new("/"));
        let base = CanonicalPath::of(parent)
            .map(CanonicalPath::into_path)
            .unwrap_or_else(|_| parent.to_path_buf());
        Ok((canonical, base))
    }

    fn enqueue(&mut self, spelling: PathBuf, reader: ConfigReader) -> Result<(), GitPinError> {
        let (canonical, base) = self.canonical_pair(&spelling)?;
        let key = (canonical.clone(), base.clone());
        let mut changed = false;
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
                self.nodes.insert(
                    key.clone(),
                    Node {
                        spelling: spelling.clone(),
                        canonical,
                        base,
                        readers: BTreeSet::from([reader]),
                        listed: false,
                        entries: Vec::new(),
                        routes: vec![spelling],
                        shared_processed: false,
                        had_listing: false,
                    },
                );
                changed = true;
            }
        }
        if changed {
            self.queue.push_back(key);
        }
        Ok(())
    }

    fn process_queue(&mut self) -> Result<(), GitPinError> {
        while let Some(key) = self.queue.pop_front() {
            self.process_node(&key)?;
        }
        Ok(())
    }

    fn process_node(&mut self, key: &(PathBuf, PathBuf)) -> Result<(), GitPinError> {
        let Some(node) = self.nodes.get(key) else {
            return Ok(());
        };
        if !node.listed {
            let spelling = node.spelling.clone();
            let canonical = node.canonical.clone();
            let readers = node.readers.clone();
            let regular = matches!(
                resolve(&SpelledPath::observed(&spelling))?.resolution,
                Resolution::Reached { ref kind, .. } if kind.is_file()
            );
            if regular {
                return self.list_node(key, &spelling, &canonical, &readers);
            }
            if let Some(node) = self.nodes.get_mut(key) {
                node.listed = true;
            }
        }
        self.maybe_process_templates(key)
    }

    fn list_node(
        &mut self,
        key: &(PathBuf, PathBuf),
        spelling: &Path,
        canonical: &Path,
        readers: &BTreeSet<ConfigReader>,
    ) -> Result<(), GitPinError> {
        let profile = self.route_for_profile();
        let canonical_path = CanonicalPath::of(canonical)?;
        let listing = profile.file_listing(&canonical_path)?;
        let parsed: Vec<_> = listing
            .entries()
            .iter()
            .map(|entry| (entry.key.clone(), entry.value.clone(), entry.source.clone()))
            .collect();
        if let Some(node) = self.nodes.get_mut(key) {
            node.listed = true;
            node.had_listing = true;
            node.entries = parsed.clone();
        }
        self.discover_includes(spelling, readers, &parsed)?;
        self.maybe_process_templates(key)
    }

    fn maybe_process_templates(&mut self, key: &(PathBuf, PathBuf)) -> Result<(), GitPinError> {
        let Some(node) = self.nodes.get(key) else {
            return Ok(());
        };
        let shared = node
            .readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Shared | ConfigReader::Template(_)));
        if !shared || node.shared_processed {
            return Ok(());
        }
        let spelling = node.spelling.clone();
        let entries = node.entries.clone();
        if let Some(node) = self.nodes.get_mut(key) {
            node.shared_processed = true;
        }
        self.process_templates(&spelling, &entries)
    }

    fn discover_includes(
        &mut self,
        spelling: &Path,
        readers: &BTreeSet<ConfigReader>,
        entries: &[(Vec<u8>, ConfigValue, ConfigSource)],
    ) -> Result<(), GitPinError> {
        for (key, value, _) in entries {
            if !is_include_key(key) {
                continue;
            }
            let Some(target) = self.include_target(spelling, readers, value)? else {
                continue;
            };
            for reader in readers {
                self.enqueue(target.clone(), reader.clone())?;
            }
        }
        Ok(())
    }

    fn include_target(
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

    fn template_value(&mut self, spelling: &Path, bytes: &[u8]) -> Result<(), GitPinError> {
        if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
            || bytes.starts_with(b"%(prefix)")
            || bytes.starts_with(b":(optional)")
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
        let canonical = canonical_or(&template);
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

    fn node_owner(&self, node: &Node) -> BudgetOwner {
        if let Some(ConfigReader::Template(template)) = node
            .readers
            .iter()
            .find(|reader| matches!(reader, ConfigReader::Template(_)))
        {
            if node.canonical.starts_with(template) {
                return BudgetOwner::HooksOrTemplate(template.clone());
            }
        }
        if node
            .readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Shared | ConfigReader::Template(_)))
        {
            return BudgetOwner::SharedConfig;
        }
        if let Some(ConfigReader::Held(git_dir)) = node
            .readers
            .iter()
            .find(|reader| matches!(reader, ConfigReader::Held(_)))
        {
            return BudgetOwner::GitDir(git_dir.clone());
        }
        if let Some(ConfigReader::Region(top)) = node
            .readers
            .iter()
            .find(|reader| matches!(reader, ConfigReader::Region(_)))
        {
            if let Some(region) = self.regions.iter().find(|region| &region.top == top) {
                if node.canonical.starts_with(&region.git_dir)
                    || node.canonical.starts_with(&region.common_dir)
                {
                    return BudgetOwner::GitDir(region.git_dir.clone());
                }
            }
            return BudgetOwner::Repository(top.clone());
        }
        BudgetOwner::SharedConfig
    }

    fn finish_nodes(&mut self) -> Result<(), GitPinError> {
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
            let owner = self.node_owner(self.nodes.get(&key).unwrap());
            let (had_listing, base) = {
                let node = self.nodes.get(&key).unwrap();
                (node.had_listing, node.base.clone())
            };
            if had_listing {
                self.plan
                    .listings
                    .push((owner.clone(), canonical.clone(), base));
            }
            let phase = if owner == BudgetOwner::SharedConfig {
                1
            } else {
                0
            };
            let repository = match &owner {
                BudgetOwner::Repository(top) => self
                    .regions
                    .iter()
                    .find(|region| &region.top == top)
                    .map(|region| region.order)
                    .unwrap_or(0),
                _ => 0,
            };
            let is_own_config = self.regions.iter().any(|region| {
                canonical == canonical_or(&region.common_dir.join("config"))
                    || canonical == canonical_or(&region.git_dir.join("config"))
            }) || self
                .held
                .iter()
                .any(|module| canonical == canonical_or(&module.join("config")));
            if is_own_config && extension_enabled(&entries) {
                self.plan.worktree_enabled.push(canonical.clone());
            }
            for route_spelling in routes {
                self.plan.routes.push(ConfigRoute {
                    spelling: route_spelling,
                    owner: owner.clone(),
                    phase,
                    repository,
                    class: super::direction::record::RecordClass::Content,
                });
            }
            for (k, value, _) in &entries {
                if is_hooks_key(k) {
                    self.process_hooks(&spelling, &readers, value, &owner, phase, repository)?;
                } else if is_worktree_key(k) {
                    self.process_worktree(&spelling, &readers, value)?;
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
        owner: &BudgetOwner,
        phase: u8,
        repository: usize,
    ) -> Result<(), GitPinError> {
        let bytes = match value {
            ConfigValue::Bare => {
                self.unsupported(spelling, RouteCause::EmptyHooksPath)?;
                return Ok(());
            }
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {
                self.unsupported(spelling, RouteCause::EmptyHooksPath)?;
                return Ok(());
            }
            ConfigValue::Explicit(bytes) => bytes,
        };
        if bytes.starts_with(b":(optional)")
            || (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
            || bytes.starts_with(b"%(prefix)")
        {
            self.unsupported(spelling, RouteCause::OptionalPath)?;
            return Ok(());
        }
        let later = readers
            .iter()
            .any(|reader| !matches!(reader, ConfigReader::Region(_)));
        if bytes.starts_with(b"~") || bytes.starts_with(b"/") {
            let Some(hooks) = expand_value(self.observed, bytes) else {
                self.unsupported(spelling, RouteCause::UnsupportedForm)?;
                return Ok(());
            };
            let canonical = canonical_or(&hooks);
            let route_owner = if later {
                BudgetOwner::SharedConfig
            } else {
                owner.clone()
            };
            self.plan.external_dirs.push(ExternalDir {
                spelling: hooks,
                route_owner,
                content_owner: BudgetOwner::HooksOrTemplate(canonical),
                phase: if later { 1 } else { phase },
                repository,
                kind: ExternalKind::Hooks,
            });
            return Ok(());
        }
        if later {
            self.unsupported(spelling, RouteCause::RelativeHooksPath)?;
            return Ok(());
        }
        for reader in readers {
            if let ConfigReader::Region(top) = reader {
                let hooks = top.join(bytes_os(bytes));
                let canonical = canonical_or(&hooks);
                self.plan.external_dirs.push(ExternalDir {
                    spelling: hooks,
                    route_owner: BudgetOwner::Repository(top.clone()),
                    content_owner: BudgetOwner::HooksOrTemplate(canonical),
                    phase,
                    repository: self
                        .regions
                        .iter()
                        .find(|region| &region.top == top)
                        .map(|region| region.order)
                        .unwrap_or(0),
                    kind: ExternalKind::Hooks,
                });
            }
        }
        Ok(())
    }

    fn process_worktree(
        &mut self,
        spelling: &Path,
        readers: &BTreeSet<ConfigReader>,
        value: &ConfigValue,
    ) -> Result<(), GitPinError> {
        if readers
            .iter()
            .any(|reader| matches!(reader, ConfigReader::Template(_)))
        {
            self.unsupported(spelling, RouteCause::TemplateWorktree)?;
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
        let own_config = canonical_or(&region.common_dir.join("config"));
        let route = resolve(&SpelledPath::observed(spelling))?;
        let node_canonical = match route.resolution {
            Resolution::Reached { path, .. }
            | Resolution::Missing(path)
            | Resolution::Unreadable(path) => path.into_path(),
        };
        let own_git_config = canonical_or(
            &CanonicalPath::of(&region.git_dir)
                .map(CanonicalPath::into_path)
                .unwrap_or_else(|_| region.git_dir.clone())
                .join("config"),
        );
        if node_canonical != own_config && node_canonical != own_git_config {
            return Ok(());
        }
        let read_by = if node_canonical == own_config {
            region.common_dir.join("config")
        } else {
            region.git_dir.join("config")
        };
        let target = NextStepFile::Worktree.target(&read_by, bytes);
        self.plan.routes.push(ConfigRoute {
            spelling: target,
            owner: BudgetOwner::Repository(region.top.clone()),
            phase: 0,
            repository: region.order,
            class: super::direction::record::RecordClass::Resolution,
        });
        Ok(())
    }

    fn add_command_scope(&mut self) -> Result<(), GitPinError> {
        let Some(first) = self.regions.first() else {
            return Ok(());
        };
        let profile = Routes {
            git: self.git,
            observed: self.observed,
            entry: &first.top,
            trust: self.trust,
        };
        let report = match profile.config_list() {
            Ok(report) => report,
            Err(_) => return Ok(()),
        };
        let rows: Vec<_> = report
            .entries()
            .iter()
            .filter(|entry| {
                matches!(
                    entry.source,
                    ConfigSource::Report(
                        super::answers::ListedScope::Command,
                        ConfigOrigin::CommandLine
                    )
                )
            })
            .cloned()
            .collect();
        for row in rows {
            let variable = self.command_variable(&row.key);
            if is_include_key(&row.key) {
                self.command_include(&variable, &row.value)?;
            } else if is_hooks_key(&row.key) {
                self.command_hooks(&variable, &row.value);
            } else if is_template_key(&row.key) {
                self.command_template(&variable, &row.value)?;
            }
        }
        Ok(())
    }

    fn command_include(&mut self, variable: &str, value: &ConfigValue) -> Result<(), GitPinError> {
        match value {
            ConfigValue::Bare => {
                self.unsupported_command(variable, RouteCause::BareInclude);
            }
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {
                self.unsupported_command(variable, RouteCause::EmptyInclude);
            }
            ConfigValue::Explicit(bytes) => {
                if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
                    || bytes.starts_with(b"%(prefix)")
                {
                    self.unsupported_command(variable, RouteCause::UnsupportedForm);
                } else if bytes.starts_with(b"/") || bytes.starts_with(b"~/") {
                    match expand_value(self.observed, bytes) {
                        Some(path) => self.enqueue(path, ConfigReader::Shared)?,
                        None => self.unsupported_command(variable, RouteCause::UnsupportedForm),
                    }
                } else {
                    self.unsupported_command(variable, RouteCause::RelativeCommandInclude);
                }
            }
        }
        Ok(())
    }

    fn command_hooks(&mut self, variable: &str, value: &ConfigValue) {
        let bytes = match value {
            ConfigValue::Bare => {
                self.unsupported_command(variable, RouteCause::EmptyHooksPath);
                return;
            }
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {
                self.unsupported_command(variable, RouteCause::EmptyHooksPath);
                return;
            }
            ConfigValue::Explicit(bytes) => bytes,
        };
        if bytes.starts_with(b":(optional)")
            || (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
            || bytes.starts_with(b"%(prefix)")
        {
            self.unsupported_command(variable, RouteCause::OptionalPath);
            return;
        }
        if bytes.starts_with(b"/") || bytes.starts_with(b"~/") {
            if let Some(path) = expand_value(self.observed, bytes) {
                let canonical = canonical_or(&path);
                self.plan.external_dirs.push(ExternalDir {
                    spelling: path,
                    route_owner: BudgetOwner::SharedConfig,
                    content_owner: BudgetOwner::HooksOrTemplate(canonical),
                    phase: 1,
                    repository: 0,
                    kind: ExternalKind::Hooks,
                });
            }
        } else {
            self.unsupported_command(variable, RouteCause::RelativeHooksPath);
        }
    }

    fn command_template(&mut self, variable: &str, value: &ConfigValue) -> Result<(), GitPinError> {
        match value {
            ConfigValue::Bare => {}
            ConfigValue::Explicit(bytes) if bytes.is_empty() => {}
            ConfigValue::Explicit(bytes) => {
                if (bytes.starts_with(b"~") && !bytes.starts_with(b"~/"))
                    || bytes.starts_with(b"%(prefix)")
                    || bytes.starts_with(b":(optional)")
                {
                    self.unsupported_command(variable, RouteCause::UnsupportedForm);
                } else if let Some(path) = expand_value(self.observed, bytes) {
                    if path.is_absolute() {
                        let canonical = canonical_or(&path);
                        self.plan.external_dirs.push(ExternalDir {
                            spelling: path.clone(),
                            route_owner: BudgetOwner::SharedConfig,
                            content_owner: BudgetOwner::HooksOrTemplate(canonical.clone()),
                            phase: 1,
                            repository: 0,
                            kind: ExternalKind::Template,
                        });
                        let reader = ConfigReader::Template(canonical);
                        self.enqueue(path.join("config"), reader.clone())?;
                        self.enqueue(path.join("config.worktree"), reader)?;
                    } else {
                        self.unsupported_command(variable, RouteCause::RelativeTemplate);
                    }
                } else {
                    self.unsupported_command(variable, RouteCause::UnsupportedForm);
                }
            }
        }
        Ok(())
    }

    fn command_variable(&self, key: &[u8]) -> String {
        let norm = normalize_key(key);
        for (variable, bytes) in &self.command_keys {
            if normalize_key(bytes) == norm {
                return variable.clone();
            }
        }
        "GIT_CONFIG_PARAMETERS".to_string()
    }
}

pub(super) fn discover(
    git: &GitEnvironment,
    trust: GitPinTrust,
    entry: &Path,
    regions: &[RegionSeed],
    held: &[PathBuf],
) -> Result<ConfigPlan, GitPinError> {
    let observed = ObservedEnv::judge(&git.inherited)?;
    let command_keys = command_scope_keys(&observed);
    let mut discovery = Discovery {
        git,
        observed: &observed,
        trust,
        entry: entry.to_path_buf(),
        regions: regions.to_vec(),
        held: held.to_vec(),
        nodes: BTreeMap::new(),
        queue: VecDeque::new(),
        command_keys,
        plan: ConfigPlan {
            routes: Vec::new(),
            listings: Vec::new(),
            external_dirs: Vec::new(),
            unsupported: Vec::new(),
            worktree_enabled: Vec::new(),
        },
    };
    for location in global_locations(&observed) {
        discovery.enqueue(location, ConfigReader::Shared)?;
    }
    if let Some(system) = system_location(&observed) {
        discovery.enqueue(system, ConfigReader::Shared)?;
    }
    for region in regions {
        discovery.enqueue(
            region.common_dir.join("config"),
            ConfigReader::Region(region.top.clone()),
        )?;
        let common_worktree = region.common_dir.join("config.worktree");
        if common_worktree.try_exists().unwrap_or(false) {
            discovery.enqueue(common_worktree, ConfigReader::Region(region.top.clone()))?;
        }
    }
    for module in held {
        let canonical = canonical_or(module);
        discovery.enqueue(module.join("config"), ConfigReader::Held(canonical.clone()))?;
        let worktree = module.join("config.worktree");
        if worktree.try_exists().unwrap_or(false) {
            discovery.enqueue(worktree, ConfigReader::Held(canonical))?;
        }
    }
    discovery.add_command_scope()?;
    discovery.process_queue()?;
    discovery.finish_nodes()?;
    Ok(discovery.plan)
}

fn extension_enabled(entries: &[(Vec<u8>, ConfigValue, ConfigSource)]) -> bool {
    entries
        .iter()
        .rev()
        .find(|(key, _, _)| key.eq_ignore_ascii_case(b"extensions.worktreeconfig"))
        .is_some_and(|(_, value, _)| value.is_git_bool_enabled())
}

fn command_scope_keys(observed: &ObservedEnv<'_>) -> Vec<(String, Vec<u8>)> {
    let count = observed
        .value("GIT_CONFIG_COUNT")
        .and_then(|value| value.to_str())
        .and_then(|text| text.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut keys = Vec::new();
    for index in 0..count {
        let key_name = format!("GIT_CONFIG_KEY_{index}");
        if let Some(value) = observed.value(&key_name) {
            keys.push((key_name, value.as_bytes().to_vec()));
        }
    }
    keys
}
