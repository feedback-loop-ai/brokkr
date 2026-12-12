//! The stored session is the only confirmation of the model and effort.

use serde::Deserialize;

use super::{plain, Pin, TurnError};

#[derive(Deserialize)]
struct Export {
    info: Info,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Info {
    id: String,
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
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum MessageInfo {
    User,
    Assistant {
        #[serde(flatten)]
        served: Served,
    },
}

#[derive(Deserialize)]
struct Served {
    #[serde(rename = "providerID")]
    provider: String,
    #[serde(rename = "modelID")]
    model: String,
    variant: String,
}

impl Served {
    fn verify(&self, pin: &Pin) -> Result<(), TurnError> {
        if self.provider == pin.provider && self.model == pin.model_id && self.variant == pin.effort
        {
            return Ok(());
        }
        if ![&self.provider, &self.model, &self.variant]
            .into_iter()
            .all(|word| plain(word))
        {
            return Err(TurnError::Export);
        }
        Err(TurnError::Substitution {
            expected: format!("{} ({})", pin.model, pin.effort),
            served: format!("{}/{} ({})", self.provider, self.model, self.variant),
        })
    }
}

pub(super) fn verify(bytes: &[u8], session: &str, pin: &Pin) -> Result<(), TurnError> {
    let export: Export = serde_json::from_slice(bytes).map_err(|_| TurnError::Export)?;
    if export.info.id != session {
        return Err(TurnError::Export);
    }
    let SessionModel {
        provider,
        id: model,
        variant,
    } = export.info.model;
    Served {
        provider,
        model,
        variant,
    }
    .verify(pin)?;
    let mut assistant = false;
    for message in export.messages {
        match message.info {
            MessageInfo::User => {}
            MessageInfo::Assistant { served } => {
                served.verify(pin)?;
                assistant = true;
            }
        }
    }
    if !assistant {
        return Err(TurnError::Export);
    }
    Ok(())
}
