use super::*;
use crate::hands::git::answers::ConfigListing;
use crate::hands::git::ask::{self, DiscoveryAnswers, Invocation, Ran, RouteQuestion};
use crate::hands::git::bounded::Limits;
use crate::hands::git::corpus::{
    DestinationPair, Environment, Fixture, Include, Layout, NestedKind, Ordinary, RelativeFile,
    Route,
};
use crate::hands::git::direction::report::{self, DestinationKind, Destinations, GlobalReport};
use crate::hands::git::env::ObservedEnv;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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

#[test]
fn reported_destinations_subtract_by_path_and_kind_then_choose_the_least() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    for case in DestinationPair::CASES {
        let config = canonical_path(&base.join(case.config));
        let alternate = canonical_path(&base.join(case.alternate));
        let report = report::GitReport::reported_only(BTreeSet::from([
            (config.clone(), DestinationKind::ConfigFile),
            (alternate.clone(), DestinationKind::Alternate),
        ]));
        let expected_min = canonical_path(&base.join(case.first_missing));
        let mut destinations = Destinations::default();
        assert_eq!(
            report::decide_reported(&destinations, &report),
            Err(ArmRefusal::MissingDestination {
                path: expected_min.clone(),
            }),
            "{case:?}"
        );
        // A different destination kind at the minimum path does not subtract it.
        destinations.insert(expected_min.clone(), DestinationKind::Hooks);
        assert_eq!(
            report::decide_reported(&destinations, &report),
            Err(ArmRefusal::MissingDestination {
                path: expected_min.clone(),
            }),
            "{case:?}"
        );
        let (first_pair, second_pair) = if config < alternate {
            (
                (config.clone(), DestinationKind::ConfigFile),
                (alternate.clone(), DestinationKind::Alternate),
            )
        } else {
            (
                (alternate.clone(), DestinationKind::Alternate),
                (config.clone(), DestinationKind::ConfigFile),
            )
        };
        destinations.insert(first_pair.0.clone(), first_pair.1);
        assert_eq!(
            report::decide_reported(&destinations, &report),
            Err(ArmRefusal::MissingDestination {
                path: second_pair.0.clone(),
            }),
            "{case:?}"
        );
        destinations.insert(second_pair.0.clone(), second_pair.1);
        assert_eq!(
            report::decide_reported(&destinations, &report),
            Ok(()),
            "{case:?}"
        );
    }
}

#[test]
fn unasked_var_global_records_the_documented_fallback_and_version() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let git = GitEnvironment::from(&f);
    let observed = ObservedEnv::judge(&git.inherited).unwrap();
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&f.repo, trust).unwrap();
    let discovery = DiscoveryAnswers {
        git_dir: pins.git_dir().unwrap().to_path_buf(),
        common_dir: pins.common_dir().unwrap().to_path_buf(),
        toplevel: pins.toplevel().map(Path::to_path_buf),
    };
    let listing = ConfigListing::report(b"").unwrap();
    for (version, asks_var) in [("2.41.0", false), ("2.42.0", true)] {
        let seen = RefCell::new(Vec::new());
        let output = format!("git version {version}\n").into_bytes();
        let launch = |invocation: &Invocation<'_>, limits: Limits| -> Ran {
            let question = invocation.question();
            seen.borrow_mut().push(question.clone());
            if question == Question::Route(RouteQuestion::Version) {
                Ran::Exited {
                    status: ExitStatusKind::Code(0),
                    stdout: output.clone(),
                    first_line: None,
                }
            } else {
                ask::launch_question(invocation, limits)
            }
        };
        let report = report::collect_report_with(
            &git,
            &observed,
            trust,
            &discovery,
            &[],
            &[(f.repo.clone(), listing.clone())],
            &launch,
        )
        .unwrap();
        let questions = seen.into_inner();
        let count = |wanted: RouteQuestion| {
            questions
                .iter()
                .filter(|question| match question {
                    Question::Route(route) => *route == wanted,
                    Question::Engine(_) => false,
                })
                .count()
        };
        assert_eq!(count(RouteQuestion::Version), 1, "{version}");
        assert_eq!(
            count(RouteQuestion::VarGlobal),
            usize::from(asks_var),
            "{version}: {questions:?}"
        );
        if asks_var {
            assert!(matches!(report.global(), GlobalReport::Asked(_)));
        } else {
            let expected = format!(
                "Unasked {{ version: GitVersion {{ major: 2, minor: {} }} }}",
                version.split('.').nth(1).unwrap()
            );
            assert_eq!(format!("{:?}", report.global()), expected);
        }
    }
}

#[test]
fn documented_global_locations_are_recorded_present_or_absent() {
    let plain = |f: &mut Fixture| {
        std::fs::write(
            f.root.join("home/.gitconfig"),
            "[fixture]\n observation = home\n",
        )
        .unwrap();
    };
    // HOME alone records both default locations, present.
    {
        let mut g = Layout::Ordinary(Ordinary::Plain).build();
        plain(&mut g);
        let pins = arm_fixture(&g, &g.repo).unwrap();
        let manifest = pins.direction_manifest().unwrap();
        for expected in [
            g.root.join("home/.config/git/config"),
            g.root.join("home/.gitconfig"),
        ] {
            assert!(
                manifest.entries().contains_key(&canonical(&expected)),
                "{expected:?}"
            );
        }
    }
    // XDG_CONFIG_HOME moves the first location and keeps $HOME/.gitconfig.
    {
        let mut g = Layout::Ordinary(Ordinary::Plain).build();
        plain(&mut g);
        let moved = g.root.join("xdg");
        std::fs::create_dir_all(moved.join("git")).unwrap();
        std::fs::write(moved.join("git/config"), "[fixture]\n observation = x\n").unwrap();
        g.set("XDG_CONFIG_HOME", &moved);
        let pins = arm_fixture(&g, &g.repo).unwrap();
        let manifest = pins.direction_manifest().unwrap();
        assert!(manifest
            .entries()
            .contains_key(&canonical(&moved.join("git/config"))));
        assert!(manifest
            .entries()
            .contains_key(&canonical(&g.root.join("home/.gitconfig"))));
        assert!(!manifest
            .entries()
            .contains_key(&canonical(&g.root.join("home/.config/git/config"))));
    }
    // An explicit override selects only that path.
    {
        let mut g = Layout::Ordinary(Ordinary::Plain).build();
        plain(&mut g);
        let custom = g.root.join("custom.gitconfig");
        std::fs::write(&custom, "[fixture]\n observation = custom\n").unwrap();
        g.set("GIT_CONFIG_GLOBAL", &custom);
        let pins = arm_fixture(&g, &g.repo).unwrap();
        let manifest = pins.direction_manifest().unwrap();
        assert!(manifest.entries().contains_key(&canonical(&custom)));
        assert!(!manifest
            .entries()
            .contains_key(&canonical(&g.root.join("home/.gitconfig"))));
    }
    // An empty override names no global location at all.
    {
        let mut g = Layout::Ordinary(Ordinary::Plain).build();
        g.set("GIT_CONFIG_GLOBAL", "");
        let pins = arm_fixture(&g, &g.repo).unwrap();
        let manifest = pins.direction_manifest().unwrap();
        assert!(!manifest
            .entries()
            .contains_key(&canonical(&g.root.join("home/.gitconfig"))));
        assert!(!manifest
            .entries()
            .contains_key(&canonical(&g.root.join("home/.config/git/config"))));
    }
}

#[test]
fn worktree_list_is_asked_once_on_the_operated_repository_and_never_at_close() {
    for layout in [
        Layout::Route(Route::NestedKind(NestedKind::Nested)),
        Layout::Route(Route::ModuleRoute(
            crate::hands::git::corpus::ModuleRoute::OperatedModule,
        )),
        Layout::Route(Route::ModuleRoute(
            crate::hands::git::corpus::ModuleRoute::WorktreeLink,
        )),
    ] {
        let f = layout.build();
        ask::test_probe::start();
        let pins = arm_fixture(&f, &f.repo).unwrap();
        let questions = ask::test_probe::take();
        let lists = questions
            .iter()
            .filter(|question| matches!(question, Question::Route(RouteQuestion::WorktreeList)))
            .count();
        assert_eq!(lists, 1, "{layout:?}: {questions:?}");
        ask::test_probe::start();
        pins.verify_entry().unwrap();
        let close = ask::test_probe::take();
        assert!(
            close
                .iter()
                .all(|question| matches!(question, Question::Engine(EngineQuestion::Data(_)))),
            "{layout:?}: {close:?}"
        );
    }
}

#[test]
fn full_arm_destinations_match_symlinked_gitfile_common_and_alternates() {
    for (kind, expected) in [
        (RelativeFile::Gitfile, "R/real"),
        (RelativeFile::Common, "R/.git"),
        (RelativeFile::Alternates, "mirror/objects"),
    ] {
        let layout = Layout::Route(Route::RelativeFile(kind));
        let f = layout.build();
        let pins = arm_fixture(&f, &f.repo).unwrap_or_else(|error| panic!("{kind:?}: {error:?}"));
        let manifest = pins.direction_manifest().unwrap();
        let expected = canonical(&f.root.join(expected));
        assert!(
            manifest.entries().contains_key(&expected),
            "{kind:?}: {expected:?} not in {} entries",
            manifest.entries().len()
        );
        pins.verify_entry().unwrap();
    }
}

#[test]
fn full_arm_refusal_nine_removes_only_the_reported_include_destination() {
    let f = Layout::Route(Route::Include(Include::TrackedInclude)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let manifest = pins.direction_manifest().unwrap();
    let report = manifest.git_report().clone();
    let mut destinations = manifest.destinations().clone();
    let included = canonical_path(&f.repo.join("tools/git.config"));
    assert!(
        destinations.remove(&included, DestinationKind::ConfigFile),
        "the arm recorded the included file"
    );
    assert_eq!(
        report::decide_reported(&destinations, &report),
        Err(ArmRefusal::MissingDestination {
            path: included.clone(),
        })
    );
    destinations.insert(included, DestinationKind::ConfigFile);
    assert_eq!(report::decide_reported(&destinations, &report), Ok(()));
}

#[test]
fn global_null_arms_and_records_the_character_device_destination() {
    use crate::hands::git::direction::record::Record;
    use std::os::unix::fs::MetadataExt;

    let f = Layout::Route(Route::Environment(Environment::GlobalNull)).build();
    let pins = arm_fixture(&f, &f.repo).unwrap();
    let manifest = pins.direction_manifest().unwrap();
    let device = std::fs::symlink_metadata("/dev/null").unwrap();
    assert_eq!(
        manifest
            .entries()
            .get(Path::new("/dev/null"))
            .map(|entry| entry.observed()),
        Some(&Record::Special {
            format: device.mode() as libc::mode_t & libc::S_IFMT,
            rdev: device.rdev(),
        })
    );
    pins.verify_entry().unwrap();
}
