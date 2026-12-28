//! Every read of a worktree whose files stall Git ends at the question
//! deadline as an unread one, after one wait, and none needs a namespace.

use super::*;
use brokkr_hands::hands::corpus::{
    fifo, stall_alternate_chain, stall_alternates, stall_branch, stall_included_config, stalled,
};
use brokkr_hands::hands::{CanonicalPath, Unanswered};

const NAMESPACE: HandsBoundary = HandsBoundary::Namespace;

fn repository() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git_commit(&repo, "base");
    (dir, repo)
}

fn no_answer<T>(repo: &Path) -> Result<T, GitPinError> {
    Err(GitPinError::Unanswered {
        repository: CanonicalPath::of(repo).unwrap(),
        cause: Unanswered::Deadline,
    })
}

/// Mutation: `resolve_pinned_checkout` calling an unanswered pin refused.
#[test]
fn an_included_fifo_leaves_every_unpinned_read_unanswered() {
    crate::engine::tests::own_engine!();
    let (_dir, repo) = repository();
    stall_included_config(&repo);
    let trust = GitTrust::Ownership;
    assert_eq!(
        stalled(|| git_head_scoped(&repo, trust)),
        (no_answer(&repo), 1)
    );
    assert_eq!(stalled(|| git_head(&repo)), (None, 1));
    assert_eq!(
        stalled(|| read_tree_pinned(&repo, NAMESPACE, None)),
        (TreeReading::Unrun, 1)
    );
    assert_eq!(
        stalled(|| git_candidate_scoped(&repo, trust)),
        (GitCandidate::Unanswered(Unanswered::Deadline), 1)
    );
    let (guard, waited) = stalled(|| git_dirs_for_ro_guard(&repo));
    let error = guard.unwrap_err().to_string();
    assert!(
        error.contains("git question reached its deadline"),
        "{error}"
    );
    assert_eq!(waited, 1);
}

/// A FIFO at `alternates` is told from a stalled Git, which is not asked.
/// Mutation: `refuse_irregular_alternates` answering `Ok(())`.
#[test]
fn a_fifo_for_alternates_refuses_every_unpinned_read_unasked() {
    crate::engine::tests::own_engine!();
    let (_dir, repo) = repository();
    stall_alternates(&repo);
    let trust = GitTrust::Ownership;
    let (head, waited) = stalled(|| git_head_scoped(&repo, trust));
    let error = head.unwrap_err().to_string();
    assert!(error.contains("objects/info/alternates"), "{error}");
    assert_eq!(waited, 0);
    assert_eq!(
        stalled(|| read_tree_pinned(&repo, NAMESPACE, None)),
        (TreeReading::Refused, 0)
    );
    assert_eq!(
        stalled(|| git_candidate_scoped(&repo, trust)),
        (GitCandidate::UnreadableTree, 0)
    );
}

/// Mutation: `git_candidate_scoped` or `git_candidate_pinned` probing for a
/// missing candidate after an unanswered read, which waits again, or
/// `unread_candidate` dropping the cause.
#[test]
fn a_stalled_branch_leaves_the_head_and_candidate_unread_after_one_wait() {
    crate::engine::tests::own_engine!();
    let (_dir, repo) = repository();
    let trust = GitTrust::Ownership;
    let pinned = resolve_pinned_checkout(&repo, trust).unwrap();
    stall_branch(&repo);
    assert_eq!(
        stalled(|| git_head_scoped(&repo, trust)),
        (no_answer(&repo), 1)
    );
    assert_eq!(
        stalled(|| git_head_pinned_trust(&repo, trust, &pinned)),
        (no_answer(&repo), 1)
    );
    let unanswered = (GitCandidate::Unanswered(Unanswered::Deadline), 1);
    assert_eq!(stalled(|| git_candidate_scoped(&repo, trust)), unanswered);
    assert_eq!(
        stalled(|| git_candidate_pinned(&repo, trust, &pinned)),
        unanswered
    );
    let missing = (MissingCandidateProbe::Unreadable, 1);
    assert_eq!(stalled(|| probe_missing_candidate(&repo, trust)), missing);
    assert_eq!(
        stalled(|| probe_missing_candidate_pinned(&repo, trust, &pinned)),
        missing
    );
}

/// The index stalls the preflight's listing, and an alternate of the
/// alternate stalls the status after it. Mutation: either answering
/// `Refused`, which says Git ran.
#[test]
fn a_stall_past_the_pin_leaves_the_tree_unrun() {
    crate::engine::tests::own_engine!();
    let (_dir, repo) = repository();
    let trust = GitTrust::Ownership;
    let pinned = resolve_pinned_checkout(&repo, trust).unwrap();
    let read = || read_tree_pinned(&repo, NAMESPACE, Some(&pinned));
    assert_eq!(read(), TreeReading::Clean);
    let index = repo.join(".git/index");
    let kept = repo.join(".git/index.kept");
    std::fs::rename(&index, &kept).unwrap();
    fifo(&index, 0o600);
    assert_eq!(stalled(read), (TreeReading::Unrun, 1));
    std::fs::rename(&kept, &index).unwrap();
    stall_alternate_chain(&repo);
    assert_eq!(stalled(read), (TreeReading::Unrun, 1));
}
