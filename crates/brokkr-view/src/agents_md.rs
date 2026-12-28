//! Single derivation of per-participant `AGENTS.md` provenance cells
//! (decision 0187 ruling 5; decision 0071 ruling 7).
//!
//! Pure over `&[EventEnvelope]` (zero I/O, zero clocks): indexes each
//! `effect/started` by both effect slot (latest attempt) and `attempt_id` so
//! active participants paint their effect's latest attempt while carried panel
//! members paint the digest their own source attempt received.

use std::collections::BTreeMap;

use brokkr_core::agents_md::{attempt_of, AgentsMdAttempt, AgentsMdRecord, AgentsMdStatus};
use brokkr_core::{EventEnvelope, EventType};
use serde::Serialize;

use crate::field;

/// Per-participant `AGENTS.md` cell on [`crate::Participant`], omitted for
/// pre-0187 journals, pure-`exec` sites, and attempts where `effect/started`
/// carried no valid `agents_md` record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AgentsMdCell {
    pub status: AgentsMdStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    /// Pre-rendered label for CLI/TUI/console surfaces.
    pub text: String,
}

impl AgentsMdCell {
    pub(crate) fn of(record: &AgentsMdRecord) -> Self {
        match record {
            AgentsMdRecord::Present(present) => Self {
                status: AgentsMdStatus::Present,
                text: format!(
                    "AGENTS.md {} ({} B)",
                    present.short_digest(),
                    present.bytes()
                ),
                sha256: Some(present.sha256().to_string()),
                bytes: Some(present.bytes()),
            },
            AgentsMdRecord::Absent => Self {
                status: AgentsMdStatus::Absent,
                sha256: None,
                bytes: None,
                text: "none".to_string(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AttemptEntry {
    cell: AgentsMdCell,
    attempt: AgentsMdAttempt,
}

/// Per-effect and per-attempt `AGENTS.md` lookup built once from a journal.
pub(crate) struct Index {
    by_effect: Vec<Option<AttemptEntry>>,
    by_attempt: BTreeMap<String, Option<AttemptEntry>>,
}

impl Index {
    pub(crate) fn of(events: &[EventEnvelope]) -> Self {
        let mut by_effect = Vec::new();
        let mut by_attempt = BTreeMap::new();
        let mut slot_by_effect: BTreeMap<&str, usize> = BTreeMap::new();
        for event in events {
            if event.event_type == EventType::EffectRequested {
                if let Some(effect_id) = field(&event.payload, "effect_id") {
                    slot_by_effect.insert(effect_id, by_effect.len());
                    by_effect.push(None);
                }
            } else if event.event_type == EventType::EffectStarted {
                let entry = match attempt_of(&event.payload) {
                    Ok(Some(attempt)) => Some(AttemptEntry {
                        cell: AgentsMdCell::of(attempt.record()),
                        attempt,
                    }),
                    Ok(None) | Err(_) => None,
                };
                if let Some(attempt_id) = field(&event.payload, "attempt_id") {
                    by_attempt.insert(attempt_id.to_string(), entry.clone());
                }
                let slot = field(&event.payload, "effect_id")
                    .and_then(|effect_id| slot_by_effect.get(effect_id))
                    .copied();
                if let Some(slot) = slot {
                    by_effect[slot] = entry;
                }
            }
        }
        Self {
            by_effect,
            by_attempt,
        }
    }

    pub(crate) fn cell_for(
        &self,
        effect_index: usize,
        member: Option<&str>,
        carried_attempt_id: Option<&str>,
    ) -> Option<AgentsMdCell> {
        let entry = match carried_attempt_id {
            Some(attempt_id) => self.by_attempt.get(attempt_id).and_then(Option::as_ref),
            None => self.by_effect.get(effect_index).and_then(Option::as_ref),
        }?;
        if let Some(member) = member {
            if !entry.attempt.applies_to_member(member) {
                return None;
            }
        }
        Some(entry.cell.clone())
    }
}

#[cfg(test)]
mod tests;
