//! One expectation table for every corpus layout and boundary (design DD15,
//! tasks 5.5 and 7.1).

use super::super::refusal::{ArmRefusalKind, Decision0164Kind, RefusalKind};
use super::{Layout, Ordinary, Route, Store};
use crate::hands::HandsBoundary;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoxRefusal {
    LeafIsSymlink,
    StoreNotShown,
    AlternateNotShown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Expect {
    Arms,
    RefusedAtArm(RefusalKind),
    BoxRefused(BoxRefusal),
}

/// The expected outcome of a layout under the given hands boundary. The
/// unboxed engine and `HandsBoundary::Container` share one column; the
/// nested namespace box is the other (design DD18).
pub fn expect(layout: Layout, boundary: HandsBoundary) -> Expect {
    match layout {
        Layout::Ordinary(case) => ordinary(case, boundary),
        Layout::Route(case) => route(case, boundary),
        Layout::Refusal(case) => Expect::RefusedAtArm(refusal_kind(case)),
    }
}

fn ordinary(case: Ordinary, boundary: HandsBoundary) -> Expect {
    match boundary {
        HandsBoundary::Container => Expect::Arms,
        HandsBoundary::Namespace => match case {
            Ordinary::Shared(Store::NewWorkdir) | Ordinary::Shared(Store::Classic) => {
                Expect::BoxRefused(BoxRefusal::LeafIsSymlink)
            }
            Ordinary::Shared(Store::Current) => Expect::BoxRefused(BoxRefusal::StoreNotShown),
            _ => Expect::Arms,
        },
    }
}

fn route(case: Route, boundary: HandsBoundary) -> Expect {
    let arms = Expect::Arms;
    match case {
        Route::Converging { overflow: true } | Route::ConvergingLate { overflow: true } => {
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal11))
        }
        Route::Reference | Route::RelativeFile(super::RelativeFile::Alternates)
            if boundary == HandsBoundary::Namespace =>
        {
            Expect::BoxRefused(BoxRefusal::AlternateNotShown)
        }
        Route::InfoLink | Route::RelativeFile(super::RelativeFile::Common)
            if boundary == HandsBoundary::Namespace =>
        {
            Expect::BoxRefused(BoxRefusal::LeafIsSymlink)
        }
        Route::PrimaryStoreLink if boundary == HandsBoundary::Namespace => {
            Expect::BoxRefused(BoxRefusal::StoreNotShown)
        }
        _ => arms,
    }
}

fn refusal_kind(case: super::Refusal) -> RefusalKind {
    use super::{Bare, CommandValue, Main, Refusal as Case, Setting};
    match case {
        Case::Entry(_) => numbered(ArmRefusalKind::Refusal1),
        Case::Alias | Case::Bare(Bare::Competing) => numbered(ArmRefusalKind::Refusal2),
        Case::Bare(Bare::Root)
        | Case::Bare(Bare::Below)
        | Case::Bare(Bare::Between)
        | Case::Bare(Bare::Walked)
        | Case::WalkedLink
        | Case::WalkedCommon => numbered(ArmRefusalKind::Refusal3),
        Case::WrongTop => numbered(ArmRefusalKind::Refusal4),
        Case::Main(Main::Inside) | Case::Main(Main::Separate) | Case::Main(Main::Configured) => {
            numbered(ArmRefusalKind::Refusal5)
        }
        Case::InnerGitfile | Case::InnerCommon => numbered(ArmRefusalKind::Refusal6),
        Case::Variable(_) => numbered(ArmRefusalKind::Refusal7),
        Case::Setting(Setting::IncludeUser)
        | Case::Setting(Setting::IncludeMissingHome)
        | Case::Setting(Setting::HooksUser)
        | Case::Setting(Setting::HooksEmpty { effective: true }) => {
            numbered(ArmRefusalKind::Refusal10)
        }
        Case::Setting(_) | Case::Template(_) => numbered(ArmRefusalKind::Refusal8),
        Case::Command(_, CommandValue::OptionalHooks) => numbered(ArmRefusalKind::Refusal8),
        Case::Command(_, CommandValue::RelativeInclude { active: false }) => {
            numbered(ArmRefusalKind::Refusal8)
        }
        Case::Command(_, CommandValue::RelativeInclude { active: true }) => {
            numbered(ArmRefusalKind::Refusal10)
        }
        Case::FileInclude { active: false, .. } => numbered(ArmRefusalKind::Refusal8),
        Case::FileInclude { active: true, .. } => numbered(ArmRefusalKind::Refusal10),
        Case::Special(_) | Case::TruncatedIndex | Case::UnknownExtension | Case::MissingGit => {
            numbered(ArmRefusalKind::Refusal10)
        }
        Case::FifoIndex => numbered(ArmRefusalKind::Refusal10),
        Case::ModuleBudget => numbered(ArmRefusalKind::Refusal11),
        Case::Sparse { .. } | Case::NestedExtension | Case::Masked { .. } => {
            RefusalKind::Decision0164(Decision0164Kind::WorktreeConfigEnabled)
        }
    }
}

fn numbered(kind: ArmRefusalKind) -> RefusalKind {
    RefusalKind::Numbered(kind)
}
