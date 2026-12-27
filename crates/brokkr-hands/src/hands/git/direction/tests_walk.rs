use super::*;
use std::os::unix::fs::symlink;

use super::super::super::answers::{Ignored, IndexStage};

#[test]
fn slice_b_walk_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    // is_hfs_ignorable & is_dot_git_alias: all remaining Unicode ranges + invalid UTF-8.
    for ch in ['\u{2060}', '\u{206A}', '\u{FE00}', '\u{E0100}'] {
        let name = format!(".g{ch}it");
        assert!(is_dot_git_alias(OsStr::new(&name)));
    }
    assert!(!is_dot_git_alias(OsStr::from_bytes(b".git\xff")));

    // git_entry_is_usable: HEAD is symlink (true) and HEAD is directory (false).
    let usable_git = root.join("usable/.git");
    std::fs::create_dir_all(&usable_git).unwrap();
    let head_target = root.join("head_file");
    std::fs::write(&head_target, "ref: refs/heads/main\n").unwrap();
    symlink(&head_target, usable_git.join("HEAD")).unwrap();
    assert!(git_entry_is_usable(&usable_git));

    let dir_head_git = root.join("dir_head/.git");
    std::fs::create_dir_all(dir_head_git.join("HEAD")).unwrap();
    assert!(!git_entry_is_usable(&dir_head_git));

    // record_nested_route: non-ELOOP resolve error (ENAMETOOLONG).
    let mut observer = Observer::new(None);
    let too_long = root.join("a".repeat(300));
    assert!(record_nested_route(&mut observer, &too_long, &root, 0).is_err());

    // Walker unit checks: add_nested_region on non-git entry, enter_directory skipping region.dirs
    // and duplicate scope insert, visit_entry on "/", missing path, path outside ctx.top,
    // and open_region without answers.
    let top = root.join("top");
    let custom_git = top.join("custom_git");
    let sub = top.join("sub");
    let outside = root.join("outside");
    std::fs::create_dir_all(&custom_git).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let ctx = WalkContext {
        git: GitEnvironment::capture(),
        trust: GitPinTrust::Namespace,
        operated_top: top.clone(),
        operated_git: custom_git.clone(),
        operated_common: custom_git.clone(),
    };
    let region = RegionArm {
        top: top.clone(),
        git_dir: custom_git.clone(),
        common_dir: custom_git.clone(),
        order: 0,
        worktree: top.clone(),
    };
    let mut walker = Walker::new(
        Some(&mut observer),
        &ctx,
        vec![region.clone()],
        BTreeMap::new(),
    );
    let mut pending = Vec::new();

    // open_region with no entry in self.answers.
    walker.open_region(&region, &mut pending).unwrap();

    // add_nested_region when resolve_nested_git returns Ok(None).
    walker
        .add_nested_region(&root.join("nonexistent_git"), &sub, &mut pending)
        .unwrap();

    let rctx = Rc::new(RegionCtx {
        top: top.clone(),
        dirs: [custom_git.clone(), custom_git.clone()],
    });
    // enter_directory skips region.dirs.
    walker
        .enter_directory(&custom_git, &rctx, &mut pending)
        .unwrap();
    // enter_directory twice hits scope.insert == false.
    walker.enter_directory(&sub, &rctx, &mut pending).unwrap();
    walker.enter_directory(&sub, &rctx, &mut pending).unwrap();

    // visit_entry: "/" (no file_name/parent), missing path, directory outside ctx.top.
    for path in [PathBuf::from("/"), root.join("gone"), outside] {
        let visit = Visit {
            path,
            region: Rc::clone(&rctx),
        };
        walker.visit_entry(&visit, &mut pending).unwrap();
    }

    // directory_entered: exact match, prefix without '/', prefix with '/'.
    let mut tracked = BTreeSet::new();
    tracked.insert(b"exact".to_vec());
    tracked.insert(b"foobar".to_vec());
    tracked.insert(b"dir/file".to_vec());
    let mut ignored = BTreeSet::new();
    ignored.insert(b"exact".to_vec());
    ignored.insert(b"foo".to_vec());
    ignored.insert(b"dir".to_vec());
    let answers = DataAnswers {
        stage: IndexStage {
            gitlinks: BTreeSet::new(),
            tracked,
        },
        ignored: Ignored(ignored),
    };
    assert!(directory_entered(&answers, b"exact"));
    assert!(!directory_entered(&answers, b"foo"));
    assert!(directory_entered(&answers, b"dir"));
}
