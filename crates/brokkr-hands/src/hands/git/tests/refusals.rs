use super::*;
use crate::hands::git::corpus::{
    Bare, CommandValue, Encoding, Entry as EntryCase, Fixture, Layout, Main, ModuleRoute,
    NestedKind, Ordinary, Refusal, Route, Setting, Special, Store, Template as TemplateCase,
    Variable,
};
use crate::hands::git::env::{DirectionVar, LocationVar, RefusedVariable};
use crate::hands::git::refusal::{RouteCause, RouteOrigin, TemplateEntry};
use std::ffi::OsStr;
use std::path::PathBuf;

fn arm_fixture(f: &Fixture, at: &Path) -> Result<GitPins, GitPinError> {
    let git = GitEnvironment::from(f);
    GitPins::arm_in(at, GitPinTrust::Namespace, &git)
}

fn canonical(path: &Path) -> PathBuf {
    CanonicalPath::of(path).unwrap().into_path()
}

fn canonical_path(path: &Path) -> CanonicalPath {
    CanonicalPath::of(path).unwrap()
}

fn question_failure(
    result: Result<GitPins, GitPinError>,
    repository: &Path,
    question: Question,
    cause: Unanswered,
    diagnostic: Option<&str>,
) {
    match result {
        Err(GitPinError::Arm(ArmRefusal::Question {
            repository: actual_repository,
            question: actual_question,
            cause: actual_cause,
            diagnostic: actual_diagnostic,
        })) => {
            assert_eq!(actual_repository, canonical_path(repository));
            assert_eq!(actual_question, question);
            assert_eq!(actual_cause, cause);
            match diagnostic {
                Some(needle) => assert!(
                    actual_diagnostic
                        .as_deref()
                        .is_some_and(|line| line.contains(needle)),
                    "diagnostic: {actual_diagnostic:?}"
                ),
                None => assert_eq!(actual_diagnostic, None),
            }
        }
        other => panic!("expected question failure {question:?} at {repository:?}, got {other:?}"),
    }
}

fn unsupported(origin: RouteOrigin, cause: RouteCause) -> GitPinError {
    GitPinError::Arm(ArmRefusal::UnsupportedRoute { origin, cause })
}

#[test]
fn refusals_one_and_two_name_the_entry_or_alias() {
    for case in [
        EntryCase::EmptyDir,
        EntryCase::EmptyFile,
        EntryCase::Invalid,
        EntryCase::Missing,
        EntryCase::Loop,
        EntryCase::Fifo,
        EntryCase::MissingHead,
    ] {
        let f = Layout::Refusal(Refusal::Entry(case)).build();
        let expected = GitPinError::Arm(ArmRefusal::InvalidNestedEntry {
            path: canonical_path(&f.repo.join("vendor/bad/.git")),
        });
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
    for case in [Refusal::Alias, Refusal::Bare(Bare::Competing)] {
        let f = Layout::Refusal(case).build();
        let expected = if case == Refusal::Alias && f.repo.join("z/.git").symlink_metadata().is_ok()
        {
            // On a case-insensitive filesystem (APFS), `z/.GIT` is seen as `z/.git`.
            GitPinError::Arm(ArmRefusal::InvalidNestedEntry {
                path: canonical_path(&f.repo.join("z/.git")),
            })
        } else {
            GitPinError::Arm(ArmRefusal::DotGitAlias {
                path: canonical_path(&f.repo.join("z/.GIT")),
            })
        };
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
}

#[test]
fn refusal_three_names_the_bare_shape_and_the_nearer_one_between() {
    for case in [Bare::Root, Bare::Below, Bare::Between, Bare::Walked] {
        let f = Layout::Refusal(Refusal::Bare(case)).build();
        let expected_path = match case {
            Bare::Root | Bare::Below => canonical(&f.root.join("bare")),
            Bare::Between => canonical(&f.root.join("R/a")),
            Bare::Walked => canonical(&f.repo.join("a")),
            Bare::Competing => unreachable!(),
        };
        assert_eq!(
            arm_fixture(&f, &f.repo).unwrap_err(),
            GitPinError::Arm(ArmRefusal::BareRepository {
                path: canonical_path(&expected_path),
            }),
            "{case:?}"
        );
    }
    let f = Layout::Ordinary(Ordinary::Plain).build();
    std::fs::create_dir(f.root.join("objects")).unwrap();
    std::fs::create_dir(f.root.join("refs")).unwrap();
    std::fs::write(f.root.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    arm_fixture(&f, &f.repo).unwrap();
    // Two bare shapes name the first by canonical path.
    let f = Layout::Ordinary(Ordinary::Plain).build();
    for name in ["a", "z"] {
        let dir = f.repo.join(name);
        std::fs::create_dir_all(dir.join("objects")).unwrap();
        std::fs::create_dir_all(dir.join("refs")).unwrap();
        std::fs::write(dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::Arm(ArmRefusal::BareRepository {
            path: canonical_path(&f.repo.join("a")),
        })
    );
}

#[test]
fn refusals_four_and_six_name_the_entry_or_escaping_link() {
    let f = Layout::Refusal(Refusal::WrongTop).build();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::Arm(ArmRefusal::NestedWorktree {
            path: canonical_path(&f.repo.join("nested/.git")),
        })
    );
    for (case, link) in [
        (Refusal::InnerGitfile, "mods"),
        (Refusal::InnerCommon, "common"),
    ] {
        let f = Layout::Refusal(case).build();
        assert_eq!(
            arm_fixture(&f, &f.repo).unwrap_err(),
            GitPinError::Arm(ArmRefusal::EscapingLink {
                path: canonical_path(&f.repo.join(link)),
            }),
            "{case:?}"
        );
    }
    for case in [Refusal::WalkedLink, Refusal::WalkedCommon] {
        let f = Layout::Refusal(case).build();
        assert_eq!(
            arm_fixture(&f, &f.repo).unwrap_err(),
            GitPinError::Arm(ArmRefusal::BareRepository {
                path: canonical_path(&f.repo.join("hidden")),
            }),
            "{case:?}"
        );
    }
}
#[test]
fn refusal_five_names_worktrees_and_main_worktrees_and_supports_q54() {
    let f = Layout::Refusal(Refusal::Main(Main::Inside)).build();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::Arm(ArmRefusal::WorktreeInCheckout {
            path: canonical_path(&f.root.join("linked/inner/m")),
        })
    );
    let f = Layout::Refusal(Refusal::Main(Main::Separate)).build();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::Arm(ArmRefusal::MainWorktreeUnnamed {
            path: canonical_path(&f.root.join("store")),
        })
    );
    let f = Layout::Refusal(Refusal::Main(Main::Configured)).build();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::Arm(ArmRefusal::MainWorktreeConfig {
            path: canonical_path(&f.root.join("R/.git/config")),
        })
    );
    for layout in [
        Layout::Ordinary(Ordinary::Linked),
        Layout::Ordinary(Ordinary::Shared(Store::Current)),
        Layout::Route(Route::Separate),
        Layout::Route(Route::BareLinked),
        Layout::Route(Route::ModuleRoute(ModuleRoute::OperatedModule)),
        Layout::Route(Route::NestedKind(NestedKind::Nested)),
        Layout::Route(Route::ModuleRoute(ModuleRoute::WorktreeLink)),
    ] {
        let f = layout.build();
        arm_fixture(&f, &f.repo).unwrap_or_else(|error| panic!("{layout:?}: {error:?}"));
    }
}

#[test]
fn refusal_seven_names_the_environment_variable_and_its_value() {
    let cases = [
        (Variable::GitDir, DirectionVar::Dir, "GIT_DIR"),
        (Variable::EmptyDir, DirectionVar::Dir, "GIT_DIR"),
        (Variable::WorkTree, DirectionVar::WorkTree, "GIT_WORK_TREE"),
        (Variable::CommonDir, DirectionVar::Common, "GIT_COMMON_DIR"),
        (
            Variable::Objects,
            DirectionVar::Objects,
            "GIT_OBJECT_DIRECTORY",
        ),
        (
            Variable::Alternates,
            DirectionVar::Alternates,
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        ),
        (
            Variable::Template,
            DirectionVar::Template,
            "GIT_TEMPLATE_DIR",
        ),
        (Variable::Both, DirectionVar::Dir, "GIT_DIR"),
    ];
    for (case, kind, name) in cases {
        let f = Layout::Refusal(Refusal::Variable(case)).build();
        let value = f.env.get(OsStr::new(name)).unwrap().clone();
        let variable = match kind {
            DirectionVar::Dir
            | DirectionVar::WorkTree
            | DirectionVar::Common
            | DirectionVar::Objects
            | DirectionVar::Alternates
            | DirectionVar::Template => RefusedVariable::Direction(kind),
        };
        let expected = GitPinError::Arm(ArmRefusal::Environment { variable, value });
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
    for (case, kind, name) in [
        (Variable::Relative, LocationVar::Global, "GIT_CONFIG_GLOBAL"),
        (Variable::Dot, LocationVar::Home, "HOME"),
        (Variable::Parent, LocationVar::Home, "HOME"),
        (Variable::Newline, LocationVar::Home, "HOME"),
    ] {
        let f = Layout::Refusal(Refusal::Variable(case)).build();
        let value = f.env.get(OsStr::new(name)).unwrap().clone();
        let expected = GitPinError::Arm(ArmRefusal::Environment {
            variable: RefusedVariable::Location(kind),
            value,
        });
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
}

fn assert_setting_refusal(case: Setting, path: &str, cause: RouteCause) {
    let f = Layout::Refusal(Refusal::Setting(case)).build();
    let origin = RouteOrigin::File(canonical_path(&f.repo.join(path)));
    let expected = unsupported(origin, cause);
    assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
}

#[test]
fn refusal_eight_names_setting_route_causes() {
    for (case, path, cause) in [
        (
            Setting::IncludePrefix,
            ".git/config",
            RouteCause::UnsupportedForm,
        ),
        (
            Setting::InactiveUser,
            ".git/config",
            RouteCause::UnsupportedForm,
        ),
        (
            Setting::HooksPrefix,
            ".git/config",
            RouteCause::UnsupportedForm,
        ),
        (
            Setting::HooksOptional,
            ".git/config",
            RouteCause::OptionalPath,
        ),
        (
            Setting::HooksEmpty { effective: false },
            "tools/empty.cfg",
            RouteCause::EmptyHooksPath,
        ),
        (
            Setting::RelativeTemplate,
            "../home/.gitconfig",
            RouteCause::RelativeTemplate,
        ),
        (
            Setting::OptionalTemplate,
            "../home/.gitconfig",
            RouteCause::OptionalPath,
        ),
        (
            Setting::GlobalRelativeHooks,
            "../home/.gitconfig",
            RouteCause::RelativeHooksPath,
        ),
        (
            Setting::HeldRelativeHooks,
            ".git/modules/lib/config",
            RouteCause::RelativeHooksPath,
        ),
    ] {
        assert_setting_refusal(case, path, cause);
    }
}

fn assert_template_refusal(case: TemplateCase, path: &str, cause: RouteCause) {
    let f = Layout::Refusal(Refusal::Template(case)).build();
    let origin = RouteOrigin::File(canonical_path(&f.root.join("template").join(path)));
    let expected = unsupported(origin, cause);
    assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
}

#[test]
fn refusal_eight_names_template_entry_causes() {
    for (case, path, cause) in [
        (TemplateCase::Hooks, "config", RouteCause::RelativeHooksPath),
        (
            TemplateCase::Include,
            "config",
            RouteCause::TemplateRelativeInclude,
        ),
        (
            TemplateCase::Worktree,
            "config",
            RouteCause::TemplateWorktree,
        ),
        (
            TemplateCase::HooksLink,
            "hooks",
            RouteCause::TemplateEntry(TemplateEntry::Symlink),
        ),
        (
            TemplateCase::FileLink,
            "hooks/post-commit",
            RouteCause::TemplateEntry(TemplateEntry::Symlink),
        ),
        (
            TemplateCase::ObjectsLink,
            "objects",
            RouteCause::TemplateEntry(TemplateEntry::Symlink),
        ),
        (
            TemplateCase::Common,
            "commondir",
            RouteCause::TemplateEntry(TemplateEntry::Commondir),
        ),
        (
            TemplateCase::Alternates,
            "objects/info/alternates",
            RouteCause::TemplateEntry(TemplateEntry::Alternates),
        ),
        (
            TemplateCase::Modules,
            "modules",
            RouteCause::TemplateEntry(TemplateEntry::Modules),
        ),
        (
            TemplateCase::Worktrees,
            "worktrees",
            RouteCause::TemplateEntry(TemplateEntry::Worktrees),
        ),
    ] {
        assert_template_refusal(case, path, cause);
    }
}

#[test]
fn refusal_eight_names_command_and_file_include_causes() {
    for (encoding, value, variable, cause) in [
        (
            Encoding::Pairs,
            CommandValue::OptionalHooks,
            "GIT_CONFIG_KEY_0",
            RouteCause::OptionalPath,
        ),
        (
            Encoding::Pairs,
            CommandValue::RelativeInclude { active: false },
            "GIT_CONFIG_KEY_0",
            RouteCause::RelativeCommandInclude,
        ),
        (
            Encoding::Parameters,
            CommandValue::OptionalHooks,
            "GIT_CONFIG_PARAMETERS",
            RouteCause::OptionalPath,
        ),
        (
            Encoding::Parameters,
            CommandValue::RelativeInclude { active: false },
            "GIT_CONFIG_PARAMETERS",
            RouteCause::RelativeCommandInclude,
        ),
    ] {
        let case = Refusal::Command(encoding, value);
        let f = Layout::Refusal(case).build();
        let expected = unsupported(RouteOrigin::Command(variable.to_string()), cause);
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
    for bare in [true, false] {
        let case = Refusal::FileInclude {
            active: false,
            bare,
        };
        let f = Layout::Refusal(case).build();
        let cause = if bare {
            RouteCause::BareInclude
        } else {
            RouteCause::EmptyInclude
        };
        let expected = unsupported(
            RouteOrigin::File(canonical_path(&f.repo.join(".git/config"))),
            cause,
        );
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
}

fn failed_128() -> Unanswered {
    Unanswered::Failed(ExitStatusKind::Code(128))
}

#[test]
fn refusal_ten_names_data_and_route_questions() {
    let f = Layout::Refusal(Refusal::TruncatedIndex).build();
    question_failure(
        arm_fixture(&f, &f.repo),
        &f.repo.join("nested"),
        Question::Engine(EngineQuestion::Data(DataQuestion::IndexStage)),
        failed_128(),
        Some("index"),
    );
    let f = Layout::Refusal(Refusal::UnknownExtension).build();
    question_failure(
        arm_fixture(&f, &f.repo),
        &f.repo.join("vendor/ext"),
        Question::Route(RouteQuestion::Toplevel),
        failed_128(),
        Some("unknown repository extension"),
    );
    let f = Layout::Refusal(Refusal::MissingGit).build();
    question_failure(
        arm_fixture(&f, &f.repo),
        &f.repo,
        Question::Route(RouteQuestion::GitDir),
        Unanswered::NotStarted(std::io::ErrorKind::NotFound),
        None,
    );
}

#[test]
fn refusal_ten_names_setting_command_and_file_failures() {
    for case in [Setting::IncludeUser, Setting::IncludeMissingHome] {
        let f = Layout::Refusal(Refusal::Setting(case)).build();
        question_failure(
            arm_fixture(&f, &f.repo),
            &f.repo,
            Question::Route(RouteQuestion::GitDir),
            failed_128(),
            Some("include"),
        );
    }
    let f = Layout::Refusal(Refusal::Setting(Setting::HooksUser)).build();
    question_failure(
        arm_fixture(&f, &f.repo),
        &f.repo,
        Question::Route(RouteQuestion::HooksPath),
        failed_128(),
        Some("user dir"),
    );
    let f = Layout::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: true })).build();
    question_failure(
        arm_fixture(&f, &f.repo),
        &f.repo,
        Question::Route(RouteQuestion::HooksPath),
        failed_128(),
        Some("empty string"),
    );
    for (encoding, value) in [
        (
            Encoding::Pairs,
            CommandValue::RelativeInclude { active: true },
        ),
        (
            Encoding::Parameters,
            CommandValue::RelativeInclude { active: true },
        ),
    ] {
        let f = Layout::Refusal(Refusal::Command(encoding, value)).build();
        question_failure(
            arm_fixture(&f, &f.repo),
            &f.repo,
            Question::Route(RouteQuestion::GitDir),
            failed_128(),
            Some("relative config includes"),
        );
    }
    for (bare, diagnostic) in [(true, "missing value"), (false, "unable to access")] {
        let f = Layout::Refusal(Refusal::FileInclude { active: true, bare }).build();
        question_failure(
            arm_fixture(&f, &f.repo),
            &f.repo,
            Question::Route(RouteQuestion::GitDir),
            failed_128(),
            Some(diagnostic),
        );
    }
}

#[test]
fn refusal_ten_names_special_config_and_fifo_questions() {
    for kind in [Special::Directory, Special::Socket] {
        let f = Layout::Refusal(Refusal::Special(kind)).build();
        question_failure(
            arm_fixture(&f, &f.repo),
            &f.repo,
            Question::Route(RouteQuestion::GitDir),
            failed_128(),
            Some(".git/config"),
        );
    }
    let f = Layout::Refusal(Refusal::Special(Special::Fifo)).build();
    let fifo = f.repo.join(".git/config");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fifo, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let writer = std::thread::spawn(move || {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(&fifo) {
            let _ = file.write_all(b"[broken\n");
        }
    });
    let result = arm_fixture(&f, &f.repo);
    let _ = writer.join();
    question_failure(
        result,
        &f.repo,
        Question::Route(RouteQuestion::GitDir),
        failed_128(),
        Some("config"),
    );
}

#[test]
fn refusal_eleven_and_decision_0164_and_the_index_precondition() {
    let f = Layout::Refusal(Refusal::ModuleBudget).build();
    let flood = canonical(&f.repo.join(".git/modules/lib/info/entry-493"));
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::DirectionManifestTooLarge {
            path: flood,
            limit: 512,
        }
    );
    for (case, path) in [
        (Refusal::FifoIndex, "R/.git/index"),
        (Refusal::Sparse { held: false }, "R/.git/modules/lib/config"),
        (Refusal::Sparse { held: true }, "R/.git/modules/lib/config"),
        (Refusal::NestedExtension, "R/nested/.git/config"),
        (Refusal::Masked { linked: false }, "R/.git/config"),
        (Refusal::Masked { linked: true }, "R/.git/config"),
    ] {
        let f = Layout::Refusal(case).build();
        let path = canonical_path(&f.root.join(path));
        let expected = if case == Refusal::FifoIndex {
            GitPinError::NonRegularIndex { path }
        } else {
            GitPinError::WorktreeConfigEnabled { path }
        };
        assert_eq!(arm_fixture(&f, &f.repo).unwrap_err(), expected, "{case:?}");
    }
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let config = f.repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[extensions]\n worktreeConfig\n");
    std::fs::write(&config, text).unwrap();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::WorktreeConfigEnabled {
            path: canonical_path(&config),
        }
    );
}

#[test]
fn refusal_order_keeps_step_four_kinds_and_0164_apart() {
    let f = Layout::Refusal(Refusal::NestedExtension).build();
    let template = f.root.join("tpl");
    std::fs::create_dir_all(template.join("hooks")).unwrap();
    std::fs::write(f.root.join("entry"), "entry\n").unwrap();
    std::os::unix::fs::symlink("../entry", template.join("hooks/post-commit")).unwrap();
    std::fs::write(
        f.root.join("home/.gitconfig"),
        format!("[init]\n templateDir = {}\n", template.display()),
    )
    .unwrap();
    let link = canonical_path(&template.join("hooks/post-commit"));
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        unsupported(
            RouteOrigin::File(link),
            RouteCause::TemplateEntry(TemplateEntry::Symlink),
        )
    );
    let f = Layout::Refusal(Refusal::NestedExtension).build();
    let commondir = f.repo.join(".git/commondir");
    std::fs::write(&commondir, ".\n").unwrap();
    assert_eq!(
        arm_fixture(&f, &f.repo).unwrap_err(),
        GitPinError::PrimaryCommonDir {
            path: canonical_path(&commondir),
        }
    );
}
