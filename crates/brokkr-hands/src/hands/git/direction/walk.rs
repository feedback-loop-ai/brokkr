//! Region frontier and walk scope (design DD13, DD14).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::ask::{self, DataAnswers, Stage};
use super::super::checkout::is_bare_shape;
use super::super::index;
use super::super::index::resolve_nested_git;
use super::super::route::{canonical_entry, destination, resolve, SpelledPath};
use super::super::{GitEnvironment, GitPinError, GitPinTrust};
use super::budget::BudgetOwner;
use super::observe::{search_failure, sorted_children, Observer, Place, RegionArm};
use super::record::RecordClass;

#[derive(Clone)]
pub(super) struct WalkContext {
    pub(super) git: GitEnvironment,
    pub(super) trust: GitPinTrust,
    pub(super) operated_top: PathBuf,
    pub(super) operated_git: PathBuf,
    pub(super) operated_common: PathBuf,
}

pub(super) struct ScopeWalk {
    pub(super) regions: Vec<RegionArm>,
    pub(super) scope: BTreeSet<PathBuf>,
    pub(super) gitlinks: BTreeSet<PathBuf>,
    pub(super) nested_entries: BTreeSet<PathBuf>,
    pub(super) symlinks: Vec<(PathBuf, PathBuf)>,
    pub(super) aliases: Vec<PathBuf>,
    pub(super) bares: Vec<PathBuf>,
    /// Directories Git may search that the close could not list.
    pub(super) unlisted: Vec<PathBuf>,
}

struct RegionCtx {
    top: PathBuf,
    dirs: [PathBuf; 2],
}

/// A nested `.git` entry the arm met and the top of the region holding it.
struct NestedEntry {
    entry: PathBuf,
    holder: PathBuf,
}

/// An entry the walk has still to visit, in the region that holds it.
struct Visit {
    path: PathBuf,
    region: Rc<RegionCtx>,
}

fn is_hfs_ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180D}'
            | '\u{200C}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{206A}'..='\u{206F}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

fn is_dot_git_alias(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    if bytes == b".git" {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let cleaned: String = text
        .chars()
        .filter(|c| !is_hfs_ignorable(*c))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    cleaned == ".git"
}

fn ask_toplevel(top: &Path, ctx: &WalkContext) -> Result<PathBuf, GitPinError> {
    let observed = super::super::env::ObservedEnv::judge(&ctx.git.inherited)?;
    let routes = ask::Routes {
        git: &ctx.git,
        observed: &observed,
        entry: top,
        trust: ctx.trust,
    };
    routes.directory(ask::RouteQuestion::Toplevel)
}

fn git_entry_is_usable(entry: &Path) -> bool {
    let Ok(resolved) = resolve_nested_git(entry) else {
        return false;
    };
    let Some(dirs) = resolved else {
        return false;
    };
    std::fs::symlink_metadata(dirs.git_dir.join("HEAD"))
        .is_ok_and(|meta| meta.file_type().is_file() || meta.file_type().is_symlink())
}

/// Record the routes of the nested entries in the order the walk met them,
/// each under the order of the region that holds it.
fn record_nested_routes(
    observer: &mut Observer<'_>,
    nested: &[NestedEntry],
    regions: &[RegionArm],
) -> Result<(), GitPinError> {
    let orders: BTreeMap<&Path, usize> = regions
        .iter()
        .map(|region| (region.top.as_path(), region.order))
        .collect();
    for NestedEntry { entry, holder } in nested {
        record_nested_route(observer, entry, holder, orders[holder.as_path()])?;
    }
    Ok(())
}

fn record_nested_route(
    observer: &mut Observer<'_>,
    entry: &Path,
    top: &Path,
    order: usize,
) -> Result<(), GitPinError> {
    let owner = BudgetOwner::Repository(top.to_path_buf());
    let entry_place = Place::new(0, order, RecordClass::Entry);
    match resolve(&SpelledPath::observed(entry)) {
        Ok(_) => {
            observer.record_spelling_route(entry, owner.clone(), entry_place)?;
        }
        Err(GitPinError::Io {
            errno: Some(libc::ELOOP),
            ..
        }) => return Ok(()),
        Err(error) => return Err(error),
    }
    let bytes = super::super::route::destination(entry)
        .ok()
        .flatten()
        .filter(|(_, kind)| kind.is_file())
        .and_then(|(path, _)| super::super::route::read_small_file(&path).ok().flatten());
    let target = bytes.and_then(|bytes| super::super::route::gitfile_target(entry, &bytes));
    if let Some(raw) = target {
        let comp = Place::new(0, order, RecordClass::Component);
        observer.record_spelling_route(&raw, owner.clone(), comp)?;
    }
    if let Some(dirs) = resolve_nested_git(entry)? {
        observer.record_commondir(&dirs.git_dir, owner, order)?;
    }
    Ok(())
}

struct Walker<'a, 'b> {
    observer: Option<&'a mut Observer<'b>>,
    ctx: &'a WalkContext,
    answers: BTreeMap<PathBuf, DataAnswers>,
    regions: Vec<RegionArm>,
    scope: BTreeSet<PathBuf>,
    gitlinks: BTreeSet<PathBuf>,
    nested_entries: BTreeSet<PathBuf>,
    nested: Vec<NestedEntry>,
    symlinks: Vec<(PathBuf, PathBuf)>,
    aliases: Vec<PathBuf>,
    bares: Vec<PathBuf>,
    unlisted: Vec<PathBuf>,
}

impl<'a, 'b> Walker<'a, 'b> {
    fn new(
        observer: Option<&'a mut Observer<'b>>,
        ctx: &'a WalkContext,
        regions: Vec<RegionArm>,
        answers: BTreeMap<PathBuf, DataAnswers>,
    ) -> Self {
        Self {
            observer,
            ctx,
            answers,
            regions,
            scope: BTreeSet::new(),
            gitlinks: BTreeSet::new(),
            nested_entries: BTreeSet::new(),
            nested: Vec::new(),
            symlinks: Vec::new(),
            aliases: Vec::new(),
            bares: Vec::new(),
            unlisted: Vec::new(),
        }
    }

    /// Keep a nested entry `holder`'s region holds, and tell whether Git can
    /// use it.
    fn meet_nested_entry(&mut self, entry: &Path, holder: &Path) -> bool {
        let canonical = canonical_entry(entry);
        self.nested_entries.insert(canonical.clone());
        let usable = git_entry_is_usable(entry);
        if let Some(observer) = self.observer.as_deref_mut() {
            self.nested.push(NestedEntry {
                entry: entry.to_path_buf(),
                holder: holder.to_path_buf(),
            });
            if !usable {
                observer.invalid_nested.push(canonical);
            }
        }
        usable
    }

    fn add_nested_region(
        &mut self,
        entry: &Path,
        dir: &Path,
        pending: &mut Vec<Visit>,
    ) -> Result<(), GitPinError> {
        let Some(nested) = resolve_nested_git(entry)? else {
            return Ok(());
        };
        let nested_top = canonical_entry(dir);
        let toplevel = ask_toplevel(&nested_top, self.ctx)?;
        if canonical_entry(&toplevel) != nested_top {
            let observer = self.observer.as_deref_mut().expect("observer present");
            observer.nested_worktree.push(canonical_entry(entry));
        }
        let region = RegionArm {
            top: nested_top,
            git_dir: nested.git_dir,
            common_dir: nested.common_dir,
            // `order_regions` settles it once every region is known.
            order: self.regions.len(),
            worktree: toplevel,
        };
        let answers = arm_answers(&region, self.ctx)?;
        self.answers.insert(region.top.clone(), answers);
        self.open_region(&region, pending)?;
        self.regions.push(region);
        Ok(())
    }

    fn handle_nested(
        &mut self,
        path: &Path,
        dir: &Path,
        ctx: &RegionCtx,
        pending: &mut Vec<Visit>,
    ) -> Result<(), GitPinError> {
        if dir == ctx.top {
            return Ok(());
        }
        if self.meet_nested_entry(path, &ctx.top) && self.observer.is_some() {
            self.add_nested_region(path, dir, pending)?;
        }
        Ok(())
    }

    fn handle_symlink(&mut self, path: &Path) {
        let canonical = canonical_entry(path);
        if let Ok(Some((target, kind))) = destination(path) {
            if kind.is_dir() {
                self.symlinks.push((canonical, target));
            }
        }
    }

    fn enter_directory(
        &mut self,
        path: &Path,
        region: &Rc<RegionCtx>,
        pending: &mut Vec<Visit>,
    ) -> Result<(), GitPinError> {
        let canonical = canonical_entry(path);
        if region.dirs.iter().any(|skip| skip == &canonical) {
            return Ok(());
        }
        if self.scope.insert(canonical) {
            self.list_directory(path, region, pending)?;
        }
        Ok(())
    }

    /// Leave a directory's entries pending in canonical path order, so the
    /// walk goes through each whole subtree before the next sibling.
    fn list_directory(
        &mut self,
        dir: &Path,
        region: &Rc<RegionCtx>,
        pending: &mut Vec<Visit>,
    ) -> Result<(), GitPinError> {
        if is_bare_shape(dir) {
            self.bares.push(canonical_entry(dir));
            if let Some(observer) = self.observer.as_deref_mut() {
                observer.bare_candidates.push(canonical_entry(dir));
            }
        }
        let children = match sorted_children(dir) {
            Ok(children) => children,
            Err(error) => return self.meet_unlisted(dir, error),
        };
        pending.extend(children.into_iter().rev().map(|path| Visit {
            path,
            region: Rc::clone(region),
        }));
        Ok(())
    }

    /// Git enters a directory by its search permission alone: one it may
    /// search that this walk cannot list can hold a repository no record
    /// names. The arm refuses there. The close takes it out of the scope, so
    /// that it is named with the directories and shapes that no longer
    /// qualify. A directory closed to search, or gone, holds nothing Git
    /// reaches.
    fn meet_unlisted(&mut self, dir: &Path, error: GitPinError) -> Result<(), GitPinError> {
        use std::io::ErrorKind::{NotFound, PermissionDenied};
        if matches!(search_failure(dir), Some(NotFound | PermissionDenied)) {
            return Ok(());
        }
        let closing = self.observer.is_none();
        match error {
            GitPinError::Io {
                kind: PermissionDenied,
                ..
            } if closing => {
                let canonical = canonical_entry(dir);
                self.scope.remove(&canonical);
                self.unlisted.push(canonical);
                Ok(())
            }
            error => Err(error),
        }
    }

    fn visit_entry(&mut self, visit: &Visit, pending: &mut Vec<Visit>) -> Result<(), GitPinError> {
        let (path, ctx) = (visit.path.as_path(), &visit.region);
        let (Some(name), Some(dir)) = (path.file_name(), path.parent()) else {
            return Ok(());
        };
        if is_dot_git_alias(name) {
            let canonical = canonical_entry(path);
            self.aliases.push(canonical.clone());
            if let Some(observer) = self.observer.as_deref_mut() {
                observer.alias_candidates.push(canonical);
            }
            return Ok(());
        }
        if name.as_bytes() == b".git" {
            return self.handle_nested(path, dir, ctx, pending);
        }
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return Ok(());
        };
        if meta.file_type().is_symlink() {
            self.handle_symlink(path);
        } else if meta.file_type().is_dir() {
            let rel = path
                .strip_prefix(&ctx.top)
                .ok()
                .map(|rel| rel.as_os_str().as_encoded_bytes());
            if let Some(rel) = rel {
                if self
                    .answers
                    .get(&ctx.top)
                    .is_some_and(|answers| !directory_entered(answers, rel))
                {
                    return Ok(());
                }
            }
            let marker = path.join(".git");
            if std::fs::symlink_metadata(&marker).is_ok() {
                self.handle_nested(&marker, path, ctx, pending)?;
                return Ok(());
            }
            self.enter_directory(path, ctx, pending)?;
        }
        Ok(())
    }

    /// Walk a region and, at arm, every nested region met on the way.
    fn walk_region(&mut self, region: &RegionArm) -> Result<(), GitPinError> {
        let mut pending = Vec::new();
        self.open_region(region, &mut pending)?;
        while let Some(visit) = pending.pop() {
            self.visit_entry(&visit, &mut pending)?;
        }
        Ok(())
    }

    /// Order the nested regions after the operated one by the canonical path
    /// of their entries (CC4 step 1). A region is opened where its directory
    /// is met, and its tree can hold an entry that sorts before its own, so
    /// the order is known only once the walk is done.
    fn order_regions(&mut self) {
        self.regions[1..].sort_by_cached_key(|region| region.top.join(".git"));
        for (order, region) in self.regions.iter_mut().enumerate() {
            region.order = order;
        }
    }

    fn open_region(
        &mut self,
        region: &RegionArm,
        pending: &mut Vec<Visit>,
    ) -> Result<(), GitPinError> {
        let ctx = Rc::new(RegionCtx {
            top: canonical_entry(&region.top),
            dirs: [
                canonical_entry(&region.git_dir),
                canonical_entry(&region.common_dir),
            ],
        });
        if let Some(answers) = self.answers.get(&ctx.top) {
            self.gitlinks.extend(
                answers
                    .stage
                    .gitlinks
                    .iter()
                    .map(|rel| ctx.top.join(OsStr::from_bytes(rel))),
            );
        }
        self.scope.insert(ctx.top.clone());
        self.list_directory(&ctx.top, &ctx, pending)
    }
}

fn arm_answers(region: &RegionArm, ctx: &WalkContext) -> Result<DataAnswers, GitPinError> {
    index::query(
        &region.top,
        &region.git_dir,
        &region.common_dir,
        ctx.trust,
        &ctx.git,
        Stage::Arm,
    )
}

fn directory_entered(answers: &DataAnswers, rel: &[u8]) -> bool {
    if !answers.ignored.0.contains(rel) {
        return true;
    }
    answers.stage.tracked.iter().any(|tracked| {
        tracked.as_slice() == rel
            || tracked
                .strip_prefix(rel)
                .is_some_and(|rest| rest.starts_with(b"/"))
    })
}

fn finish_scope(mut walker: Walker<'_, '_>) -> ScopeWalk {
    let mut roots = vec![
        walker.ctx.operated_top.clone(),
        walker.ctx.operated_git.clone(),
        walker.ctx.operated_common.clone(),
    ];
    for region in &walker.regions {
        roots.push(region.git_dir.clone());
        roots.push(region.common_dir.clone());
    }
    for (link, target) in &walker.symlinks {
        let inside = roots.iter().any(|root| target.starts_with(root));
        if inside && !walker.scope.contains(target) {
            if let Some(observer) = walker.observer.as_deref_mut() {
                observer.symlink_refusals.push(link.clone());
            }
        }
    }
    ScopeWalk {
        regions: walker.regions,
        scope: walker.scope,
        gitlinks: walker.gitlinks,
        nested_entries: walker.nested_entries,
        symlinks: walker.symlinks,
        aliases: walker.aliases,
        bares: walker.bares,
        unlisted: walker.unlisted,
    }
}

pub(super) fn walk_arm(
    observer: &mut Observer<'_>,
    ctx: &WalkContext,
) -> Result<ScopeWalk, GitPinError> {
    let top = canonical_entry(&ctx.operated_top);
    let first = RegionArm {
        top: top.clone(),
        worktree: top.clone(),
        git_dir: canonical_entry(&ctx.operated_git),
        common_dir: canonical_entry(&ctx.operated_common),
        order: 0,
    };
    let answers = arm_answers(&first, ctx)?;
    let mut map = BTreeMap::new();
    map.insert(top, answers);
    let mut walker = Walker::new(Some(&mut *observer), ctx, vec![first.clone()], map);
    walker.walk_region(&first)?;
    walker.order_regions();
    let nested = std::mem::take(&mut walker.nested);
    let walked = finish_scope(walker);
    record_nested_routes(observer, &nested, &walked.regions)?;
    Ok(walked)
}

pub(super) fn close_region_answers(
    ctx: &WalkContext,
    regions: &[RegionArm],
) -> Result<Vec<(RegionArm, DataAnswers)>, GitPinError> {
    let mut out = Vec::with_capacity(regions.len());
    for region in regions {
        let answers = index::query(
            &region.top,
            &region.git_dir,
            &region.common_dir,
            ctx.trust,
            &ctx.git,
            Stage::Close,
        )?;
        out.push((region.clone(), answers));
    }
    Ok(out)
}

pub(super) fn walk_close(
    ctx: &WalkContext,
    regions: &[RegionArm],
    answers: &[(RegionArm, DataAnswers)],
) -> Result<ScopeWalk, GitPinError> {
    let mut map = BTreeMap::new();
    for (region, answer) in answers {
        map.insert(region.top.clone(), answer.clone());
    }
    let mut walker = Walker::new(None, ctx, regions.to_vec(), map);
    for (region, _) in answers {
        walker.walk_region(region)?;
    }
    Ok(finish_scope(walker))
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod walk_tests;
