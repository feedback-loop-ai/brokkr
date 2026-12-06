//! Compile-time parsing, validation, and manifest pinning for the closed
//! `replay` seat declaration (decision 0006's 2026-10-11 addendum, rulings 3,
//! 4, and 7; #434; proposed decision 0140).
//!
//! `replay` accepts only `none` (the default, omitted from `run-manifest/v15`
//! so non-adopting bundles keep their digest byte for byte) or `deduplicates`.
//! `deduplicates` is admitted ONLY on a single-body `exec` site whose command
//! template names `{idempotency_key}` — never on an agent, model harness,
//! non-exec command, panel, sequence, select container, panel member, or
//! sequence step.

use std::collections::BTreeMap;

use brokkr_core::replay::{ReplayMode, ReplayModeError, IDEMPOTENCY_KEY_PLACEHOLDER};
use serde_json::{Map, Value};
use thiserror::Error;

use super::{CompileError, SiteFacts};
use crate::argv::Dispatch;

/// Structural context where `replay: deduplicates` is refused (decision 0006's
/// 2026-10-11 addendum, rulings 3 and 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReplaySiteContext {
    Agent,
    Panel,
    Sequence,
    Select,
    WrappedVerify,
}

/// Typed compile-time refusal for an invalid `replay` declaration.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
enum ReplayCompileError<'a> {
    #[error("seat '{what}': {error}")]
    InvalidValue {
        what: &'a str,
        error: ReplayModeError,
    },
    #[error(
        "seat '{what}' declares replay: deduplicates on an agent (model harness); \
         only a single-body `exec` site may declare `deduplicates` \
         (decision 0006's 2026-10-11 addendum, ruling 3)"
    )]
    Agent { what: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates on model harness '{harness}'; \
         only a single-body `exec` site may declare `deduplicates` \
         (decision 0006's 2026-10-11 addendum, ruling 3)"
    )]
    ModelHarness { what: &'a str, harness: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates on a non-exec command; \
         only a single-body `exec` site may declare `deduplicates` \
         (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    )]
    NonExecCommand { what: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates on or inside a panel; \
         the effect identity belongs to the whole effect, so only a single-body \
         `exec` site may declare `deduplicates` \
         (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    )]
    Panel { what: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates on or inside a sequence; \
         the effect identity belongs to the whole effect, so only a single-body \
         `exec` site may declare `deduplicates` \
         (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    )]
    Sequence { what: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates on a select container; \
         declare `replay` on an individual single-body `exec` select arm instead \
         (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    )]
    Select { what: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates, but a realm dialect wraps \
         it into a sequence; only a single-body `exec` site may declare `deduplicates` \
         (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    )]
    WrappedVerify { what: &'a str },
    #[error(
        "seat '{what}' declares replay: deduplicates, but its exec command does \
         not name the `{placeholder}` placeholder \
         (decision 0006's 2026-10-11 addendum, ruling 4)",
        placeholder = IDEMPOTENCY_KEY_PLACEHOLDER
    )]
    MissingPlaceholder { what: &'a str },
}

fn refused(err: ReplayCompileError<'_>) -> CompileError {
    CompileError::Invalid(err.to_string())
}

/// Parse the optional `replay` field on any site (`none` when absent).
pub(super) fn parse_raw_replay(what: &str, raw: &Value) -> Result<ReplayMode, CompileError> {
    let Some(value) = raw.get("replay") else {
        return Ok(ReplayMode::None);
    };
    let Some(word) = value.as_str() else {
        return Err(refused(ReplayCompileError::InvalidValue {
            what,
            error: ReplayModeError::NotAString,
        }));
    };
    ReplayMode::parse(word)
        .map_err(|error| refused(ReplayCompileError::InvalidValue { what, error }))
}

/// Validate `replay` on a site where `deduplicates` is never allowed.
/// Unknown values always refuse; explicit `none` refuses nowhere.
pub(super) fn refuse_deduplicates(
    what: &str,
    raw: &Value,
    context: ReplaySiteContext,
) -> Result<(), CompileError> {
    let mode = parse_raw_replay(what, raw)?;
    if !mode.is_deduplicating() {
        return Ok(());
    }
    Err(refused(match context {
        ReplaySiteContext::Agent => ReplayCompileError::Agent { what },
        ReplaySiteContext::Panel => ReplayCompileError::Panel { what },
        ReplaySiteContext::Sequence => ReplayCompileError::Sequence { what },
        ReplaySiteContext::Select => ReplayCompileError::Select { what },
        ReplaySiteContext::WrappedVerify => ReplayCompileError::WrappedVerify { what },
    }))
}

/// Validate `replay` on a single-body inline site (a `Single` seat or a
/// `Select` arm that is `Single`).
pub(super) fn validate_inline_single(
    what: &str,
    raw: &Value,
    command: &[String],
) -> Result<ReplayMode, CompileError> {
    let mode = parse_raw_replay(what, raw)?;
    if !mode.is_deduplicating() {
        return Ok(ReplayMode::None);
    }
    let dispatch = Dispatch::of(command);
    match dispatch {
        Dispatch::Driver { tail, .. } if dispatch.is_exec() => {
            if tail
                .iter()
                .any(|part| part.contains(IDEMPOTENCY_KEY_PLACEHOLDER))
            {
                Ok(ReplayMode::Deduplicates)
            } else {
                Err(refused(ReplayCompileError::MissingPlaceholder { what }))
            }
        }
        Dispatch::Driver { kind, .. } => Err(refused(ReplayCompileError::ModelHarness {
            what,
            harness: kind,
        })),
        Dispatch::Raw => Err(refused(ReplayCompileError::NonExecCommand { what })),
    }
}

/// Pin every site declared `deduplicates` into `manifest["replay"]`
/// (`run-manifest/v15`). Omitted when empty so non-adopting bundles keep their
/// v14 digest byte for byte.
pub(super) fn pin_manifest(sites: &BTreeMap<String, SiteFacts>, manifest: &mut Value) {
    let entries: Map<String, Value> = sites
        .iter()
        .filter(|(_, facts)| facts.replay.is_deduplicating())
        .map(|(site, facts)| (site.clone(), Value::String(facts.replay.as_str().into())))
        .collect();
    if !entries.is_empty() {
        manifest["replay"] = Value::Object(entries);
    }
}

#[cfg(test)]
mod tests;
