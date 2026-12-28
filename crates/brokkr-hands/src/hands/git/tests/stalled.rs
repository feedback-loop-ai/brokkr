//! A repository whose files stall Git: every read of it ends at the
//! question deadline, refuses with that cause, and is waited on once. No
//! test here needs a namespace, and none waits production's deadline out.

use super::*;
use crate::hands::git::corpus::{
    stall_alternates, stall_included_config, stalled, Layout, Ordinary,
};
use crate::hands::{HandsBoundary, HandsSpec};

fn plain() -> corpus::Fixture {
    Layout::Ordinary(Ordinary::Plain).build()
}

fn unanswered(repo: &Path) -> GitPinError {
    GitPinError::unanswered(repo, Unanswered::Deadline)
}

const BOUNDARIES: [HandsBoundary; 2] = [HandsBoundary::Namespace, HandsBoundary::Container];

/// The unanswered question is neither "no repository" nor an absent
/// identity. Mutation: `git_answer` answering `Ok(None)` for any cause.
#[test]
fn an_included_fifo_leaves_the_git_directories_and_identity_unanswered() {
    let f = plain();
    stall_included_config(&f.repo);
    for boundary in BOUNDARIES {
        assert_eq!(
            stalled(|| git_dirs_for(&f.repo, boundary)),
            (Err(unanswered(&f.repo)), 1),
            "{boundary:?}"
        );
    }
    let boundary = HandsBoundary::Namespace;
    assert_eq!(
        stalled(|| git_identity_for(&f.repo, boundary)),
        (Err(unanswered(&f.repo)), 1)
    );
    let (facts, waited) = stalled(|| git_facts_for(&f.repo, boundary));
    assert_eq!((facts, waited), (Err(unanswered(&f.repo)), 1));
    assert_eq!(
        unanswered(&f.repo).to_string(),
        format!(
            "git gave no answer at '{}': git question reached its deadline",
            f.repo.display()
        )
    );
}

/// Every resolver of a pin, and the toplevel over it, refuses alike.
/// Mutation: `resolve_with` reading an unanswered question as no answer.
#[test]
fn an_included_fifo_refuses_every_pin_after_one_wait() {
    let f = plain();
    stall_included_config(&f.repo);
    for trust in [GitPinTrust::Namespace, GitPinTrust::Container] {
        assert_eq!(
            stalled(|| GitPins::resolve(&f.repo, trust)),
            (Err(unanswered(&f.repo)), 1),
            "{trust:?}"
        );
    }
    assert_eq!(
        stalled(|| toplevel(&f.repo)),
        (Err(ToplevelError::Pin(unanswered(&f.repo))), 1)
    );
    let metadata = f.repo.join(".git");
    assert_eq!(
        stalled(|| GitPins::resolve_explicit_bare(&metadata, GitPinTrust::Namespace)),
        (Err(unanswered(&metadata)), 1)
    );
}

/// A Git from 2.56 opens the alternates in every `rev-parse`; an earlier
/// one would answer here, so only the check before Git refuses on both.
/// Mutation: `refuse_irregular_alternates` answering `Ok(())`.
#[test]
fn a_fifo_for_alternates_refuses_before_git_is_asked() {
    let f = plain();
    let alternates = stall_alternates(&f.repo);
    let told = format!(
        "'{}': direction file is not a regular file",
        alternates.display()
    );
    let refused = |answer: (Result<(), String>, usize)| {
        let (Err(error), 0) = &answer else {
            panic!("{answer:?}");
        };
        assert!(error.contains(&told), "{error}\n{told}");
    };
    fn words<T>(answer: Result<T, GitPinError>) -> Result<(), String> {
        answer.map(drop).map_err(|error| error.to_string())
    }
    let below = f.repo.join("below");
    std::fs::create_dir(&below).unwrap();
    for boundary in BOUNDARIES {
        for at in [&f.repo, &below] {
            refused(stalled(|| words(git_dirs_for(at, boundary))));
        }
    }
    let trust = GitPinTrust::Namespace;
    refused(stalled(|| words(GitPins::resolve(&f.repo, trust))));
    let metadata = f.repo.join(".git");
    refused(stalled(|| {
        words(GitPins::resolve_explicit_bare(&metadata, trust))
    }));
}

/// A linked worktree's objects stand in its common directory.
/// Mutation: `refuse_irregular_alternates_at` reading the Git directory.
#[test]
fn a_fifo_for_alternates_refuses_a_linked_worktree_before_git_is_asked() {
    let f = plain();
    let linked = f.root.join("linked");
    let path = linked.to_str().unwrap();
    f.run(&f.repo, &["worktree", "add", "-q", "-b", "linked", path]);
    stall_alternates(&f.repo);
    let (answer, waited) = stalled(|| git_dirs_for(&linked, HandsBoundary::Namespace));
    let error = answer.unwrap_err().to_string();
    assert!(error.contains("objects/info/alternates"), "{error}");
    assert_eq!(waited, 0);
}

/// A reach sealed before its repository stalled is not confirmed by a Git
/// that no longer answers. Mutation: `git_answer` answering `Ok(None)`.
#[test]
fn an_unanswered_recheck_of_a_sealed_reach_is_not_a_clean_one() {
    let f = plain();
    let spec = HandsSpec::default();
    let facts = git_facts(&f.repo).unwrap();
    let sealed = crate::hands::sealed::seal(&spec, &f.root.join("home"), &f.repo, &facts, None);
    assert_eq!(crate::hands::drifted(&sealed, &spec, &f.repo), Ok(None));
    stall_included_config(&f.repo);
    for boundary in BOUNDARIES {
        assert_eq!(
            stalled(|| crate::hands::drifted_for(&sealed, &spec, &f.repo, boundary)),
            (Err(unanswered(&f.repo)), 1),
            "{boundary:?}"
        );
    }
}

/// The deadline also ends what the stalled Git started. Its answer is not
/// read before that tree is proved gone. Mutation: `run` skipping the end
/// of a tree whose deadline ran out.
#[test]
fn a_stalled_question_leaves_no_process_behind() {
    let f = plain();
    let pid = f.root.join("pid");
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!("sleep 600 & echo $! > '{}'; wait", pid.display()),
    ]);
    let (answer, waited) = stalled(|| bounded_output(&mut command));
    assert_eq!((answer.unwrap_err(), waited), (Unanswered::Deadline, 1));
    let sleeper = std::fs::read_to_string(&pid).unwrap();
    let alive = Command::new("kill")
        .args(["-0", sleeper.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!alive.success(), "{sleeper} outlived its question");
}
