//! Strict, fail-closed parsing for crew JSON files and `--seat <SEAT>=<SPEC>`
//! CLI flags (decision 0136 ruling 3).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use brokkr_core::canonical::parse_strict;
use brokkr_core::crew::CrewLimits;
use serde::Deserialize;

use super::{CrewError, CrewSeatSpec};
use crate::agents::{valid_name, NAME_GRAMMAR};

/// One seat entry inside a crew JSON file (or inline JSON `--seat` spec).
/// Kept distinct from [`CrewSeatSpec`] so JSON files cannot smuggle internal
/// CLI-shorthand fields like `uniform_effort` (decision 0071 ruling 3).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CrewFileSeatSpec {
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    models: Option<Vec<String>>,
    #[serde(default)]
    efforts: Option<BTreeMap<String, String>>,
    #[serde(default)]
    limits: Option<CrewLimits>,
}

impl CrewFileSeatSpec {
    pub(super) fn into_spec(self) -> CrewSeatSpec {
        CrewSeatSpec {
            agent: self.agent,
            models: self.models,
            efforts: self.efforts,
            uniform_effort: None,
            limits: self.limits,
        }
    }
}

/// Top-level schema of `<library>/crews/<name>.json`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CrewFile {
    #[serde(default)]
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) description: Option<String>,
    pub(super) seats: BTreeMap<String, CrewFileSeatSpec>,
}

/// Parse a crew JSON file strictly (rejecting duplicate keys and unknown fields).
pub(super) fn crew_file(bytes: &[u8], path: &Path) -> Result<CrewFile, CrewError> {
    let text = std::str::from_utf8(bytes).map_err(|error| CrewError::StrictJson {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })?;
    let value = parse_strict(text).map_err(|error| CrewError::StrictJson {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })?;
    serde_json::from_value(value).map_err(|error| CrewError::ParseCrewFile {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })
}

/// Parse one `--seat <SEAT>=<SPEC>` CLI flag.
pub(super) fn seat_flag(raw: &str) -> Result<(String, CrewSeatSpec), CrewError> {
    let Some((seat, spec_raw)) = raw.split_once('=') else {
        return Err(CrewError::InvalidSeatFlag {
            raw: raw.to_string(),
            reason: "expected '<SEAT>=<SPEC>' (for example 'implement=fast-implementer' or \
                     'implement=models=flash,efforts=flash:high')"
                .to_string(),
        });
    };
    validate_site_address(seat, raw)?;
    if spec_raw.trim().is_empty() {
        return Err(CrewError::InvalidSeatFlag {
            raw: raw.to_string(),
            reason: "seat binding specification after '=' must not be empty".to_string(),
        });
    }
    let spec = if spec_raw.starts_with('{') {
        parse_json_seat_spec(spec_raw, raw)?
    } else if spec_raw.contains('=') {
        parse_kv_seat_spec(spec_raw, raw)?
    } else {
        parse_bare_agent_spec(spec_raw, raw)?
    };
    spec.validate(seat, "CLI --seat flag")?;
    Ok((seat.to_string(), spec))
}

/// Validate a seat or site address (`<seat>`, `<seat>:<member>`, `<seat>:<step>:<member>`).
pub(super) fn validate_site_address(site: &str, context: &str) -> Result<(), CrewError> {
    let valid = !site.is_empty()
        && site.split(':').all(|part| {
            !part.is_empty() && part.chars().all(|c| !c.is_whitespace() && !c.is_control())
        });
    if !valid {
        return Err(CrewError::InvalidSeatFlag {
            raw: context.to_string(),
            reason: format!(
                "invalid seat address '{site}'; expected a non-empty seat or site path like \
                 'implement' or 'review:security'"
            ),
        });
    }
    Ok(())
}

fn parse_json_seat_spec(spec_raw: &str, raw: &str) -> Result<CrewSeatSpec, CrewError> {
    let value = parse_strict(spec_raw).map_err(|reason| CrewError::InvalidSeatFlag {
        raw: raw.to_string(),
        reason: format!("invalid JSON spec: {reason}"),
    })?;
    let parsed: CrewFileSeatSpec =
        serde_json::from_value(value).map_err(|error| CrewError::InvalidSeatFlag {
            raw: raw.to_string(),
            reason: format!("invalid JSON spec: {error}"),
        })?;
    Ok(parsed.into_spec())
}

fn parse_bare_agent_spec(spec_raw: &str, raw: &str) -> Result<CrewSeatSpec, CrewError> {
    if !valid_name(spec_raw) {
        return Err(CrewError::InvalidSeatFlag {
            raw: raw.to_string(),
            reason: format!(
                "'{spec_raw}' is not a valid agent name ({NAME_GRAMMAR}); pass a bare agent name, \
                 key=value pairs (agent=...,models=...,efforts=...,max_attempts=...,timeout_seconds=...), \
                 or a JSON object"
            ),
        });
    }
    Ok(CrewSeatSpec {
        agent: Some(spec_raw.to_string()),
        ..CrewSeatSpec::default()
    })
}

fn parse_kv_seat_spec(spec_raw: &str, raw: &str) -> Result<CrewSeatSpec, CrewError> {
    let mut spec = CrewSeatSpec::default();
    let mut seen = BTreeSet::new();
    for part in spec_raw.split(',') {
        let Some((key, value)) = part.split_once('=') else {
            return Err(CrewError::InvalidSeatFlag {
                raw: raw.to_string(),
                reason: format!("malformed clause '{part}'; expected key=value"),
            });
        };
        apply_kv_clause(&mut spec, &mut seen, key, value, raw)?;
    }
    Ok(spec)
}

#[derive(Clone, Copy)]
enum KvKey {
    Agent,
    Model,
    Models,
    Effort,
    Efforts,
    MaxAttempts,
    TimeoutSeconds,
}

impl KvKey {
    fn parse(key: &str, raw: &str) -> Result<Self, CrewError> {
        match key {
            "agent" => Ok(Self::Agent),
            "model" => Ok(Self::Model),
            "models" => Ok(Self::Models),
            "effort" => Ok(Self::Effort),
            "efforts" => Ok(Self::Efforts),
            "max_attempts" => Ok(Self::MaxAttempts),
            "timeout_seconds" => Ok(Self::TimeoutSeconds),
            other => Err(CrewError::InvalidSeatFlag {
                raw: raw.to_string(),
                reason: format!(
                    "unknown key '{other}'; valid keys are agent, model, models, effort, efforts, \
                     max_attempts, timeout_seconds"
                ),
            }),
        }
    }

    fn canonical(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Model | Self::Models => "models",
            Self::Effort | Self::Efforts => "efforts",
            Self::MaxAttempts => "max_attempts",
            Self::TimeoutSeconds => "timeout_seconds",
        }
    }
}

fn apply_kv_clause(
    spec: &mut CrewSeatSpec,
    seen: &mut BTreeSet<&'static str>,
    key: &str,
    value: &str,
    raw: &str,
) -> Result<(), CrewError> {
    let parsed = KvKey::parse(key, raw)?;
    let canonical = parsed.canonical();
    if !seen.insert(canonical) {
        return Err(CrewError::InvalidSeatFlag {
            raw: raw.to_string(),
            reason: format!(
                "duplicate key '{key}' (conflicts with an earlier '{canonical}' clause)"
            ),
        });
    }
    match parsed {
        KvKey::Agent => spec.agent = Some(value.to_string()),
        KvKey::Model => spec.models = Some(vec![value.to_string()]),
        KvKey::Models => spec.models = Some(value.split('+').map(str::to_string).collect()),
        KvKey::Effort => parse_effort_value(spec, value, raw)?,
        KvKey::Efforts => spec.efforts = Some(parse_efforts_map(value, raw)?),
        KvKey::MaxAttempts => {
            let n = value
                .parse::<u64>()
                .map_err(|_| CrewError::InvalidSeatFlag {
                    raw: raw.to_string(),
                    reason: format!("max_attempts '{value}' must be a positive integer"),
                })?;
            spec.limits
                .get_or_insert_with(CrewLimits::default)
                .max_attempts = Some(n);
        }
        KvKey::TimeoutSeconds => {
            let n = value
                .parse::<u64>()
                .map_err(|_| CrewError::InvalidSeatFlag {
                    raw: raw.to_string(),
                    reason: format!("timeout_seconds '{value}' must be a positive integer"),
                })?;
            spec.limits
                .get_or_insert_with(CrewLimits::default)
                .timeout_seconds = Some(n);
        }
    }
    Ok(())
}

fn parse_effort_value(spec: &mut CrewSeatSpec, value: &str, raw: &str) -> Result<(), CrewError> {
    if value.contains(':') {
        spec.efforts = Some(parse_efforts_map(value, raw)?);
    } else {
        spec.uniform_effort = Some(value.to_string());
    }
    Ok(())
}

fn parse_efforts_map(value: &str, raw: &str) -> Result<BTreeMap<String, String>, CrewError> {
    let mut efforts = BTreeMap::new();
    for entry in value.split('+') {
        let Some((model, level)) = entry.split_once(':') else {
            return Err(CrewError::InvalidSeatFlag {
                raw: raw.to_string(),
                reason: format!(
                    "malformed effort entry '{entry}'; expected '<model>:<level>' (separated by '+')"
                ),
            });
        };
        if efforts
            .insert(model.to_string(), level.to_string())
            .is_some()
        {
            return Err(CrewError::InvalidSeatFlag {
                raw: raw.to_string(),
                reason: format!("duplicate effort entry for model '{model}'"),
            });
        }
    }
    Ok(efforts)
}
