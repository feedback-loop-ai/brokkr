//! Typed refusals for reading capability plans, launch provenance, private
//! launch records, sealed serving inputs, verified role text, and declared
//! grammar values (#353): one variant per check, whose `Display` reproduces
//! today's text byte for byte.

use super::{bounded_line, grammar, SandboxIntent, CLASSES};

/// Why a capability plan inside `native_controls` could not be decoded.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DecodeRefusal {
    /// The plan value is not a JSON object.
    #[error("it is not an object")]
    NotObject,
    /// A required string field is absent or not a string.
    #[error("'{path}' is not a string")]
    NotString { path: String },
    /// A string-array field is not an array of strings.
    #[error("'{path}' is not an array of strings")]
    NotStringArray { path: String },
    /// A required member is absent.
    #[error("'{path}' is missing")]
    Missing { path: String },
    /// The `inventory` discriminator is neither `"known"` nor `"unmeasured"`.
    #[error("'inventory' is not known or unmeasured")]
    InvalidInventory,
    /// `guards` is present but not an array.
    #[error("'guards' is not an array")]
    GuardsNotArray,
    /// `admits` is present but not an object.
    #[error("'admits' is not an object")]
    AdmitsNotObject,
    /// `hands` is present but not a non-negative argument count.
    #[error("'hands' is not a count of arguments")]
    InvalidHandsCount,
    /// `overlay` is present but not a list of DSH web keys.
    #[error("'overlay' is not a list of DSH web keys")]
    Overlay,
}

/// Why reading `native_controls` from a driver input refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ManagedRefusal {
    /// The engine explicitly wrote `"native_controls": null`.
    #[error(
        "refusing to invoke the agent CLI: the engine computed no capability authority for \
         this site, and a harness is never launched on its own defaults — everything is off \
         until the realm lists it (decision 0065 ruling 4)"
    )]
    NoAuthority,
    /// The plan object could not be decoded.
    #[error(
        "{}",
        bounded_line(&format!(
            "refusing to invoke the agent CLI: the engine's capability plan for this site \
             cannot be read ({}). A plan is never repaired into an empty one: a harness \
             launched on a guess is launched on its own defaults (decision 0066 ruling 2)",
            .0
        ))
    )]
    Unreadable(DecodeRefusal),
}

const LAUNCH_ARGUMENTS_TAIL: &str =
    "What a recipe authored and what the engine composed are judged apart, and an argv whose \
     provenance is unknown is never trusted by its bytes (decision 0066 ruling 4)";

fn launch_arguments_text(problem: &str) -> String {
    bounded_line(&format!(
        "refusing to invoke the agent CLI: {problem}. {LAUNCH_ARGUMENTS_TAIL}"
    ))
}

/// Why reading `launch_arguments` provenance from a driver input refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LaunchArgumentsRefusal {
    /// `launch_arguments` is absent or null.
    #[error(
        "{}",
        launch_arguments_text("the engine recorded no provenance for this site's arguments")
    )]
    Missing,
    /// `authored` or `managed` is absent or not an array of strings.
    #[error(
        "{}",
        launch_arguments_text("the engine's record of this site's arguments cannot be read")
    )]
    Unreadable,
    /// `authored` followed by `managed` does not equal the handed `extra` argv.
    #[error("{}", launch_arguments_text("the engine's record of this site's arguments does not reassemble the arguments the driver was handed"))]
    Mismatch,
}

/// The closed set of field-level decoding faults for private launch records
/// and sealed serving inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FaultKind {
    #[error("is missing")]
    Missing,
    #[error("is null")]
    Null,
    #[error("is not an object")]
    NotObject,
    #[error("carries an unknown member")]
    UnknownMember,
    #[error("is not a string")]
    NotString,
    #[error("is not an array")]
    NotArray,
    #[error("names no known kind")]
    UnknownKind,
    #[error("is not one of authored, template, local, hands or native")]
    InvalidOrigin,
    #[error("is empty")]
    Empty,
    #[error("is not an MCP isolation intent")]
    NotIsolationIntent,
    #[error("is not a hands declaration")]
    NotHandsDeclaration,
    #[error("is not a hands declaration's canonical form")]
    NonCanonicalHandsDeclaration,
}

/// One decoding problem: the fixed field path and its typed [`FaultKind`].
#[derive(Debug, PartialEq, Eq)]
pub struct FieldFault {
    pub path: String,
    pub kind: FaultKind,
}

impl FieldFault {
    pub(crate) fn new(path: impl Into<String>, kind: FaultKind) -> Self {
        Self {
            path: path.into(),
            kind,
        }
    }
}

/// Why decoding a private [`super::LaunchRecord`] refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "refusing the private launch record: '{}' {}; a record is never \
     repaired into an empty or default one (decision 0065 slice one, design D5.7)",
    .0.path,
    .0.kind
)]
pub struct RecordRefusal(pub FieldFault);

/// Why decoding [`super::SealedServing`] inputs refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "refusing the sealed serving inputs: '{}' {}; the inputs a final \
     command is rebuilt from are never repaired into empty or default ones, nor \
     recovered from its argv (rebuild unit 14a2; design D5.7, D6)",
    .0.path,
    .0.kind
)]
pub struct ServingRefusal(pub FieldFault);

/// Why a private launch record's segments failed to reassemble the supplied argv.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "refusing the private launch record: its segments do not reassemble the arguments \
     supplied; they first differ at argument {first} ({recorded} recorded, {supplied} supplied), \
     and an argument whose origin is not recorded is never trusted by its bytes (decision 0065 \
     slice one, design D5.7)"
)]
pub struct ReassembleRefusal {
    pub first: usize,
    pub recorded: usize,
    pub supplied: usize,
}

/// Why verifying the charter text of a named role refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum VerifiedRoleRefusal {
    /// `role_path` is non-empty, but `role_text` is missing or not a string.
    #[error(
        "refusing to invoke the agent CLI: the engine named a charter for this site but \
         handed over none of its text. What a seat is told is read once, where the pin is \
         compared; a driver that opened the path itself would read whatever it said by \
         then (decision 0066 ruling 5)"
    )]
    MissingRoleText,
}

/// Why a declared option's values failed [`super::declared_values`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeclaredValueRefusal {
    /// A managed tool-list value failed [`grammar::managed_patterns`].
    #[error("value {position} {refusal}")]
    ListValue {
        position: usize,
        refusal: grammar::ManagedPatternRefusal,
    },
    /// A configuration assignment failed [`grammar::launch_setting`].
    #[error("value {position} {refusal}")]
    ConfigValue {
        position: usize,
        refusal: grammar::LaunchSettingRefusal,
    },
    /// A sandbox control's value is outside [`CLASSES`].
    #[error(
        "names a value outside its bounded set: {}",
        CLASSES.map(SandboxIntent::word).join(", ")
    )]
    SandboxOutOfBounds,
    /// A permission control has no recorded bounded value set.
    #[error(
        "is a permission control whose values the engine records no bounded \
         set for, so no declared value of it can be read"
    )]
    UnboundedPermissionControl,
}

/// Why rebuilding a complete serving command from sealed inputs refused
/// ([`super::judge_final_with`], #353): one variant per check, whose `Display`
/// reproduces today's text byte for byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RebuildRefusal {
    /// A Claude or Codex serving request carried DSH-only serving inputs.
    #[error(
        "a staged overlay, a stream shape or a prompt argument, which only a dsh command \
         carries, while this harness reads its prompt on stdin"
    )]
    DshOnlyOnStdinHarness,
    /// A Codex rejoin has no sandbox class to re-impose.
    #[error("a rejoin its driver declines, no class to re-impose")]
    CodexRejoinSandboxUnavailable,
    /// A Codex rejoin names an unsupported sandbox class.
    #[error("a rejoin its driver declines, an unsupported class")]
    CodexRejoinUnsupportedSandbox,
    /// A Codex rejoin carries an argument a rejoin cannot carry.
    #[error("a rejoin its driver declines, an argument a rejoin cannot carry")]
    CodexRejoinUncarriableArgument,
    /// A boxed Codex rejoin lacks a valid verified engine-origin hands range.
    #[error("a rejoin its driver declines, restrictions unavailable")]
    CodexRejoinRestrictionsUnavailable,
    /// A DSH serving request lacks a staged overlay or prompt.
    #[error("no staged overlay or no prompt, which every dsh command carries")]
    DshMissingOverlayOrPrompt,
    /// A DSH rejoin lacks the stream flag a rejoin is spawned under.
    #[error("a rejoin without the stream reading a dsh rejoin is spawned under")]
    DshRejoinWithoutStream,
    /// Qoder has no modelled grammar to read back.
    #[error("a qoder command, which no modelled grammar reads back")]
    UnmodelledQoder,
    /// The opencode driver delivers its controls in engine-owned configuration.
    #[error("an opencode command, which no modelled grammar reads back")]
    UnmodelledOpencode,
    /// Agy has no modelled grammar to read back.
    #[error("an agy command, which no modelled grammar reads back")]
    UnmodelledAgy,
    /// Grok Build composes its whole command in the driver.
    #[error("grok composes its serving command in its driver")]
    UnmodelledGrok,
    /// Pi composes its whole command in the driver.
    #[error("a pi command, which no modelled grammar reads back")]
    UnmodelledPi,
    /// Muse composes its whole command in the driver.
    #[error("a muse command, which no modelled grammar reads back")]
    UnmodelledMuse,
    /// Mistral Vibe composes its whole command in the driver.
    #[error("a vibe command, which no modelled grammar reads back")]
    UnmodelledVibe,
}

#[cfg(test)]
mod tests;
