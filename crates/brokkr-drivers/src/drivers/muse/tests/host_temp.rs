//! A start without `scratch_dir` stages the private HOME under the host's
//! temporary root, outside the worktree (decision 0173 addendum).

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use serde_json::json;

use super::super::launch;
use super::round12::StageFixture;

#[test]
fn an_absent_scratch_dir_stages_outside_the_worktree_and_cleans_up() {
    let fx = StageFixture::new();
    let (_, plan) = fx.plan("muse", &json!({"workdir": &fx.workspace}));
    let stage = plan.home.path().to_path_buf();
    let root = Path::new("/tmp").canonicalize().unwrap();
    assert_eq!(stage.parent(), Some(root.as_path()));
    let name = stage.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("brokkr-muse-"), "{name}");
    let mode = fs::metadata(&stage).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    assert_eq!(plan.env["HOME"], stage.as_os_str());
    plan.verify_stage().unwrap();
    drop(plan);
    assert!(!stage.exists(), "the private stage is removed on drop");
    assert!(
        fs::read_dir(&fx.workspace).unwrap().next().is_none(),
        "nothing may be written to the worktree"
    );
}

#[test]
fn a_replaced_private_stage_refuses_and_is_left_in_place() {
    let fx = StageFixture::new();
    let input = json!({"workdir": &fx.workspace});
    for linked in [false, true] {
        let (_, plan) = fx.plan("muse", &input);
        let stage = plan.home.path().to_path_buf();
        let moved = stage.with_extension("moved");
        fs::rename(&stage, &moved).unwrap();
        if linked {
            symlink(&moved, &stage).unwrap();
        } else {
            fs::create_dir(&stage).unwrap();
        }
        let refused = plan.verify_stage();
        drop(plan);
        let kept = fs::symlink_metadata(&stage).is_ok();
        let emptied = fs::read_dir(&moved).unwrap().next().is_none();
        let _ = fs::remove_file(&stage).or_else(|_| fs::remove_dir(&stage));
        fs::remove_dir_all(&moved).unwrap();
        assert!(matches!(refused, Err(launch::Error::ScratchEscape)));
        assert!(kept, "a replacement is not ours to remove");
        assert!(emptied, "the held stage is still cleared");
    }
}
