//! Git's own answer to whether a path under a bundle is ignored (#908),
//! split from `places.rs` so that file stays within its ceiling (decision
//! 0071 ruling 4).

use std::path::Path;

use brokkr_hands::hands::{bounded_output, git_command_for, GitPinTrust, GitPins, HandsBoundary};

use super::{SkipError, GIT};

/// Whether `dir` has a `.git` entry at itself or an ancestor: the one
/// question that tells a bundle outside any git work tree, which asks git
/// nothing, from one whose answer must be read (#908).
fn stands_in_git(dir: &Path) -> bool {
    dir.ancestors()
        .any(|at| at.join(GIT).symlink_metadata().is_ok())
}

/// Git's own answer to whether `rel` under `dir` is ignored (#908):
/// `git check-ignore` for the repository the bundle stands in, so
/// `.gitignore`, `.git/info/exclude` and a global exclude rule alike are
/// git's rules, never a copy of them. `rel` is the entry's full relative
/// path, so a tree ignored at any depth is judged, not only the first
/// component. It is passed to git as `./<rel>`, so git judges the literal
/// name the walk named and never a pathspec (#908).
///
/// A bundle outside a git work tree answers "not ignored": it skips only
/// [`GIT`]. A `.git` stands above the bundle but git cannot answer for it:
/// that refusal is by name, with git's own stderr, never read as "nothing
/// is ignored" or "everything is".
///
/// The house's one asker: the hands placement check asks it too, of a
/// worktree and its temporary directory's path in it, before any session
/// tree is made there (brokkr-cli `hands`, #1091 ar3).
pub fn git_ignored(dir: &Path, rel: &str) -> Result<bool, SkipError> {
    git_ignored_under(dir, rel, HandsBoundary::Namespace)
}

/// [`git_ignored`] scoped to `boundary`: adds `-c safe.directory=<exact_worktree>`
/// ONLY under [`HandsBoundary::Container`] so differently owned container
/// checkouts do not fail with dubious-ownership errors while `namespace` mode
/// keeps full Git ownership verification (#1570).
pub(crate) fn git_ignored_under(
    dir: &Path,
    rel: &str,
    boundary: HandsBoundary,
) -> Result<bool, SkipError> {
    // A directory that is no longer there has no repository to ask: the
    // read that follows names it missing, as it always did, rather than
    // asking git about a bundle that does not stand.
    if !dir.exists() {
        return Ok(false);
    }
    // A directory with no `.git` at it or above it stands in no work tree,
    // so there is no question to ask and it skips only `.git`, as it did
    // before #908. A path that is not a directory is still asked, so git's
    // own refusal names it rather than being read as "not ignored".
    if dir.is_dir() && !stands_in_git(dir) {
        return Ok(false);
    }
    // Run git in the bundle, as the house's other git calls do, with the
    // shared pinned invocation. A bundle whose directory cannot be entered is
    // a spawn failure, refused by name rather than read as "nothing is
    // ignored"; a refused repository pin refuses the same way.
    let trust = GitPinTrust::from(boundary);
    let pins = GitPins::resolve(dir, trust)?;
    // A resolved repository with no worktree toplevel (Git's own metadata
    // directory or a bare repository) stands outside any work tree: pin as a
    // bundle outside a work tree without asking `check-ignore`. Asking
    // `rev-parse --is-inside-work-tree` through pinned `--git-dir` +
    // `GIT_COMMON_DIR` would report `true` even inside `.git/`.
    if pins.is_repository() && pins.toplevel().is_none() {
        return Ok(false);
    }
    let run = |args: &[&str]| -> Result<std::process::Output, SkipError> {
        bounded_output(git_command_for(&pins, trust).args(args))
            .map_err(std::io::Error::from)
            .map_err(|error| SkipError::Git {
                bundle: dir.to_path_buf(),
                kind: Some(error.kind()),
                detail: error.to_string(),
            })
    };
    // Git's own test for the question. A repository git cannot read is a
    // refusal by name carrying git's stderr.
    let inside = run(&["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() {
        return Err(SkipError::Git {
            bundle: dir.to_path_buf(),
            detail: git_refusal(&inside, "rev-parse"),
            kind: None,
        });
    }
    // Git reads a bare relative operand as a pathspec, and `--` ends
    // options without making it literal: a `:`-leading name is pathspec
    // magic, so git would judge a different path than the walk named.
    // Prefixing `./` judges the literal name relative to the bundle git
    // already runs in (`--literal-pathspecs` and `--stdin` are no help,
    // and check-ignore expands no glob) (#908).
    //
    // A bundle whose own root git ignores stands outside the repository's
    // tracked content: it is judged as a bundle outside any work tree, so
    // it skips only `.git` and nothing inside it is skipped as ignored
    // (operator, 2026-11-01, #908). Asked first, as `.`, the bundle itself.
    if check_ignore(dir, &run, ".")? {
        return Ok(false);
    }
    check_ignore(dir, &run, &format!("./{rel}"))
}

/// `git check-ignore --quiet -- <operand>` in `dir`: 0 is ignored, 1 is
/// not, and any other answer is a refusal by name with git's own words.
fn check_ignore(
    dir: &Path,
    run: &dyn Fn(&[&str]) -> Result<std::process::Output, SkipError>,
    operand: &str,
) -> Result<bool, SkipError> {
    let checked = run(&["check-ignore", "--quiet", "--", operand])?;
    match checked.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(SkipError::Git {
            bundle: dir.to_path_buf(),
            detail: git_refusal(&checked, "check-ignore"),
            kind: None,
        }),
    }
}

/// Git's own words for an answer it could not give (#908): its status and
/// stderr, so the refusal names what git said rather than guessing.
pub(super) fn git_refusal(output: &std::process::Output, verb: &str) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        format!("git {verb} answered {}", output.status)
    } else {
        format!("git {verb} answered {}: {stderr}", output.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn git_ignored_returns_false_outside_work_tree() {
        let dir = tempfile::tempdir().unwrap();
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        let bare = Command::new("git")
            .args(["config", "core.bare", "true"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(bare.success());
        assert!(!git_ignored(&dir.path().join(".git"), "config").unwrap());
    }
}
