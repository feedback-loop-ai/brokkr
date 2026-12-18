//! Git directory and nested `.git` mount helpers for the namespace workspace
//! box: the bind scope, read-only direction leaves, parent-chain self binds,
//! and the existing nested `.git` entries a boxed seat cannot move or change.

use super::*;

#[derive(Clone, Copy)]
pub(super) struct BindScope<'a> {
    pub(super) host: &'a Path,
    pub(super) shown: &'a Path,
    pub(super) within: &'a Path,
    pub(super) rest_base: &'a Path,
}

pub(super) fn self_bind_parent_chain(
    namespace: &mut Namespace,
    scope: BindScope<'_>,
    rel: &Path,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    let Some(parent_rel) = rel.parent() else {
        return Ok(());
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
            within: scope.within.to_path_buf(),
            rest: scope.rest_base.join(&parent),
            expected: sealed::Expected::Dir,
        });
    }
    Ok(())
}

fn ro_bind_if_exists(
    namespace: &mut Namespace,
    scope: BindScope<'_>,
    rel: &Path,
    expected: sealed::Expected,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    let host = scope.host.join(rel);
    if path_exists(&host)? {
        self_bind_parent_chain(namespace, scope, rel, bound, extra)?;
        let target = scope.shown.join(rel);
        namespace.mount(Mount::RoBind, &host, &namespace_path(&target));
        extra.push(sealed::Beneath {
            host,
            within: scope.within.to_path_buf(),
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
    scope: BindScope<'_>,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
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
                bound,
                extra,
            )?;
        }
    }
    Ok(())
}

fn self_bind_dir(
    namespace: &mut Namespace,
    scope: BindScope<'_>,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(scope.host).is_ok_and(|meta| meta.is_dir()) {
        return Ok(());
    }
    if !bound.insert(scope.host.to_path_buf()) {
        return Ok(());
    }
    namespace.mount(Mount::Bind, scope.host, &namespace_path(scope.shown));
    extra.push(sealed::Beneath {
        host: scope.host.to_path_buf(),
        within: scope.within.to_path_buf(),
        rest: scope.rest_base.to_path_buf(),
        expected: sealed::Expected::Dir,
    });
    Ok(())
}

fn bind_git_dir_hooks(
    namespace: &mut Namespace,
    scope: BindScope<'_>,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    let hooks = scope.host.join("hooks");
    if std::fs::symlink_metadata(&hooks).is_ok_and(|meta| meta.is_dir()) {
        return ro_bind_if_exists(
            namespace,
            scope,
            Path::new("hooks"),
            sealed::Expected::Dir,
            bound,
            extra,
        );
    }
    let target = namespace_join(&namespace_path(scope.shown), Path::new("hooks"));
    namespace.tmpfs(&target);
    Ok(())
}

fn bind_git_dir_leaves(
    namespace: &mut Namespace,
    scope: BindScope<'_>,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
    treated: &mut std::collections::BTreeSet<PathBuf>,
) -> std::io::Result<()> {
    for (name, expected) in [
        ("config", sealed::Expected::File),
        ("commondir", sealed::Expected::File),
        ("config.worktree", sealed::Expected::File),
        ("info", sealed::Expected::Dir),
        ("gitdir", sealed::Expected::File),
    ] {
        ro_bind_if_exists(namespace, scope, Path::new(name), expected, bound, extra)?;
    }
    bind_git_dir_hooks(namespace, scope, bound, extra)?;
    ro_bind_worktree_entries(namespace, scope, bound, extra)?;
    bind_modules(
        namespace,
        scope,
        Path::new("modules"),
        bound,
        extra,
        treated,
    )?;
    Ok(())
}

fn bind_nested_git_dir(
    namespace: &mut Namespace,
    parent: BindScope<'_>,
    rel: &Path,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
    treated: &mut std::collections::BTreeSet<PathBuf>,
) -> std::io::Result<()> {
    let host = parent.host.join(rel);
    if !treated.insert(host.clone()) {
        return Ok(());
    }
    self_bind_parent_chain(namespace, parent, rel, bound, extra)?;
    let shown = parent.shown.join(rel);
    let rest_base = parent.rest_base.join(rel);
    let scope = BindScope {
        host: &host,
        shown: &shown,
        within: parent.within,
        rest_base: &rest_base,
    };
    self_bind_dir(namespace, scope, bound, extra)?;
    bind_git_dir_leaves(namespace, scope, bound, extra, treated)?;
    Ok(())
}

fn bind_modules(
    namespace: &mut Namespace,
    parent: BindScope<'_>,
    rel_dir: &Path,
    bound: &mut std::collections::BTreeSet<PathBuf>,
    extra: &mut Vec<sealed::Beneath>,
    treated: &mut std::collections::BTreeSet<PathBuf>,
) -> std::io::Result<()> {
    for name in sorted_child_dirs(&parent.host.join(rel_dir))? {
        let child_rel = rel_dir.join(&name);
        let config_rel = child_rel.join("config");
        if path_exists(&parent.host.join(&config_rel))? {
            bind_nested_git_dir(namespace, parent, &child_rel, bound, extra, treated)?;
        } else {
            bind_modules(namespace, parent, &child_rel, bound, extra, treated)?;
        }
    }
    Ok(())
}

pub(super) fn git_direction_mounts(
    namespace: &mut Namespace,
    common: &Path,
    seen: &Path,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    let scope = BindScope {
        host: common,
        shown: seen,
        within: common,
        rest_base: Path::new(""),
    };
    let mut bound = std::collections::BTreeSet::new();
    let mut treated = std::collections::BTreeSet::new();
    for (name, expected) in [
        ("commondir", sealed::Expected::File),
        ("config.worktree", sealed::Expected::File),
        ("info", sealed::Expected::Dir),
        ("gitdir", sealed::Expected::File),
    ] {
        ro_bind_if_exists(
            namespace,
            scope,
            Path::new(name),
            expected,
            &mut bound,
            extra,
        )?;
    }
    ro_bind_worktree_entries(namespace, scope, &mut bound, extra)?;
    bind_modules(
        namespace,
        scope,
        Path::new("modules"),
        &mut bound,
        extra,
        &mut treated,
    )?;
    Ok(())
}

fn discover_nested_git(sealed: &Sealed, worktree: &Path) -> std::io::Result<Vec<PathBuf>> {
    match sealed.git() {
        Some(git) if worktree.join(".git").symlink_metadata().is_ok() => {
            crate::hands::git::nested_git_entries(
                worktree,
                git.dir().path(),
                git.common().path(),
                crate::hands::git::GitPinTrust::Namespace,
            )
            .map_err(std::io::Error::other)
        }
        _ => Ok(Vec::new()),
    }
}

fn is_top_git_module_or_worktree(rel: &Path) -> bool {
    let mut components = rel.components();
    if components.next() != Some(std::path::Component::Normal(std::ffi::OsStr::new(".git"))) {
        return false;
    }
    matches!(
        components.next(),
        Some(std::path::Component::Normal(name))
            if name == "modules" || name == "worktrees"
    )
}

pub(super) fn nested_git_mounts(
    namespace: &mut Namespace,
    sealed: &Sealed,
    workdir: &Path,
    extra: &mut Vec<sealed::Beneath>,
) -> std::io::Result<()> {
    let worktree = sealed.worktree_path();
    let nested = discover_nested_git(sealed, worktree)?;
    if nested.is_empty() {
        return Ok(());
    }
    let scope = BindScope {
        host: worktree,
        shown: workdir,
        within: worktree,
        rest_base: Path::new(""),
    };
    let mut bound = std::collections::BTreeSet::new();
    let dot_git = worktree.join(".git");
    if std::fs::symlink_metadata(&dot_git).is_ok() {
        bound.insert(dot_git);
    }
    let mut treated = std::collections::BTreeSet::new();
    for path in nested {
        let Ok(rel) = path.strip_prefix(worktree) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_dir() {
            bind_nested_git_dir(namespace, scope, rel, &mut bound, extra, &mut treated)?;
        } else if meta.file_type().is_file() {
            self_bind_parent_chain(namespace, scope, rel, &mut bound, extra)?;
            let target = workdir.join(rel);
            namespace.mount(Mount::RoBind, &path, &namespace_path(&target));
            extra.push(sealed::Beneath {
                host: path.clone(),
                within: worktree.to_path_buf(),
                rest: rel.to_path_buf(),
                expected: sealed::Expected::File,
            });
            let bytes = std::fs::read(&path)?;
            let Some(gitdir) = crate::hands::snapshot::parse_gitfile_target(
                path.parent().unwrap_or(&path),
                &bytes,
            ) else {
                continue;
            };
            let Ok(canonical) = std::fs::canonicalize(gitdir) else {
                continue;
            };
            if !canonical.is_dir() || !canonical.starts_with(worktree) {
                continue;
            }
            let Ok(rel_target) = canonical.strip_prefix(worktree) else {
                continue;
            };
            if rel_target == Path::new(".git") || is_top_git_module_or_worktree(rel_target) {
                continue;
            }
            bind_nested_git_dir(
                namespace,
                scope,
                rel_target,
                &mut bound,
                extra,
                &mut treated,
            )?;
        }
    }
    Ok(())
}
