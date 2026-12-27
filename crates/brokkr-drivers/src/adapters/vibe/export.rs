//! Mistral Vibe's export.json verification, token accounting and refusals.

use serde_json::{Map, Value};

use super::wire::Outcome;
use super::wire::{parse_export, Export};
use super::TurnError;
use crate::adapters::escapes::plain_evidence;
use crate::adapters::refusal::{bounded_wire_line, STEP_NAME_LIMIT};
use crate::adapters::stream_turn::plain;
use crate::drivers::vibe::VERSION;
use crate::secret::{self, BoundSecret};
use crate::{PreSessionRefusal, RefusalClass, REFUSAL_WORDS_LIMIT};

pub(super) fn export_version_compatible(found: &str, measured: &str) -> bool {
    let Some((f_maj, f_min, f_pat)) = parse_release_semver(found) else {
        return false;
    };
    let Some((m_maj, m_min, m_pat)) = parse_release_semver(measured) else {
        return false;
    };
    f_maj == m_maj && (f_min, f_pat) >= (m_min, m_pat)
}

fn parse_release_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let mut parts = raw.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    parts.next().is_none().then_some((major, minor, patch))
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        .then(|| part.parse().ok())
        .flatten()
}

pub(super) fn read_export(bytes: &[u8]) -> Result<Export, TurnError> {
    let export = parse_export(bytes).map_err(|_| TurnError::Export)?;
    if export.schema_version != 1 {
        return Err(TurnError::SchemaVersion(export.schema_version));
    }
    if !export_version_compatible(&export.vibe_version, VERSION) {
        return Err(TurnError::Version {
            found: export.vibe_version.clone(),
            measured: VERSION,
        });
    }
    Ok(export)
}

pub(super) fn verify(
    export: &Export,
    pin: &str,
    session_id: &str,
    exit_code: i32,
) -> Result<(), TurnError> {
    if !brokkr_core::seat::is_agy_uuid(&export.session_id) || export.session_id != session_id {
        return Err(TurnError::ExportSession);
    }
    if export.outcome.expected_exit() != exit_code {
        return Err(TurnError::OutcomeExit {
            outcome: export.outcome.token(),
            exit_code,
        });
    }
    if export.usage.cached_input_tokens > export.usage.input_tokens
        || export
            .usage
            .input_tokens
            .checked_add(export.usage.output_tokens)
            != Some(export.usage.total_tokens)
    {
        return Err(TurnError::Usage);
    }
    if !export.cost_usd.is_finite() || export.cost_usd < 0.0 {
        return Err(TurnError::Usage);
    }
    if export.outcome == Outcome::Finished && export.steps == 0 {
        return Err(TurnError::NoSteps);
    }
    if export.config.active_model != pin {
        let served = if plain(&export.config.active_model) {
            export.config.active_model.clone()
        } else {
            "a model that is not a plain id".to_string()
        };
        return Err(TurnError::Substitution {
            expected: pin.to_owned(),
            served,
        });
    }
    Ok(())
}

pub(super) fn session_meta(export: &Export) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert(
        "model".into(),
        Value::String(export.config.active_model.clone()),
    );
    for (key, count) in [
        ("input_tokens", export.usage.input_tokens),
        ("output_tokens", export.usage.output_tokens),
        ("cache_read_tokens", export.usage.cached_input_tokens),
    ] {
        if count > 0 {
            meta.insert(key.into(), Value::from(count));
        }
    }
    if shows_work(export) {
        meta.insert("num_turns".into(), Value::from(1));
    }
    if export.cost_usd > 0.0 {
        meta.insert("total_cost_usd".into(), Value::from(export.cost_usd));
    }
    meta
}

/// Whether a failed export carries evidence that a turn already ran, so it
/// cannot be reported as a pre-session refusal the chain may retry.
pub(super) fn shows_work(export: &Export) -> bool {
    export.steps > 0 || export.usage.total_tokens > 0 || export.cost_usd > 0.0
}

/// The typed provider outcome and its bounded, masked diagnostic line.
pub(super) fn diagnostic(export: &Export, bindings: &[BoundSecret]) -> String {
    let mut parts = vec![export.outcome.token().to_string()];
    if let Some(error) = &export.error {
        if let Some(code) = &error.code {
            parts.push(format!("code {code}"));
        }
        parts.push(error.message.clone());
    } else if let Some(stop) = &export.stop_reason {
        parts.push(stop.clone());
    }
    let raw = parts.join(": ");
    let clean = plain_evidence(raw.as_bytes(), bindings);
    let masked = secret::mask_projected(&clean, bindings);
    bounded_wire_line(&masked, REFUSAL_WORDS_LIMIT)
}

/// Accounting plus the contract-admitted `step_name` carrying the typed outcome
/// and bounded diagnostic on the finishing checkpoint.
pub(super) fn failure_meta(
    export: &Export,
    diagnostic: &str,
    stream_worked: bool,
) -> Map<String, Value> {
    let mut meta = session_meta(export);
    if stream_worked && !meta.contains_key("num_turns") {
        meta.insert("num_turns".into(), Value::from(1));
    }
    meta.insert(
        "step_name".into(),
        Value::String(bounded_wire_line(diagnostic, STEP_NAME_LIMIT)),
    );
    meta
}

pub(super) fn refusal(export: &Export, bindings: &[BoundSecret]) -> PreSessionRefusal {
    let words = diagnostic(export, bindings);
    let (class, status) = classify(export);
    PreSessionRefusal::from_parts(class, words, status, None)
}

fn classify(export: &Export) -> (RefusalClass, Option<i64>) {
    let Some(error) = export.error.as_ref() else {
        return (RefusalClass::Other, None);
    };
    let Some(code) = error.code.as_deref() else {
        return (RefusalClass::Other, None);
    };
    let status = code
        .parse::<i64>()
        .ok()
        .filter(|status| (100..=599).contains(status));
    let class = if status == Some(429) {
        RefusalClass::RateLimit
    } else {
        RefusalClass::Other
    };
    (class, status)
}
