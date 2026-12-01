//! The boundary words a sealed launch records, and what each boundary is.

use super::SealedBoundary;

impl SealedBoundary {
    /// The five, in the order decision 0046 ruling 1 lists them.
    pub(super) const ALL: [SealedBoundary; 5] = {
        use SealedBoundary::*;
        [Namespace, Seatbelt, Container, Harness, Open]
    };

    /// The boundary `word` names, `None` for any other word.
    pub fn named(word: &str) -> Option<SealedBoundary> {
        Self::ALL
            .into_iter()
            .find(|boundary| boundary.word() == word)
    }

    /// The word decision 0046 names this boundary by.
    pub fn word(self) -> &'static str {
        match self {
            SealedBoundary::Namespace => "namespace",
            SealedBoundary::Seatbelt => "seatbelt",
            SealedBoundary::Container => "container",
            SealedBoundary::Harness => "harness",
            SealedBoundary::Open => "open",
        }
    }

    /// Whether Brokkr builds this boundary's box, as core's
    /// `Boundary::is_boxed` rules it: this crate reads no core type, so the
    /// copy is held to it by the runtime's
    /// `a_sealed_boundary_boxes_exactly_where_core_rules_it`.
    pub fn boxes(self) -> bool {
        use SealedBoundary::{Container, Harness, Namespace, Open, Seatbelt};
        match self {
            Namespace | Seatbelt | Container => true,
            Harness | Open => false,
        }
    }
}
