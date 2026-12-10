//! An export binds the served pin and, for level 2, the persisted turn.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{plain, Pin, TurnError};

#[derive(Deserialize)]
pub(super) struct Export {
    info: Info,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Info {
    id: String,
    directory: PathBuf,
    model: SessionModel,
}

#[derive(Deserialize)]
struct SessionModel {
    #[serde(rename = "providerID")]
    provider: String,
    id: String,
    variant: String,
}

#[derive(Deserialize)]
struct Message {
    info: MessageInfo,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageInfo {
    id: String,
    #[serde(rename = "sessionID")]
    session: String,
    #[serde(flatten)]
    role: Role,
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum Role {
    User,
    Assistant {
        #[serde(flatten)]
        served: Served,
        finish: Option<String>,
    },
}

#[derive(Deserialize)]
struct Part {
    id: String,
    #[serde(rename = "type")]
    kind: PartKind,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum PartKind {
    StepFinish,
    #[serde(other)]
    Other,
}

/// The stream's final step_finish identifies the particular assistant
/// message and part that must have been appended to the export.
#[derive(Deserialize)]
pub(super) struct FinishedPart {
    id: Option<String>,
    #[serde(rename = "messageID")]
    message: Option<String>,
}

#[derive(Deserialize)]
struct Served {
    #[serde(rename = "providerID")]
    provider: String,
    #[serde(rename = "modelID")]
    model: String,
    variant: Option<String>,
}

impl Served {
    fn verify(&self, pin: &Pin) -> Result<(), TurnError> {
        let variant = self.variant.as_deref().unwrap_or("default");
        if self.provider == pin.provider && self.model == pin.model_id && variant == pin.effort {
            return Ok(());
        }
        if ![self.provider.as_str(), self.model.as_str(), variant]
            .into_iter()
            .all(plain)
        {
            return Err(TurnError::Export);
        }
        Err(TurnError::Substitution {
            expected: format!("{} ({})", pin.model, pin.effort),
            served: format!("{}/{} ({variant})", self.provider, self.model),
        })
    }
}

impl Export {
    pub(super) fn read(bytes: &[u8], session: &str) -> Result<Self, TurnError> {
        let export: Self = serde_json::from_slice(bytes).map_err(|_| TurnError::Export)?;
        if export.info.id != session
            || export
                .messages
                .iter()
                .any(|message| message.info.session != session)
        {
            return Err(TurnError::ExportSession);
        }
        Ok(export)
    }

    pub(super) fn directory(&self) -> &Path {
        &self.info.directory
    }

    pub(super) fn verify_pin(&self, pin: &Pin) -> Result<(), TurnError> {
        let SessionModel {
            provider,
            id,
            variant,
        } = &self.info.model;
        Served {
            provider: provider.clone(),
            model: id.clone(),
            variant: Some(variant.clone()),
        }
        .verify(pin)?;
        let mut assistant = false;
        for message in &self.messages {
            if let Role::Assistant { served, .. } = &message.info.role {
                served.verify(pin)?;
                assistant = true;
            }
        }
        if !assistant {
            return Err(TurnError::Export);
        }
        Ok(())
    }

    pub(super) fn verify_turn(
        &self,
        directory: &Path,
        before: Option<&Self>,
        finish: Option<&FinishedPart>,
    ) -> Result<(), TurnError> {
        if self.directory() != directory {
            return Err(TurnError::ExportDirectory);
        }
        let finish = finish.ok_or(TurnError::ExportTurn)?;
        let start = before.map_or(0, |export| export.messages.len());
        let Some((history, appended)) = self.messages.split_at_checked(start) else {
            return Err(TurnError::ExportTurn);
        };
        if let Some(before) = before {
            if !history
                .iter()
                .zip(&before.messages)
                .all(|(after, old)| after.info.id == old.info.id)
                || history
                    .iter()
                    .any(|message| Some(message.info.id.as_str()) == finish.message.as_deref())
            {
                return Err(TurnError::ExportTurn);
            }
        }
        let [first, .., last] = appended else {
            return Err(TurnError::ExportTurn);
        };
        let same_turn = matches!(first.info.role, Role::User)
            && appended[1..]
                .iter()
                .all(|message| matches!(message.info.role, Role::Assistant { .. }))
            && Some(last.info.id.as_str()) == finish.message.as_deref()
            && matches!(&last.info.role, Role::Assistant { finish: Some(reason), .. } if reason == "stop")
            && last.parts.iter().any(|part| {
                part.kind == PartKind::StepFinish && Some(part.id.as_str()) == finish.id.as_deref()
            });
        same_turn.then_some(()).ok_or(TurnError::ExportTurn)
    }
}

#[cfg(test)]
pub(super) fn verify(bytes: &[u8], session: &str, pin: &Pin) -> Result<(), TurnError> {
    Export::read(bytes, session)?.verify_pin(pin)
}
