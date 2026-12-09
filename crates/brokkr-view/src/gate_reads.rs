//! Single derivation of gate read analytics and per-participant read cells
//! (decision 0109 ruling 13; decision 0071 ruling 7; proposed decision 0145).
//!
//! Pure over `&[EventEnvelope]` (zero I/O, zero clocks): separates `full`
//! reads from `delta` reads, counts each whole-read trigger, and totals
//! reported cost and metered tokens per bucket using the crate's canonical
//! checkpoint metering rules.

use std::collections::BTreeMap;

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::gate_read::{GateReadMode, GateReadRecord, WholeReadTrigger};
use brokkr_core::seat::meter::sum_usage;
use brokkr_core::stamp::parse_millis;
use brokkr_core::summary::{checkpoints, sites};
use serde::Serialize;

use crate::analytics::Window;
use crate::{field, fmt_tokens, TokenUsage, ABSENT};

/// Per-participant gate read cell on [`crate::Participant`], omitted for
/// non-adopting seats so existing run views stay byte-identical.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GateReadCell {
    pub mode: GateReadMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<WholeReadTrigger>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since_head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_files_total: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing_findings_count: Option<usize>,
    /// Pre-rendered label for CLI/TUI/console surfaces.
    pub text: String,
}

impl GateReadCell {
    fn of(record: &GateReadRecord) -> Self {
        match record {
            GateReadRecord::Full {
                trigger,
                since_head,
                ..
            } => Self {
                mode: GateReadMode::Full,
                trigger: Some(*trigger),
                since_head: since_head.clone(),
                changed_files_total: None,
                standing_findings_count: None,
                text: format!("full ({trigger})"),
            },
            GateReadRecord::Delta {
                since_head,
                changed_files_total,
                standing_findings,
                ..
            } => {
                let noun = if *changed_files_total == 1 {
                    "file"
                } else {
                    "files"
                };
                Self {
                    mode: GateReadMode::Delta,
                    trigger: None,
                    since_head: Some(since_head.clone()),
                    changed_files_total: Some(*changed_files_total),
                    standing_findings_count: Some(standing_findings.len()),
                    text: format!("delta ({changed_files_total} {noun})"),
                }
            }
        }
    }
}

/// Whether a recorded gate read was a full read (with its trigger) or a delta read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateReadKind {
    Full(WholeReadTrigger),
    Delta,
}

/// One recorded gate read fact emitted by [`facts_of`] and folded by
/// [`summarize`] across a run or analytics window.
#[derive(Clone, Debug, PartialEq)]
pub struct GateReadFact {
    pub at: i64,
    pub kind: GateReadKind,
    pub usd: Option<f64>,
    pub usage: Option<TokenUsage>,
}

/// Separated count, reported cost, and metered token totals for either
/// `full` or `delta` gate reads.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GateReadBucket {
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub cost_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    pub tokens_text: String,
}

/// Separated `full` vs `delta` gate read analytics derived once for both
/// `brokkr runs inspect` and `brokkr stats analytics`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GateReadSummary {
    pub full: GateReadBucket,
    pub delta: GateReadBucket,
    pub triggers: BTreeMap<WholeReadTrigger, usize>,
    /// Pre-rendered summary line for terminal/TUI/console surfaces.
    pub text: String,
}

/// Each requested effect's optional [`GateReadCell`], in request order
/// (matching [`crate::participant::visits`]).
pub(crate) fn cells(events: &[EventEnvelope]) -> Vec<Option<GateReadCell>> {
    let mut out = Vec::new();
    for event in events {
        if event.event_type != EventType::EffectRequested
            || field(&event.payload, "effect_id").is_none()
        {
            continue;
        }
        let cell = GateReadRecord::read(&event.payload)
            .ok()
            .flatten()
            .as_ref()
            .map(GateReadCell::of);
        out.push(cell);
    }
    out
}

/// Extract [`GateReadFact`] entries from one run's `events`, optionally
/// filtered to `window`.
pub fn facts_of(events: &[EventEnvelope], window: Option<Window>) -> Vec<GateReadFact> {
    let mut requested = Vec::new();
    let mut latest_request = BTreeMap::new();
    let mut attempt_to_request = BTreeMap::new();
    for event in events {
        match event.event_type {
            EventType::EffectRequested => {
                let Some(effect_id) = field(&event.payload, "effect_id") else {
                    continue;
                };
                latest_request.insert(effect_id, event.seq);
                let Some(at) = parse_millis(&event.recorded_at) else {
                    continue;
                };
                if window.is_some_and(|w| !w.holds(at)) {
                    continue;
                }
                if let Ok(Some(record)) = GateReadRecord::read(&event.payload) {
                    requested.push((event.seq, at, record));
                }
            }
            EventType::EffectStarted => {
                let request = field(&event.payload, "effect_id")
                    .and_then(|effect_id| latest_request.get(effect_id));
                if let (Some(attempt_id), Some(&seq)) =
                    (field(&event.payload, "attempt_id"), request)
                {
                    attempt_to_request.insert(attempt_id, seq);
                }
            }
            _ => {}
        }
    }
    if requested.is_empty() {
        return Vec::new();
    }
    let mut metered = meter_by_request(events, &attempt_to_request);
    requested
        .into_iter()
        .map(|(seq, at, record)| {
            let (usd, usage) = metered.remove(&seq).unwrap_or_default();
            let kind = match record {
                GateReadRecord::Full { trigger, .. } => GateReadKind::Full(trigger),
                GateReadRecord::Delta { .. } => GateReadKind::Delta,
            };
            GateReadFact {
                at,
                kind,
                usd,
                usage,
            }
        })
        .collect()
}

type EffectMeter = (Option<f64>, Option<TokenUsage>);

fn meter_by_request(
    events: &[EventEnvelope],
    attempt_to_request: &BTreeMap<&str, u64>,
) -> BTreeMap<u64, EffectMeter> {
    let mut by_request = BTreeMap::<u64, BucketAcc>::new();
    for cp in checkpoints(events) {
        let Some(&seq) = attempt_to_request.get(cp.attempt_id.as_str()) else {
            continue;
        };
        if let Some(usd) = cp.usd {
            let entry = by_request.entry(seq).or_default();
            entry.usd_sum += usd;
            entry.usd_any = true;
        }
    }
    for site in sites(events) {
        let Some(&seq) = attempt_to_request.get(site.attempt_id.as_str()) else {
            continue;
        };
        let entry = by_request.entry(seq).or_default();
        for cp in site.metered {
            if let Some(usage) = cp.meter.counted(site.metering, cp.session) {
                entry.usages.push(usage);
            }
        }
    }
    by_request
        .into_iter()
        .map(|(seq, meter)| {
            let usd = meter.usd_any.then_some(meter.usd_sum);
            (seq, (usd, sum_usage(meter.usages.into_iter())))
        })
        .collect()
}

/// Summarize one run's gate reads for [`crate::RunView`]. Returns `None` when
/// no gate reads were recorded.
pub fn summarize_run(events: &[EventEnvelope]) -> Option<GateReadSummary> {
    summarize(facts_of(events, None))
}

/// Aggregate a stream of [`GateReadFact`] into [`GateReadSummary`]. Returns
/// `None` when `facts` is empty.
pub fn summarize(facts: impl IntoIterator<Item = GateReadFact>) -> Option<GateReadSummary> {
    let mut full = BucketAcc::default();
    let mut delta = BucketAcc::default();
    let mut triggers: BTreeMap<WholeReadTrigger, usize> = BTreeMap::new();
    for fact in facts {
        match fact.kind {
            GateReadKind::Full(trigger) => {
                full.add(fact.usd, fact.usage);
                *triggers.entry(trigger).or_default() += 1;
            }
            GateReadKind::Delta => delta.add(fact.usd, fact.usage),
        }
    }
    if full.count == 0 && delta.count == 0 {
        return None;
    }
    let full_bucket = full.finish();
    let delta_bucket = delta.finish();
    let text = format_summary(&full_bucket, &delta_bucket, &triggers);
    Some(GateReadSummary {
        full: full_bucket,
        delta: delta_bucket,
        triggers,
        text,
    })
}

#[derive(Default)]
struct BucketAcc {
    count: usize,
    usd_sum: f64,
    usd_any: bool,
    usages: Vec<TokenUsage>,
}

impl BucketAcc {
    fn add(&mut self, usd: Option<f64>, usage: Option<TokenUsage>) {
        self.count += 1;
        if let Some(cost) = usd {
            self.usd_sum += cost;
            self.usd_any = true;
        }
        if let Some(u) = usage {
            self.usages.push(u);
        }
    }

    fn finish(self) -> GateReadBucket {
        let cost_usd = self.usd_any.then_some(self.usd_sum);
        let cost_text = cost_usd.map_or_else(|| ABSENT.to_string(), |usd| format!("${usd:.2}"));
        let usage = sum_usage(self.usages.into_iter());
        let tokens_text = usage
            .as_ref()
            .and_then(|u| u.total_tokens)
            .map_or_else(|| ABSENT.to_string(), fmt_tokens);
        GateReadBucket {
            count: self.count,
            cost_usd,
            cost_text,
            usage,
            tokens_text,
        }
    }
}

fn format_bucket(label: &str, bucket: &GateReadBucket) -> String {
    let mut details = Vec::new();
    if bucket.cost_usd.is_some() {
        details.push(bucket.cost_text.clone());
    }
    if bucket.usage.as_ref().and_then(|u| u.total_tokens).is_some() {
        details.push(bucket.tokens_text.clone());
    }
    if details.is_empty() {
        format!("{label} {}", bucket.count)
    } else {
        format!("{label} {} ({})", bucket.count, details.join(", "))
    }
}

fn format_summary(
    full: &GateReadBucket,
    delta: &GateReadBucket,
    triggers: &BTreeMap<WholeReadTrigger, usize>,
) -> String {
    let mut parts = vec![format_bucket("full", full), format_bucket("delta", delta)];
    if !triggers.is_empty() {
        let joined: Vec<String> = triggers
            .iter()
            .map(|(name, count)| format!("{name}={count}"))
            .collect();
        parts.push(format!("triggers: {}", joined.join(", ")));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests;
