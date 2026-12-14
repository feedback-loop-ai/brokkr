//! Terminal provider-refusal evidence for candidate selection.

use brokkr_core::EventEnvelope;
use brokkr_protocol::{AttemptReport, PreSessionRefusal};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::carry::record::Tag;
use super::selection::{failed_to_start, refused_after_start, start_failure_fields};
use super::{Selection, Site};

const FIELD: &str = "refused_after_start";

/// The journal adds a site to the existing closed refusal object, excluding
/// retry-after because a started attempt never waits.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Entry {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(super) member: Site,
    #[serde(flatten)]
    refusal: PreSessionRefusal,
}

impl Entry {
    pub(super) fn from_report(member: Site, report: &AttemptReport) -> Option<Self> {
        let refusal = refused_after_start(report)?
            .clone()
            .with_retry_after_seconds(None);
        Some(Self { member, refusal })
    }
}

/// A present extension that does not read. No journal content is copied
/// into the reason.
#[derive(Debug, thiserror::Error)]
#[error("event {seq} field 'refused_after_start' does not read as effect-refused-after-start/v1")]
pub(super) struct Unreadable {
    pub(super) seq: u64,
}

pub(super) fn read(event: &EventEnvelope) -> Result<Vec<Entry>, Unreadable> {
    let Some(value) = event.payload.get(FIELD) else {
        return Ok(Vec::new());
    };
    let unreadable = || Unreadable { seq: event.seq };
    let entries = Vec::<Entry>::deserialize(value).map_err(|_| unreadable())?;
    if entries.is_empty()
        || entries
            .iter()
            .any(|entry| entry.refusal.retry_after_seconds().is_some())
    {
        return Err(unreadable());
    }
    Ok(entries)
}

pub(super) fn record(payload: &mut Value, entries: &[Entry]) {
    if !entries.is_empty() {
        payload[FIELD] = super::payloads::into_value(&entries);
    }
}

/// The two ways a site's failure can advance its chain, collected in the
/// order the dispatch declared the sites.
#[derive(Clone, Default)]
pub(super) struct SiteFailures {
    pub(super) start: Vec<Site>,
    after_start: Vec<Entry>,
}

impl SiteFailures {
    pub(super) fn spawn_failed(site: Site) -> Self {
        Self {
            start: vec![site],
            after_start: Vec::new(),
        }
    }

    pub(super) fn observe(&mut self, site: Site, report: &AttemptReport) {
        if failed_to_start(report) {
            self.start.push(site);
        } else {
            self.after_start.extend(Entry::from_report(site, report));
        }
    }

    pub(super) fn members(reports: &[(String, AttemptReport)], tag_prefix: &str) -> Self {
        let mut sites = Self::default();
        for (name, report) in reports {
            sites.observe(Some(Tag::prefixed(tag_prefix, name).0), report);
        }
        sites
    }

    pub(super) fn record(&self, payload: &mut Value, selection: &Selection) {
        start_failure_fields(payload, selection, self.start.clone());
        record(payload, &self.after_start);
    }
}
