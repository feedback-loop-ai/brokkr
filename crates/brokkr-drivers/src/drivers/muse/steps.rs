//! Prove completed model steps by the provider response IDs in Muse's records.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::wire::{self, JsonSource};
use super::Error;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Steps {
    pending: Option<Response>,
    completed: BTreeMap<String, Completion>,
    order: Vec<String>,
    envelopes: BTreeSet<String>,
    sources: BTreeSet<String>,
    last_sequence: u64,
}

#[derive(Debug, PartialEq, Eq)]
struct Response {
    id: String,
    model: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Completion {
    envelope: String,
    source: String,
    sequence: u64,
}

impl Steps {
    pub(super) fn observe(
        &mut self,
        row: &Value,
        pin: &str,
        source: JsonSource,
    ) -> Result<(), Error> {
        if row["payload_type"] != "runtime.session" {
            return Ok(());
        }
        let payload = &row["payload"];
        let event = &payload["event"];
        match event["kind"].as_str() {
            Some("model_response_created") => self.open(event, payload, pin, source),
            Some(
                "assistant_message_committed"
                | "assistant_tool_calls_committed"
                | "reasoning_committed"
                | "reasoning_summary_committed",
            ) => self.observe_response(event, source),
            Some("status") => self.observe_status(event, pin, source),
            Some("model_completed") => self.finish(row, payload, event, pin, source),
            _ => Ok(()),
        }
    }

    fn observe_response(&mut self, event: &Value, source: JsonSource) -> Result<(), Error> {
        let id = nonempty(&event["response_id"], source)?;
        if self.active_response(source)? != id {
            return Err(source.error());
        }
        Ok(())
    }

    fn active_response(&self, source: JsonSource) -> Result<&str, Error> {
        match self.pending.as_ref() {
            Some(pending) => Ok(pending.id.as_str()),
            None => self.order.last().map(String::as_str).ok_or(source.error()),
        }
    }

    fn open(
        &mut self,
        event: &Value,
        payload: &Value,
        pin: &str,
        source: JsonSource,
    ) -> Result<(), Error> {
        let id = nonempty(&event["response_id"], source)?;
        if self.pending.is_some() || self.completed.contains_key(id) {
            return Err(source.error());
        }
        self.advance(payload, source)?;
        self.pending = Some(Response {
            id: id.into(),
            model: wire::verify_value_models(event, pin)?,
        });
        Ok(())
    }

    fn observe_status(
        &mut self,
        event: &Value,
        pin: &str,
        source: JsonSource,
    ) -> Result<(), Error> {
        let succeeded = event["details"]["phase"] == "stream_succeeded";
        let facets = event["details"]["facets"]
            .as_array()
            .ok_or(source.error())?;
        if succeeded {
            let pending = self.pending.as_mut().ok_or(source.error())?;
            for facet in facets.iter().filter(|facet| facet["kind"] == "producer") {
                if nonempty(&facet["detail"]["response_id"], source)? != pending.id {
                    return Err(source.error());
                }
            }
            pending.model |= wire::verify_value_models(event, pin)?;
            return Ok(());
        }
        for facet in facets.iter().filter(|facet| facet["kind"] == "producer") {
            let Some(value) = facet["detail"].get("response_id") else {
                continue;
            };
            let id = nonempty(value, source)?;
            if self.active_response(source)? != id {
                return Err(source.error());
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        row: &Value,
        payload: &Value,
        event: &Value,
        pin: &str,
        source: JsonSource,
    ) -> Result<(), Error> {
        let response = self.pending.take().ok_or(source.error())?;
        if !response.model && !wire::verify_value_models(event, pin)? {
            return Err(source.error());
        }
        let envelope = nonempty(&row["id"], source)?;
        let record = nonempty(&payload["source_run_record_id"], source)?;
        if !self.envelopes.insert(envelope.into()) || !self.sources.insert(record.into()) {
            return Err(source.error());
        }
        // The run record sequence increases across response starts and completions.
        // Reissuing only the outer ID and source ID cannot put a copied completion
        // inside a later response's interval.
        self.advance(payload, source)?;
        self.order.push(response.id.clone());
        self.completed.insert(
            response.id,
            Completion {
                envelope: envelope.into(),
                source: record.into(),
                sequence: self.last_sequence,
            },
        );
        Ok(())
    }

    fn advance(&mut self, payload: &Value, source: JsonSource) -> Result<(), Error> {
        let seq = payload["source_run_record_sequence"]
            .as_u64()
            .ok_or(source.error())?;
        if seq <= self.last_sequence {
            return Err(source.error());
        }
        self.last_sequence = seq;
        Ok(())
    }

    pub(super) fn count(&self) -> Result<usize, Error> {
        if self.pending.is_some() {
            return Err(Error::Export);
        }
        Ok(self.completed.len())
    }

    pub(super) fn matches_stream(&self, stream_responses: &[String]) -> bool {
        self.pending.is_none() && self.order == stream_responses
    }
}

fn nonempty(value: &Value, source: JsonSource) -> Result<&str, Error> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or(source.error())
}
