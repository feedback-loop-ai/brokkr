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
        listing_with(&invocation, at, launch_question),
        ConfigListing::parse(answer, Listing::OwnFile).map_err(Unanswered::Malformed)
    );
    let short = Limits {
        answer_bound: answer.len() - 1,
        ..limits
    };
    assert_eq!(
        listing_with(&invocation, short, launch_question),
        Err(Unanswered::OverBound)
    );
    let read = fs::File::open(dir.path()).unwrap();
    let failed = read_answer(read, limits.answer_bound).unwrap_err();
    assert_eq!(
        listing_with(&invocation, limits, |_, _| failed),
        Err(Unanswered::ReadFailed(io::ErrorKind::IsADirectory))
    );
    let nonzero = Ran::Exited {
        status: ExitStatusKind::Code(128),
        stdout: answer.to_vec(),
        first_line: Some("partial".into()),
    };
    assert_eq!(
        listing_with(&invocation, limits, |_, _| nonzero),
        Err(Unanswered::Failed(ExitStatusKind::Code(128)))
    );
    let unsettled = Ran::Unsettled(Unsettled::Stderr);
    assert_eq!(
        listing_with(&invocation, limits, |_, _| unsettled),
        Err(Unanswered::Unsettled(Unsettled::Stderr))
    );
    assert_eq!(
        diagnostic(b"first\nsecond\n".as_slice()),
        Ok(Some("first".into()))
    );
    git.program = dir.path().join("absent").into_os_string();
    assert_eq!(
        listing_with(&file(&git, &path), limits, launch_question),
        Err(Unanswered::NotStarted(io::ErrorKind::NotFound))
    );
}

#[test]
fn a_killed_git_retains_its_signal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    rustix::fs::mkfifoat(rustix::fs::CWD, &path, rustix::fs::Mode::RUSR).unwrap();
    let git = GitEnvironment::capture();
    let result = listing_with(&file(&git, &path), Limits::PRODUCTION, |invocation, _| {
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
            seen.borrow_mut().push(invocation.question());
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
        assert_eq!(
            seen.into_inner(),
            expected
                .into_iter()
                .map(EngineQuestion::Decision0164)
                .collect::<Vec<_>>()
        );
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

#[test]
fn data_stops_at_a_malformed_stage_and_keeps_the_first_git_diagnostic() {
    use crate::hands::git::corpus::Ordinary;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&f.repo, trust).unwrap();
    let region = Region {
        git: &git,
        pins: &pins,
        trust,
    };
    let repository = CanonicalPath::of(&f.repo).unwrap();
    let bad = |invocation: &Invocation<'_>, _: Limits| {
        assert_eq!(
            invocation.question(),
            EngineQuestion::Data(DataQuestion::IndexStage)
        );
        Ran::Exited {
            status: ExitStatusKind::Code(0),
            stdout: b"no-tab\0".to_vec(),
            first_line: None,
        }
    };
    assert_eq!(
        data_with(&region, Stage::Arm, Limits::PRODUCTION, bad),
        Err(GitPinError::Arm(ArmRefusal::Question {
            repository: repository.clone(),
            question: EngineQuestion::Data(DataQuestion::IndexStage),
            cause: Unanswered::Malformed(AnswerShape::IncompleteRecord),
            diagnostic: None
        }))
    );
    fs::write(f.repo.join(".git/index"), b"bad").unwrap();
    let answer = f.output(
        &f.repo,
        &[
            "--git-dir",
            f.repo.join(".git").to_str().unwrap(),
            "--work-tree",
            f.repo.to_str().unwrap(),
            "ls-files",
            "--stage",
            "-z",
        ],
    );
    assert_eq!(answer.status.code(), Some(128));
    assert_eq!(answer.stdout, b"");
    let diagnostic = String::from_utf8(answer.stderr)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let seen = RefCell::new(Vec::new());
    let result = data_with(
        &region,
        Stage::Close,
        Limits::PRODUCTION,
        |invocation, limits| {
            seen.borrow_mut().push(invocation.question());
            launch_question(invocation, limits)
        },
    );
    assert_eq!(
        seen.into_inner(),
        [EngineQuestion::Data(DataQuestion::IndexStage)]
    );
    assert_eq!(
        result,
        Err(GitPinError::CloseQuestion {
            repository,
            question: DataQuestion::IndexStage,
            cause: Unanswered::Failed(ExitStatusKind::Code(128)),
            diagnostic: Some(diagnostic)
        })
    );
}

#[test]
fn fifo_ignore_deadline_reaps_the_git_that_followed_the_stage() {
    use crate::hands::git::corpus::Ordinary;
    use rustix::process::{waitpid, Pid, WaitOptions};
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&f.repo, trust).unwrap();
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        f.repo.join(".gitignore"),
        rustix::fs::Mode::RUSR,
    )
    .unwrap();
    let region = Region {
        git: &git,
        pins: &pins,
        trust,
    };
    let seen = RefCell::new(Vec::new());
    let limits = Limits {
        deadline: Duration::from_millis(500),
        ..Limits::PRODUCTION
    };
    let result = data_with(&region, Stage::Close, limits, |invocation, limits| {
        launch_with(engine_argv(invocation), limits, |cmd| {
            let child = Launched::spawn(cmd)?;
            seen.borrow_mut()
                .push((invocation.question(), Pid::from_child(&child.child)));
            Ok(child)
        })
    });
    let calls = seen.into_inner();
    assert_eq!(
        calls
            .iter()
            .map(|(question, _)| *question)
            .collect::<Vec<_>>(),
        [
            EngineQuestion::Data(DataQuestion::IndexStage),
            EngineQuestion::Data(DataQuestion::Ignored)
        ]
    );
    for (_, pid) in calls {
        assert!(matches!(
            waitpid(Some(pid), WaitOptions::NOHANG),
            Err(rustix::io::Errno::CHILD)
        ));
    }
    assert_eq!(
        result,
        Err(GitPinError::CloseQuestion {
            repository: CanonicalPath::of(&f.repo).unwrap(),
            question: DataQuestion::Ignored,
            cause: Unanswered::Deadline,
            diagnostic: None
        })
    );
}
