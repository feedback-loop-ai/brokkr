use std::collections::HashSet;

use brokkr_core::seat::is_agy_uuid;
use serde_json::json;

use super::wire::{parse_stream_row, ContentField, Role, RowKind};
use super::TurnError;
use crate::adapters::step::{Emitted, Step};

pub(super) struct Fold {
    session_id: String,
    offered: Option<String>,
    prior_turns: HashSet<String>,
    turn_ids: Vec<String>,
    started: bool,
    confirmed: bool,
    answer: String,
}

impl Fold {
    pub(super) fn new(session_id: &str, offered: Option<&str>, prior_turns: &[String]) -> Self {
        Self {
            session_id: session_id.to_owned(),
            offered: offered.map(str::to_owned),
            prior_turns: prior_turns.iter().cloned().collect(),
            turn_ids: Vec::new(),
            started: false,
            confirmed: false,
            answer: String::new(),
        }
    }

    pub(super) fn started(&self) -> bool {
        self.started
    }

    pub(super) fn confirmed(&self) -> bool {
        self.confirmed
    }

    pub(super) fn answer(&self) -> &str {
        &self.answer
    }

    #[cfg(test)]
    pub(super) fn turn_ids(&self) -> &[String] {
        &self.turn_ids
    }

    #[cfg(test)]
    pub(super) fn read(
        &mut self,
        bytes: &[u8],
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<(), TurnError> {
        self.read_settled(bytes, emit, &mut |_| Ok(()))
    }

    /// Read one row, settling a newly observed turn identifier before any
    /// checkpoint for that turn is emitted so a crash or malformed tail can
    /// never leave the effect countable by a later rejoin.
    pub(super) fn read_settled(
        &mut self,
        bytes: &[u8],
        emit: &mut dyn FnMut(&Emitted),
        settled: &mut dyn FnMut(&str) -> Result<(), TurnError>,
    ) -> Result<(), TurnError> {
        let row = parse_stream_row(bytes).map_err(|_| TurnError::Row)?;
        self.check_session(&row.session_id)?;
        if row.turn_id.is_empty() {
            return Err(TurnError::Row);
        }
        let kind = row.kind;
        let role = row.role.0;
        let turn_id = row.turn_id;
        // A row carrying a turn identifier seen in an earlier turn of this kept
        // session is replayed history, never the current turn's work, but its
        // shape is still validated before it is ignored.
        let replayed = self.prior_turns.contains(&turn_id);
        if !replayed && !self.turn_ids.contains(&turn_id) {
            settled(&turn_id)?;
            self.turn_ids.push(turn_id);
        }
        let answer = row_answer(kind, role, row.content)?;
        if replayed {
            return Ok(());
        }
        // The user's prompt echo is the harness repeating the request, not a
        // turn beginning: it settles the identifier durably but confirms
        // nothing, counts nothing and emits no checkpoint, so a pre-inference
        // refusal stays a refusal to start.
        if kind == RowKind::Message && role == Some(Role::User) {
            return Ok(());
        }
        self.confirmed = true;
        self.ensure_started(emit);
        if kind == RowKind::Effect {
            emit(&Emitted::new(Step::SeatTurn, json!({})));
        }
        if let Some(text) = answer {
            self.answer.push_str(&text);
        }
        Ok(())
    }

    fn ensure_started(&mut self, emit: &mut dyn FnMut(&Emitted)) {
        if self.started {
            return;
        }
        self.started = true;
        emit(&Emitted::new(Step::TurnStarted, json!({})));
    }

    fn check_session(&mut self, session: &str) -> Result<(), TurnError> {
        if !is_agy_uuid(session) {
            return Err(TurnError::Session);
        }
        if self
            .offered
            .as_deref()
            .is_some_and(|offered| offered != session)
        {
            return Err(TurnError::OfferedSession);
        }
        if session != self.session_id {
            return Err(TurnError::Session);
        }
        Ok(())
    }
}

fn row_answer(
    kind: RowKind,
    role: Option<Role>,
    content: ContentField,
) -> Result<Option<String>, TurnError> {
    match kind {
        RowKind::Message => match content {
            ContentField::Text(text) => Ok((role == Some(Role::Assistant)).then_some(text)),
            ContentField::Missing | ContentField::Other => Err(TurnError::Content),
        },
        RowKind::Reasoning => match content {
            ContentField::Text(_) => Ok(None),
            ContentField::Missing | ContentField::Other => Err(TurnError::Content),
        },
        RowKind::Effect => match content {
            ContentField::Missing => Err(TurnError::Content),
            ContentField::Text(_) | ContentField::Other => Ok(None),
        },
    }
}
