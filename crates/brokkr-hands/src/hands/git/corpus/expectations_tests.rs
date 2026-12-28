//! Corpus expectation mapping checks (tasks 7.1 and the mapping tests of
//! 5.5), split from `corpus/mod.rs` to keep that file within its ceiling.

use super::*;

#[test]
fn expectations_cover_refusal_kinds() {
    use super::super::refusal::{ArmRefusalKind, RefusalKind};
    use crate::hands::HandsBoundary::{Container, Namespace};
    let mut kinds = std::collections::BTreeSet::new();
    for &layout in Layout::ALL {
        for boundary in [Container, Namespace] {
            if let Expect::RefusedAtArm(RefusalKind::Numbered(kind)) = expect(layout, boundary) {
                kinds.insert(kind.number());
            }
        }
    }
    let expected: std::collections::BTreeSet<u8> = ArmRefusalKind::ALL
        .into_iter()
        .map(ArmRefusalKind::number)
        .filter(|number| *number != 9)
        .collect();
    assert_eq!(kinds, expected, "every refusal kind but 9 has a layout");
}

#[cfg(test)]
fn assert_expectations(boundary: crate::hands::HandsBoundary, cases: &[(Layout, Expect)]) {
    for &(layout, expected) in cases {
        assert_eq!(expect(layout, boundary), expected, "{layout:?}");
    }
}

#[test]
fn expectations_map_box_refusals_and_decision_0164() {
    use super::super::refusal::{ArmRefusalKind, Decision0164Kind, RefusalKind};
    use crate::hands::HandsBoundary::Namespace;
    let boxed = |kind| Expect::BoxRefused(kind);
    let decision = |kind| Expect::RefusedAtArm(RefusalKind::Decision0164(kind));
    assert_expectations(
        Namespace,
        &[
            (
                Layout::Ordinary(Ordinary::Shared(Store::NewWorkdir)),
                boxed(BoxRefusal::LeafIsSymlink),
            ),
            (
                Layout::Ordinary(Ordinary::Shared(Store::Classic)),
                boxed(BoxRefusal::LeafIsSymlink),
            ),
            (
                Layout::Ordinary(Ordinary::Shared(Store::Current)),
                boxed(BoxRefusal::StoreNotShown),
            ),
            (
                Layout::Route(Route::InfoLink),
                boxed(BoxRefusal::LeafIsSymlink),
            ),
            (
                Layout::Route(Route::RelativeFile(RelativeFile::Common)),
                boxed(BoxRefusal::LeafIsSymlink),
            ),
            (
                Layout::Route(Route::Reference),
                boxed(BoxRefusal::AlternateNotShown),
            ),
            (
                Layout::Route(Route::RelativeFile(RelativeFile::Alternates)),
                boxed(BoxRefusal::AlternateNotShown),
            ),
            (
                Layout::Route(Route::PrimaryStoreLink),
                boxed(BoxRefusal::StoreNotShown),
            ),
            (
                Layout::Route(Route::SparseRestored { update: false }),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::SparseRestored { update: true }),
                Expect::Arms,
            ),
            (Layout::Route(Route::IncludedExtension), Expect::Arms),
            (
                Layout::Route(Route::NestedKind(NestedKind::ExternalObjects)),
                Expect::Arms,
            ),
            (
                Layout::Refusal(Refusal::Sparse { held: false }),
                decision(Decision0164Kind::WorktreeConfigEnabled),
            ),
            (
                Layout::Refusal(Refusal::Masked { linked: true }),
                decision(Decision0164Kind::WorktreeConfigEnabled),
            ),
            (
                Layout::Refusal(Refusal::NestedExtension),
                decision(Decision0164Kind::WorktreeConfigEnabled),
            ),
        ],
    );

    assert_expectations(
        Namespace,
        &[
            (
                Layout::Route(Route::Converging { overflow: false }),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::Converging { overflow: true }),
                Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal11)),
            ),
            (
                Layout::Refusal(Refusal::ModuleBudget),
                Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal11)),
            ),
            (
                Layout::Route(Route::CopyTemplate(CopyTemplate::Template)),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateTree)),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateInclude)),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateWorktree)),
                Expect::Arms,
            ),
        ],
    );
}

#[test]
fn expectations_map_hook_template_and_include_rules() {
    use super::super::refusal::{ArmRefusalKind, RefusalKind};
    use crate::hands::HandsBoundary::{Container, Namespace};
    let numbered = |number| Expect::RefusedAtArm(RefusalKind::Numbered(number));
    assert_expectations(
        Namespace,
        &[
            (
                Layout::Route(Route::Held {
                    module: Held::Lib,
                    hook: false,
                }),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::Held {
                    module: Held::Lib,
                    hook: true,
                }),
                Expect::Arms,
            ),
            (
                Layout::Route(Route::Include(Include::TrackedInclude)),
                Expect::Arms,
            ),
            (
                Layout::Refusal(Refusal::Setting(Setting::GlobalRelativeHooks)),
                numbered(ArmRefusalKind::Refusal8),
            ),
            (
                Layout::Refusal(Refusal::Setting(Setting::HeldRelativeHooks)),
                numbered(ArmRefusalKind::Refusal8),
            ),
            (
                Layout::Refusal(Refusal::Setting(Setting::RelativeTemplate)),
                numbered(ArmRefusalKind::Refusal8),
            ),
            (
                Layout::Refusal(Refusal::Template(Template::Worktree)),
                numbered(ArmRefusalKind::Refusal8),
            ),
            (
                Layout::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: true })),
                numbered(ArmRefusalKind::Refusal10),
            ),
            (
                Layout::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: false })),
                numbered(ArmRefusalKind::Refusal8),
            ),
            (
                Layout::Refusal(Refusal::FileInclude {
                    active: true,
                    bare: true,
                }),
                numbered(ArmRefusalKind::Refusal10),
            ),
            (
                Layout::Refusal(Refusal::FileInclude {
                    active: false,
                    bare: true,
                }),
                numbered(ArmRefusalKind::Refusal8),
            ),
        ],
    );
    assert_expectations(
        Container,
        &[(
            Layout::Route(Route::Intermediate(Intermediate::LinkedHooks)),
            Expect::Arms,
        )],
    );
    assert_expectations(
        Namespace,
        &[(
            Layout::Route(Route::Intermediate(Intermediate::LinkedHooks)),
            Expect::Arms,
        )],
    );
    assert_expectations(
        Namespace,
        &[
            (
                Layout::Refusal(Refusal::Command(
                    Encoding::Pairs,
                    CommandValue::RelativeInclude { active: true },
                )),
                numbered(ArmRefusalKind::Refusal10),
            ),
            (
                Layout::Refusal(Refusal::Command(
                    Encoding::Pairs,
                    CommandValue::RelativeInclude { active: false },
                )),
                numbered(ArmRefusalKind::Refusal8),
            ),
        ],
    );
}

#[test]
fn every_arms_layout_has_applicable_operations_and_others_have_none() {
    use crate::hands::HandsBoundary::{Container, Namespace};
    for &layout in Layout::ALL {
        for boundary in [Container, Namespace] {
            let expected = matches!(expect(layout, boundary), Expect::Arms);
            let ops = operations(layout, boundary);
            assert_eq!(
                !ops.is_empty(),
                expected,
                "{layout:?} {boundary:?}: {ops:?}"
            );
            for op in ops {
                assert!(op.applies(boundary), "{layout:?} {boundary:?}: {op:?}");
            }
        }
    }
}

fn folded_occupancy(folding: bool) -> Occupancy {
    if folding {
        Occupancy::Alias
    } else {
        Occupancy::Absent
    }
}

fn verify_distinct_hardlinks(f: &Fixture, folding: bool, child: &Path) {
    if !folding {
        fs::remove_file(child.join(".git")).unwrap();
        write(child.join(".git"), "one");
        fs::hard_link(child.join(".git"), child.join(".GIT")).unwrap();
        assert_eq!(
            f.discovery_names(child),
            [Occupancy::Occupied, Occupancy::Occupied]
        );
    }
}

#[test]
fn discovery_names_distinguish_absence_aliases_and_existing_entries() {
    use Occupancy::*;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let child = f.repo.join("src");
    assert_eq!(f.discovery_names(&child), [Absent, Absent]);

    // Establish the volume's rule independently with a third spelling.
    let git = f.repo.join(".git");
    let folding = f.repo.join(".Git").try_exists().unwrap();
    assert_eq!(folded_occupancy(true), Alias);
    assert_eq!(folded_occupancy(false), Absent);
    let second = folded_occupancy(folding);
    assert_eq!(f.discovery_names(&f.repo), [Occupied, second]);
    link("missing", child.join(".git"));
    assert_eq!(f.discovery_names(&child), [Occupied, second]);
    assert!(git.is_dir());

    verify_distinct_hardlinks(&f, true, &child);
    verify_distinct_hardlinks(&f, folding, &child);
}

#[test]
fn corpus_helpers_cover_umask_occupancy_and_errors() {
    assert!(child_umask().is_ok());

    // classify_occupancy covers Alias and missing-listed-entry panic.
    let p = Path::new("/tmp/fake");
    assert_eq!(
        classify_occupancy(p, [true, false], [Some((1, 2)), Some((1, 2))]),
        [Occupancy::Occupied, Occupancy::Alias]
    );
    assert!(std::panic::catch_unwind(|| {
        classify_occupancy(p, [true, false], [None, None]);
    })
    .is_err());

    // output_command_within deadline panic.
    assert!(std::panic::catch_unwind(|| {
        Fixture::output_command_within(Command::new("sleep"), &["10"], Duration::from_millis(10));
    })
    .is_err());

    // Fixture::run non-zero exit panic.
    let f = Layout::Ordinary(Ordinary::Plain).build();
    assert!(std::panic::catch_unwind(|| {
        f.run(&f.repo, &["rev-parse", "--verify", "no-such-ref-1088"]);
    })
    .is_err());

    // discovery_names non-NotFound symlink_metadata error (chmod 0o444 allows read_dir but blocks stat).
    let locked = f.root.join("locked-dir");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
    let res = std::panic::catch_unwind(|| f.discovery_names(&locked));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(res.is_err());
}

#[test]
fn discovery_plan_keeps_tracked_parents_links_and_the_negative_start() {
    let f = Layout::Route(Route::DirectoryLinks).build();
    let starts = DiscoveryStart::plan(&f);
    let paths = starts
        .iter()
        .map(|s| name(s.spelling.strip_prefix(&f.repo).unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "",
            "alias",
            "lib",
            "lib/d1",
            "lib/src",
            "outside",
            "src",
            "untracked"
        ]
    );
    let external = Layout::Route(Route::ExternalMods).build();
    let expected = vec![
        DiscoveryStart {
            spelling: external.repo.join("lib"),
            expected: Discovery::Repository {
                top: external.repo.join("lib"),
                git: external.root.join("old/lib"),
            },
        },
        DiscoveryStart {
            spelling: external.repo.join("mods"),
            expected: Discovery::Outside {
                target: external.root.join("old"),
            },
        },
    ];
    let starts = DiscoveryStart::plan(&external);
    for start in expected {
        assert!(starts.contains(&start), "{start:?} missing in {starts:?}");
    }
}
