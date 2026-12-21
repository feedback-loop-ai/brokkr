//! Git directory and nested `.git` mount helpers for the namespace workspace
//! box: the bind scope, read-only direction leaves, parent-chain self binds,
//! and every nested `.git` entry (symlink, gitfile or directory), its git
//! directory and the `commondir` it follows, which a boxed seat cannot move
//! or change.

use super::*;

#[derive(Clone)]
pub(super) struct BindScope {
    pub(super) host: PathBuf,
    pub(super) shown: PathBuf,
    pub(super) within: PathBuf,
    pub(super) rest_base: PathBuf,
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
    bound: std::collections::BTreeSet<PathBuf>,
    extra: &'a mut Vec<sealed::Beneath>,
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
        bound: std::collections::BTreeSet::new(),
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
    Ok(std::collections::BTreeSet::new())
}
