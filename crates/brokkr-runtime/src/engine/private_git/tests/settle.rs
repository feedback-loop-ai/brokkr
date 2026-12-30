//! How a sequence settles its private store when it does not succeed: a
//! gate-only move while a step is unsettled, a gate defect whose store the
//! runner cannot take back, the kept notice joined onto a step's stderr,
//! and the store a gate alone moved.

use super::*;

const BRANCH: &str = "refs/heads/brokkr/entry-1";

/// A staged engine whose private branch the seat moved by one commit: the
/// fixture, the engine, the store path, and the seat's commit.
fn moved_store(label: &str) -> (LinkedFixture, Engine, PathBuf, String) {
    let fx = LinkedFixture::new();
    let (eng, path) = fx.stage_engine(label, &format!("run-{label}"), BranchPolicy::RequireBranch);
    let wt_store = path.join("worktrees/wt-a");
    commit_in_wt_store(&fx.wt_a, &wt_store, "base.txt", label);
    let tip = git_ok(&wt_store, &["rev-parse", "HEAD"]);
    (fx, eng, path, tip)
}

fn unsettled_notice(fx: &LinkedFixture, path: &Path) -> String {
    KeptStore::Unreclaimed {
        problem: StoreError::UnsettledAttempt,
        path: path.to_path_buf(),
        reference: BRANCH.into(),
        alternates: fx.main.join(".git/objects").display().to_string(),
        cause: "the attempt's processes were not proven settled, so reclaim was skipped to avoid \
                mutating a store a live child may still hold open"
            .into(),
    }
    .to_string()
}

#[test]
fn an_unsettled_gate_only_move_keeps_the_store_unreclaimed_and_tells_the_step() {
    let (fx, mut eng, path, tip) = moved_store("gate-unsettled");
    eng.attempt.stderr.active = Some("gate said\n".into());

    let refused = eng.promote_sequence_private_git(true, false).unwrap_err();

    assert_eq!(
        refused,
        SequencePrivateGitError::GateMovedHead {
            moved: MovedHead {
                head_at_start: Some(fx.base_oid.clone()),
                head_at_end: Some(tip),
            }
        }
    );
    let told = format!("gate said\n{}", unsettled_notice(&fx, &path));
    assert_eq!(eng.attempt.stderr.active.as_deref(), Some(told.as_str()));
    assert!(path.join("worktrees/wt-a/index").is_file());
    assert_eq!(git_ok(&fx.main, &["rev-parse", BRANCH]), fx.base_oid);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_kept_notice_joins_a_steps_stderr_on_a_line_of_its_own() {
    let fx = LinkedFixture::new();
    let mut eng = fx.boxed_engine(&fx.wt_a, &fx.root.join("notice.db"), "notice");
    for (existing, told) in [
        (None, "kept"),
        (Some(""), "kept"),
        (Some("said"), "said\nkept"),
        (Some("said\n"), "said\nkept"),
    ] {
        eng.attempt.stderr.active = existing.map(str::to_string);
        eng.append_kept_notice_to_stderr("kept");
        assert_eq!(
            eng.attempt.stderr.active.as_deref(),
            Some(told),
            "{existing:?}"
        );
    }
}

#[test]
fn a_gate_defect_store_the_runner_cannot_take_back_keeps_its_branch_name() {
    let (fx, mut eng, path, tip) = moved_store("defect-unreclaimed");
    std::fs::rename(&path, fx.root.join("taken")).unwrap();
    std::fs::create_dir(&path).unwrap();

    let kept = *eng.settle_gate_defect_private_git(Some(tip), true).unwrap();

    let KeptStore::Unreclaimed {
        problem,
        path: kept_path,
        reference,
        ..
    } = kept
    else {
        panic!("expected an unreclaimed store, got {kept:?}");
    };
    assert_eq!(problem, GateDefectKeep::PriorWorkCommitted);
    assert_eq!(
        (kept_path.as_path(), reference.as_str()),
        (path.as_path(), BRANCH)
    );
    assert!(eng.attempt.private_git.is_none());
    std::fs::remove_dir(path).unwrap();
}

#[test]
fn a_store_only_a_gate_moved_is_discarded_and_an_unmoved_one_promotes_nothing() {
    let (fx, mut eng, path, _) = moved_store("gate-moved");
    let mut reason = String::from("step failed");
    eng.settle_non_success_sequence_private_git(false, true, &mut reason);
    assert_eq!(reason, "step failed");
    assert!(eng.attempt.private_git.is_none());
    assert!(!path.exists());
    assert_eq!(git_ok(&fx.main, &["rev-parse", BRANCH]), fx.base_oid);

    let (mut idle, path) = fx.stage_engine("idle", "run-idle", BranchPolicy::RequireBranch);
    idle.settle_non_success_sequence_private_git(false, true, &mut reason);
    assert_eq!(reason, "step failed");
    assert!(idle.attempt.private_git.is_none());
    assert!(!path.exists());
}

#[test]
fn an_unsettled_step_joins_the_kept_notice_onto_its_reason() {
    let (fx, mut eng, path, _) = moved_store("step-unsettled");
    let mut reason = String::from("step failed");
    eng.settle_non_success_sequence_private_git(true, false, &mut reason);
    assert_eq!(
        reason,
        format!("step failed; {}", unsettled_notice(&fx, &path))
    );
    std::fs::remove_dir_all(path).unwrap();
}
