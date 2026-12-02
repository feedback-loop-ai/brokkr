//! Whether an `agy` launch's hands are boxed (#1224, #1492): the one value
//! that decides the launch's mode, the gate's list, whether the seat's
//! `--allow` is admitted, and the standing a rejoin is bound to.

use crate::native_controls::SealedBoundary;

use super::LaunchError;

/// The mode an unboxed launch runs in after `HEAD`, accepting edits. A
/// boxed launch carries no mode, as every boxed turn of the record ran.
const ACCEPT_EDITS: [&str; 2] = ["--mode", "accept-edits"];

/// Whether a launch's hands are boxed: the one value that decides the
/// launch's mode, the gate's list, whether the seat's `--allow` is
/// admitted, and the standing a rejoin is bound to, made once in
/// [`super::prepared_with`] from the launch's sealed inputs (#1224, #1492).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hands<'a> {
    /// No sealed boundary that boxes: level 1, the native tools on the
    /// gate's list, the seat's own grants, accepting edits.
    Native,
    /// The engine's set serves the box's hands under this sealed boundary,
    /// granted by these rules: `call_mcp_tool` alone on the gate's list,
    /// the rules alone in the settings, and no mode.
    Boxed(SealedBoundary, &'a [String]),
}

impl<'a> Hands<'a> {
    /// The hands of a launch whose sealed inputs stand under `boxing`, the
    /// boundary that boxes them (`mcp::agy_boxing`), and whose set grants
    /// `rules`: native where nothing boxes, boxed where the set serves the
    /// box's hands, and refused where a boundary boxes and they were not
    /// served, so a seat compiled as boxed never runs with agy's native
    /// tools.
    pub(super) fn of(
        boxing: Option<SealedBoundary>,
        rules: &'a [String],
    ) -> Result<Hands<'a>, LaunchError> {
        match boxing {
            None => Ok(Hands::Native),
            Some(boundary) if rules.is_empty() => Err(LaunchError::Unboxed(boundary)),
            Some(boundary) => Ok(Hands::Boxed(boundary, rules)),
        }
    }

    /// The mode the launch runs in, after `HEAD`.
    pub(super) fn mode(self) -> &'static [&'static str] {
        match self {
            Hands::Native => &ACCEPT_EDITS,
            Hands::Boxed(_, _) => &[],
        }
    }

    /// The `(boundary, hands)` standing this launch actually runs with,
    /// derived by meaning from the same `Hands` value the launch is built
    /// from (#1492): native launches stand at `(NOT_APPLICABLE, "none")`,
    /// and boxed launches stand at `(boundary.word(), "boxed")`.
    pub(super) fn standing(self) -> (&'static str, &'static str) {
        match self {
            Hands::Native => (brokkr_core::realms::NOT_APPLICABLE, "none"),
            Hands::Boxed(boundary, _) => (boundary.word(), "boxed"),
        }
    }
}
