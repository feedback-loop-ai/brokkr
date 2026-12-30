//! A warm export covers the whole session. Bind its old events to the last
//! audited visit and require Muse to identify that visit's terminal record.

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{wire, Error, JsonSource, SessionLog};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct Receipt {
    pub(in super::super) locator: String,
    pub(in super::super) workdir: PathBuf,
    bytes: usize,
    log_digest: String,
    #[serde(deserialize_with = "crate::object::one")]
    export: Prefix,
    #[serde(deserialize_with = "crate::object::one")]
    terminal: Terminal,
    pub(in super::super) turns: u64,
    model: String,
    creation_model: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "Visit::read"
    )]
    pub(in super::super) boxed: Option<Visit>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct Visit {
    pub(in super::super) turn_id: String,
    pub(in super::super) history: String,
    #[serde(deserialize_with = "word")]
    history_format: HistoryFormat,
}

// Serde also accepts a unit variant as a one-key map. The receipt and
// durable verdicts use only the string form.
pub(super) fn word<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<T, D::Error> {
    use serde::de::IntoDeserializer;
    T::deserialize(String::deserialize(input)?.into_deserializer())
}

// A receipt without this marker may chain items in ID order. Decline it
// during decoding, before session/resume can expose the mismatch.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum HistoryFormat {
    FirstAppearance,
}

impl Visit {
    fn read<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Self>, D::Error> {
        use serde::de::Error as _;
        let visit: Self = crate::object::one(input)?;
        // MSP uses command_id().to_string() as the turn ID.
        let turn = Uuid::parse_str(&visit.turn_id).map_err(D::Error::custom)?;
        if turn.get_version() != Some(uuid::Version::SortRand)
            || turn.get_variant() != uuid::Variant::RFC4122
            || turn.to_string() != visit.turn_id
            || !brokkr_core::canonical::is_sha256_hex(&visit.history)
        {
            return Err(D::Error::custom("invalid Muse visit"));
        }
        Ok(Some(visit))
    }

    pub(in super::super) fn new(turn_id: String, history: String) -> Self {
        Self {
            turn_id,
            history,
            history_format: HistoryFormat::FirstAppearance,
        }
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Prefix {
    events: usize,
    digest: String,
    gaps: u64,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Terminal {
    id: String,
    sequence: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct History {
    terminal: Option<Terminal>,
    resumed: Option<(Resume, u64)>,
    pub(super) work_started: bool,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Resume {
    #[serde(deserialize_with = "wire::uuid")]
    session_id: Uuid,
    prior_turn_count: u64,
    resumed_from_record_id: String,
    resumed_from_sequence: u64,
    schema_version: u32,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

impl Receipt {
    pub(super) fn floor(&self) -> u64 {
        self.terminal.sequence
    }

    pub(in super::super) fn read(file: &mut dyn Read, size: u64) -> io::Result<Self> {
        if size > 64 * 1024 {
            return Err(io::Error::other("oversized Muse receipt"));
        }
        // A writer can grow the file after the metadata check.
        let mut text = String::new();
        file.take(size + 1).read_to_string(&mut text)?;
        if text.len() as u64 != size {
            return Err(io::Error::other("Muse receipt size changed during read"));
        }
        let receipt = crate::object::json(&text, |reader| crate::object::one(reader))?;
        Ok(receipt)
    }

    pub(in super::super) fn matches(&self, locator: &str, bytes: &[u8]) -> bool {
        self.locator == locator && self.bytes == bytes.len() && self.log_digest == digest(bytes)
    }

    pub(in super::super) fn matches_file(
        &self,
        locator: &str,
        file: &mut File,
    ) -> io::Result<bool> {
        let expected = self.bytes as u64;
        if self.locator != locator || file.metadata()?.len() != expected {
            return Ok(false);
        }
        let mut hash = Sha256::new();
        let count = io::copy(&mut file.take(expected.saturating_add(1)), &mut hash)?;
        Ok(count == expected && self.log_digest == hex::encode(hash.finalize()))
    }

    pub(super) fn suffix<'a>(&self, locator: &str, bytes: &'a [u8]) -> Result<&'a [u8], Error> {
        let prefix = bytes.get(..self.bytes).ok_or(Error::Continuity)?;
        if !self.matches(locator, prefix) {
            return Err(Error::Continuity);
        }
        Ok(&bytes[self.bytes..])
    }

    pub(super) fn new(
        locator: String,
        workdir: PathBuf,
        model: String,
        bytes: &[u8],
        log: SessionLog,
        prior: Option<&Self>,
        session: Uuid,
    ) -> Result<Self, Error> {
        let terminal = log.history.terminal.ok_or(Error::Continuity)?;
        let turns = match (prior, log.history.resumed) {
            (None, None) => 1,
            (Some(old), Some((resume, resumed_sequence)))
                if resume.session_id == session
                    && resume.schema_version == 1
                    && resume.prior_turn_count == old.turns
                    && resume.resumed_from_record_id == old.terminal.id
                    && resume.resumed_from_sequence == old.terminal.sequence
                    && resumed_sequence > old.terminal.sequence =>
            {
                old.turns.saturating_add(1)
            }
            _ => return Err(Error::Continuity),
        };
        Ok(Self {
            locator,
            workdir,
            boxed: None,
            creation_model: prior.map_or_else(|| model.clone(), |old| old.creation_model.clone()),
            model,
            bytes: bytes.len(),
            log_digest: digest(bytes),
            export: log.prefix,
            terminal,
            turns,
        })
    }
}

impl History {
    pub(super) fn observe(&mut self, row: &Value, source: JsonSource) -> Result<(), Error> {
        if row["payload_type"] == "session.resumed" {
            let resume =
                Resume::deserialize(&row["payload"]["record"]).map_err(|_| source.error())?;
            let sequence = row["sequence"].as_u64().ok_or(source.error())?;
            if self.resumed.replace((resume, sequence)).is_some() || self.work_started {
                return Err(source.error());
            }
        } else if !startup(row) {
            self.work_started = true;
            if let Some((_, resumed_sequence)) = &self.resumed {
                let sequence = row.get("sequence").unwrap_or(&row["position"]["sequence"]);
                if sequence.as_u64().ok_or(source.error())? <= *resumed_sequence {
                    return Err(source.error());
                }
            }
        }
        if row["payload_type"] == "runtime.session" && row["payload"]["event"]["kind"] == "terminal"
        {
            let terminal = Terminal {
                id: row["id"].as_str().ok_or(source.error())?.to_owned(),
                sequence: row["sequence"].as_u64().ok_or(source.error())?,
            };
            if self.terminal.replace(terminal).is_some() {
                return Err(source.error());
            }
        }
        Ok(())
    }
}

// Only the observed session-opening records may precede the resume proof.
fn startup(row: &Value) -> bool {
    match row["payload_type"].as_str() {
        Some(
            "runtime.session.route_facts"
            | "runtime.model_reconfigure.completed"
            | "runtime.session_start.intake_v3"
            | "session.started"
            | "session.workspace_branch.observed"
            | "session.opened.observed",
        ) => true,
        Some("runtime.command_intake.received") => {
            row["payload"]["record"]["command"]["kind"] == "session_start"
        }
        Some("runtime.session") => row["payload"]["kind"] == "security_mode",
        _ => false,
    }
}

impl Prefix {
    pub(super) fn of(events: &[Value], gaps: u64) -> Result<Self, Error> {
        let bytes = serde_json::to_vec(events).map_err(|_| Error::Export)?;
        Ok(Self {
            events: events.len(),
            digest: digest(&bytes),
            gaps,
        })
    }

    pub(super) fn split<'a>(
        prior: Option<&Receipt>,
        events: &'a [Value],
    ) -> Result<(&'a [Value], u64), Error> {
        let Some(old) = prior else {
            return Ok((events, 0));
        };
        let prefix = events.get(..old.export.events).ok_or(Error::Continuity)?;
        if Self::of(prefix, old.export.gaps)? != old.export {
            return Err(Error::Continuity);
        }
        Ok((&events[old.export.events..], old.export.gaps))
    }
}

/// Opening metadata names the creation model, while the effective
/// configuration and all served-model claims must match the new pin.
pub(super) fn verify_models(row: &Value, pin: &str, prior: Option<&Receipt>) -> Result<(), Error> {
    let envelope = row.get("envelope").unwrap_or(row);
    let Some(old) = prior else {
        return wire::verify_value_models(row, pin).map(|_| ());
    };
    let (path, expected) = match envelope["payload_type"].as_str() {
        Some("runtime.model_reconfigure.completed") => ("/payload/record/previous", &old.model),
        Some("runtime.command_intake.received") => (
            "/payload/record/command/session_metadata",
            &old.creation_model,
        ),
        Some("runtime.session_start.intake_v3") => {
            ("/payload/payload/session_metadata", &old.creation_model)
        }
        _ => return wire::verify_value_models(row, pin).map(|_| ()),
    };
    let previous = envelope.pointer(path);
    if let Some(value) = previous {
        wire::verify_value_models(value, expected)?;
    }
    wire::verify_except(row, pin, &|v| previous.is_some_and(|p| std::ptr::eq(v, p))).map(|_| ())
}
