use super::*;
use crate::hands::{GitPinTrust, GitPins};
use std::fs;
use std::os::unix::fs::symlink;

#[test]
fn snapshot_errors_keep_their_own_paths_and_causes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    let location = CanonicalPath::of(&path).unwrap();
    let extension = GitPinError::WorktreeConfigEnabled {
        path: location.clone(),
    };
    assert_eq!(
        GitPinError::from(SnapshotError::WorktreeConfigEnabled { path: path.clone() }),
        extension
    );
    assert_eq!(
        GitPinError::from(SnapshotError::Pin(extension.clone())),
        extension
    );
    let source = io::Error::from_raw_os_error(libc::EACCES);
    let detail = source.to_string();
    assert_eq!(
        GitPinError::from(SnapshotError::Io {
            path: path.clone(),
            source
        }),
        GitPinError::Io {
            path: location.clone(),
            kind: io::ErrorKind::PermissionDenied,
            errno: Some(libc::EACCES),
            detail
        }
    );
    for (failure, cause) in [
        (
            SnapshotError::NotADirectory { path: path.clone() },
            EntryCause::SnapshotDirectory(path.clone()),
        ),
        (
            SnapshotError::NotRegularFile { path: path.clone() },
            EntryCause::SnapshotRegularFile(path.clone()),
        ),
    ] {
        let detail = failure.to_string();
        let error = GitPinError::from(failure);
        assert_eq!(
            error,
            GitPinError::UnresolvableEntry {
                path: location.clone(),
                cause
            }
        );
        assert_eq!(
            error.to_string(),
            format!(
                "git repository pin refused at '{}': {detail}",
                location.as_path().display()
            )
        );
    }
}

#[test]
fn nested_loop_and_missing_head_refuse_at_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let mut pins = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    let nested = repo.join("vendor");
    fs::create_dir(&nested).unwrap();
    let entry = nested.join(".git");
    symlink(".git", &entry).unwrap();
    let path = CanonicalPath::of(&entry).unwrap();
    let expected = GitPinError::Arm(ArmRefusal::InvalidNestedEntry { path: path.clone() });
    assert_eq!(pins.arm_direction(), Err(expected.clone()));
    assert_eq!(
        expected.to_string(),
        format!(
            "nested .git entry names no git directory with HEAD at '{}'",
            path.as_path().display()
        )
    );
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    assert_eq!(pins.arm_direction(), Err(expected));
}

#[test]
fn arm_refusal_variants_keep_their_path_operator_text() {
    use crate::hands::git::env::{DirectionVar, RefusedVariable};
    let dir = tempfile::tempdir().unwrap();
    let location = CanonicalPath::of(dir.path()).unwrap();
    let display = location.as_path().display().to_string();
    let cases = [
        (
            ArmRefusal::InvalidNestedEntry {
                path: location.clone(),
            },
            format!("nested .git entry names no git directory with HEAD at '{display}'"),
        ),
        (
            ArmRefusal::DotGitAlias {
                path: location.clone(),
            },
            format!("entry at '{display}' may be opened as .git under another name"),
        ),
        (
            ArmRefusal::BareRepository {
                path: location.clone(),
            },
            format!("bare repository shape at '{display}'"),
        ),
        (
            ArmRefusal::NestedWorktree {
                path: location.clone(),
            },
            format!("nested repository at '{display}' names another worktree"),
        ),
        (
            ArmRefusal::WorktreeInCheckout {
                path: location.clone(),
            },
            format!("worktree '{display}' lies inside the checkout"),
        ),
        (
            ArmRefusal::MainWorktreeUnnamed {
                path: location.clone(),
            },
            format!("operated linked worktree's main worktree is not named at '{display}'"),
        ),
        (
            ArmRefusal::MainWorktreeConfig {
                path: location.clone(),
            },
            format!("main worktree is placed by core.worktree in '{display}'"),
        ),
        (
            ArmRefusal::EscapingLink {
                path: location.clone(),
            },
            format!("symlink at '{display}' names a directory outside the walk's scope"),
        ),
        (
            ArmRefusal::MissingDestination {
                path: location.clone(),
            },
            format!("Git reported destination '{display}' that the manifest does not record"),
        ),
        (
            ArmRefusal::Environment {
                variable: RefusedVariable::Direction(DirectionVar::Dir),
                value: "value".into(),
            },
            "git direction cannot be pinned with GIT_DIR=value".to_string(),
        ),
    ];
    for (refusal, text) in cases {
        assert_eq!(refusal.to_string(), text);
    }
}

#[test]
fn arm_refusal_variants_keep_their_question_and_route_text() {
    use crate::hands::git::refusal::{RouteCause, RouteOrigin, TemplateEntry};
    let dir = tempfile::tempdir().unwrap();
    let location = CanonicalPath::of(dir.path()).unwrap();
    let display = location.as_path().display().to_string();
    assert_eq!(
        ArmRefusal::Question {
            repository: location.clone(),
            question: Question::Route(super::super::ask::RouteQuestion::GitDir),
            cause: Unanswered::Deadline,
            diagnostic: None,
        }
        .to_string(),
        format!("git question git-dir at '{display}': git question reached its deadline")
    );
    assert_eq!(
        ArmRefusal::UnsupportedRoute {
            origin: RouteOrigin::File(location.clone()),
            cause: RouteCause::BareInclude,
        }
        .to_string(),
        format!("route value bare include path is not supported at '{display}'")
    );
    assert_eq!(
        ArmRefusal::UnsupportedRoute {
            origin: RouteOrigin::Command("GIT_CONFIG_KEY_0".into()),
            cause: RouteCause::TemplateEntry(TemplateEntry::Symlink),
        }
        .to_string(),
        "route value template entry symlink names the next step in a new repository is not supported at variable GIT_CONFIG_KEY_0"
    );
}

#[test]
fn template_entry_kinds_and_canonical_path_error_fallbacks() {
    for (entry, expected) in [
        (TemplateEntry::Symlink, "symlink"),
        (TemplateEntry::Commondir, "commondir"),
        (TemplateEntry::Alternates, "objects/info/alternates"),
        (TemplateEntry::Modules, "modules"),
        (TemplateEntry::Worktrees, "worktrees"),
    ] {
        assert_eq!(entry.to_string(), expected);
    }

    for (kind, name) in [
        (Decision0164Kind::PrimaryCommonDir, "primary-commondir"),
        (
            Decision0164Kind::WorktreeConfigEnabled,
            "worktree-config-enabled",
        ),
        (Decision0164Kind::UnresolvableEntry, "unresolvable-entry"),
    ] {
        assert_eq!(kind.name(), name);
    }

    let dir = tempfile::tempdir().unwrap();
    let location = CanonicalPath::of(dir.path()).unwrap();
    assert_eq!(
        ArmRefusal::MissingDestination {
            path: location.clone(),
        }
        .kind(),
        ArmRefusalKind::Refusal9
    );
    assert_eq!(
        ArmRefusal::Question {
            repository: location,
            question: Question::Route(super::super::ask::RouteQuestion::GitDir),
            cause: Unanswered::Deadline,
            diagnostic: None,
        }
        .kind(),
        ArmRefusalKind::Refusal10
    );

    let loop_link = dir.path().join("loop");
    symlink("loop", &loop_link).unwrap();
    let looping = loop_link.join("child");
    assert!(matches!(
        GitPinError::entry(&looping, EntryCause::WrongKind),
        GitPinError::Io {
            errno: Some(libc::ELOOP),
            ..
        }
    ));
    assert!(matches!(
        GitPinError::unanswered(&looping, Unanswered::Deadline),
        GitPinError::Io {
            errno: Some(libc::ELOOP),
            ..
        }
    ));
    assert!(matches!(
        GitPinError::from(SnapshotError::WorktreeConfigEnabled { path: looping }),
        GitPinError::Io {
            errno: Some(libc::ELOOP),
            ..
        }
    ));
}
