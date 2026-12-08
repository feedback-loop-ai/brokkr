//! Per-attempt and per-opening accounting buckets for [`super::EffectAccounting`].
//!
//! Associative token usage across all buckets — and across members inside each
//! bucket — is maintained in bottom-up binary reduction trees ([`UsageTree`]) so
//! every point mutation updates in `O(log M + log N)` and `sync` reads the
//! combined usage in `O(1)` regardless of how many distinct attempts,
//! legacy-usage openings, or finishing members exist. Per-model `model_usage`
//! stays folded in strict `(bucket_idx, member_key)` order over every populated
//! model site using an incremental `frozen_models` map backed by a `model_sites`
//! index and a per-entry rollback undo log (`frozen_model_undo`) so wide single
//! openings advance in `O(M log M)` without rescanning earlier members,
//! floating-point `cost_usd` summation order is preserved bit-for-bit, lagged
//! updates roll back only from the mutated site without cloning the cumulative
//! map, identical replays do not roll back at all, and `clear_member_finishing`
//! never resets the model prefix.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

#[cfg(test)]
use super::TestCounter;
use super::{read_model_usage, EffectAccounting, ModelUsage, Usage};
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

/// Sticky finishing-checkpoint state for one member in an opening: once any
/// finishing checkpoint arrives, `Unseen` transitions to `Seen` or `Settling`
/// and never returns to `Unseen`, while clearing finishing usage only downgrades
/// `Settling` to `Seen`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum FinishingCheckpoint {
    #[default]
    Unseen,
    Seen,
    Settling,
}

impl FinishingCheckpoint {
    fn was_seen(self) -> bool {
        !matches!(self, Self::Unseen)
    }

    fn settles(self) -> bool {
        matches!(self, Self::Settling)
    }

    fn clear_settling(&mut self) {
        if matches!(self, Self::Settling) {
            *self = Self::Seen;
        }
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
    pub(super) finishing_checkpoint: FinishingCheckpoint,
    pub(super) model_usage: BTreeMap<String, ModelUsage>,
    pub(super) seen_turns: bool,
    pub(super) seen_cost: bool,
    #[cfg(test)]
    effective_evals: TestCounter,
}

impl MemberAttempt {
    fn effective_usage(&self) -> Usage {
        #[cfg(test)]
        self.effective_evals.inc();
        if !self.turns_usage.has_any() {
            return self.finishing_usage.clone();
        }
        let mut out = self.turns_usage.clone();
        let turns = validated_cache_tiers(&out);
        out.cache_write_5m = turns.cache_write_5m_tokens;
        out.cache_write_1h = turns.cache_write_1h_tokens;
        if !self.finishing_checkpoint.settles() {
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

    pub(super) fn bucket_usage(&self) -> BucketUsage {
        BucketUsage {
            usage: self.effective_usage(),
            has_turns: self.turns_usage.has_any(),
        }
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
type ModelSite = (usize, MemberKey);

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct AttemptBucket {
    pub(super) members: BTreeMap<MemberKey, MemberAttempt>,
    member_index: BTreeMap<MemberKey, usize>,
    member_tree: UsageTree,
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

    pub(super) fn member_saw_finishing_checkpoint(&self, member: &Option<String>) -> bool {
        [false, true].into_iter().any(|sited| {
            self.members
                .get(&(member.clone(), sited))
                .is_some_and(|entry| entry.finishing_checkpoint.was_seen())
        })
    }

    fn set_member_usage(&mut self, key: &MemberKey, value: BucketUsage) -> BucketUsage {
        let pos = match self.member_index.get(key) {
            Some(&pos) => pos,
            None => {
                let pos = self.member_index.len();
                self.member_index.insert(key.clone(), pos);
                pos
            }
        };
        self.member_tree.set(pos, value);
        self.member_tree.total()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct BucketUsage {
    usage: Usage,
    has_turns: bool,
}

impl BucketUsage {
    fn combine(&self, other: &Self) -> Self {
        let mut usage = self.usage.clone();
        usage.merge(&other.usage);
        Self {
            usage,
            has_turns: self.has_turns | other.has_turns,
        }
    }
}

/// Bottom-up binary reduction tree over bucket indices `0..buckets.len()`,
/// providing `O(log N)` point updates and `O(1)` total queries over the
/// commutative monoid [`BucketUsage`].
#[derive(Debug, Clone, Default, PartialEq)]
struct UsageTree {
    cap: usize,
    nodes: Vec<BucketUsage>,
    #[cfg(test)]
    node_updates: usize,
}

impl UsageTree {
    fn set(&mut self, idx: usize, value: BucketUsage) {
        if idx >= self.cap {
            self.grow(idx + 1);
        }
        let mut pos = self.cap + idx;
        self.nodes[pos] = value;
        #[cfg(test)]
        {
            self.node_updates += 1;
        }
        while pos > 1 {
            pos >>= 1;
            self.nodes[pos] = self.nodes[pos << 1].combine(&self.nodes[(pos << 1) | 1]);
            #[cfg(test)]
            {
                self.node_updates += 1;
            }
        }
    }

    fn grow(&mut self, min_len: usize) {
        let new_cap = min_len.next_power_of_two();
        let mut next = vec![BucketUsage::default(); new_cap * 2];
        if self.cap > 0 {
            next[new_cap..new_cap + self.cap].clone_from_slice(&self.nodes[self.cap..self.cap * 2]);
            for pos in (1..new_cap).rev() {
                next[pos] = next[pos << 1].combine(&next[(pos << 1) | 1]);
                #[cfg(test)]
                {
                    self.node_updates += 1;
                }
            }
        }
        self.cap = new_cap;
        self.nodes = next;
    }

    fn total(&self) -> BucketUsage {
        self.nodes.get(1).cloned().unwrap_or_default()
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
    usage_tree: UsageTree,
    model_sites: BTreeSet<ModelSite>,
    frozen_models: BTreeMap<String, ModelUsage>,
    frozen_model_undo: Vec<(ModelSite, String, Option<ModelUsage>)>,
    frozen_cursor: Option<ModelSite>,
    dirty_model_keys: BTreeSet<String>,
    models_need_sync: bool,
    openings: OpeningTracker,
    finishing_sites: BTreeMap<FinishingOwner, BTreeSet<FinishingSite>>,
    last_started: Option<AttemptKey>,
    next_unnamed: u64,
    #[cfg(test)]
    frozen_model_resets: usize,
    #[cfg(test)]
    model_bucket_visits: usize,
    #[cfg(test)]
    model_entry_writes: usize,
    #[cfg(test)]
    bucket_summary_merges: usize,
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

    fn named_attempt(&self, idx: usize) -> Option<String> {
        match &self.buckets[idx].0 {
            AttemptKey::Named(id, _) => Some(id.clone()),
            AttemptKey::Unnamed(_) => None,
        }
    }

    pub(super) fn note_finishing(&mut self, member: &Option<String>, idx: usize, sited: bool) {
        if let Some(id) = self.named_attempt(idx) {
            self.finishing_sites
                .entry((id, member.clone()))
                .or_default()
                .insert((idx, sited));
        }
    }

    /// Move the finishing session flag off earlier openings and pre-start
    /// unsited entries of the bucket's named attempt and `member` when a
    /// finishing checkpoint arrives, clearing every finishing writer
    /// (`record_finishing_checkpoint`, legacy `usage-reported` checkpoints, and
    /// `add_result`) in `O(log N)` while matching `summary/checkpoint.rs`,
    /// `summary/site.rs`, and `SeatRow`.
    pub(super) fn clear_earlier_finishing(
        &mut self,
        member: &Option<String>,
        current_idx: usize,
        current_sited: bool,
    ) -> bool {
        let Some(id) = self.named_attempt(current_idx) else {
            return false;
        };
        let Some(sites) = self.finishing_sites.remove(&(id, member.clone())) else {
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
        let key = (member.clone(), sited);
        let entry = self.buckets[idx].1.members.entry(key.clone()).or_default();
        entry.finishing_usage = Usage::default();
        entry.finishing_checkpoint.clear_settling();
        let member_usage = entry.bucket_usage();
        self.update_usage_tree(idx, &key, member_usage);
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

    pub(super) fn update_usage_tree(
        &mut self,
        idx: usize,
        member_key: &MemberKey,
        member_usage: BucketUsage,
    ) {
        let summary = self.buckets[idx]
            .1
            .set_member_usage(member_key, member_usage);
        #[cfg(test)]
        {
            self.bucket_summary_merges += summary.usage.merges.get();
        }
        self.usage_tree.set(idx, summary);
    }

    pub(super) fn note_models_mutated(
        &mut self,
        idx: usize,
        member_key: &MemberKey,
        populated: bool,
    ) {
        let site = (idx, member_key.clone());
        if populated {
            self.model_sites.insert(site.clone());
        } else {
            self.model_sites.remove(&site);
        }
        self.models_need_sync = true;
        if self
            .frozen_cursor
            .as_ref()
            .is_some_and(|cursor| &site <= cursor)
        {
            while let Some((entry_site, model, previous)) = self.frozen_model_undo.pop() {
                if entry_site < site {
                    self.frozen_model_undo.push((entry_site, model, previous));
                    break;
                }
                self.dirty_model_keys.insert(model.clone());
                match previous {
                    Some(usage) => {
                        self.frozen_models.insert(model, usage);
                    }
                    None => {
                        self.frozen_models.remove(&model);
                    }
                }
                #[cfg(test)]
                {
                    self.model_entry_writes += 1;
                }
            }
            self.frozen_cursor = self.frozen_model_undo.last().map(|(pos, _, _)| pos.clone());
            #[cfg(test)]
            {
                self.frozen_model_resets += 1;
            }
        }
    }

    pub(super) fn record_checkpoint_usage(
        &mut self,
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
            let member = self.buckets[idx]
                .1
                .members
                .entry(member_key.clone())
                .or_default();
            if member.last_turn.as_ref() == Some(&meter) {
                return false;
            }
            member.last_turn = Some(meter);
            member.turns_usage.merge(&Usage::from_record(checkpoint));
            let member_usage = member.bucket_usage();
            self.update_usage_tree(idx, &member_key, member_usage);
            return true;
        }
        if is_finishing_step(step) {
            return self.record_finishing_checkpoint(idx, step, member_key, checkpoint);
        }
        if !is_session_started(step)
            && !self.buckets[idx]
                .1
                .member_saw_finishing_checkpoint(&member_key.0)
        {
            let usage = Usage::from_record(checkpoint);
            if usage.has_any() {
                let (member_name, sited) = (member_key.0.clone(), member_key.1);
                let member = self.buckets[idx]
                    .1
                    .members
                    .entry(member_key.clone())
                    .or_default();
                member.finishing_usage = usage;
                let member_usage = member.bucket_usage();
                self.note_finishing(&member_name, idx, sited);
                self.update_usage_tree(idx, &member_key, member_usage);
                return true;
            }
        }
        false
    }

    fn record_finishing_checkpoint(
        &mut self,
        idx: usize,
        step: Option<&str>,
        member_key: MemberKey,
        checkpoint: &Value,
    ) -> bool {
        let mut usage_changed = false;
        let mut models_changed = false;
        let usage = Usage::from_record(checkpoint);
        let has_usage = usage.has_any();
        let (member_name, sited) = (member_key.0.clone(), member_key.1);
        let member = self.buckets[idx]
            .1
            .members
            .entry(member_key.clone())
            .or_default();
        if has_usage {
            member.finishing_checkpoint =
                if is_settling_finishing_step(step) && usage.output.is_some() {
                    FinishingCheckpoint::Settling
                } else {
                    FinishingCheckpoint::Seen
                };
            member.finishing_usage = usage;
            usage_changed = true;
        } else {
            let had_active =
                member.finishing_usage.has_any() || member.finishing_checkpoint.settles();
            member.finishing_checkpoint = FinishingCheckpoint::Seen;
            if had_active {
                member.finishing_usage = Usage::default();
                usage_changed = true;
            }
        }
        // `ModelUsage` compares `cost_usd` via `Cost`'s bit-exact `to_bits`
        // equality alongside every `u64` counter and model key, so replaying an
        // identical `model_usage` map leaves the frozen prefix untouched.
        let models = read_model_usage(checkpoint);
        let models_populated = !models.is_empty();
        if member.model_usage != models {
            member.model_usage = models;
            models_changed = true;
        }
        let updated_usage = usage_changed.then(|| member.bucket_usage());
        if has_usage {
            self.note_finishing(&member_name, idx, sited);
        }
        if let Some(member_usage) = updated_usage {
            self.update_usage_tree(idx, &member_key, member_usage);
        }
        if models_changed {
            self.note_models_mutated(idx, &member_key, models_populated);
        }
        usage_changed || models_changed
    }

    fn sync_models(&mut self, accounting: &mut EffectAccounting) {
        self.models_need_sync = false;
        for key in std::mem::take(&mut self.dirty_model_keys) {
            #[cfg(test)]
            {
                self.model_entry_writes += 1;
            }
            match self.frozen_models.get(&key) {
                Some(frozen) => {
                    accounting.model_usage.insert(key, frozen.clone());
                }
                None => {
                    accounting.model_usage.remove(&key);
                }
            }
        }
        let cursor = self.frozen_cursor.take();
        let mut last = cursor.clone();
        // Every site in `model_sites` was inserted after populating
        // `buckets[idx].1.members[member_key]` (never removed), and
        // `frozen_cursor` is always a site currently present in `model_sites`
        // (removing a site `<= cursor` rolls back `frozen_cursor` past it;
        // pinned by `empty_second_finishing_clears_stale_model_usage_and_allows_result_fallback`
        // and `wide_single_opening_keeps_model_usage_m_log_m_and_bit_exact`).
        let (sites, skip) = match &cursor {
            Some(pos) => (self.model_sites.range(pos..), 1),
            None => (self.model_sites.range(..), 0),
        };
        for site in sites.skip(skip) {
            #[cfg(test)]
            {
                self.model_bucket_visits += 1;
            }
            for (model, mu) in &self.buckets[site.0].1.members[&site.1].model_usage {
                #[cfg(test)]
                {
                    self.model_entry_writes += 1;
                }
                let updated = if let Some(existing) = self.frozen_models.get_mut(model) {
                    self.frozen_model_undo.push((
                        site.clone(),
                        model.clone(),
                        Some(existing.clone()),
                    ));
                    existing.merge(mu);
                    existing.clone()
                } else {
                    self.frozen_model_undo
                        .push((site.clone(), model.clone(), None));
                    self.frozen_models
                        .entry(model.clone())
                        .or_insert_with(|| mu.clone())
                        .clone()
                };
                accounting.model_usage.insert(model.clone(), updated);
            }
            last = Some(site.clone());
        }
        self.frozen_cursor = last;
    }

    pub(super) fn sync(&mut self, accounting: &mut EffectAccounting) {
        if self.models_need_sync {
            self.sync_models(accounting);
        }
        let BucketUsage {
            mut usage,
            has_turns,
        } = self.usage_tree.total();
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
    pub(super) fn usage_tree_updates(&self) -> usize {
        self.usage_tree.node_updates
    }

    #[cfg(test)]
    pub(super) fn member_tree_updates(&self) -> usize {
        self.buckets
            .iter()
            .map(|(_, bucket)| bucket.member_tree.node_updates)
            .sum()
    }

    #[cfg(test)]
    pub(super) fn frozen_model_resets(&self) -> usize {
        self.frozen_model_resets
    }

    #[cfg(test)]
    pub(super) fn model_bucket_visits(&self) -> usize {
        self.model_bucket_visits
    }

    #[cfg(test)]
    pub(super) fn model_entry_writes(&self) -> usize {
        self.model_entry_writes
    }

    #[cfg(test)]
    pub(super) fn frozen_model_undo_len(&self) -> usize {
        self.frozen_model_undo.len()
    }

    #[cfg(test)]
    pub(super) fn member_effective_evals(&self) -> usize {
        self.buckets
            .iter()
            .flat_map(|(_, bucket)| bucket.members.values())
            .map(|member| member.effective_evals.get())
            .sum()
    }

    #[cfg(test)]
    pub(super) fn bucket_summary_merges(&self) -> usize {
        self.bucket_summary_merges
    }

    #[cfg(test)]
    pub(super) fn frozen_model_clones(&self, accounting: &EffectAccounting) -> usize {
        self.frozen_models
            .values()
            .chain(accounting.model_usage.values())
            .map(|mu| mu.clones.get())
            .sum()
    }
}
