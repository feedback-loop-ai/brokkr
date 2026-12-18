//! Git directory and nested `.git` mount helpers for the namespace workspace
//! box: the bind scope, read-only direction leaves, parent-chain self binds,
//! and every nested `.git` entry (symlink, gitfile or directory), its git
//! directory and the `commondir` it follows, which a boxed seat cannot move
//! or change.

use super::*;
use crate::hands::git::{is_git_dir, resolve_commondir, resolve_nested_git};

#[derive(Clone)]
pub(super) struct BindScope {
    pub(super) host: PathBuf,
    pub(super) shown: PathBuf,
    pub(super) within: PathBuf,
    pub(super) rest_base: PathBuf,
}

impl BindScope {
    fn root_shown(&self) -> PathBuf {
        let depth = self.rest_base.components().count();
        self.shown
            .ancestors()
            .nth(depth)
            .unwrap_or(&self.shown)
            .to_path_buf()
    }
}

/// Every host directory the box mounts that a resolved nested git or common
/// directory can lie under, mapped to where the box shows it.
#[derive(Clone, Default)]
struct MountRoots {
    roots: Vec<(PathBuf, PathBuf)>,
}

impl MountRoots {
    fn add(&mut self, host: &Path, shown: &Path) {
        self.roots.push((host.to_path_buf(), shown.to_path_buf()));
    }

    fn scope_for(&self, host: &Path) -> Option<BindScope> {
        let (within, root_shown) = self
            .roots
            .iter()
            .filter(|(root, _)| host.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())?;
        let rel = host.strip_prefix(within).ok()?;
        Some(BindScope {
            host: host.to_path_buf(),
            shown: root_shown.join(rel),
            within: within.clone(),
            rest_base: rel.to_path_buf(),
        })
    }
}

struct BindState<'a> {
    roots: MountRoots,
    bound: std::collections::BTreeSet<PathBuf>,
    treated: std::collections::BTreeSet<PathBuf>,
    extra: &'a mut Vec<sealed::Beneath>,
}

fn outside_refusal(path: &Path) -> std::io::Error {
    std::io::Error::other(GitArmRefusal::NestedGitOutsideWorktree {
        path: path.to_path_buf(),
    })
}

fn pin_refusal(error: crate::hands::GitPinError) -> std::io::Error {
    std::io::Error::other(GitArmRefusal::NestedGitPin(error))
}

pub(super) fn self_bind_parent_chain_parts(
    namespace: &mut Namespace,
    scope: &BindScope,
    rel: &Path,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
) {
    let Some(parent_rel) = rel.parent() else {
        return;
    };
    let mut parent = PathBuf::new();
    for component in parent_rel.components() {
        parent.push(component);
        let host = scope.host.join(&parent);
        if !bound.insert(host.clone()) {
            continue;
        }
        if !std::fs::symlink_metadata(&host).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let target = scope.shown.join(&parent);
        namespace.mount(Mount::Bind, &host, &namespace_path(&target));
        extra.push(sealed::Beneath {
            host,
            within: scope.within.clone(),
            rest: scope.rest_base.join(&parent),
            expected: sealed::Expected::Dir,
        });
    }
}

fn self_bind_parent_chain(
    namespace: &mut Namespace,
    scope: &BindScope,
    rel: &Path,
    state: &mut BindState<'_>,
) {
    self_bind_parent_chain_parts(namespace, scope, rel, &mut state.bound, state.extra);
}

fn ro_bind_if_exists(
    namespace: &mut Namespace,
    scope: &BindScope,
    rel: &Path,
    expected: sealed::Expected,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    let host = scope.host.join(rel);
    if path_exists(&host)? {
        self_bind_parent_chain(namespace, scope, rel, state);
        let target = scope.shown.join(rel);
        namespace.mount(Mount::RoBind, &host, &namespace_path(&target));
        state.extra.push(sealed::Beneath {
            host,
            within: scope.within.clone(),
            rest: scope.rest_base.join(rel),
            expected,
        });
    }
    Ok(())
}

fn sorted_child_dirs(dir: &Path) -> std::io::Result<Vec<OsString>> {
    if !std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            names.push(entry.file_name());
        }
    }
    names.sort();
    Ok(names)
}

fn ro_bind_worktree_entries(
    namespace: &mut Namespace,
    scope: &BindScope,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    let worktrees_rel = Path::new("worktrees");
    for name in sorted_child_dirs(&scope.host.join(worktrees_rel))? {
        let wt_rel = worktrees_rel.join(&name);
        for leaf in ["commondir", "config.worktree", "gitdir"] {
            ro_bind_if_exists(
                namespace,
                scope,
                &wt_rel.join(leaf),
                sealed::Expected::File,
                state,
            )?;
        }
    }
    Ok(())
}

fn self_bind_dir(namespace: &mut Namespace, scope: &BindScope, state: &mut BindState<'_>) {
    if !std::fs::symlink_metadata(&scope.host).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    if !state.bound.insert(scope.host.clone()) {
        return;
    }
    namespace.mount(Mount::Bind, &scope.host, &namespace_path(&scope.shown));
    state.extra.push(sealed::Beneath {
        host: scope.host.clone(),
        within: scope.within.clone(),
        rest: scope.rest_base.clone(),
        expected: sealed::Expected::Dir,
    });
}

fn bind_git_dir_hooks(
    namespace: &mut Namespace,
    scope: &BindScope,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    let hooks = scope.host.join("hooks");
    if std::fs::symlink_metadata(&hooks).is_ok_and(|meta| meta.is_dir()) {
        return ro_bind_if_exists(
            namespace,
            scope,
            Path::new("hooks"),
            sealed::Expected::Dir,
            state,
        );
    }
    let target = namespace_join(&namespace_path(&scope.shown), Path::new("hooks"));
    namespace.tmpfs(&target);
    Ok(())
}

fn bind_nested_git_dir(
    namespace: &mut Namespace,
    host: &Path,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    if !state.treated.insert(host.to_path_buf()) {
        return Ok(());
    }
    let Some(scope) = state.roots.scope_for(host) else {
        return Err(outside_refusal(host));
    };
    let root_scope = BindScope {
        host: scope.within.clone(),
        shown: scope.root_shown(),
        within: scope.within.clone(),
        rest_base: PathBuf::new(),
    };
    self_bind_parent_chain(namespace, &root_scope, &scope.rest_base, state);
    self_bind_dir(namespace, &scope, state);
    bind_git_dir_leaves(namespace, &scope, state)
}

fn bind_git_dir_leaves(
    namespace: &mut Namespace,
    scope: &BindScope,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    for (name, expected) in [
        ("config", sealed::Expected::File),
        ("commondir", sealed::Expected::File),
        ("config.worktree", sealed::Expected::File),
        ("info", sealed::Expected::Dir),
        ("gitdir", sealed::Expected::File),
    ] {
        ro_bind_if_exists(namespace, scope, Path::new(name), expected, state)?;
    }
    bind_git_dir_hooks(namespace, scope, state)?;
    ro_bind_worktree_entries(namespace, scope, state)?;
    bind_modules(namespace, &scope.host.join("modules"), state)?;
    let common = resolve_commondir(&scope.host).map_err(pin_refusal)?;
    if common != scope.host {
        bind_nested_git_dir(namespace, &common, state)?;
    }
    Ok(())
}

fn bind_modules(
    namespace: &mut Namespace,
    dir_host: &Path,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    for name in sorted_child_dirs(dir_host)? {
        let child = dir_host.join(&name);
        if is_git_dir(&child)? {
            bind_nested_git_dir(namespace, &child, state)?;
        } else {
            bind_modules(namespace, &child, state)?;
        }
    }
    Ok(())
}

pub(super) fn git_direction_mounts(
    namespace: &mut Namespace,
    common: &Path,
    seen: &Path,
    worktree: &Path,
    workdir: &Path,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<std::collections::BTreeSet<PathBuf>> {
    let mut roots = MountRoots::default();
    roots.add(worktree, workdir);
    roots.add(common, seen);
    let scope = roots
        .scope_for(common)
        .expect("the common directory root was just added");
    let mut state = BindState {
        roots,
        bound: std::collections::BTreeSet::new(),
        treated: std::collections::BTreeSet::new(),
        extra,
    };
    for (name, expected) in [
        ("commondir", sealed::Expected::File),
        ("config.worktree", sealed::Expected::File),
        ("info", sealed::Expected::Dir),
        ("gitdir", sealed::Expected::File),
    ] {
        ro_bind_if_exists(namespace, &scope, Path::new(name), expected, &mut state)?;
    }
    ro_bind_worktree_entries(namespace, &scope, &mut state)?;
    bind_modules(namespace, &common.join("modules"), &mut state)?;
    Ok(state.treated)
}

fn pinned_toplevel(worktree: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    canonical
        .ancestors()
        .find(|dir| crate::hands::has_git_entry(dir))
        .map(Path::to_path_buf)
        .unwrap_or(canonical)
}

fn discover_nested_git(sealed: &Sealed, toplevel: &Path) -> std::io::Result<Vec<PathBuf>> {
    let Some(git) = sealed.git() else {
        return Ok(Vec::new());
    };
    if !crate::hands::has_git_entry(toplevel) {
        return Ok(Vec::new());
    }
    crate::hands::git::nested_git_entries(
        toplevel,
        git.dir().path(),
        git.common().path(),
        crate::hands::git::GitPinTrust::Namespace,
    )
    .map_err(pin_refusal)
}

fn bind_worktree_relative(
    namespace: &mut Namespace,
    scope: &BindScope,
    rel: &Path,
    state: &mut BindState<'_>,
) {
    self_bind_parent_chain(namespace, scope, rel, state);
}

fn bind_nested_entry(
    namespace: &mut Namespace,
    worktree: &Path,
    workdir: &Path,
    path: &Path,
    rel: &Path,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let root_scope = BindScope {
        host: worktree.to_path_buf(),
        shown: workdir.to_path_buf(),
        within: worktree.to_path_buf(),
        rest_base: PathBuf::new(),
    };
    if meta.file_type().is_dir() {
        return bind_nested_git_dir(namespace, path, state);
    }
    if meta.file_type().is_symlink() {
        let resolved = resolve_nested_git(path).map_err(pin_refusal)?;
        let target = resolved.as_ref().map(|dirs| dirs.git_dir.as_path());
        if target.is_some_and(|target| !state.treated.contains(target)) {
            bind_worktree_relative(namespace, &root_scope, rel, state);
            namespace.mount(Mount::RoBind, path, &namespace_path(&workdir.join(rel)));
        }
        if let Some(resolved) = resolved {
            bind_nested_git_dir(namespace, &resolved.git_dir, state)?;
            if resolved.common_dir != resolved.git_dir {
                bind_nested_git_dir(namespace, &resolved.common_dir, state)?;
            }
        }
        return Ok(());
    }
    if meta.file_type().is_file() {
        bind_worktree_relative(namespace, &root_scope, rel, state);
        namespace.mount(Mount::RoBind, path, &namespace_path(&workdir.join(rel)));
        state.extra.push(sealed::Beneath {
            host: path.to_path_buf(),
            within: worktree.to_path_buf(),
            rest: rel.to_path_buf(),
            expected: sealed::Expected::File,
        });
        if let Some(resolved) = resolve_nested_git(path).map_err(pin_refusal)? {
            bind_nested_git_dir(namespace, &resolved.git_dir, state)?;
            if resolved.common_dir != resolved.git_dir {
                bind_nested_git_dir(namespace, &resolved.common_dir, state)?;
            }
        }
    }
    Ok(())
}

pub(super) fn nested_git_mounts(
    namespace: &mut Namespace,
    sealed: &Sealed,
    workdir: &Path,
    extra: &mut Vec<sealed::Beneath>,
    treated: std::collections::BTreeSet<PathBuf>,
) -> std::io::Result<()> {
    let Some(git) = sealed.git() else {
        return Ok(());
    };
    let worktree = sealed.worktree_path().to_path_buf();
    let toplevel = pinned_toplevel(&worktree);
    let nested = discover_nested_git(sealed, &toplevel)?;
    if nested.is_empty() {
        return Ok(());
    }
    let mut roots = MountRoots::default();
    roots.add(&worktree, workdir);
    if sealed.private_common().is_none() {
        let common = git.common().path();
        let shown = common
            .strip_prefix(&worktree)
            .map(|rest| workdir.join(rest))
            .unwrap_or_else(|_| common.to_path_buf());
        roots.add(common, &shown);
    }
    let mut state = BindState {
        roots,
        bound: std::collections::BTreeSet::new(),
        treated,
        extra,
    };
    state.treated.insert(git.dir().path().to_path_buf());
    state.treated.insert(git.common().path().to_path_buf());
    for path in nested {
        let Ok(rel) = path.strip_prefix(&worktree) else {
            continue;
        };
        bind_nested_entry(namespace, &worktree, workdir, &path, rel, &mut state)?;
    }
    Ok(())
}
