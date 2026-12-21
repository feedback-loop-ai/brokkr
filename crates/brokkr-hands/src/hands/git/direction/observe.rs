//! The direction walker: records, routes, scopes, configuration and budgets
//! for one arm (design DD3-DD14).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::route::{
    self, resolve, CanonicalPath, NextStepFile, Resolution, SpelledPath, Step,
};
use super::super::GitPinError;
use super::budget::{BudgetOwner, Budgets};
use super::data::{self, Classified, FileKind, Scope};
use super::record::{file_kind, ArmedEntry, Record, RecordClass};

pub(in crate::hands) type MetadataReader<'a> = &'a dyn Fn(&Path) -> std::io::Result<Metadata>;

pub(in crate::hands) const DIRECTION_FILE_BYTE_LIMIT: u64 =
    super::budget::DIRECTION_FILE_BYTE_LIMIT;
#[cfg(test)]
pub(in crate::hands) const DIRECTION_TOTAL_BYTE_LIMIT: u64 =
    super::budget::DIRECTION_TOTAL_BYTE_LIMIT;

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
    pub(super) extra_nested_dirs: Vec<(PathBuf, PathBuf, usize)>,
    pub(super) symlink_refusals: Vec<PathBuf>,
    pub(super) dry_run: bool,
    pub(super) template_root: Option<PathBuf>,
}

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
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
            extra_nested_dirs: Vec::new(),
            symlink_refusals: Vec::new(),
            dry_run: false,
            template_root: None,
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
        let route = resolve(&SpelledPath::observed(spelling))?;
        for step in &route.steps {
            self.record_step(step, &owner, place)?;
        }
        self.record_resolution(&route.resolution, &owner, place, false)?;
        Ok(route.resolution)
    }

    pub(super) fn record_config_route(
        &mut self,
        spelling: &Path,
        owner: BudgetOwner,
        place: Place,
    ) -> Result<Resolution, GitPinError> {
        let route = resolve(&SpelledPath::observed(spelling))?;
        for step in &route.steps {
            self.record_step(step, &owner, place)?;
        }
        self.record_resolution(&route.resolution, &owner, place, true)?;
        Ok(route.resolution)
    }

    fn record_step(
        &mut self,
        step: &Step,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        match step {
            Step::Dir {
                path,
                device,
                inode,
            } => self.record(
                path.as_path().to_path_buf(),
                Record::Identified {
                    device: *device,
                    inode: *inode,
                },
                None,
                owner.clone(),
                Place::new(place.phase, place.repository, RecordClass::Component),
            ),
            Step::Link { path, target } => self.record(
                path.as_path().to_path_buf(),
                Record::Symlink {
                    link: target.as_os_str().as_encoded_bytes().to_vec(),
                },
                None,
                owner.clone(),
                Place::new(place.phase, place.repository, RecordClass::Component),
            ),
        }
    }

    fn record_resolution(
        &mut self,
        resolution: &Resolution,
        owner: &BudgetOwner,
        place: Place,
        config_location: bool,
    ) -> Result<(), GitPinError> {
        match resolution {
            Resolution::Reached { path, kind } => {
                self.record_reached(path.as_path(), *kind, owner, place, config_location)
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
                Record::Unreadable,
                None,
                owner.clone(),
                place,
            ),
        }
    }

    fn record_reached(
        &mut self,
        canonical: &Path,
        kind: std::fs::FileType,
        owner: &BudgetOwner,
        place: Place,
        config_location: bool,
    ) -> Result<(), GitPinError> {
        if kind.is_dir() {
            let meta = std::fs::symlink_metadata(canonical)
                .map_err(|error| route::entry_io(canonical, error))?;
            self.record(
                canonical.to_path_buf(),
                Record::Identified {
                    device: meta.dev(),
                    inode: meta.ino(),
                },
                None,
                owner.clone(),
                place,
            )
        } else if kind.is_file() {
            if self.dry_run {
                let meta = std::fs::symlink_metadata(canonical)
                    .map_err(|error| route::entry_io(canonical, error))?;
                return self.record(
                    canonical.to_path_buf(),
                    Record::Regular {
                        digest: [0; 32],
                        executable: meta.mode() & 0o111 != 0,
                    },
                    Some(meta.len()),
                    owner.clone(),
                    place,
                );
            }
            match super::record::hash_regular(canonical) {
                Ok((digest, executable, bytes)) => self.record(
                    canonical.to_path_buf(),
                    Record::Regular { digest, executable },
                    Some(bytes),
                    owner.clone(),
                    place,
                ),
                Err(GitPinError::Io {
                    kind: std::io::ErrorKind::PermissionDenied,
                    ..
                }) if config_location => self.record(
                    canonical.to_path_buf(),
                    Record::Unreadable,
                    None,
                    owner.clone(),
                    place,
                ),
                Err(error) => Err(error),
            }
        } else {
            let meta = std::fs::symlink_metadata(canonical)
                .map_err(|error| route::entry_io(canonical, error))?;
            self.record(
                canonical.to_path_buf(),
                Record::Special {
                    format: meta.mode() & libc::S_IFMT,
                    rdev: meta.rdev(),
                },
                None,
                owner.clone(),
                place,
            )
        }
    }

    fn record_from_meta(
        &mut self,
        path: &Path,
        meta: &Metadata,
        identity: bool,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let canonical = canonical_or(path);
        let record = match file_kind(meta) {
            FileKind::Symlink => {
                let link =
                    std::fs::read_link(path).map_err(|error| route::entry_io(path, error))?;
                Record::Symlink {
                    link: link.as_os_str().as_encoded_bytes().to_vec(),
                }
            }
            FileKind::Dir if identity => Record::Identified {
                device: meta.dev(),
                inode: meta.ino(),
            },
            FileKind::Dir => Record::Present,
            FileKind::File => {
                let (record, bytes) = if self.dry_run {
                    (
                        Record::Regular {
                            digest: [0; 32],
                            executable: meta.mode() & 0o111 != 0,
                        },
                        meta.len(),
                    )
                } else {
                    let (digest, executable, bytes) = super::record::hash_regular(&canonical)?;
                    (Record::Regular { digest, executable }, bytes)
                };
                return self.record(canonical, record, Some(bytes), owner.clone(), place);
            }
            FileKind::Special(_) => Record::Special {
                format: meta.mode() & libc::S_IFMT,
                rdev: meta.rdev(),
            },
        };
        self.record(canonical, record, None, owner.clone(), place)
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
        let canonical = canonical_or(root);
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
        let meta = self
            .meta(&canonical)
            .map_err(|error| route::entry_io(&canonical, error))?;
        let class = place.class;
        let record = Record::Present;
        let _ = (meta.dev(), meta.ino(), is_root_git);
        self.record(
            canonical.clone(),
            record,
            None,
            owner.clone(),
            Place::new(place.phase, place.repository, class),
        )?;
        if scope == Scope::Template {
            self.template_root = Some(canonical.clone());
            self.template_roots.push(canonical.clone());
        }
        let result = self.walk_children(&canonical, spelled, scope, &owner, place);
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
        let read = std::fs::read_dir(dir).map_err(|error| route::entry_io(dir, error))?;
        let mut children: Vec<PathBuf> = Vec::new();
        for child in read {
            let entry = child.map_err(|error| route::entry_io(dir, error))?;
            children.push(entry.path());
        }
        children.sort();
        for path in children {
            self.visit_child(&path, spelled, scope, owner, place)?;
        }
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
            return self.record_template_entry(path, name, &meta, owner, place);
        }
        match data::classify(scope, name, kind) {
            Classified::Data(_) => Ok(()),
            Classified::DataLink(_) => self.visit_data_link(path, &spelled_child, owner, place),
            Classified::Descend(Scope::Store) => {
                self.record(
                    canonical_or(path),
                    Record::Present,
                    None,
                    owner.clone(),
                    Place::new(place.phase, place.repository, RecordClass::Content),
                )?;
                self.observe_alternates(
                    &spelled_child,
                    owner.clone(),
                    place,
                    &BudgetOwner::Repository(spelled.to_path_buf()),
                )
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
        spelled_child: &Path,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let Some(name) = path.file_name() else {
            return Ok(());
        };
        let link_canonical = canonical_or(path);
        let link = std::fs::read_link(path)
            .map_err(|error| route::entry_io(path, error))?
            .as_os_str()
            .as_encoded_bytes()
            .to_vec();
        self.record(
            link_canonical,
            Record::Symlink { link },
            None,
            owner.clone(),
            Place::new(place.phase, place.repository, RecordClass::Content),
        )?;
        if let Ok(target_meta) = std::fs::metadata(path) {
            if target_meta.file_type().is_dir() {
                let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                self.record(
                    target,
                    Record::Identified {
                        device: target_meta.dev(),
                        inode: target_meta.ino(),
                    },
                    None,
                    owner.clone(),
                    Place::new(place.phase, place.repository, RecordClass::Content),
                )?;
            }
        }
        if matches!(
            data::classify(Scope::Admin, name, FileKind::Symlink),
            Classified::DataLink(data::DataName::Objects)
        ) {
            self.observe_alternates(
                spelled_child,
                owner.clone(),
                place,
                &BudgetOwner::Repository(spelled_child.to_path_buf()),
            )?;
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
            let canonical = canonical_or(path);
            return self.start_content_root(
                &canonical,
                spelled_child,
                Scope::Admin,
                BudgetOwner::GitDir(canonical.clone()),
                Place::new(place.phase, place.repository, RecordClass::Content),
                true,
            );
        }
        self.record(
            canonical_or(path),
            Record::Present,
            None,
            owner.clone(),
            Place::new(place.phase, place.repository, RecordClass::Content),
        )?;
        self.walk_children(path, spelled_child, child_scope, owner, place)
    }

    fn visit_module(
        &mut self,
        path: &Path,
        spelled_child: &Path,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        if self.is_module_root(path)? {
            let canonical = canonical_or(path);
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
        self.record(
            canonical_or(path),
            Record::Present,
            None,
            owner.clone(),
            Place::new(place.phase, place.repository, RecordClass::Content),
        )?;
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
        let kind = file_kind(meta);
        let name = path.file_name().unwrap_or(OsStr::new(""));
        match kind {
            FileKind::Symlink => {
                self.visit_record_symlink(path, spelled_child, scope, owner, place)
            }
            FileKind::Dir => {
                self.record_from_meta(
                    path,
                    meta,
                    false,
                    owner,
                    Place::new(place.phase, place.repository, RecordClass::Content),
                )?;
                let next_scope = match (scope, name.as_bytes()) {
                    (Scope::Admin, b"info") => Scope::Info,
                    (Scope::Admin, b"lfs") => Scope::Lfs,
                    _ => Scope::Whole,
                };
                self.walk_children(path, spelled_child, next_scope, owner, place)
            }
            FileKind::File | FileKind::Special(_) => self.record_from_meta(
                path,
                meta,
                false,
                owner,
                Place::new(place.phase, place.repository, RecordClass::Content),
            ),
        }
    }

    fn visit_record_symlink(
        &mut self,
        path: &Path,
        spelled_child: &Path,
        scope: Scope,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let canonical = canonical_or(path);
        let link = std::fs::read_link(path)
            .map_err(|error| route::entry_io(path, error))?
            .as_os_str()
            .as_encoded_bytes()
            .to_vec();
        let target_place = Place::new(place.phase, place.repository, RecordClass::Content);
        self.record(
            canonical,
            Record::Symlink { link: link.clone() },
            None,
            owner.clone(),
            target_place,
        )?;
        let target = super::symlink::observe_target(path, &link, self.dry_run)?;
        self.record(
            target.path.clone(),
            target.record,
            target.bytes,
            owner.clone(),
            target_place,
        )?;
        if !target.is_directory {
            return Ok(());
        }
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
        let _ = spelled_child;
        self.start_content_root(
            &target.path,
            &target.path,
            link_scope,
            owner.clone(),
            target_place,
            false,
        )
    }

    fn record_template_entry(
        &mut self,
        path: &Path,
        _name: &OsStr,
        meta: &Metadata,
        owner: &BudgetOwner,
        place: Place,
    ) -> Result<(), GitPinError> {
        let canonical = canonical_or(path);
        let kind = file_kind(meta);
        match kind {
            FileKind::Symlink => {
                let link = std::fs::read_link(path)
                    .map_err(|error| route::entry_io(path, error))?
                    .as_os_str()
                    .as_encoded_bytes()
                    .to_vec();
                self.record(
                    canonical,
                    Record::Symlink { link },
                    None,
                    owner.clone(),
                    Place::new(place.phase, place.repository, RecordClass::Content),
                )
            }
            FileKind::Dir => {
                self.record_from_meta(
                    path,
                    meta,
                    false,
                    owner,
                    Place::new(place.phase, place.repository, RecordClass::Content),
                )?;
                self.walk_children(path, path, Scope::Template, owner, place)
            }
            _ => self.record_from_meta(
                path,
                meta,
                false,
                owner,
                Place::new(place.phase, place.repository, RecordClass::Content),
            ),
        }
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
        let resolution = self.record_spelling_route(
            &alternates,
            file_owner.clone(),
            Place::new(place.phase, place.repository, RecordClass::Content),
        )?;
        let Resolution::Reached { path, kind } = resolution else {
            return Ok(());
        };
        if !kind.is_file() {
            return Ok(());
        }
        let Some(bytes) = route::read_regular_bounded(path.as_path())? else {
            return Ok(());
        };
        for line in bytes.split(|&byte| byte == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let raw = super::super::answers_unquote(line).map_err(|shape| {
                route::entry_io(
                    path.as_path(),
                    std::io::Error::new(std::io::ErrorKind::InvalidData, shape.to_string()),
                )
            })?;
            if raw.is_empty() {
                continue;
            }
            let spelling = NextStepFile::Alternates.target(&alternates, &raw);
            let resolution = self.record_spelling_route(
                &spelling,
                destination_owner.clone(),
                Place::new(place.phase, place.repository, RecordClass::Resolution),
            )?;
            let destination = match resolution {
                Resolution::Reached { path, .. }
                | Resolution::Missing(path)
                | Resolution::Unreadable(path) => path,
            };
            self.alternate_destinations.push(destination);
            if let Ok(meta) = std::fs::metadata(&spelling) {
                if meta.file_type().is_dir() {
                    let canonical =
                        std::fs::canonicalize(&spelling).unwrap_or_else(|_| spelling.clone());
                    self.observe_alternates(
                        &canonical,
                        file_owner.clone(),
                        place,
                        destination_owner,
                    )?;
                }
            }
        }
        Ok(())
    }
}
