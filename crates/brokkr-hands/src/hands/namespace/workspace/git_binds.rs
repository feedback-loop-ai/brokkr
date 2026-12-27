//! Git directory mount helpers for the namespace workspace box: the bind
//! scope, read-only direction leaves and parent-chain self binds of the
//! operated repository's git and common directories (decision 0168; design
//! DD12).

use super::*;

#[derive(Clone)]
pub(super) struct BindScope {
    pub(super) host: PathBuf,
    pub(super) shown: PathBuf,
    pub(super) within: PathBuf,
    pub(super) rest_base: PathBuf,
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

fn ro_bind_if_exists(
    namespace: &mut Namespace,
    scope: &BindScope,
    rel: &Path,
    expected: sealed::Expected,
    state: &mut BindState<'_>,
) -> std::io::Result<()> {
    let host = scope.host.join(rel);
    if path_exists(&host)? {
        self_bind_parent_chain_parts(namespace, scope, rel, &mut state.bound, state.extra);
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
            let leaf_rel = wt_rel.join(leaf);
            let expected = sealed::Expected::File;
            ro_bind_if_exists(namespace, scope, &leaf_rel, expected, state)?;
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
        host: common.to_path_buf(),
        shown: seen.to_path_buf(),
        within: common.to_path_buf(),
        rest_base: PathBuf::new(),
    };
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_bind_parent_chain_skips_empty_rel_and_missing_parent_dir() {
        let dir = tempfile::tempdir().unwrap();
        let scope = BindScope {
            host: dir.path().to_path_buf(),
            shown: dir.path().to_path_buf(),
            within: dir.path().to_path_buf(),
            rest_base: PathBuf::new(),
        };
        let mut ns = Namespace::open(Profile::Workspace, false);
        let mut bound = std::collections::BTreeSet::new();
        let mut extra = Vec::new();
        self_bind_parent_chain_parts(&mut ns, &scope, Path::new(""), &mut bound, &mut extra);
        assert!(extra.is_empty());

        self_bind_parent_chain_parts(
            &mut ns,
            &scope,
            Path::new("missing/leaf"),
            &mut bound,
            &mut extra,
        );
        assert!(extra.is_empty());
    }
}
