//! Per-attempt and per-opening accounting buckets for [`super::EffectAccounting`].
//!
//! Sequential attempts fold finalized buckets into a prefix summary in exact
//! insertion order so each checkpoint or result updates `EffectAccounting` in
//! amortized `O(log N)` instead of rescanning every earlier attempt; buckets
//! that still carry clearable `finishing_usage` hold their associative token
//! usage in `held_usage` while keeping `model_usage` folded in strict insertion
//! order so multi-member sequential reopens never rebuild the prefix.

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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum FinishingOrigin {
    #[default]
    Other,
    Checkpoint {
        settles: bool,
    },
}

impl FinishingOrigin {
    fn settles(self) -> bool {
        matches!(self, Self::Checkpoint { settles: true })
    }

    fn is_checkpoint(self) -> bool {
        matches!(self, Self::Checkpoint { .. })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct MemberAttempt {
    pub(super) turns_usage: Usage,
    pub(super) last_turn: Option<Meter>,
    pub(super) finishing_usage: Usage,
    pub(super) finishing_origin: FinishingOrigin,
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
        if !self.finishing_origin.settles() {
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
type FinishingOwner = (String, Option<String>);
type FinishingSite = (usize, bool);

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct AttemptBucket {
    pub(super) members: BTreeMap<MemberKey, MemberAttempt>,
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

    pub(super) fn has_finishing_checkpoint_for(&self, member: &Option<String>) -> bool {
        [false, true].into_iter().any(|sited| {
            self.members
                .get(&(member.clone(), sited))
                .is_some_and(|entry| entry.finishing_origin.is_checkpoint())
        })
    }

    fn has_any_finishing_usage(&self) -> bool {
        self.members
            .values()
            .any(|member| member.finishing_usage.has_any())
    }
}

fn fold_bucket_usage(bucket: &AttemptBucket, usage: &mut Usage, has_turns: &mut bool) {
    for member in bucket.members.values() {
        if member.turns_usage.has_any() {
            *has_turns = true;
        }
        usage.merge(&member.effective_usage());
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct FrozenTotals {
    usage: Usage,
    models: BTreeMap<String, ModelUsage>,
    has_turns: bool,
}

impl FrozenTotals {
    fn fold_usage(&mut self, bucket: &AttemptBucket) {
        fold_bucket_usage(bucket, &mut self.usage, &mut self.has_turns);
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
    held_usage: BTreeSet<usize>,
    active_model_keys: BTreeSet<String>,
    models_dirty: bool,
    openings: OpeningTracker,
    finishing_sites: BTreeMap<FinishingOwner, BTreeSet<FinishingSite>>,
    last_started: Option<AttemptKey>,
    next_unnamed: u64,
    #[cfg(test)]
    frozen_resets: usize,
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

    pub(super) fn note_finishing(
        &mut self,
        attempt_id: Option<&str>,
        member: &Option<String>,
        idx: usize,
        sited: bool,
    ) {
        if let Some(id) = attempt_id {
            self.finishing_sites
                .entry((id.to_string(), member.clone()))
                .or_default()
                .insert((idx, sited));
        }
    }

    /// Move the finishing session flag off earlier openings and pre-start
    /// unsited entries of `(attempt_id, member)` when a finishing checkpoint
    /// arrives, clearing every finishing writer (`record_finishing_checkpoint`,
    /// legacy `usage-reported` checkpoints, and `add_result`) in amortized
    /// `O(log N)` while matching `summary/checkpoint.rs`, `summary/site.rs`,
    /// and `SeatRow`.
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
        let Some(sites) = self
            .finishing_sites
            .remove(&(id.to_string(), member.clone()))
        else {
            return false;
        };
        let mut cleared = false;
        for (prev_idx, prev_sited) in sites {
            if (prev_idx, prev_sited) != (current_idx, current_sited) {
                self.clear_member_finishing(prev_idx, member, prev_sited);
                cleared = true;
            }
        }
        cleared
    }

    fn clear_member_finishing(&mut self, idx: usize, member: &Option<String>, sited: bool) {
        // Every site in `finishing_sites` was recorded after populating
        // `members` (never removed) and `finishing_usage` (pinned by
        // `finishing_checkpoint_clears_earlier_legacy_and_result_finishing`).
        let entry = self.buckets[idx]
            .1
            .members
            .entry((member.clone(), sited))
            .or_default();
        entry.finishing_usage = Usage::default();
        entry.finishing_origin = FinishingOrigin::Other;
        if idx < self.frozen_len && !self.buckets[idx].1.has_any_finishing_usage() {
            // Every frozen bucket with active `finishing_usage` stays in
            // `held_usage` until its last finishing member clears (pinned by
            // `multi_member_sequential_reopenings_avoid_prefix_rebuilds`).
            self.held_usage.remove(&idx);
            self.frozen.fold_usage(&self.buckets[idx].1);
        }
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
            self.held_usage.clear();
            self.models_dirty = true;
            #[cfg(test)]
            {
                self.frozen_resets += 1;
            }
        }
    }

    pub(super) fn record_checkpoint_usage(
        &mut self,
        attempt_id: Option<&str>,
        idx: usize,
        member_key: MemberKey,
        checkpoint: &Value,
    ) -> bool {
        let step = checkpoint.get("step").and_then(Value::as_str);
        if is_turn_step(step) {
            let meter = Meter::of(checkpoint);
            if !meter.metered() {
                return false;
            }
            let member = self.buckets[idx].1.members.entry(member_key).or_default();
            if member.last_turn.as_ref() == Some(&meter) {
                return false;
            }
            member.last_turn = Some(meter);
            member.turns_usage.merge(&Usage::from_record(checkpoint));
            return true;
        }
        if is_finishing_step(step) {
            return self.record_finishing_checkpoint(attempt_id, idx, step, member_key, checkpoint);
        }
        if !is_session_started(step)
            && !self.buckets[idx]
                .1
                .has_finishing_checkpoint_for(&member_key.0)
        {
            let usage = Usage::from_record(checkpoint);
            if usage.has_any() {
                let (member_name, sited) = (member_key.0.clone(), member_key.1);
                let member = self.buckets[idx].1.members.entry(member_key).or_default();
                member.finishing_usage = usage;
                member.finishing_origin = FinishingOrigin::Other;
                self.note_finishing(attempt_id, &member_name, idx, sited);
                return true;
            }
        }
        false
    }

    fn record_finishing_checkpoint(
        &mut self,
        attempt_id: Option<&str>,
        idx: usize,
        step: Option<&str>,
        member_key: MemberKey,
        checkpoint: &Value,
    ) -> bool {
        let mut changed = false;
        let usage = Usage::from_record(checkpoint);
        let (member_name, sited) = (member_key.0.clone(), member_key.1);
        if usage.has_any() {
            let settles = is_settling_finishing_step(step) && usage.output.is_some();
            let member = self.buckets[idx]
                .1
                .members
                .entry(member_key.clone())
                .or_default();
            member.finishing_usage = usage;
            member.finishing_origin = FinishingOrigin::Checkpoint { settles };
            self.note_finishing(attempt_id, &member_name, idx, sited);
            changed = true;
        } else if let Some(member) = self.buckets[idx].1.members.get_mut(&member_key) {
            if member.finishing_usage.has_any() {
                member.finishing_usage = Usage::default();
                member.finishing_origin = FinishingOrigin::Other;
                changed = true;
            }
        }
        let models = read_model_usage(checkpoint);
        if !models.is_empty() {
            self.buckets[idx]
                .1
                .members
                .entry(member_key)
                .or_default()
                .model_usage = models;
            changed = true;
        } else if let Some(member) = self.buckets[idx].1.members.get_mut(&member_key) {
            if !member.model_usage.is_empty() {
                member.model_usage.clear();
                changed = true;
            }
        }
        changed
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
            let idx = self.frozen_len;
            let bucket = &self.buckets[idx].1;
            for member in bucket.members.values() {
                merge_model_usage(&mut self.frozen.models, &member.model_usage);
                merge_model_usage(&mut accounting.model_usage, &member.model_usage);
            }
            if bucket.has_any_finishing_usage() {
                self.held_usage.insert(idx);
            } else {
                self.frozen.fold_usage(bucket);
            }
            self.frozen_len += 1;
        }
        let mut usage = self.frozen.usage.clone();
        let mut has_turns = self.frozen.has_turns;
        for &idx in &self.held_usage {
            fold_bucket_usage(&self.buckets[idx].1, &mut usage, &mut has_turns);
        }
        for (_, bucket) in &self.buckets[self.frozen_len..] {
            fold_bucket_usage(bucket, &mut usage, &mut has_turns);
            for member in bucket.members.values() {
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

    #[cfg(test)]
    pub(super) fn held_usage_len(&self) -> usize {
        self.held_usage.len()
    }

    #[cfg(test)]
    pub(super) fn frozen_resets(&self) -> usize {
        self.frozen_resets
    }
}
