//! Launch-time crew binding (decision 0136, Slice 1): typed crew files under
//! `<library>/crews/<name>.json`, explicit paths via `--crew <NAME_OR_PATH>`,
//! repeatable `--seat <SEAT>=<SPEC>` CLI overrides, linear precedence
//! (`base < extends < --crew < --seat`), typed-tree resolution over agent/seat
//! structures, and manifest drift diagnostics.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::crew::CrewLimits;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::agents::{valid_name, NAME_GRAMMAR};

pub(in crate::bundle) mod bind;
mod load;
mod parse;

#[cfg(test)]
pub(in crate::bundle) use load::SeatBindingKind;
pub(crate) use load::{crews_dir_for, manifest_diff, ResolvedCrew};
pub(in crate::bundle) use load::{CrewInput, ResolvedSeatBinding};

/// Default crews library directory name, sibling to `agents/` and `adapters/`.
pub const DEFAULT_CREWS_DIR: &str = "crews";

/// Typed refusal for crew loading, parsing, and resolution (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub enum CrewError {
    #[error("--crew value must not be empty")]
    EmptyCrewName,
    #[error(
        "crew name '{name}' does not match {NAME_GRAMMAR}; pass a valid crew name under \
         crews/<name>.json or an explicit file path"
    )]
    InvalidCrewName { name: String },
    #[error(
        "crew file '{}' does not exist (decision 0136): create it or pass an existing crew name \
         or path",
        .path.display()
    )]
    MissingCrewFile { path: PathBuf },
    #[error("reading crew file '{}': {source}", .path.display())]
    ReadCrewFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("crew file '{}' is not valid strict JSON: {reason}", .path.display())]
    StrictJson { path: PathBuf, reason: String },
    #[error("crew file '{}' failed schema validation: {reason}", .path.display())]
    ParseCrewFile { path: PathBuf, reason: String },
    #[error(
        "crew file '{}' declares name '{declared}', which does not match expected crew name \
         '{expected}'",
        .path.display()
    )]
    NameMismatch {
        path: PathBuf,
        declared: String,
        expected: String,
    },
    #[error("crew file '{}' declares an empty 'seats' map; a crew must bind at least one seat", .path.display())]
    EmptySeats { path: PathBuf },
    #[error(
        "crew binding for seat '{site}' ({origin}) is empty; specify at least one of agent, \
         models, efforts, or limits"
    )]
    EmptyBinding { site: String, origin: &'static str },
    #[error("crew binding for seat '{site}' ({origin}): {reason}")]
    InvalidField {
        site: String,
        origin: &'static str,
        reason: String,
    },
    #[error(
        "duplicate --seat binding for '{seat}'; each seat may be bound at most once on the \
         command line"
    )]
    DuplicateSeatFlag { seat: String },
    #[error("invalid --seat '{raw}': {reason}")]
    InvalidSeatFlag { raw: String, reason: String },
    #[error(
        "crew binds unknown seat(s): {}; declared seats/sites in this recipe: {}",
        .unknown.join(", "),
        .known.join(", ")
    )]
    UnknownSeats {
        unknown: Vec<String>,
        known: Vec<String>,
    },
    #[error(
        "crew binds models/efforts onto inline seat '{site}', which has no base agent; swap it \
         to a named agent with 'agent' or target an agent-backed seat"
    )]
    InlineRequiresAgent { site: String },
    #[error(
        "crew binds agent/models/efforts onto container seat '{site}' ({shape}); address its \
         individual member, step, or case (for example '{site}:<member>')"
    )]
    ContainerSite { site: String, shape: &'static str },
    #[error(
        "crew binds 'limits' onto '{site}', which is a nested member, step, or case; limits \
         belong to top-level seats only"
    )]
    MemberLimits { site: String },
    #[error(
        "crew binding for '{site}' names effort for model '{model}', which is not in its \
         resolved models chain [{}]",
        .chain.join(", ")
    )]
    UnmatchedEffortModel {
        site: String,
        model: String,
        chain: Vec<String>,
    },
    #[error(
        "duplicate --model override for '{seat}'; each seat may have at most one --model \
         override on the command line"
    )]
    DuplicateModelFlag { seat: String },
    #[error("invalid --model '{raw}': {reason}")]
    InvalidModelFlag { raw: String, reason: String },
    #[error(
        "cannot combine --model and --seat for '{seat}'; use either --model to pin one of the \
         agent's declared models or --seat for a full seat binding"
    )]
    ConflictingModelAndSeatFlag { seat: String },
    #[error(
        "cannot combine --model with a crew binding for '{seat}'; use --seat to replace the crew \
         binding on '{seat}' or remove '{seat}' from the crew"
    )]
    ConflictingModelAndCrew { seat: String },
    #[error(
        "model override for seat '{site}' requests '{model}', which is not in agent '{agent}' \
         declared models [{}]",
        .declared.join(", ")
    )]
    UndeclaredModelOverride {
        site: String,
        agent: String,
        model: String,
        declared: Vec<String>,
    },
}

/// How `--crew` named the crew file: a library name or an explicit filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CrewSource {
    Name(String),
    Path(PathBuf),
}

impl CrewSource {
    /// Classify a `--crew <NAME_OR_PATH>` argument (decision 0136 ruling 3).
    pub fn parse(raw: &str) -> Result<CrewSource, CrewError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CrewError::EmptyCrewName);
        }
        let is_path = trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.starts_with('.')
            || trimmed.ends_with(".json");
        if is_path {
            return Ok(CrewSource::Path(PathBuf::from(trimmed)));
        }
        if !valid_name(trimmed) {
            return Err(CrewError::InvalidCrewName {
                name: trimmed.to_string(),
            });
        }
        Ok(CrewSource::Name(trimmed.to_string()))
    }
}

/// One seat binding specification, from either a crew file or a `--seat` CLI flag.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewSeatSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<CrewLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uniform_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<BTreeMap<String, String>>,
}

impl CrewSeatSpec {
    /// Whether this spec changes the seat's agent or model/effort chain (not limits alone).
    pub(crate) fn binds_execution(&self) -> bool {
        self.agent.is_some()
            || self.models.is_some()
            || self.efforts.is_some()
            || self.uniform_effort.is_some()
    }

    /// Validate all fields fail-closed.
    pub(crate) fn validate(&self, site: &str, origin: &'static str) -> Result<(), CrewError> {
        if !self.binds_execution() && self.limits.is_none() {
            return Err(CrewError::EmptyBinding {
                site: site.to_string(),
                origin,
            });
        }
        self.validate_agent_and_models(site, origin)?;
        self.validate_efforts_and_limits(site, origin)?;
        Ok(())
    }

    fn validate_agent_and_models(&self, site: &str, origin: &'static str) -> Result<(), CrewError> {
        if let Some(agent) = &self.agent {
            if !valid_name(agent) {
                return Err(invalid_field(
                    site,
                    origin,
                    format!("agent '{agent}' does not match {NAME_GRAMMAR}"),
                ));
            }
        }
        if let Some(models) = &self.models {
            if models.is_empty() {
                return Err(invalid_field(
                    site,
                    origin,
                    "'models' must not be empty".to_string(),
                ));
            }
            for model in models {
                if !valid_name(model) {
                    return Err(invalid_field(
                        site,
                        origin,
                        format!("model '{model}' does not match {NAME_GRAMMAR}"),
                    ));
                }
            }
        }
        Ok(())
    }

    fn validate_efforts_and_limits(
        &self,
        site: &str,
        origin: &'static str,
    ) -> Result<(), CrewError> {
        if self.efforts.is_some() && self.uniform_effort.is_some() {
            return Err(invalid_field(
                site,
                origin,
                "cannot combine per-model 'efforts' with uniform 'effort'".to_string(),
            ));
        }
        if let Some(level) = &self.uniform_effort {
            if level.trim().is_empty() {
                return Err(invalid_field(
                    site,
                    origin,
                    "'effort' must not be empty".to_string(),
                ));
            }
        }
        self.validate_efforts(site, origin)?;
        self.validate_limits(site, origin)
    }

    fn validate_efforts(&self, site: &str, origin: &'static str) -> Result<(), CrewError> {
        let Some(efforts) = &self.efforts else {
            return Ok(());
        };
        for (model, level) in efforts {
            if !valid_name(model) {
                return Err(invalid_field(
                    site,
                    origin,
                    format!("effort model '{model}' does not match {NAME_GRAMMAR}"),
                ));
            }
            if level.trim().is_empty() {
                return Err(invalid_field(
                    site,
                    origin,
                    format!("effort level for '{model}' must not be empty"),
                ));
            }
            if let Some(models) = &self.models {
                if !models.contains(model) {
                    return Err(CrewError::UnmatchedEffortModel {
                        site: site.to_string(),
                        model: model.clone(),
                        chain: models.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    fn validate_limits(&self, site: &str, origin: &'static str) -> Result<(), CrewError> {
        let Some(limits) = &self.limits else {
            return Ok(());
        };
        if limits.max_attempts.is_none() && limits.timeout_seconds.is_none() {
            return Err(invalid_field(
                site,
                origin,
                "'limits' must specify max_attempts and/or timeout_seconds".to_string(),
            ));
        }
        if limits.max_attempts == Some(0) {
            return Err(invalid_field(
                site,
                origin,
                "'limits.max_attempts' must be >= 1".to_string(),
            ));
        }
        if limits.timeout_seconds == Some(0) {
            return Err(invalid_field(
                site,
                origin,
                "'limits.timeout_seconds' must be >= 1".to_string(),
            ));
        }
        Ok(())
    }
}

/// The crew, per-seat bindings, and per-seat declared-model overrides
/// requested at launch or compile time (decision 0136; decision 0181).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew: Option<CrewSource>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seats: BTreeMap<String, CrewSeatSpec>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
}

impl CrewRequest {
    pub fn is_empty(&self) -> bool {
        self.crew.is_none() && self.seats.is_empty() && self.models.is_empty()
    }

    /// Parse `--crew`, repeatable `--seat`, and repeatable `--model` CLI flags
    /// into an optional typed [`CrewRequest`], refusing malformed specs,
    /// duplicates, and conflicting `--model`/`--seat` targets.
    pub fn from_cli(
        crew: Option<&str>,
        seats: &[String],
        models: &[String],
    ) -> Result<Option<CrewRequest>, CrewError> {
        let crew = crew.map(CrewSource::parse).transpose()?;
        let mut parsed_seats = BTreeMap::new();
        for raw in seats {
            let (seat, spec) = parse::seat_flag(raw)?;
            if parsed_seats.insert(seat.clone(), spec).is_some() {
                return Err(CrewError::DuplicateSeatFlag { seat });
            }
        }
        let mut parsed_models = BTreeMap::new();
        for raw in models {
            let (seat, model) = parse::model_flag(raw)?;
            if parsed_seats.contains_key(&seat) {
                return Err(CrewError::ConflictingModelAndSeatFlag { seat });
            }
            if parsed_models.insert(seat.clone(), model).is_some() {
                return Err(CrewError::DuplicateModelFlag { seat });
            }
        }
        let request = CrewRequest {
            crew,
            seats: parsed_seats,
            models: parsed_models,
        };
        Ok((!request.is_empty()).then_some(request))
    }

    /// Anchor any relative explicit `--crew` path to `base` (used by `QueuedLaunch`
    /// and CLI layout resolution).
    pub fn anchor(&self, base: &Path) -> CrewRequest {
        let crew = match &self.crew {
            Some(CrewSource::Path(path)) => Some(CrewSource::Path(base.join(path))),
            other => other.clone(),
        };
        CrewRequest {
            crew,
            seats: self.seats.clone(),
            models: self.models.clone(),
        }
    }
}

fn invalid_field(site: &str, origin: &'static str, reason: String) -> CrewError {
    CrewError::InvalidField {
        site: site.to_string(),
        origin,
        reason,
    }
}

#[cfg(test)]
mod tests;
