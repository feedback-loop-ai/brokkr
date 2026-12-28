//! How a `.git` gitfile's target is read before any staging: a target that
//! is a file or is missing, a standalone git directory inside the
//! workspace, and a relative target spelled from `./`.

use std::fs;

use super::*;
use crate::hands::private_common::slice2_tests::{git_ok, LinkedPair};

struct Workspace {
    _dir: tempfile::TempDir,
    root: PathBuf,
    ws: PathBuf,
}

impl Workspace {
    fn pointing_at(name: &str) -> (Self, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let ws = root.join("ws");
        fs::create_dir(&ws).unwrap();
        let target = root.join(name);
        fs::write(ws.join(".git"), format!("gitdir: {}\n", target.display())).unwrap();
        (
            Self {
                _dir: dir,
                root,
                ws,
            },
            target,
        )
    }
}

fn facts(git_dir: Option<PathBuf>, common_dir: Option<PathBuf>) -> GitFacts {
    GitFacts {
        git_dir,
        common_dir,
        identity: Vec::new(),
    }
}

#[test]
fn a_gitfile_naming_a_regular_file_has_no_readable_commondir() {
    let (layout, target) = Workspace::pointing_at("plain-file");
    fs::write(&target, "not a git directory\n").unwrap();
    assert_eq!(
        detect_linked_scope(&layout.ws, &facts(None, None)).unwrap_err(),
        ScopeRefusal::MissingCommonDir {
            commondir: target.join("commondir"),
        }
    );
}

#[test]
fn a_gitfile_naming_a_missing_directory_is_malformed_whatever_git_reports() {
    let (layout, _) = Workspace::pointing_at("missing");
    let (one, other) = (layout.root.join("one"), layout.root.join("other"));
    for reported in [
        facts(None, None),
        facts(Some(one.clone()), Some(other)),
        facts(Some(one.clone()), Some(one)),
    ] {
        assert_eq!(
            detect_linked_scope(&layout.ws, &reported).unwrap_err(),
            ScopeRefusal::MalformedGitFile {
                workspace_git: layout.ws.join(".git"),
            }
        );
    }
}

#[test]
fn a_separate_git_dir_inside_the_workspace_is_standalone() {
    let (layout, _) = Workspace::pointing_at("unused");
    fs::remove_file(layout.ws.join(".git")).unwrap();
    let real = layout.ws.join(".realgit");
    let ws = layout.ws.to_str().unwrap();
    git_ok(
        &layout.root,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            real.to_str().unwrap(),
            ws,
        ],
    );
    assert_eq!(
        fs::read_to_string(layout.ws.join(".git")).unwrap().trim(),
        format!("gitdir: {}", real.display())
    );
    assert_eq!(
        detect_linked_scope(&layout.ws, &crate::hands::git_facts(&layout.ws).unwrap()),
        Ok(None)
    );
}

#[test]
fn a_relative_gitfile_spelled_from_cur_dir_is_a_linked_scope() {
    let pair = LinkedPair::new();
    let gitfile = pair.wt_a.join(".git");
    fs::write(&gitfile, "gitdir: ./../main/.git/worktrees/wt-a\n").unwrap();
    let reported = crate::hands::git_facts(&pair.wt_a).unwrap();
    let scope = detect_linked_scope(&pair.wt_a, &reported).unwrap().unwrap();
    assert_eq!(scope.workspace, pair.wt_a);
    assert_eq!(Some(scope.git_dir), reported.git_dir);
    assert_eq!(Some(scope.common_dir), reported.common_dir);
    assert!(same_path(
        &pair.scope.git_dir,
        &pair.main.join(".git/worktrees/wt-a")
    ));
}
