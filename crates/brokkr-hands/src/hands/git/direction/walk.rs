//! Region frontier and walk scope (design DD13, DD14).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::super::ask::{self, DataAnswers, Stage};
use super::super::checkout::is_bare_shape;
use super::super::index;
use super::super::index::resolve_nested_git;
use super::super::route::{
    destination, read_small_line, resolve, CanonicalPath, NextStepFile, SpelledPath,
};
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
            let commondir = dirs.git_dir.join("commondir");
            let line = destination(&commondir)
                .ok()
                .flatten()
                .filter(|(_, kind)| kind.is_file())
                .and_then(|(path, _)| read_small_line(&path).ok().flatten());
            if let Some(line) = line {
                let target = NextStepFile::Commondir.target(&commondir, &line);
                observer.record_spelling_route(
                    &target,
                    BudgetOwner::Repository(top.to_path_buf()),
                    Place::new(0, order, RecordClass::Component),
                )?;
            }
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

    fn add_nested_region(&mut self, entry: &Path, dir: &Path) -> Result<(), GitPinError> {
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
        self.regions.push(RegionArm {
            top: nested_top,
            git_dir: nested.git_dir.clone(),
            common_dir: nested.common_dir.clone(),
            order: nested_order,
            worktree: toplevel,
        });
        if let Some(observer) = self.observer.as_deref_mut() {
            observer
                .extra_nested_dirs
                .push((nested.git_dir, nested.common_dir, nested_order));
        }
        Ok(())
    }

    fn handle_nested(
        &mut self,
        path: &Path,
        dir: &Path,
        ctx: &RegionCtx,
    ) -> Result<(), GitPinError> {
        if dir == ctx.top {
            return Ok(());
        }
        if self.record_nested_entry(path, &ctx.top, ctx.order)? && self.observer.is_some() {
            self.add_nested_region(path, dir)?;
        }
        Ok(())
    }

    fn handle_symlink(&mut self, path: &Path) {
        let canonical = canonical_or(path);
        if let Ok(target) = std::fs::canonicalize(path) {
            if std::fs::metadata(&target).is_ok_and(|m| m.file_type().is_dir()) {
                self.symlinks.push((canonical, target));
            }
        }
    }

    fn enter_directory(&mut self, path: &Path, ctx: &RegionCtx, stack: &mut Vec<PathBuf>) {
        let canonical = canonical_or(path);
        if ctx.dirs.iter().any(|skip| skip == &canonical) {
            return;
        }
        let rel = path
            .strip_prefix(&ctx.top)
            .map(|rel| rel.as_os_str().as_encoded_bytes().to_vec())
            .unwrap_or_default();
        if let Some(answers) = self.answers.get(&ctx.top) {
            if !directory_entered(answers, &rel) {
                return;
            }
        }
        if self.scope.insert(canonical) {
            stack.push(path.to_path_buf());
        }
    }

    fn visit_entry(
        &mut self,
        path: &Path,
        dir: &Path,
        ctx: &RegionCtx,
        stack: &mut Vec<PathBuf>,
    ) -> Result<(), GitPinError> {
        let Some(name) = path.file_name().map(|name| name.to_os_string()) else {
            return Ok(());
        };
        if is_dot_git_alias(&name) {
            let canonical = canonical_or(path);
            self.aliases.push(canonical.clone());
            if let Some(observer) = self.observer.as_deref_mut() {
                observer.alias_candidates.push(canonical);
            }
            return Ok(());
        }
        if name.as_bytes() == b".git" {
            return self.handle_nested(path, dir, ctx);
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
                self.handle_nested(&marker, path, ctx)?;
                return Ok(());
            }
            self.enter_directory(path, ctx, stack);
        }
        Ok(())
    }

    fn walk_region(
        &mut self,
        top: &Path,
        region_git: &Path,
        region_common: &Path,
        order: usize,
    ) -> Result<(), GitPinError> {
        let ctx = RegionCtx {
            top: canonical_or(top),
            dirs: [canonical_or(region_git), canonical_or(region_common)],
            order,
        };
        if let Some(answers) = self.answers.get(&ctx.top).cloned() {
            self.gitlinks.extend(
                answers
                    .stage
                    .gitlinks
                    .iter()
                    .map(|rel| ctx.top.join(OsStr::from_bytes(rel))),
            );
        }
        self.scope.insert(ctx.top.clone());
        let mut stack = vec![ctx.top.clone()];
        while let Some(dir) = stack.pop() {
            if is_bare_shape(&dir) {
                self.bares.push(canonical_or(&dir));
                if let Some(observer) = self.observer.as_deref_mut() {
                    observer.bare_candidates.push(canonical_or(&dir));
                }
            }
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<PathBuf> = read.flatten().map(|child| child.path()).collect();
            children.sort();
            for path in children {
                self.visit_entry(&path, &dir, &ctx, &mut stack)?;
            }
        }
        Ok(())
    }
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
    let answers = index::query(
        &first.top,
        &first.git_dir,
        &first.common_dir,
        ctx.trust,
        &ctx.git,
        Stage::Arm,
    )?;
    let mut map = BTreeMap::new();
    map.insert(top, answers);
    let mut walker = Walker {
        observer: Some(observer),
        ctx,
        record: true,
        answers: map,
        regions: vec![first],
        scope: BTreeSet::new(),
        gitlinks: BTreeSet::new(),
        nested_entries: BTreeSet::new(),
        symlinks: Vec::new(),
        aliases: Vec::new(),
        bares: Vec::new(),
        next_order: 0,
    };
    let first_region = walker.regions[0].clone();
    walker.walk_region(
        &first_region.top,
        &first_region.git_dir,
        &first_region.common_dir,
        first_region.order,
    )?;
    let mut index = 1;
    while index < walker.regions.len() {
        let region = walker.regions[index].clone();
        if !walker.answers.contains_key(&region.top) {
            let answers = index::query(
                &region.top,
                &region.git_dir,
                &region.common_dir,
                ctx.trust,
                &ctx.git,
                Stage::Arm,
            )?;
            walker.answers.insert(region.top.clone(), answers);
        }
        walker.walk_region(
            &region.top,
            &region.git_dir,
            &region.common_dir,
            region.order,
        )?;
        index += 1;
    }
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
    let first = regions.first().cloned().unwrap_or_else(|| RegionArm {
        top: canonical_or(&ctx.operated_top),
        worktree: canonical_or(&ctx.operated_top),
        git_dir: canonical_or(&ctx.operated_git),
        common_dir: canonical_or(&ctx.operated_common),
        order: 0,
    });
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
    let _ = walker.walk_region(&first.top, &first.git_dir, &first.common_dir, first.order);
    let mut index = 1;
    while index < walker.regions.len() {
        let region = walker.regions[index].clone();
        if walker.answers.contains_key(&region.top) {
            let _ = walker.walk_region(
                &region.top,
                &region.git_dir,
                &region.common_dir,
                region.order,
            );
        }
        index += 1;
    }
    finish_scope(walker)
}
