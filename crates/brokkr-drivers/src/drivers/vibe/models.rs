//! The measured Mistral Vibe 3.2.7 model catalogue and per-model thinking levels.

use crate::adapters::stream_turn::plain;

const LARGE_EFFORTS: &[&str] = &["low", "medium", "high"];
const FLASH_EFFORTS: &[&str] = &["off", "low", "medium", "high"];
const NANO_EFFORTS: &[&str] = &["off", "low", "high", "max"];

struct ModelEntry {
    alias: &'static str,
    id: &'static str,
    efforts: &'static [&'static str],
}

const MODELS: &[ModelEntry] = &[
    ModelEntry {
        alias: "vibe-mistral-large-4",
        id: "mistral-large-4-0",
        efforts: LARGE_EFFORTS,
    },
    ModelEntry {
        alias: "vibe-mistral-5-flash",
        id: "mistral-5-0-flash",
        efforts: FLASH_EFFORTS,
    },
    ModelEntry {
        alias: "vibe-mistral-5-nano",
        id: "mistral-5-0-nano",
        efforts: NANO_EFFORTS,
    },
];

/// The validated request pin and the concrete served id Mistral Vibe reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    pub(crate) served: &'static str,
    pub(crate) effort: String,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("vibe seat needs a model pin (--model) and a thinking level pin (--thinking)")]
    MissingPin,
    #[error("vibe seat requires a plain model id and thinking level")]
    NonePlain,
    #[error("vibe model is outside the measured {measured} catalogue")]
    Model { measured: &'static str },
    #[error("vibe model '{model}' does not offer the requested thinking level; choose {allowed}")]
    Effort {
        model: &'static str,
        allowed: String,
    },
}

impl Pin {
    pub(crate) fn read(model: Option<&str>, effort: Option<&str>) -> Result<Self, Error> {
        let (Some(model), Some(effort)) = (model, effort) else {
            return Err(Error::MissingPin);
        };
        if !plain(model) || !plain(effort) {
            return Err(Error::NonePlain);
        }
        let entry = MODELS
            .iter()
            .find(|entry| entry.alias == model || entry.id == model)
            .ok_or(Error::Model {
                measured: super::VERSION,
            })?;
        if !entry.efforts.contains(&effort) {
            return Err(Error::Effort {
                model: entry.id,
                allowed: entry.efforts.join(", "),
            });
        }
        Ok(Self {
            served: entry.id,
            effort: effort.to_owned(),
        })
    }
}
