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
use super::super::route::{destination, resolve, CanonicalPath, SpelledPath};
use super::super::{GitEnvironment, GitPinError, GitPinTrust};
use super::budget::BudgetOwner;
use super::observe::{Observer, Place, RegionArm};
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
}

struct RegionCtx {
    top: PathBuf,
    dirs: [PathBuf; 2],
    order: usize,
}

/// An entry the walk has still to visit, in the region that holds it.
struct Visit {
    path: PathBuf,
    region: Rc<RegionCtx>,
}

fn canonical_or(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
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

struct Walker<'a, 'b> {
    observer: Option<&'a mut Observer<'b>>,
    ctx: &'a WalkContext,
    record: bool,
    answers: BTreeMap<PathBuf, DataAnswers>,
    regions: Vec<RegionArm>,
    scope: BTreeSet<PathBuf>,
    gitlinks: BTreeSet<PathBuf>,
    nested_entries: BTreeSet<PathBuf>,
    symlinks: Vec<(PathBuf, PathBuf)>,
    aliases: Vec<PathBuf>,
    bares: Vec<PathBuf>,
    next_order: usize,
}

impl Walker<'_, '_> {
    fn record_nested_route(
        &mut self,
        entry: &Path,
        top: &Path,
        order: usize,
    ) -> Result<(), GitPinError> {
        let owner = BudgetOwner::Repository(top.to_path_buf());
        let Some(observer) = self.observer.as_deref_mut() else {
            return Ok(());
        };
        match resolve(&SpelledPath::observed(entry)) {
            Ok(_) => {
                observer.record_spelling_route(
                    entry,
                    owner,
                    Place::new(0, order, RecordClass::Entry),
                )?;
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
            observer.record_spelling_route(
                &raw,
                BudgetOwner::Repository(top.to_path_buf()),
                Place::new(0, order, RecordClass::Component),
            )?;
        }
        if let Some(dirs) = resolve_nested_git(entry)? {
            let owner = BudgetOwner::Repository(top.to_path_buf());
            observer.record_commondir(&dirs.git_dir, owner, order)?;
        }
        Ok(())
    }

    fn record_nested_entry(
        &mut self,
        entry: &Path,
        top: &Path,
        order: usize,
    ) -> Result<bool, GitPinError> {
        let canonical = canonical_or(entry);
        self.nested_entries.insert(canonical.clone());
        if self.record {
            self.record_nested_route(entry, top, order)?;
        }
        let ok = git_entry_is_usable(entry);
        if !ok {
            if let Some(observer) = self.observer.as_deref_mut() {
                observer.invalid_nested.push(canonical);
            }
        }
        Ok(ok)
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
        let nested_top = canonical_or(dir);
        let toplevel = ask_toplevel(&nested_top, self.ctx)?;
        if canonical_or(&toplevel) != nested_top {
            if let Some(observer) = self.observer.as_deref_mut() {
                observer.nested_worktree.push(canonical_or(entry));
            }
        }
        self.next_order += 1;
        let nested_order = self.next_order;
        let region = RegionArm {
            top: nested_top,
            git_dir: nested.git_dir.clone(),
            common_dir: nested.common_dir.clone(),
            order: nested_order,
            worktree: toplevel,
        };
        if let Some(observer) = self.observer.as_deref_mut() {
            observer
                .extra_nested_dirs
                .push((nested.git_dir, nested.common_dir, nested_order));
        }
        let answers = arm_answers(&region, self.ctx)?;
        self.answers.insert(region.top.clone(), answers);
        self.open_region(&region, pending);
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
        if self.record_nested_entry(path, &ctx.top, ctx.order)? && self.observer.is_some() {
            self.add_nested_region(path, dir, pending)?;
        }
        Ok(())
    }

    fn handle_symlink(&mut self, path: &Path) {
        let canonical = canonical_or(path);
        if let Ok(Some((target, kind))) = destination(path) {
            if kind.is_dir() {
                self.symlinks.push((canonical, target));
            }
        }
    }

    fn enter_directory(&mut self, path: &Path, region: &Rc<RegionCtx>, pending: &mut Vec<Visit>) {
        let canonical = canonical_or(path);
        if region.dirs.iter().any(|skip| skip == &canonical) {
            return;
        }
        if self.scope.insert(canonical) {
            self.list_directory(path, region, pending);
        }
    }

    /// Leave a directory's entries pending in canonical path order, so the
    /// walk goes through each whole subtree before the next sibling.
    fn list_directory(&mut self, dir: &Path, region: &Rc<RegionCtx>, pending: &mut Vec<Visit>) {
        if is_bare_shape(dir) {
            self.bares.push(canonical_or(dir));
            if let Some(observer) = self.observer.as_deref_mut() {
                observer.bare_candidates.push(canonical_or(dir));
            }
        }
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut children: Vec<PathBuf> = read.flatten().map(|child| child.path()).collect();
        children.sort();
        pending.extend(children.into_iter().rev().map(|path| Visit {
            path,
            region: Rc::clone(region),
        }));
    }

    fn visit_entry(&mut self, visit: &Visit, pending: &mut Vec<Visit>) -> Result<(), GitPinError> {
        let (path, ctx) = (visit.path.as_path(), &visit.region);
        let (Some(name), Some(dir)) = (path.file_name(), path.parent()) else {
            return Ok(());
        };
        if is_dot_git_alias(name) {
            let canonical = canonical_or(path);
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
            self.enter_directory(path, ctx, pending);
        }
        Ok(())
    }

    /// Walk a region and, at arm, every nested region where its entry
    /// stands, so the regions take their order from the canonical path of
    /// their entries (CC4 step 1).
    fn walk_region(&mut self, region: &RegionArm) -> Result<(), GitPinError> {
        let mut pending = Vec::new();
        self.open_region(region, &mut pending);
        while let Some(visit) = pending.pop() {
            self.visit_entry(&visit, &mut pending)?;
        }
        Ok(())
    }

    fn open_region(&mut self, region: &RegionArm, pending: &mut Vec<Visit>) {
        let ctx = Rc::new(RegionCtx {
            top: canonical_or(&region.top),
            dirs: [
                canonical_or(&region.git_dir),
                canonical_or(&region.common_dir),
            ],
            order: region.order,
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
        self.list_directory(&ctx.top, &ctx, pending);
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
            || (tracked.starts_with(rel) && tracked.len() > rel.len() && tracked[rel.len()] == b'/')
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
    }
}

pub(super) fn walk_arm(
    observer: &mut Observer<'_>,
    ctx: &WalkContext,
) -> Result<ScopeWalk, GitPinError> {
    let top = canonical_or(&ctx.operated_top);
    let first = RegionArm {
        top: top.clone(),
        worktree: top.clone(),
        git_dir: canonical_or(&ctx.operated_git),
        common_dir: canonical_or(&ctx.operated_common),
        order: 0,
    };
    let answers = arm_answers(&first, ctx)?;
    let mut map = BTreeMap::new();
    map.insert(top, answers);
    let mut walker = Walker {
        observer: Some(observer),
        ctx,
        record: true,
        answers: map,
        regions: vec![first.clone()],
        scope: BTreeSet::new(),
        gitlinks: BTreeSet::new(),
        nested_entries: BTreeSet::new(),
        symlinks: Vec::new(),
        aliases: Vec::new(),
        bares: Vec::new(),
        next_order: 0,
    };
    walker.walk_region(&first)?;
    Ok(finish_scope(walker))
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
) -> ScopeWalk {
    let mut map = BTreeMap::new();
    for (region, answer) in answers {
        map.insert(region.top.clone(), answer.clone());
    }
    let mut walker = Walker {
        observer: None,
        ctx,
        record: false,
        answers: map,
        regions: regions.to_vec(),
        scope: BTreeSet::new(),
        gitlinks: BTreeSet::new(),
        nested_entries: BTreeSet::new(),
        symlinks: Vec::new(),
        aliases: Vec::new(),
        bares: Vec::new(),
        next_order: regions.iter().map(|region| region.order).max().unwrap_or(0),
    };
    for (region, _) in answers {
        let _ = walker.walk_region(region);
    }
    finish_scope(walker)
}
