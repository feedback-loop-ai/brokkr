//! Decision 0186. One ephemeral, non-resumable forge-driver/v1 exchange.
//! The service transports bytes. Only the host chooses their destinations.
use crate::{Body, Message, ResultStatus, PROTO};
use brokkr_core::realms::Boundary;
use serde::Deserialize;
use serde_json::{json, Value};

/// The only manifest pin this executor understands.
pub fn pin() -> Value {
    json!({"boundary": Boundary::MicroVm, "protocol": PROTO, "cleanup": "verified"})
}

/// An attempt's portable input. No ambient host paths, journal or secret bindings.
pub struct Turn<'a> {
    pub effect: &'a str,
    pub attempt: &'a str,
    pub site: &'a str,
    pub feature: &'a str,
    pub input_digest: &'a str,
}

impl Turn<'_> {
    pub fn start(&self) -> Message {
        Message::new(Body::Start {
            effect_id: self.effect.into(),
            attempt_id: self.attempt.into(),
            seat: self.site.into(),
            input: json!({"feature": self.feature, "input_digest": self.input_digest}),
            probe: None,
            idempotency_key: None,
        })
    }

    /// Require both echoes before releasing even a single artifact.
    pub fn admit(&self, reply: Reply) -> Result<Returned, Fault> {
        if reply.accepted.proto != PROTO || reply.result.proto != PROTO {
            return Err(Fault::Protocol);
        }
        let Body::Accepted {
            effect_id,
            attempt_id,
            session_ref: None,
            idempotency_key: None,
        } = reply.accepted.body
        else {
            return Err(Fault::Protocol);
        };
        if (effect_id.as_str(), attempt_id.as_str()) != (self.effect, self.attempt) {
            return Err(Fault::Protocol);
        }
        let Body::Result {
            effect_id,
            attempt_id,
            status: ResultStatus::Succeeded,
            result: Some(record),
            error: None,
            refusal: None,
        } = reply.result.body
        else {
            return Err(Fault::Result);
        };
        if (effect_id.as_str(), attempt_id.as_str()) != (self.effect, self.attempt) {
            return Err(Fault::Protocol);
        }
        let Verdict { result } = serde_json::from_value(record).map_err(|_| Fault::Result)?;
        Ok(Returned {
            result,
            patch: reply.patch,
            artifacts: reply.artifacts,
        })
    }
}

/// A remote driver has no checkpoint, session or engine evidence channel.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    result: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub accepted: Message,
    pub result: Message,
    pub patch: Option<Vec<u8>>,
    pub artifacts: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub struct Returned {
    pub result: String,
    pub patch: Option<Vec<u8>>,
    pub artifacts: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Fault {
    #[error("microvm executor transport failed")]
    Transport,
    #[error("microvm executor did not confirm the forge-driver/v1 attempt")]
    Protocol,
    #[error("microvm executor returned no valid successful verdict")]
    Result,
    #[error("microvm teardown could not be verified")]
    Cleanup,
}

#[cfg(test)]
mod tests;
