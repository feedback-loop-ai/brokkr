//! The adversary's partial-clone lazy-fetch fixture shared by the anchor,
//! keep-refs, ledger and recovery-bundle regression tests: a repository whose
//! config promises a missing anchored commit from a repository-configured
//! transport program, in both the `ext::` and remote-helper alias variants.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "git_signed_fixture.rs"]
mod signed;

/// The two repository-configured transports that can run a host program when
/// Git lazily fetches a promised object during an engine read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LazyFetchVariant {
    /// `remote.o.url = ext::...` with `protocol.ext.allow = always`.
    Ext,
    /// `remote.o.vcs = zz` with `protocol.zz.allow = always` and an
    /// `alias.remote-zz` shell command, outside the `ext` protocol name.
    RemoteHelperAlias,
}

/// A partial-clone checkout whose HEAD commit object is missing, plus the
/// marker its repository-configured transport program would write.
pub(crate) struct LazyFetchFixture {
    pub(crate) repo: PathBuf,
    pub(crate) marker: PathBuf,
    pub(crate) deleted_commit: String,
}

/// Plant the adversarial layout under `root` and return its coordinates.
pub(crate) fn plant(
    root: &Path,
    name: &str,
    variant: LazyFetchVariant,
) -> LazyFetchFixture {
    let base = root.join(name);
    std::fs::create_dir_all(&base).unwrap();
    let repo = signed::base_repo(&base);
    let deleted_commit = signed::sign_branch(&repo);
    let object = repo
        .join(".git/objects")
        .join(&deleted_commit[..2])
        .join(&deleted_commit[2..]);
    std::fs::remove_file(&object).unwrap();
    let marker = base.join("lazy-fetch-marker");
    for (key, value) in [
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "o"),
        ("remote.o.promisor", "true"),
    ] {
        set_config(&repo, key, value);
    }
    match variant {
        LazyFetchVariant::Ext => {
            set_config(
                &repo,
                "remote.o.url",
                &format!("ext::sh -c touch% {}", marker.display()),
            );
            set_config(&repo, "protocol.ext.allow", "always");
        }
        LazyFetchVariant::RemoteHelperAlias => {
            set_config(&repo, "remote.o.url", "zz::x");
            set_config(&repo, "remote.o.vcs", "zz");
            set_config(&repo, "protocol.zz.allow", "always");
            set_config(
                &repo,
                "alias.remote-zz",
                &format!("!touch {}", marker.display()),
            );
        }
    }
    LazyFetchFixture {
        repo,
        marker,
        deleted_commit,
    }
}

fn set_config(repo: &Path, key: &str, value: &str) {
    let out = Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["config", key, value])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git config {key}={value}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
