//! An export binds the served pin and, for level 2, the persisted turn.

use std::path::{Path, PathBuf};

use serde::{de, Deserialize, Deserializer};
use sha2::{Digest, Sha256};

use super::{plain, wire::FinishReason, Pin, TurnError};

#[derive(Deserialize)]
pub(super) struct Export {
    info: Info,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Info {
    id: String,
    #[serde(default)]
    location: Option<Location>,
    #[serde(default)]
    model: Option<SessionModel>,
}

#[derive(Deserialize)]
struct Location {
    #[serde(default)]
    directory: Option<PathBuf>,
}

#[derive(Deserialize)]
struct SessionModel {
    #[serde(rename = "providerID")]
    provider: String,
    id: String,
    #[serde(default)]
    variant: Option<String>,
}

struct Message {
    fields: MessageFields,
    digest: [u8; 32],
}

#[derive(Deserialize)]
struct MessageFields {
    id: String,
    model: Option<SessionModel>,
    #[serde(flatten)]
    kind: MessageKind,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum MessageKind {
    User,
    Assistant { finish: Option<FinishReason> },
    Idle { outcome: Outcome },
    ModelSwitched,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Succeeded,
    #[serde(other)]
    Other,
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Hash the canonical JSON of the whole message at the wire edge.
        // Identity alone would miss rewritten text and tool results.
        let wire = serde_json::Value::deserialize(deserializer)?;
        let canonical = serde_json::to_vec(&wire).map_err(de::Error::custom)?;
        let fields = serde_json::from_value(wire).map_err(de::Error::custom)?;
        Ok(Self {
            fields,
            digest: Sha256::digest(canonical).into(),
        })
    }
}

impl SessionModel {
    fn verify(&self, pin: &Pin) -> Result<(), TurnError> {
        let variant = self.variant.as_deref().ok_or(TurnError::ExportModel)?;
        if self.provider == pin.provider && self.id == pin.model_id && variant == pin.effort {
            return Ok(());
        }
        if ![self.provider.as_str(), self.id.as_str(), variant]
            .into_iter()
            .all(plain)
        {
            return Err(TurnError::Export);
        }
        Err(TurnError::Substitution {
            expected: format!("{} ({})", pin.model, pin.effort),
            served: format!("{}/{} ({})", self.provider, self.id, variant),
        })
    }
}

impl Export {
    pub(super) fn read(bytes: &[u8], session: &str) -> Result<Self, TurnError> {
        let export: Self = serde_json::from_slice(bytes).map_err(|_| TurnError::Export)?;
        if export.info.id != session {
            return Err(TurnError::ExportSession);
        }
        Ok(export)
    }

    pub(super) fn directory(&self) -> Option<&Path> {
        self.info
            .location
            .as_ref()
            .and_then(|location| location.directory.as_deref())
    }

    pub(super) fn verify_pin(&self, pin: &Pin) -> Result<(), TurnError> {
        self.info
            .model
            .as_ref()
            .ok_or(TurnError::ExportModel)?
            .verify(pin)?;
        let mut assistant = false;
        for message in &self.messages {
            let fields = &message.fields;
            if matches!(fields.kind, MessageKind::Assistant { .. }) {
                fields
                    .model
                    .as_ref()
                    .ok_or(TurnError::ExportModel)?
                    .verify(pin)?;
                assistant = true;
            } else if let Some(model) = &fields.model {
                model.verify(pin)?;
            }
        }
        assistant.then_some(()).ok_or(TurnError::Export)
    }

    pub(super) fn require_history(&self, before: &Self) -> Result<(), TurnError> {
        let history = self.messages.get(..before.messages.len());
        let matches = !before.messages.is_empty()
            && history.is_some_and(|history| {
                history
                    .iter()
                    .zip(&before.messages)
                    .all(|(after, old)| after.digest == old.digest)
            });
        matches.then_some(()).ok_or(TurnError::ExportHistory)
    }

    /// Decide once whether a warm turn's post-turn export confirmed the offered
    /// session, directory and pre-turn history, or declined as a mismatch.
    pub(super) fn check_warm(
        fetched: Result<Vec<u8>, TurnError>,
        session: &str,
        directory: &Path,
        before: &Self,
    ) -> Result<WarmExport, TurnError> {
        let (bytes, export) = match fetched.and_then(|bytes| {
            let export = Self::read(&bytes, session)?;
            Ok((bytes, export))
        }) {
            Ok(pair) => pair,
            Err(TurnError::ExportMissing) => {
                return Ok(WarmExport::Declined(WarmMismatch::Missing));
            }
            Err(TurnError::ExportTimedOut) => {
                return Ok(WarmExport::Declined(WarmMismatch::TimedOut));
            }
            Err(TurnError::ExportTooLarge) => {
                return Ok(WarmExport::Declined(WarmMismatch::TooLarge));
            }
            Err(TurnError::Export) => {
                return Ok(WarmExport::Declined(WarmMismatch::Unreadable));
            }
            Err(TurnError::ExportSession) => {
                return Ok(WarmExport::Declined(WarmMismatch::Session));
            }
            Err(TurnError::Spawn(_)) => {
                return Ok(WarmExport::Declined(WarmMismatch::Spawn));
            }
            Err(error) => return Err(error),
        };
        if export.directory() != Some(directory) {
            return Ok(WarmExport::Declined(WarmMismatch::Directory));
        }
        if export.require_history(before).is_err() {
            return Ok(WarmExport::Declined(WarmMismatch::History));
        }
        Ok(WarmExport::Confirmed(bytes, export))
    }

    pub(super) fn verify_turn(
        &self,
        directory: &Path,
        before: Option<&Self>,
        message: Option<&str>,
    ) -> Result<(), TurnError> {
        if self.directory() != Some(directory) {
            return Err(TurnError::ExportDirectory);
        }
        if let Some(before) = before {
            self.require_history(before)?;
        }
        self.verify_appended(before, message)
    }

    pub(super) fn verify_appended(
        &self,
        before: Option<&Self>,
        message: Option<&str>,
    ) -> Result<(), TurnError> {
        let message = message.ok_or(TurnError::ExportTurn)?;
        let start = if let Some(before) = before {
            if before.messages.iter().any(|old| old.fields.id == message) {
                return Err(TurnError::ExportTurn);
            }
            before.messages.len()
        } else {
            0
        };
        let [first, middle @ .., assistant, idle] = &self.messages[start..] else {
            return Err(TurnError::ExportTurn);
        };
        // Step part IDs do not survive in 2.x exports. Bind the streamed
        // final assistant message ID, its finish, and the following idle row.
        let same_turn = matches!(first.fields.kind, MessageKind::User)
            && middle
                .iter()
                .all(|row| matches!(row.fields.kind, MessageKind::Assistant { .. }))
            && assistant.fields.id == message
            && matches!(
                assistant.fields.kind,
                MessageKind::Assistant {
                    finish: Some(FinishReason::Stop)
                }
            )
            && matches!(
                idle.fields.kind,
                MessageKind::Idle {
                    outcome: Outcome::Succeeded
                }
            );
        same_turn.then_some(()).ok_or(TurnError::ExportTurn)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WarmMismatch {
    Missing,
    Spawn,
    TimedOut,
    TooLarge,
    Unreadable,
    Session,
    Directory,
    History,
}

impl WarmMismatch {
    pub(super) fn error(self) -> TurnError {
        match self {
            Self::Missing => TurnError::ExportMissing,
            Self::Spawn => TurnError::ExportSpawn,
            Self::TimedOut => TurnError::ExportTimedOut,
            Self::TooLarge => TurnError::ExportTooLarge,
            Self::Unreadable => TurnError::Export,
            Self::Session => TurnError::ExportSession,
            Self::Directory => TurnError::ExportDirectory,
            Self::History => TurnError::ExportHistory,
        }
    }
}

impl std::fmt::Display for WarmMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error().fmt(f)
    }
}

pub(super) enum WarmExport {
    Confirmed(Vec<u8>, Export),
    Declined(WarmMismatch),
}
