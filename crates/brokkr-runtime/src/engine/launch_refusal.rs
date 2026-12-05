//! Typed refusals for launch-record sealing, expected-state construction,
//! composition segment supply, and dispatch-door verification (#353): one
//! variant per check, whose `Display` reproduces today's text byte for byte.

use brokkr_protocol::native_controls::{
    grammar, ReassembleRefusal, RecordRefusal, ServingRefusal, SERVING_INPUTS,
};

use super::{boxed::ComposedDispatchError, LAUNCH_RECORD};

/// Why [`super::SiteSpawn::seal`] refused to seal a launch record.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SealRefusal {
    /// The emitted permission template differs from `expected.template`.
    #[error(
        "dispatch refused: the permission template this spawn emits is not the one its \
         expected state records from the adapter's declaration; a template omitted, \
         altered or added on its way into the command is never sealed as the engine's \
         (operator ruling of 2026-09-24, the permission template at inline sites; \
         rebuild unit 5c-fix)"
    )]
    TemplateMismatch,
    /// The engine's own `local` segments did not parse under the harness grammar.
    /// Carries only the grammar's value-free position and cause — never the raw
    /// token, so neither `Display` nor `Debug` can leak an attached value.
    #[error(
        "dispatch refused: the engine's own `local` segments of this spawn cannot be \
         read under the '{harness}' grammar (argument {}: it {cause}), so the \
         sandbox class they express cannot be checked against its expected state; an \
         unreadable contribution is never sealed as the engine's (operator ruling 2 of \
         2026-09-23; rebuild unit 5d)",
        at.saturating_add(1)
    )]
    UnreadableLocalSegments {
        harness: String,
        at: usize,
        cause: String,
    },
    /// The sandbox class expressed by `local` segments disagrees with expected state.
    #[error(
        "dispatch refused: the sandbox class this spawn's own `local` segments express \
         is not the one its expected state records from the site's typed declaration; a \
         class omitted, altered or added on its way into the command is never sealed as \
         the engine's (operator ruling 2 of 2026-09-23; ruling of 2026-09-25, inline \
         Codex sandbox classes; rebuild unit 5d)"
    )]
    SandboxMismatch,
}

/// Why the dispatch door refused the sealed serving inputs on a driver input.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum VerifyServingRefusal {
    /// The input carries serving inputs where the spawn sealed none.
    #[error(
        "dispatch refused: the input carries sealed serving inputs ('{SERVING_INPUTS}') \
         the engine sealed none for, and they are never accepted from anything but the \
         dispatch that sealed them (rebuild unit 14a2; design D5.7)"
    )]
    UnexpectedInputs,
    /// Decoding the handed serving inputs failed.
    #[error(transparent)]
    Decode(ServingRefusal),
    /// The decoded serving inputs differ from the ones sealed for this spawn.
    #[error(
        "dispatch refused: the serving inputs handed over are not the ones the engine sealed \
         beside this spawn's record; a dialect, pin or hands declaration that differs is never \
         trusted by its shape (rebuild unit 14a2; design D5.7, D6)"
    )]
    Mismatch,
}

const INLINE_CODEX_DOOR_CITATION: &str =
    "(decision 0046 ruling 4; operator ruling 2 of 2026-09-23; ruling of 2026-09-25; \
     rebuild unit 5d-fix-b)";

/// The one shared wording for an inline Codex launch refusal across admission
/// and the dispatch door (rebuild unit 5d-fix-c1), given an already-bounded
/// seat representation ([`crate::bundle::bounded_site`]).
pub(crate) fn inline_codex_named(named: &str, cause: &impl std::fmt::Display) -> String {
    format!("the inline Codex launch of seat {named} {cause}")
}

/// Why the dispatch door refused an inline Codex launch.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InlineCodexDoorRefusal {
    /// The input's result door disagrees with the admitted sandbox class.
    #[error(
        "dispatch refused: the inline Codex launch of seat {seat} is admitted '{class_name}', \
         a {role}, but its input names the {door} result door; the door follows the admitted \
         class, a gate's result reaching the engine only through the last-message door and a \
         work seat's only through the file it writes {INLINE_CODEX_DOOR_CITATION}",
        class_name = class.name(),
        role = if *class == crate::agents::Sandbox::ReadOnly { "gate" } else { "work seat" },
        door = if *class == crate::agents::Sandbox::ReadOnly { "file" } else { "last-message" }
    )]
    ResultDoorMismatch {
        seat: String,
        class: crate::agents::Sandbox,
    },
    /// The input's `native_controls` plan is null or could not be decoded.
    #[error(
        "dispatch refused: the native plan of seat {seat} is null or cannot be read, so the \
         launch has no capability authority; the reader's cause is not echoed, because it can \
         carry the plan's own text (rebuild unit 5d-fix-c1) {INLINE_CODEX_DOOR_CITATION}"
    )]
    UnreadableNativePlan { seat: String },
    /// The sealed expectation denies native powers, but the input carries no native plan.
    #[error(
        "dispatch refused: the inline Codex launch of seat {seat} carries no native plan, while \
         its sealed expectation denies {denied} native power(s); only the plan's OFF argv \
         expresses a denial, so without it the harness would run at its own defaults (decision \
         0065 ruling 4; rebuild unit 5d-fix-c1) {INLINE_CODEX_DOOR_CITATION}"
    )]
    MissingNativePlan { seat: String, denied: usize },
    /// The sealed expectation denies native powers, but the native plan carries no argv.
    #[error(
        "dispatch refused: the inline Codex launch of seat {seat} carries a native plan with no \
         argv, while its sealed expectation denies {denied} native power(s); only the plan's OFF \
         argv expresses a denial, so without it the harness would run at its own defaults \
         (decision 0065 ruling 4; rebuild unit 5d-fix-c1) {INLINE_CODEX_DOOR_CITATION}"
    )]
    EmptyNativePlan { seat: String, denied: usize },
    /// `judge_inline_codex_launch` refused the combined launch.
    #[error(
        "dispatch refused: {} {INLINE_CODEX_DOOR_CITATION}",
        inline_codex_named(.seat, .cause)
    )]
    LaunchJudgment {
        seat: String,
        cause: grammar::BoundedCause,
    },
    /// A sealed native denial is not expressed in the launch's parsed argv.
    #[error(
        "dispatch refused: the inline Codex launch of seat {seat} does not express its sealed \
         native denial of {power}; a denial is something the launch proves, so a plan whose \
         OFF argv was removed or changed is refused, never trusted by its claim (decision \
         0066; rebuild unit 5d-fix-c1) {INLINE_CODEX_DOOR_CITATION}"
    )]
    UnexpressedDenial { seat: String, power: String },
}

/// Why [`super::verify_record`] refused a driver input at the dispatch door.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum VerifyRecordRefusal {
    /// The input carries a launch record where the spawn sealed none.
    #[error(
        "dispatch refused: the input carries a private launch record ('{LAUNCH_RECORD}') \
         the engine sealed no record for, and a record is never accepted from anything \
         but the dispatch that sealed it (decision 0065 slice one, design D5.7)"
    )]
    UnexpectedRecord,
    /// Decoding the handed launch record failed.
    #[error(transparent)]
    Decode(RecordRefusal),
    /// The decoded record differs from the one sealed for this spawn.
    #[error(
        "dispatch refused: the private launch record handed over is not the one the engine \
         sealed for this spawn; a record whose segments, origins or expected state differ is \
         never trusted by its shape (decision 0065 slice one, design D5.7)"
    )]
    RecordMismatch,
    /// The record's segments failed to reassemble the spawn's extras argv.
    #[error(transparent)]
    Reassemble(ReassembleRefusal),
    /// Verifying the sealed serving inputs refused.
    #[error(transparent)]
    Serving(VerifyServingRefusal),
    /// The inline Codex door check refused.
    #[error(transparent)]
    InlineCodexDoor(InlineCodexDoorRefusal),
}

const EXPECTED_STATE_TAIL: &str =
    "so no launch record can be sealed for this site; a record is sealed from typed facts \
     and never repaired into a default one (decision 0065 slice one, design D5.7)";

/// Why [`super::expected_state`] refused to construct an expected state.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExpectedStateRefusal {
    /// The selected candidate carries no composition.
    #[error(
        "dispatch refused: the selected candidate carries no composition, {EXPECTED_STATE_TAIL}"
    )]
    CandidateNoComposition,
    /// The inline site's local declaration was never judged.
    #[error(
        "dispatch refused: the site's local declaration was never judged, {EXPECTED_STATE_TAIL}"
    )]
    LocalDeclarationUnjudged,
    /// The inline site declares a typed local restriction no inline command lowers.
    #[error(
        "dispatch refused: the inline site declares a typed local restriction no inline command \
         lowers, {EXPECTED_STATE_TAIL}"
    )]
    InlineRestrictionNotLowered,
    /// A lowered inline restriction carries no recorded adapter permission template.
    #[error(
        "dispatch refused: the inline site's lowered restriction carries no recorded declaration \
         of its adapter's permission template, {EXPECTED_STATE_TAIL}"
    )]
    MissingDeclaredTemplate,
}

/// Why [`super::supplied`] refused to attribute the segments of a composed command.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum SuppliedRefusal {
    /// The composed dispatch check refused the candidate's opening segment.
    #[error(transparent)]
    ComposedDispatch(ComposedDispatchError),
    /// The command handed to composition does not equal the candidate's composition.
    #[error(
        "dispatch refused: the command handed to composition is not the selected \
         candidate's own composition, and an argument whose origin is not carried is never \
         trusted by its bytes (decision 0065 slice one, design D5.7)"
    )]
    CommandMismatch,
    /// The selected candidate carries no composition.
    #[error(
        "dispatch refused: the selected candidate carries no composition, so who supplied \
         its arguments is unknown (decision 0065 slice one, design D5.7)"
    )]
    NoComposition,
}

#[cfg(test)]
mod tests;
