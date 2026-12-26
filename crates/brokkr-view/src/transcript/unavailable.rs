//! The closed transcript unavailability vocabulary and its one shared display
//! derivation (decisions 0055 and 0180; decision 0071 rulings 2 and 7).

use serde::{Deserialize, Serialize};

/// The closed unavailability vocabulary the command delta fixes, plus
/// `Reaped` for kept session files removed by `brokkr system reap-sessions`
/// (decision 0180 ruling 4).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unavailable {
    NoReference,
    None,
    UnsupportedKind,
    Unannounced,
    MissingHome,
    InvalidReference,
    UnsafePath,
    NotFound,
    Reaped,
    AmbiguousSource,
    DiscoveryLimit,
    Unreadable,
    UnsupportedFormat,
    TurnNotRetained,
}

impl Unavailable {
    pub fn as_str(self) -> &'static str {
        match self {
            Unavailable::NoReference => "no-reference",
            Unavailable::None => "none",
            Unavailable::UnsupportedKind => "unsupported-kind",
            Unavailable::Unannounced => "unannounced",
            Unavailable::MissingHome => "missing-home",
            Unavailable::InvalidReference => "invalid-reference",
            Unavailable::UnsafePath => "unsafe-path",
            Unavailable::NotFound => "not-found",
            Unavailable::Reaped => "reaped",
            Unavailable::AmbiguousSource => "ambiguous-source",
            Unavailable::DiscoveryLimit => "discovery-limit",
            Unavailable::Unreadable => "unreadable",
            Unavailable::UnsupportedFormat => "unsupported-format",
            Unavailable::TurnNotRetained => "turn-not-retained",
        }
    }
}

/// The sanitized explanation that accompanies each closed reason.
pub fn explanation_for(reason: Unavailable) -> String {
    match reason {
        Unavailable::NoReference => "no transcript reference was recorded".to_string(),
        Unavailable::None => "the recorded reference is explicitly none".to_string(),
        Unavailable::UnsupportedKind => "the recorded transcript kind is not supported".to_string(),
        Unavailable::Unannounced => "the recorded reference has no locator".to_string(),
        Unavailable::MissingHome => "the recorded reference has no home".to_string(),
        Unavailable::InvalidReference => {
            "the recorded reference is not valid for its kind".to_string()
        }
        Unavailable::UnsafePath => {
            "no safe unique transcript source exists below the recorded home".to_string()
        }
        Unavailable::NotFound => "no retained transcript file was found".to_string(),
        Unavailable::Reaped => "the kept session files for this transcript were reaped".to_string(),
        Unavailable::AmbiguousSource => {
            "more than one safe transcript source matches the reference".to_string()
        }
        Unavailable::DiscoveryLimit => "the transcript lookup exceeded its entry bound".to_string(),
        Unavailable::Unreadable => "the transcript source could not be read".to_string(),
        Unavailable::UnsupportedFormat => "DSH transcript format is not supported".to_string(),
        Unavailable::TurnNotRetained => {
            "the requested turn is outside the retained projection".to_string()
        }
    }
}

/// The explanation for a reaped transcript carrying the RFC 3339 instant the
/// reaper recorded (decision 0180 ruling 4).
pub fn reaped_explanation(reaped_at: &str) -> String {
    format!("the kept session files for this transcript were reaped at {reaped_at}")
}

/// The one operator-facing status line every surface derives for a refused or
/// reaped transcript read (decision 0071 ruling 7; decision 0180 ruling 4).
/// A reaped session carries a typed `reaped` notice rather than `unavailable`.
pub fn status_line(reason: Unavailable, explanation: &str) -> String {
    match reason {
        Unavailable::Reaped => format!("transcript reaped: {explanation}"),
        Unavailable::NoReference
        | Unavailable::None
        | Unavailable::UnsupportedKind
        | Unavailable::Unannounced
        | Unavailable::MissingHome
        | Unavailable::InvalidReference
        | Unavailable::UnsafePath
        | Unavailable::NotFound
        | Unavailable::AmbiguousSource
        | Unavailable::DiscoveryLimit
        | Unavailable::Unreadable
        | Unavailable::UnsupportedFormat
        | Unavailable::TurnNotRetained => {
            format!("transcript unavailable: {}: {explanation}", reason.as_str())
        }
    }
}
