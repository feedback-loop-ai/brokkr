//! The direction walker: records, routes, scopes, configuration and budgets
//! for one arm (design DD3-DD14).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::super::route::{
    self, canonical_entry, destination, read_small_line, resolve, CanonicalPath, NextStepFile,
    Resolution, SpelledPath, Step,
};
use super::super::GitPinError;
use super::budget::{BudgetOwner, Budgets};
use super::data::{self, Classified, FileKind, Scope};
use super::reach::Reaches;
use super::record::{file_kind, ArmedEntry, Barred, Record, RecordClass};

pub(in crate::hands) type MetadataReader<'a> = &'a dyn Fn(&Path) -> std::io::Result<Metadata>;

pub(in crate::hands) const DIRECTION_FILE_BYTE_LIMIT: u64 =
    super::budget::DIRECTION_FILE_BYTE_LIMIT;
#[cfg(test)]
pub(in crate::hands) const DIRECTION_TOTAL_BYTE_LIMIT: u64 =
    super::budget::DIRECTION_TOTAL_BYTE_LIMIT;

/// What a recorded route is for. Each records every symlink on the way by
/// its link bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteUse {
    /// A route Git takes to its direction: each directory by its identity.
    Direction,
    /// A direction route to a configuration location, the one kind that may
    /// be unreadable.
    Config,
    /// What a symlink in walked content names: each directory on the way by
    /// its presence, since only a symlink in its place moves the target.
    Link,
}

impl RouteUse {
    fn step_class(self) -> RecordClass {
        match self {
            Self::Direction | Self::Config => RecordClass::Component,
            Self::Link => RecordClass::Content,
        }
    }

    fn step_record(self, step: &Step) -> Record {
        match (self, step) {
            (Self::Link, Step::Dir { .. }) => Record::Present,
            (Self::Direction | Self::Config | Self::Link, step) => Record::of_step(step),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Place {
    pub(super) phase: u8,
    pub(super) repository: usize,
    pub(super) class: RecordClass,
}

impl Place {
    pub(super) fn new(phase: u8, repository: usize, class: RecordClass) -> Self {
        Self {
            phase,
            repository,
            class,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ContentRoot {
    pub(super) root: PathBuf,
    pub(super) spelled: PathBuf,
    pub(super) scope: Scope,
    pub(super) owner: BudgetOwner,
    pub(super) phase: u8,
    pub(super) repository: usize,
    pub(super) is_root_git: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::hands::git) struct RegionArm {
    pub(in crate::hands::git) top: PathBuf,
    pub(in crate::hands::git) git_dir: PathBuf,
    pub(in crate::hands::git) common_dir: PathBuf,
    pub(in crate::hands::git) order: usize,
    pub(in crate::hands::git) worktree: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PruneCandidate {
    pub(super) admin: PathBuf,
    pub(super) parent: Option<PathBuf>,
    pub(super) eligible: bool,
}

pub(super) struct Observer<'a> {
    pub(super) entries: BTreeMap<PathBuf, ArmedEntry>,
    pub(super) read_meta: Option<MetadataReader<'a>>,
    pub(super) budgets: Budgets,
    pub(super) content_roots: Vec<ContentRoot>,
    pub(super) seen: BTreeSet<(PathBuf, Scope)>,
    pub(super) module_roots: Vec<PathBuf>,
    pub(super) alternates_seen: BTreeSet<PathBuf>,
    pub(super) alternate_destinations: Vec<CanonicalPath>,
    pub(super) template_roots: Vec<PathBuf>,
    pub(super) invalid_nested: Vec<PathBuf>,
    pub(super) bare_candidates: Vec<PathBuf>,
    pub(super) alias_candidates: Vec<PathBuf>,
    pub(super) nested_worktree: Vec<PathBuf>,
    pub(super) symlink_refusals: Vec<PathBuf>,
    pub(super) dry_run: bool,
    pub(super) template_root: Option<PathBuf>,
    pub(super) reaches: Reaches,
    /// What the close's scan could not read, by the path it stopped at.
    pub(super) unscanned: BTreeMap<PathBuf, GitPinError>,
}

/// Why this process cannot search `dir`, or none where it can. Git runs as
/// the same user, so it reaches nothing beneath a directory closed to this.
pub(super) fn search_failure(dir: &Path) -> Option<std::io::ErrorKind> {
    let looked = std::fs::symlink_metadata(dir.join("."));
    looked.err().map(|error| error.kind())
}

pub(super) fn sorted_children(dir: &Path) -> Result<Vec<PathBuf>, GitPinError> {
    let mut children = std::fs::read_dir(dir)
        .and_then(|read| {
            read.map(|child| child.map(|entry| entry.path()))
                .collect::<std::io::Result<Vec<_>>>()
        })
        .map_err(|error| route::entry_io(dir, error))?;
    children.sort();
    Ok(children)
}

impl<'a> Observer<'a> {
    pub(super) fn new(read_meta: Option<MetadataReader<'a>>) -> Self {
        Self {
            entries: BTreeMap::new(),
            read_meta,
            budgets: Budgets::new(),
            content_roots: Vec::new(),
            seen: BTreeSet::new(),
            module_roots: Vec::new(),
            alternates_seen: BTreeSet::new(),
            alternate_destinations: Vec::new(),
            template_roots: Vec::new(),
            invalid_nested: Vec::new(),
            bare_candidates: Vec::new(),
            alias_candidates: Vec::new(),
            nested_worktree: Vec::new(),
            symlink_refusals: Vec::new(),
            dry_run: false,
            template_root: None,
            reaches: Reaches::default(),
            unscanned: BTreeMap::new(),
        }
    }

    pub(super) fn dry() -> Self {
        let mut observer = Self::new(None);
        observer.dry_run = true;
        observer
    }

    fn meta(&self, path: &Path) -> std::io::Result<Metadata> {
        match self.read_meta {
            Some(read) => read(path),
            None => std::fs::symlink_metadata(path),
        }
    }

    pub(super) fn record(
        &mut self,
        path: PathBuf,
        record: Record,
        bytes: Option<u64>,
        owner: BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        if !self.dry_run {
            self.budgets.charge(owner.clone(), &path, bytes)?;
        }
        self.reaches.met(&path);
        let order = super::record::OrderKey {
            phase: place.phase,
            repository: place.repository,
            class: place.class,
            path: path.clone(),
        };
        match self.entries.get_mut(&path) {
            Some(entry) => {
                entry.record = entry.record.clone().merge(record);
                entry.add_owner(owner);
                if order < entry.order {
                    entry.order = order;
                }
            }
            None => {
                self.entries.insert(
                    path.clone(),
                    ArmedEntry::new(
                        record,
                        bytes.unwrap_or(0) as usize,
                        owner,
                        place.phase,
                        place.repository,
                        place.class,
                        path,
                    ),
                );
            }
        }
        Ok(())
    }

    pub(super) fn record_spelling_route(
        &mut self,
        spelling: &Path,
        owner: BudgetOwner,
        place: Place,
    ) -> Result<Resolution, GitPinError> {
        self.record_route(spelling, &owner, place, RouteUse::Direction)
    }

    pub(super) fn record_config_route(
        &mut self,
        spelling: &Path,
        owner: BudgetOwner,
        place: Place,
    ) -> Result<Resolution, GitPinError> {
        self.record_route(spelling, &owner, place, RouteUse::Config)
    }

    /// Record every step of the route Git takes to `spelling`, each symlink
    /// among them by its link bytes, then what the route reaches.
    fn record_route(
        &mut self,
        spelling: &Path,
        owner: &BudgetOwner,
        place: Place,
        route_use: RouteUse,
    ) -> Result<Resolution, GitPinError> {
        let route = resolve(&SpelledPath::observed(spelling))?;
        let interrupted = self.reaches.walk(None);
        let recorded = self.record_resolved(&route, owner, place, route_use);
        self.reaches.walk(interrupted);
        recorded?;
        Ok(route.resolution)
    }

    fn record_resolved(
        &mut self,
        route: &route::Route,
        owner: &BudgetOwner,
        place: Place,
        route_use: RouteUse,
    ) -> Result<(), GitPinError> {
        let mut keys = Vec::with_capacity(route.steps.len() + 1);
        let step_place = Place::new(place.phase, place.repository, route_use.step_class());
        for step in &route.steps {
            let path = step.path().as_path().to_path_buf();
            keys.push(path.clone());
            let record = route_use.step_record(step);
            self.record(path, record, None, owner.clone(), step_place)?;
        }
        self.record_resolution(&route.resolution, owner, place, route_use)?;
        keys.push(route.resolution.path().as_path().to_path_buf());
        self.reaches.route(keys);
        Ok(())
    }

    /// Record the route Git opens to a git directory's `commondir`, a
    /// symlinked one's every component included, and the route its line
    /// names. A git directory without one is its own common directory.
    pub(super) fn record_commondir(
        &mut self,
        git_dir: &Path,
        owner: BudgetOwner,
        order: usize,
    ) -> Result<(), GitPinError> {
        let commondir = git_dir.join("commondir");
        let line = destination(&commondir)
            .ok()
            .flatten()
            .filter(|(_, kind)| kind.is_file())
            .and_then(|(path, _)| read_small_line(&path).ok().flatten());
        let Some(line) = line else {
            return Ok(());
        };
        let place = Place::new(0, order, RecordClass::Component);
        let own = BudgetOwner::GitDir(git_dir.to_path_buf());
        self.record_spelling_route(&commondir, own, place)?;
        let target = NextStepFile::Commondir.target(&commondir, &line);
        self.record_spelling_route(&target, owner, place)?;
        Ok(())
    }

    fn record_resolution(
        &mut self,
        resolution: &Resolution,
        owner: &BudgetOwner,
        place: Place,
        route_use: RouteUse,
    ) -> Result<(), GitPinError> {
        match resolution {
            Resolution::Reached { path, .. } => {
                self.record_reached(path.as_path(), owner, place, route_use)
            }
            Resolution::Missing(path) => self.record(
                path.as_path().to_path_buf(),
                Record::Absent,
                None,
                owner.clone(),
                place,
            ),
            Resolution::Unreadable(path) => self.record(
                path.as_path().to_path_buf(),
                Record::Unreadable(Barred::Directory),
                None,
                owner.clone(),
                place,
            ),
        }
    }

    fn record_reached(
        &mut self,
        canonical: &Path,
        owner: &BudgetOwner,
        place: Place,
        route_use: RouteUse,
    ) -> Result<(), GitPinError> {
        let meta = std::fs::symlink_metadata(canonical)
            .map_err(|error| route::entry_io(canonical, error))?;
        let (record, bytes) = match Record::observed(canonical, &meta, self.dry_run) {
            Err(GitPinError::Io {
                kind: std::io::ErrorKind::PermissionDenied,
                ..
            }) if route_use == RouteUse::Config => (Record::Unreadable(Barred::File), None),
            observed => observed?,
        };
        self.record(canonical.to_path_buf(), record, bytes, owner.clone(), place)
    }

    /// Record an entry the content walk met: a directory by its presence,
    /// anything else as it stands.
    fn record_content(
        &mut self,
        path: &Path,
        meta: &Metadata,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let canonical = canonical_entry(path);
        let (record, bytes) = if meta.is_dir() {
            (Record::Present, None)
        } else {
            Record::observed(&canonical, meta, self.dry_run)?
        };
        let content = Place::new(place.phase, place.repository, RecordClass::Content);
        self.record(canonical, record, bytes, owner.clone(), content)
    }

    pub(super) fn start_content_root(
        &mut self,
        root: &Path,
        spelled: &Path,
        scope: Scope,
        owner: BudgetOwner,
        place: Place,
        is_root_git: bool,
    ) -> Result<(), GitPinError> {
        let canonical = canonical_entry(root);
        self.reaches.met(&canonical);
        if !self.seen.insert((canonical.clone(), scope)) {
            return Ok(());
        }
        self.content_roots.push(ContentRoot {
            root: canonical.clone(),
            spelled: spelled.to_path_buf(),
            scope,
            owner: owner.clone(),
            phase: place.phase,
            repository: place.repository,
            is_root_git,
        });
        self.meta(&canonical)
            .map_err(|error| route::entry_io(&canonical, error))?;
        let root_owner = owner.clone();
        self.record(canonical.clone(), Record::Present, None, root_owner, place)?;
        if scope == Scope::Template {
            self.template_root = Some(canonical.clone());
            self.template_roots.push(canonical.clone());
        }
        let interrupted = self.reaches.walk(Some(canonical.clone()));
        let result = self.walk_children(&canonical, spelled, scope, &owner, place);
        self.reaches.walk(interrupted);
        if scope == Scope::Template {
            self.template_root = None;
        }
        result
    }

    fn walk_children(
        &mut self,
        dir: &Path,
        spelled: &Path,
        scope: Scope,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let children = match sorted_children(dir) {
            Ok(children) => children,
            Err(error) => return self.unscanned(dir, error),
        };
        for path in children {
            if let Err(error) = self.visit_child(&path, spelled, scope, owner, place) {
                self.unscanned(&path, error)?;
            }
        }
        Ok(())
    }

    /// An arm refuses at the first entry it cannot read. The close's scan
    /// keeps the failure and goes on, so that every addition it can see is
    /// charged in canonical order first (clarify Q148).
    fn unscanned(&mut self, path: &Path, error: GitPinError) -> Result<(), GitPinError> {
        if !self.dry_run {
            return Err(error);
        }
        self.unscanned.insert(path.to_path_buf(), error);
        Ok(())
    }

    fn visit_child(
        &mut self,
        path: &Path,
        spelled: &Path,
        scope: Scope,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let Some(name) = path.file_name() else {
            return Ok(());
        };
        let meta = match self.meta(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(route::entry_io(path, error)),
        };
        let kind = file_kind(&meta);
        let spelled_child = spelled.join(name);
        if scope == Scope::Template {
            return self.record_template_entry(path, &meta, owner, place);
        }
        match data::classify(scope, name, kind) {
            Classified::Data(_) => Ok(()),
            // A new link is itself the addition; the close follows none.
            Classified::DataLink(_) | Classified::Record if self.dry_run && meta.is_symlink() => {
                self.record_content(path, &meta, owner, place)
            }
            Classified::DataLink(_) => {
                self.visit_data_link(path, &meta, &spelled_child, owner, place)
            }
            Classified::Descend(Scope::Store) => {
                self.record_present(path, owner, place)?;
                let repo_owner = BudgetOwner::Repository(spelled.to_path_buf());
                self.observe_alternates(&spelled_child, owner.clone(), place, &repo_owner)
            }
            Classified::Descend(child_scope) => {
                self.visit_descend(path, &spelled_child, child_scope, scope, owner, place)
            }
            Classified::Record => {
                self.visit_record(path, &meta, &spelled_child, scope, owner, place)
            }
        }
    }

    fn visit_data_link(
        &mut self,
        path: &Path,
        meta: &Metadata,
        spelled_child: &Path,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let Some(name) = path.file_name() else {
            return Ok(());
        };
        let content = Place::new(place.phase, place.repository, RecordClass::Content);
        self.record_content(path, meta, owner, place)?;
        if std::fs::metadata(path).is_ok_and(|target| target.is_dir()) {
            self.record_route(path, owner, content, RouteUse::Link)?;
        }
        if matches!(
            data::classify(Scope::Admin, name, FileKind::Symlink),
            Classified::DataLink(data::DataName::Objects)
        ) {
            let repo_owner = BudgetOwner::Repository(spelled_child.to_path_buf());
            self.observe_alternates(spelled_child, owner.clone(), place, &repo_owner)?;
        }
        Ok(())
    }

    fn visit_descend(
        &mut self,
        path: &Path,
        spelled_child: &Path,
        child_scope: Scope,
        scope: Scope,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        if scope == Scope::Modules {
            return self.visit_module(path, spelled_child, owner, place);
        }
        if scope == Scope::Worktrees {
            let canonical = canonical_entry(path);
            return self.start_content_root(
                &canonical,
                spelled_child,
                Scope::Admin,
                BudgetOwner::GitDir(canonical.clone()),
                Place::new(place.phase, place.repository, RecordClass::Content),
                true,
            );
        }
        self.record_present(path, owner, place)?;
        self.walk_children(path, spelled_child, child_scope, owner, place)
    }

    fn record_present(
        &mut self,
        path: &Path,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let content = Place::new(place.phase, place.repository, RecordClass::Content);
        self.record(
            canonical_entry(path),
            Record::Present,
            None,
            owner.clone(),
            content,
        )
    }

    fn visit_module(
        &mut self,
        path: &Path,
        spelled_child: &Path,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        if self.is_module_root(path)? {
            let canonical = canonical_entry(path);
            self.module_roots.push(canonical.clone());
            return self.start_content_root(
                &canonical,
                &canonical,
                Scope::Admin,
                BudgetOwner::GitDir(canonical.clone()),
                place,
                true,
            );
        }
        self.record_present(path, owner, place)?;
        self.walk_children(path, spelled_child, Scope::Modules, owner, place)
    }

    fn visit_record(
        &mut self,
        path: &Path,
        meta: &Metadata,
        spelled_child: &Path,
        scope: Scope,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        if meta.is_symlink() {
            return self.visit_record_symlink(path, meta, scope, owner, place);
        }
        self.record_content(path, meta, owner, place)?;
        if !meta.is_dir() {
            return Ok(());
        }
        // The one directory recorded whole is one Git LFS does not use.
        self.walk_children(path, spelled_child, Scope::Whole, owner, place)
    }

    fn visit_record_symlink(
        &mut self,
        path: &Path,
        meta: &Metadata,
        scope: Scope,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let content = Place::new(place.phase, place.repository, RecordClass::Content);
        self.record_content(path, meta, owner, place)?;
        let target = match self.record_route(path, owner, content, RouteUse::Link)? {
            Resolution::Reached { path, kind } if kind.is_dir() => path.into_path(),
            Resolution::Reached { .. } | Resolution::Missing(_) => return Ok(()),
            Resolution::Unreadable(at) => {
                return Err(route::entry_io(
                    at.as_path(),
                    std::io::Error::from_raw_os_error(libc::EACCES),
                ))
            }
        };
        let name = path.file_name().unwrap_or(OsStr::new(""));
        // A git directory's `hooks` link is the first component of the
        // default hooks directory's route; that route walks its target
        // under the hooks directory's own owner (design DD6, Q104).
        if scope == Scope::Admin && name.as_bytes() == b"hooks" {
            return Ok(());
        }
        let link_scope = match (scope, name.as_bytes()) {
            (Scope::Admin, b"modules") => Scope::Modules,
            (Scope::Admin, b"worktrees") => Scope::Worktrees,
            (Scope::Admin, b"info") => Scope::Info,
            (Scope::Admin, b"lfs") => Scope::Lfs,
            (Scope::Admin, _) => Scope::Whole,
            (other, _) => other,
        };
        let interrupted = self.reaches.walk(None);
        let walked =
            self.start_content_root(&target, &target, link_scope, owner.clone(), content, false);
        self.reaches.walk(interrupted);
        walked
    }

    /// A template entry: its tree walked whole, a symlink by its link alone.
    fn record_template_entry(
        &mut self,
        path: &Path,
        meta: &Metadata,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        self.record_content(path, meta, owner, place)?;
        if !meta.is_dir() {
            return Ok(());
        }
        self.walk_children(path, path, Scope::Template, owner, place)
    }

    fn is_module_root(&self, path: &Path) -> Result<bool, GitPinError> {
        let head = path.join("HEAD");
        match self.meta(&head) {
            Ok(meta) => {
                let ty = meta.file_type();
                Ok(ty.is_file() || ty.is_symlink())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(route::entry_io(&head, error)),
        }
    }

    pub(super) fn observe_alternates(
        &mut self,
        objects_spelled: &Path,
        file_owner: BudgetOwner,
        place: Place,
        destination_owner: &BudgetOwner,
    ) -> Result<(), GitPinError> {
        let canonical_dir = std::fs::canonicalize(objects_spelled).ok();
        if let Some(dir) = &canonical_dir {
            if !self.alternates_seen.insert(dir.clone()) {
                return Ok(());
            }
        }
        let alternates = objects_spelled.join("info/alternates");
        let content = Place::new(place.phase, place.repository, RecordClass::Content);
        let resolution = self.record_spelling_route(&alternates, file_owner.clone(), content)?;
        let Resolution::Reached { path, kind } = resolution else {
            return Ok(());
        };
        if self.dry_run || !kind.is_file() {
            return Ok(());
        }
        let bytes = route::read_regular_bounded(path.as_path())?.unwrap_or_default();
        let ctx = AlternateCtx {
            alternates: &alternates,
            path: path.as_path(),
            file_owner: &file_owner,
            place,
            destination_owner,
        };
        for line in bytes.split(|&byte| byte == b'\n') {
            self.observe_alternate_line(&ctx, line)?;
        }
        Ok(())
    }

    fn observe_alternate_line(
        &mut self,
        ctx: &AlternateCtx<'_>,
        line: &[u8],
    ) -> Result<(), GitPinError> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() || line.starts_with(b"#") {
            return Ok(());
        }
        let raw = super::super::answers_unquote(line).map_err(|shape| {
            route::entry_io(
                ctx.path,
                std::io::Error::new(std::io::ErrorKind::InvalidData, shape.to_string()),
            )
        })?;
        if raw.is_empty() {
            return Ok(());
        }
        let spelling = NextStepFile::Alternates.target(ctx.alternates, &raw);
        let res_place = Place::new(
            ctx.place.phase,
            ctx.place.repository,
            RecordClass::Resolution,
        );
        let resolution =
            self.record_spelling_route(&spelling, ctx.destination_owner.clone(), res_place)?;
        self.alternate_destinations.push(resolution.path().clone());
        if let Ok(meta) = std::fs::metadata(&spelling) {
            if meta.file_type().is_dir() {
                let canonical = route::canonical_target(&spelling);
                let owner = ctx.file_owner.clone();
                self.observe_alternates(&canonical, owner, ctx.place, ctx.destination_owner)?;
            }
        }
        Ok(())
    }
}

struct AlternateCtx<'a> {
    alternates: &'a Path,
    path: &'a Path,
    file_owner: &'a BudgetOwner,
    place: Place,
    destination_owner: &'a BudgetOwner,
}

#[cfg(test)]
#[path = "observe_tests.rs"]
mod observe_tests;
