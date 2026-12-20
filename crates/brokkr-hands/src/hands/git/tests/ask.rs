use super::*;
use crate::hands::git::corpus::{Layout, Refusal};
use crate::hands::namespace::workspace::GitArmRefusal;
use std::cell::RefCell;
use std::fs;

fn file<'a>(git: &'a GitEnvironment, path: &'a Path) -> Invocation<'a> {
    Invocation::File {
        git,
        path,
        listing: Listing::OwnFile,
    }
}

#[test]
fn answers_are_whole_and_only_a_success_can_supply_them() {
    let limits = Limits::PRODUCTION;
    assert_eq!(limits.deadline, Duration::from_secs(120));
    assert_eq!(limits.answer_bound, 67_108_864);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "[sample]\n key = text\n").unwrap();
    let mut git = GitEnvironment::capture();
    let invocation = file(&git, &path);
    let answer = b"sample.key\ntext\0";
    let at = Limits {
        answer_bound: answer.len(),
        ..limits
    };
    assert_eq!(
        ask_with(&invocation, at, launch_question),
        ConfigListing::parse(answer, Listing::OwnFile).map_err(Unanswered::Malformed)
    );
    let short = Limits {
        answer_bound: answer.len() - 1,
        ..limits
    };
    assert_eq!(
        ask_with(&invocation, short, launch_question),
        Err(Unanswered::OverBound)
    );
    let read = fs::File::open(dir.path()).unwrap();
    let failed = read_answer(read, limits.answer_bound).unwrap_err();
    assert_eq!(
        ask_with(&invocation, limits, |_, _| failed),
        Err(Unanswered::ReadFailed(io::ErrorKind::IsADirectory))
    );
    let nonzero = Ran::Exited {
        status: ExitStatusKind::Code(128),
        stdout: answer.to_vec(),
        first_line: Some("partial".into()),
    };
    assert_eq!(
        ask_with(&invocation, limits, |_, _| nonzero),
        Err(Unanswered::Failed(ExitStatusKind::Code(128)))
    );
    let unsettled = Ran::Unsettled(Unsettled::Stderr);
    assert_eq!(
        ask_with(&invocation, limits, |_, _| unsettled),
        Err(Unanswered::Unsettled(Unsettled::Stderr))
    );
    assert_eq!(
        diagnostic(b"first\nsecond\n".as_slice()),
        Ok(Some("first".into()))
    );
    git.program = dir.path().join("absent").into_os_string();
    assert_eq!(
        ask_with(&file(&git, &path), limits, launch_question),
        Err(Unanswered::NotStarted(io::ErrorKind::NotFound))
    );
}

#[test]
fn a_killed_git_retains_its_signal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    rustix::fs::mkfifoat(rustix::fs::CWD, &path, rustix::fs::Mode::RUSR).unwrap();
    let git = GitEnvironment::capture();
    let result = ask_with(&file(&git, &path), Limits::PRODUCTION, |invocation, _| {
        let launched = Launched::spawn(&mut engine_argv(invocation)).unwrap();
        let status = launched.end().unwrap();
        Ran::Exited {
            status: status.into(),
            stdout: Vec::new(),
            first_line: None,
        }
    });
    assert_eq!(
        result,
        Err(Unanswered::Failed(ExitStatusKind::Signal(libc::SIGKILL)))
    );
}

#[test]
fn own_config_enable_cannot_be_masked_by_an_include() {
    let f = Layout::Refusal(Refusal::Masked { linked: false }).build();
    let config = f.repo.join(".git/config");
    assert!(config_file_enables_worktree_config(&config).unwrap());
    for (value, expected) in [("", true), (" =", false)] {
        fs::write(
            &config,
            format!("[extensions]\n worktreeConfig{value}\n[include]\n path = mask.cfg\n"),
        )
        .unwrap();
        assert_eq!(
            config_file_enables_worktree_config(&config).unwrap(),
            expected
        );
    }
    fs::write(
        config.with_file_name("mask.cfg"),
        "[extensions]\n worktreeConfig = yes\n",
    )
    .unwrap();
    assert!(config_file_enables_worktree_config(&config).unwrap());
}

#[test]
fn file_deadlines_identify_the_listing_and_stop_at_first_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    fs::write(&config, "[include]\n path = fifo\n").unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, root.join("fifo"), rustix::fs::Mode::RUSR).unwrap();
    for (failed, expected) in [
        (Listing::OwnFile, vec![Listing::OwnFile]),
        (
            Listing::IncludingFile,
            vec![Listing::OwnFile, Listing::IncludingFile],
        ),
    ] {
        let seen = RefCell::new(Vec::new());
        let error = check_file_with(&config, |invocation, limits| {
            seen.borrow_mut().push(invocation.listing());
            if failed == Listing::OwnFile {
                Ran::Deadline
            } else {
                launch_question(
                    invocation,
                    Limits {
                        deadline: Duration::from_millis(500),
                        ..limits
                    },
                )
            }
        })
        .unwrap_err();
        assert_eq!(seen.into_inner(), expected);
        assert_eq!(
            error.get_ref().unwrap().downcast_ref::<GitArmRefusal>(),
            Some(&GitArmRefusal::ConfigUnanswered {
                path: config.clone(),
                listing: failed,
                cause: Unanswered::Deadline
            })
        );
    }
}
