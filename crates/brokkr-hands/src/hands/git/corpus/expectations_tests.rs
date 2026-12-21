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
