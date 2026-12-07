//! Per-attempt and per-opening accounting buckets for [`super::EffectAccounting`].
//!
//! Sequential attempts fold finalized buckets into a prefix summary in exact
//! insertion order so each checkpoint or result updates `EffectAccounting` in
//! amortized `O(log N)` instead of rescanning every earlier attempt; an
//! interleaved late checkpoint or reopen-finishing clear invalidates only the
//! cached prefix and rebuilds it in insertion order.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{merge_model_usage, read_model_usage, EffectAccounting, ModelUsage, Usage};
use crate::envelope::EventEnvelope;
use crate::seat::meter::{
    is_finishing_step, is_session_started, is_settling_finishing_step, is_turn_step,
    settles_cache_tiers, Meter, OpeningTracker,
};
use crate::seat::{enforce_cache_write_tiers, TokenUsage};

fn validated_cache_tiers(usage: &Usage) -> TokenUsage {
    let mut write_5m = usage.cache_write_5m;
    let mut write_1h = usage.cache_write_1h;
    enforce_cache_write_tiers(usage.cache_write, &mut write_5m, &mut write_1h);
    TokenUsage {
        cache_write_tokens: usage.cache_write,
        cache_write_5m_tokens: write_5m,
        cache_write_1h_tokens: write_1h,
        ..TokenUsage::default()
    }
}

/// Per-member token and model accounting within a single attempt of an effect:
/// a panel's members each keep their own turns/finishing usage and `model_usage`
/// so a second member's finishing checkpoint accumulates alongside the first
/// instead of overwriting it, while a repeated finishing checkpoint for the same
/// member replaces only that member's finishing state.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct MemberAttempt {
    pub(super) turns_usage: Usage,
    pub(super) last_turn: Option<Meter>,
    pub(super) finishing_usage: Usage,
    pub(super) finishing_settles: bool,
    pub(super) model_usage: BTreeMap<String, ModelUsage>,
    pub(super) seen_turns: bool,
    pub(super) seen_cost: bool,
}

impl MemberAttempt {
    fn effective_usage(&self) -> Usage {
        if !self.turns_usage.has_any() {
            return self.finishing_usage.clone();
        }
        let mut out = self.turns_usage.clone();
        let turns = validated_cache_tiers(&out);
        out.cache_write_5m = turns.cache_write_5m_tokens;
        out.cache_write_1h = turns.cache_write_1h_tokens;
        if !self.finishing_settles {
            return out;
        }
        out.output = self.finishing_usage.output;
        out.reasoning = self.finishing_usage.reasoning;
        let finish = validated_cache_tiers(&self.finishing_usage);
        if settles_cache_tiers(
            turns.cache_write_tokens,
            turns.cache_write_5m_tokens,
            turns.cache_write_1h_tokens,
            Some(&finish),
        ) {
            out.cache_write = finish.cache_write_tokens;
            out.cache_write_5m = finish.cache_write_5m_tokens;
            out.cache_write_1h = finish.cache_write_1h_tokens;
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum AttemptKey {
    Named(String, u64),
    Unnamed(u64),
}

/// Key within one `(attempt_id, reopen)` bucket: the member tag plus whether
/// that member has entered a provider-bearing opening (`sited`), keeping
/// pre-start unsited turns isolated from post-start sited turns while letting
/// member-tagged checkpoints and terminal results share the attempt opening's
/// deduplication flags.
pub(super) type MemberKey = (Option<String>, bool);

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct AttemptBucket {
    pub(super) members: BTreeMap<MemberKey, MemberAttempt>,
    has_finishing_checkpoint: bool,
}

impl AttemptBucket {
    fn any_for_step(&self, step: Option<&str>, pred: impl Fn(&MemberAttempt) -> bool) -> bool {
        match step {
            Some(name) => [false, true].into_iter().any(|sited| {
                self.members
                    .get(&(Some(name.to_string()), sited))
                    .is_some_and(&pred)
            }),
            None => self.members.values().any(pred),
        }
    }

    pub(super) fn has_usage_for(&self, step: Option<&str>) -> bool {
        self.any_for_step(step, |member| {
            member.finishing_usage.has_any() || member.turns_usage.has_any()
        })
    }

    pub(super) fn has_model_usage_for(&self, step: Option<&str>) -> bool {
        self.any_for_step(step, |member| !member.model_usage.is_empty())
    }

    pub(super) fn has_turns_count_for(&self, step: Option<&str>) -> bool {
        self.any_for_step(step, |member| member.seen_turns)
    }

    pub(super) fn has_cost_for(&self, step: Option<&str>) -> bool {
        self.any_for_step(step, |member| member.seen_cost)
    }

    fn has_any_finishing_usage(&self) -> bool {
        self.members
            .values()
            .any(|member| member.finishing_usage.has_any())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct FrozenTotals {
    usage: Usage,
    models: BTreeMap<String, ModelUsage>,
    has_turns: bool,
}

impl FrozenTotals {
    fn fold_bucket(&mut self, bucket: &AttemptBucket) {
        for member in bucket.members.values() {
            if member.turns_usage.has_any() {
                self.has_turns = true;
            }
            self.usage.merge(&member.effective_usage());
            merge_model_usage(&mut self.models, &member.model_usage);
        }
    }
}

/// Per-attempt checkpoint state for one effect, keyed by `attempt_id` so
/// interleaved late checkpoints stay on their own attempt while per-attempt
/// turn deduplication, turn precedence, panel-member finishing checkpoints,
/// and result fallbacks are resolved per attempt and summed cleanly across attempts.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AttemptState {
    buckets: Vec<(AttemptKey, AttemptBucket)>,
    index: BTreeMap<AttemptKey, usize>,
    frozen: FrozenTotals,
    frozen_len: usize,
    active_model_keys: BTreeSet<String>,
    models_dirty: bool,
    openings: OpeningTracker,
    last_finishing: BTreeMap<(String, Option<String>), (usize, bool)>,
    last_started: Option<AttemptKey>,
    next_unnamed: u64,
}

impl AttemptState {
    fn bucket_index(&mut self, key: AttemptKey) -> usize {
        if let Some(&pos) = self.index.get(&key) {
            return pos;
        }
        let pos = self.buckets.len();
        self.buckets.push((key.clone(), AttemptBucket::default()));
        self.index.insert(key, pos);
        pos
    }

    pub(super) fn start_attempt(&mut self, attempt_id: Option<&str>, event: &EventEnvelope) {
        let key = match attempt_id {
            Some(id) => {
                self.openings.start(id, event);
                AttemptKey::Named(id.to_string(), self.openings.generation(id, None).0)
            }
            None => {
                self.next_unnamed += 1;
                AttemptKey::Unnamed(self.next_unnamed)
            }
        };
        self.bucket_index(key.clone());
        self.last_started = Some(key);
    }

    /// Move the finishing session flag off earlier openings of `(attempt_id, member)`
    /// when a reopened opening records a finishing checkpoint, matching
    /// `summary/checkpoint.rs`, `summary/site.rs`, and `SeatRow`.
    pub(super) fn clear_earlier_finishing(
        &mut self,
        attempt_id: Option<&str>,
        member: &Option<String>,
        current_idx: usize,
        current_sited: bool,
    ) -> bool {
        let Some(id) = attempt_id else {
            return false;
        };
        let key = (id.to_string(), member.clone());
        let mut cleared = false;
        if let Some((prev_idx, prev_sited)) = self
            .last_finishing
            .insert(key, (current_idx, current_sited))
        {
            if (prev_idx, prev_sited) != (current_idx, current_sited) {
                cleared |= self.clear_member_finishing(prev_idx, member, prev_sited);
            }
        }
        if current_sited {
            cleared |= self.clear_member_finishing(current_idx, member, false);
        }
        cleared
    }

    fn clear_member_finishing(&mut self, idx: usize, member: &Option<String>, sited: bool) -> bool {
        let key = (member.clone(), sited);
        let Some(entry) = self.buckets[idx].1.members.get_mut(&key) else {
            return false;
        };
        if !entry.finishing_usage.has_any() {
            return false;
        }
        entry.finishing_usage = Usage::default();
        entry.finishing_settles = false;
        self.note_mutated(idx);
        true
    }

    pub(super) fn opening_for(
        &mut self,
        attempt_id: Option<&str>,
        member: Option<&str>,
    ) -> (usize, bool) {
        let (key, sited) = match attempt_id {
            Some(id) => {
                let (reopen, sited) = self.openings.generation(id, member);
                (AttemptKey::Named(id.to_string(), reopen), sited)
            }
            None => (
                self.last_started.clone().unwrap_or(AttemptKey::Unnamed(0)),
                false,
            ),
        };
        (self.bucket_index(key), sited)
    }

    pub(super) fn bucket_at_mut(&mut self, idx: usize) -> &mut AttemptBucket {
        &mut self.buckets[idx].1
    }

    pub(super) fn note_mutated(&mut self, idx: usize) {
        if idx < self.frozen_len {
            self.frozen = FrozenTotals::default();
            self.frozen_len = 0;
            self.models_dirty = true;
        }
    }

    pub(super) fn sync(&mut self, accounting: &mut EffectAccounting) {
        let target = self.buckets.len().saturating_sub(1);
        if self.models_dirty {
            accounting.model_usage.clear();
            self.active_model_keys.clear();
            self.models_dirty = false;
        } else {
            for key in std::mem::take(&mut self.active_model_keys) {
                match self.frozen.models.get(&key) {
                    Some(frozen) => {
                        accounting.model_usage.insert(key, frozen.clone());
                    }
                    None => {
                        accounting.model_usage.remove(&key);
                    }
                }
            }
        }
        while self.frozen_len < target {
            let bucket = &self.buckets[self.frozen_len].1;
            self.frozen.fold_bucket(bucket);
            for member in bucket.members.values() {
                merge_model_usage(&mut accounting.model_usage, &member.model_usage);
            }
            self.frozen_len += 1;
        }
        let mut usage = self.frozen.usage.clone();
        let mut has_turns = self.frozen.has_turns;
        for (_, bucket) in &self.buckets[self.frozen_len..] {
            for member in bucket.members.values() {
                has_turns |= member.turns_usage.has_any();
                usage.merge(&member.effective_usage());
                for (model, mu) in &member.model_usage {
                    self.active_model_keys.insert(model.clone());
                    accounting
                        .model_usage
                        .entry(model.clone())
                        .and_modify(|existing| existing.merge(mu))
                        .or_insert_with(|| mu.clone());
                }
            }
        }
        enforce_cache_write_tiers(
            usage.cache_write,
            &mut usage.cache_write_5m,
            &mut usage.cache_write_1h,
        );
        if has_turns {
            accounting.turns_usage = usage;
            accounting.finishing_usage = Usage::default();
        } else {
            accounting.turns_usage = Usage::default();
            accounting.finishing_usage = usage;
        }
    }
}

pub(super) fn record_checkpoint_usage(
    bucket: &mut AttemptBucket,
    member_key: MemberKey,
    checkpoint: &Value,
) -> bool {
    let step = checkpoint.get("step").and_then(Value::as_str);
    if is_turn_step(step) {
        let meter = Meter::of(checkpoint);
        if !meter.metered() {
            return false;
        }
        let member = bucket.members.entry(member_key).or_default();
        if member.last_turn.as_ref() == Some(&meter) {
            return false;
        }
        member.last_turn = Some(meter);
        member.turns_usage.merge(&Usage::from_record(checkpoint));
        return true;
    }
    if is_finishing_step(step) {
        return record_finishing_checkpoint(bucket, step, member_key, checkpoint);
    }
    if !is_session_started(step) && !bucket.has_finishing_checkpoint {
        let usage = Usage::from_record(checkpoint);
        if usage.has_any() {
            let member = bucket.members.entry(member_key).or_default();
            member.finishing_usage = usage;
            member.finishing_settles = false;
            return true;
        }
    }
    false
}

fn record_finishing_checkpoint(
    bucket: &mut AttemptBucket,
    step: Option<&str>,
    member_key: MemberKey,
    checkpoint: &Value,
) -> bool {
    let mut changed = false;
    let usage = Usage::from_record(checkpoint);
    if usage.has_any() {
        let settles = is_settling_finishing_step(step) && usage.output.is_some();
        let member = bucket.members.entry(member_key.clone()).or_default();
        member.finishing_usage = usage;
        member.finishing_settles = settles;
        bucket.has_finishing_checkpoint = true;
        changed = true;
    } else if let Some(member) = bucket.members.get_mut(&member_key) {
        if member.finishing_usage.has_any() {
            member.finishing_usage = Usage::default();
            member.finishing_settles = false;
            changed = true;
        }
    }
    if !bucket.has_any_finishing_usage() {
        bucket.has_finishing_checkpoint = false;
    }
    let models = read_model_usage(checkpoint);
    if !models.is_empty() {
        bucket.members.entry(member_key).or_default().model_usage = models;
        changed = true;
    } else if let Some(member) = bucket.members.get_mut(&member_key) {
        if !member.model_usage.is_empty() {
            member.model_usage.clear();
            changed = true;
        }
    }
    changed
}
