//! Scale, complexity, and independent-reference parity tests for
//! [`super::super::AttemptState`] and [`super::super::EffectAccounting`].

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{att_cp, att_start, event, implement_req, numbered, verify_row_parity};
use crate::envelope::{EventEnvelope, EventType};
use crate::seat::costs::model_fold::{ModelTotal, Site};
use crate::seat::costs::{AttemptState, EffectAccounting, ModelFold};

// Count the comparisons made by BTreeMap without changing the order of its keys.
impl PartialOrd for Site {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Site {
    fn cmp(&self, other: &Self) -> Ordering {
        self.counted_key().cmp(&other.counted_key())
    }
}

const TOKEN_KEYS: [&str; 7] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "cache_write_5m_tokens",
    "cache_write_1h_tokens",
    "reasoning_output_tokens",
];

const MODEL_TOKEN_KEYS: [&str; 5] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_output_tokens",
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct RefModel<C> {
    tokens: [Option<u64>; 5],
    cost: Option<C>,
}

impl RefModel<f64> {
    fn is_empty(&self) -> bool {
        self.tokens.iter().all(Option::is_none) && self.cost.is_none()
    }

    fn merge(&mut self, other: &Self) {
        for (dst, src) in self.tokens.iter_mut().zip(other.tokens) {
            add_opt(dst, src);
        }
        if let Some(cost) = other.cost {
            self.cost = Some(self.cost.map_or(cost, |prev| prev + cost));
        }
    }

    fn to_bits(&self) -> RefModel<u64> {
        RefModel {
            tokens: self.tokens,
            cost: self.cost.map(f64::to_bits),
        }
    }
}

#[derive(Debug, Default)]
struct RefMember {
    turns: [Option<u64>; 7],
    last_turn: Option<[Option<u64>; 7]>,
    finishing: [Option<u64>; 7],
    saw_finishing: bool,
    settling: bool,
    models: BTreeMap<String, RefModel<f64>>,
}

#[derive(Debug, PartialEq, Eq)]
struct RefTotals {
    counts: [Option<u64>; 7],
    models: BTreeMap<String, RefModel<u64>>,
}

type RefBucket = BTreeMap<(Option<String>, bool), RefMember>;

fn add_opt(dst: &mut Option<u64>, src: Option<u64>) {
    if let Some(v) = src {
        *dst = Some(dst.unwrap_or(0).saturating_add(v));
    }
}

fn read_u64s<const N: usize>(record: &Value, keys: [&str; N]) -> [Option<u64>; N] {
    let mut out = [None; N];
    for (slot, key) in out.iter_mut().zip(keys) {
        *slot = record.get(key).and_then(Value::as_u64);
    }
    out
}

/// Independent cache-write tier validator: drops `5m`/`1h` split counters when
/// `cache_write_tokens` is absent, saturated at `u64::MAX`, or smaller than
/// `5m + 1h`.
fn ref_validate_cache_tiers(counts: &mut [Option<u64>; 7]) {
    if counts[4].is_none() && counts[5].is_none() {
        return;
    }
    let valid = counts[3].is_some_and(|total| {
        total < u64::MAX
            && counts[4]
                .unwrap_or(0)
                .checked_add(counts[5].unwrap_or(0))
                .is_some_and(|sum| sum <= total)
    });
    if !valid {
        counts[4] = None;
        counts[5] = None;
    }
}

/// Independent Claude cache-tier settlement rule over validated turn counts
/// and validated finishing counts.
fn ref_settles_cache_tiers(turns: &[Option<u64>; 7], finish: &[Option<u64>; 7]) -> bool {
    if finish[4].is_none() && finish[5].is_none() {
        return false;
    }
    if turns[3].is_none() {
        return true;
    }
    if turns[3] != finish[3] {
        return false;
    }
    if turns[4].is_none() && turns[5].is_none() {
        return true;
    }
    let (t5, t1) = (turns[4].unwrap_or(0), turns[5].unwrap_or(0));
    let (s5, s1) = (finish[4].unwrap_or(0), finish[5].unwrap_or(0));
    s5 >= t5 && s1 >= t1 && (s5 > t5 || s1 > t1)
}

fn ref_effective_usage(member: &RefMember) -> [Option<u64>; 7] {
    if !member.turns.iter().any(Option::is_some) {
        return member.finishing;
    }
    let mut out = member.turns;
    ref_validate_cache_tiers(&mut out);
    if !member.settling {
        return out;
    }
    out[1] = member.finishing[1];
    out[6] = member.finishing[6];
    let mut finish = member.finishing;
    ref_validate_cache_tiers(&mut finish);
    if ref_settles_cache_tiers(&out, &finish) {
        out[3] = finish[3];
        out[4] = finish[4];
        out[5] = finish[5];
    }
    out
}

fn read_ref_models(record: &Value) -> BTreeMap<String, RefModel<f64>> {
    let Some(map) = record.get("model_usage").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (model, entry) in map {
        if !entry.is_object() {
            continue;
        }
        let mu = RefModel {
            tokens: read_u64s(entry, MODEL_TOKEN_KEYS),
            cost: entry
                .get("cost_usd")
                .and_then(Value::as_f64)
                .filter(|c| *c >= 0.0),
        };
        if !mu.is_empty() {
            out.insert(model.clone(), mu);
        }
    }
    out
}

fn ref_bucket_pos(buckets: &mut Vec<((String, u64), RefBucket)>, key: (String, u64)) -> usize {
    if let Some(pos) = buckets.iter().position(|(k, _)| *k == key) {
        return pos;
    }
    buckets.push((key, BTreeMap::new()));
    buckets.len() - 1
}

fn clear_ref_earlier_finishing(
    buckets: &mut [((String, u64), RefBucket)],
    att_id: &str,
    member: &Option<String>,
    pos: usize,
    is_sited: bool,
) {
    for (b_idx, ((b_att, _), b)) in buckets.iter_mut().enumerate() {
        if b_att != att_id {
            continue;
        }
        for ((m, s), entry) in b.iter_mut() {
            if m == member && (b_idx != pos || *s != is_sited) {
                entry.finishing = [None; 7];
                entry.settling = false;
                entry.models.clear();
            }
        }
    }
}

fn apply_ref_checkpoint(
    buckets: &mut Vec<((String, u64), RefBucket)>,
    att_id: &str,
    gen: u64,
    sited: &BTreeMap<String, BTreeSet<Option<String>>>,
    cp: &Value,
) {
    let step = cp.get("step").and_then(Value::as_str);
    let member = cp.get("member").and_then(Value::as_str).map(str::to_string);
    let is_sited = sited.get(att_id).is_some_and(|set| set.contains(&member));
    let pos = ref_bucket_pos(buckets, (att_id.to_string(), gen));
    let key = (member.clone(), is_sited);
    let mut tokens = read_u64s(cp, TOKEN_KEYS);
    ref_validate_cache_tiers(&mut tokens);
    if matches!(step, Some("seat-turn" | "turn-completed")) {
        if tokens.iter().any(Option::is_some) {
            let entry = buckets[pos].1.entry(key).or_default();
            if entry.last_turn != Some(tokens) {
                entry.last_turn = Some(tokens);
                for (d, s) in entry.turns.iter_mut().zip(tokens) {
                    add_opt(d, s);
                }
            }
        }
        return;
    }
    if step.is_some_and(|s| s.ends_with("-session-finished")) {
        clear_ref_earlier_finishing(buckets, att_id, &member, pos, is_sited);
        let entry = buckets[pos].1.entry(key).or_default();
        entry.saw_finishing = true;
        if tokens.iter().any(Option::is_some) {
            entry.finishing = tokens;
            entry.settling = step.is_some_and(|s| s.starts_with("claude-")) && tokens[1].is_some();
        } else {
            entry.finishing = [None; 7];
            entry.settling = false;
        }
        entry.models = read_ref_models(cp);
        return;
    }
    if step != Some("session-started") && tokens.iter().any(Option::is_some) {
        let saw = [false, true].into_iter().any(|s| {
            buckets[pos]
                .1
                .get(&(member.clone(), s))
                .is_some_and(|e| e.saw_finishing)
        });
        if !saw {
            buckets[pos].1.entry(key).or_default().finishing = tokens;
        }
    }
}

fn apply_ref_result(bucket: &mut RefBucket, sited: bool, payload: &Value) {
    let member = payload.get("step").and_then(Value::as_str);
    let matches_member = |tag: &Option<String>| member.is_none() || tag.as_deref() == member;
    let has_usage = bucket.iter().any(|((tag, _), entry)| {
        matches_member(tag)
            && entry
                .turns
                .iter()
                .chain(&entry.finishing)
                .any(Option::is_some)
    });
    let has_models = bucket
        .iter()
        .any(|((tag, _), entry)| matches_member(tag) && !entry.models.is_empty());
    let result = &payload["result"];
    let mut tokens = read_u64s(result, TOKEN_KEYS);
    ref_validate_cache_tiers(&mut tokens);
    let entry = bucket
        .entry((member.map(str::to_string), sited))
        .or_default();
    if !has_usage && tokens.iter().any(Option::is_some) {
        entry.finishing = tokens;
    }
    if !has_models {
        entry.models = read_ref_models(result);
    }
}

/// Independent from-scratch reference fold over raw events (never calling
/// `EffectAccounting::note` or `AttemptState`), preserving strict insertion
/// order for left-to-right `f64` `cost_usd` summation.
fn reference_fold(events: &[EventEnvelope]) -> RefTotals {
    let mut reopens: BTreeMap<String, u64> = BTreeMap::new();
    let mut sited: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
    let mut buckets: Vec<((String, u64), RefBucket)> = Vec::new();
    for ev in events {
        let p = &ev.payload;
        let att_id = p.get("attempt_id").and_then(Value::as_str).unwrap_or("");
        match ev.event_type {
            EventType::EffectStarted => {
                let gen = reopens
                    .entry(att_id.to_string())
                    .and_modify(|c| *c += 1)
                    .or_insert(0);
                sited.remove(att_id);
                let prov = p.get("provenance").and_then(Value::as_array);
                for item in prov.into_iter().flatten() {
                    if item.get("provider").and_then(Value::as_str).is_some() {
                        let m = item
                            .get("member")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        sited.entry(att_id.to_string()).or_default().insert(m);
                    }
                }
                ref_bucket_pos(&mut buckets, (att_id.to_string(), *gen));
            }
            EventType::EffectCheckpointed => {
                let gen = reopens.get(att_id).copied().unwrap_or(0);
                apply_ref_checkpoint(&mut buckets, att_id, gen, &sited, &p["checkpoint"]);
            }
            EventType::EffectSucceeded => {
                let gen = reopens.get(att_id).copied().unwrap_or(0);
                let member = p.get("step").and_then(Value::as_str).map(str::to_string);
                let is_sited = sited.get(att_id).is_some_and(|set| set.contains(&member));
                let pos = ref_bucket_pos(&mut buckets, (att_id.to_string(), gen));
                apply_ref_result(&mut buckets[pos].1, is_sited, p);
            }
            // Failed or indeterminate outcomes do not contribute a result fallback.
            _ => {}
        }
    }
    let mut counts = [None; 7];
    let mut models: BTreeMap<String, RefModel<f64>> = BTreeMap::new();
    for (_, bucket) in &buckets {
        for member in bucket.values() {
            let eff = ref_effective_usage(member);
            for (d, s) in counts.iter_mut().zip(eff) {
                add_opt(d, s);
            }
            for (model, mu) in &member.models {
                models
                    .entry(model.clone())
                    .and_modify(|existing| existing.merge(mu))
                    .or_insert_with(|| mu.clone());
            }
        }
    }
    ref_validate_cache_tiers(&mut counts);
    RefTotals {
        counts,
        models: models.into_iter().map(|(k, v)| (k, v.to_bits())).collect(),
    }
}

pub(super) fn fold_and_check(events: &[EventEnvelope]) -> (AttemptState, EffectAccounting, Value) {
    let mut acct = EffectAccounting::default();
    let mut attempt = AttemptState::default();
    for ev in &events[1..] {
        acct.note(ev, &mut attempt);
    }
    let expected = reference_fold(events);
    let actual_counts = if acct.turns_usage.counts().iter().any(Option::is_some) {
        acct.turns_usage.counts()
    } else {
        acct.finishing_usage.counts()
    };
    assert_eq!(
        actual_counts, expected.counts,
        "token counters vs reference"
    );
    let actual_models: BTreeMap<String, RefModel<u64>> = acct
        .model_usage
        .total()
        .as_ref()
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                RefModel {
                    tokens: [
                        v.input_tokens,
                        v.output_tokens,
                        v.cache_read_tokens,
                        v.cache_write_tokens,
                        v.reasoning_output_tokens,
                    ],
                    cost: v.cost_usd.map(|c| c.0.to_bits()),
                },
            )
        })
        .collect();
    assert_eq!(
        actual_models, expected.models,
        "bit-exact model_usage vs reference"
    );
    let (v, _) = verify_row_parity(events);
    (attempt, acct, v)
}

fn finish_with_model(att: &str, output: u64, model: &str, cost: f64) -> EventEnvelope {
    att_cp(
        att,
        json!({
            "step": "claude-code-session-finished",
            "output_tokens": output,
            "model_usage": {
                model: {
                    "input_tokens": output * 11,
                    "output_tokens": output,
                    "cache_read_tokens": output * 7,
                    "cache_write_tokens": output * 5,
                    "reasoning_output_tokens": output * 3,
                    "cost_usd": cost
                }
            }
        }),
    )
}

/// Non-associative `f64` `cost_usd` summation preserves bit-exact left-to-right
/// order across both immediate and late contributions.
#[test]
fn model_usage_cost_usd_preserves_bit_exact_insertion_order() {
    let run_order = |costs: [f64; 3]| -> u64 {
        let mut evs = vec![implement_req()];
        for (i, cost) in costs.into_iter().enumerate() {
            let id = format!("att-{i}");
            evs.push(att_start(&id));
            evs.push(finish_with_model(&id, 1, "m-a", cost));
        }
        let (_, acct, _) = fold_and_check(&numbered(evs));
        acct.model_usage.total().as_ref()["m-a"]
            .cost_usd
            .unwrap()
            .0
            .to_bits()
    };
    // (1e16 + 1.0) + 1.0 == 1e16, while (1.0 + 1.0) + 1e16 == 1e16 + 2.0.
    assert_eq!(run_order([1e16_f64, 1.0, 1.0]), 1e16_f64.to_bits());
    assert_eq!(run_order([1.0, 1.0, 1e16_f64]), (1e16_f64 + 2.0).to_bits());

    // A middle bucket arriving late still precedes the final bucket in the sum.
    let lagged_order = numbered(vec![
        implement_req(),
        att_start("att-0"),
        att_start("att-1"),
        att_start("att-2"),
        att_start("att-3"),
        finish_with_model("att-0", 1, "m-a", 1e16_f64),
        finish_with_model("att-1", 1, "m-a", 1.0),
        finish_with_model("att-3", 1, "m-a", 1.0),
        finish_with_model("att-2", 1, "m-a", 1.0),
    ]);
    let (_, acct_mid, _) = fold_and_check(&lagged_order);
    assert_eq!(
        acct_mid.model_usage.total().as_ref()["m-a"]
            .cost_usd
            .unwrap()
            .0
            .to_bits(),
        1e16_f64.to_bits()
    );

    // Mutating bucket 0 from 1e16 to 1.0 after bucket 2 holds 1e16 shifts the
    // left-to-right sum from 1e16 to 1e16 + 2.0.
    let mutate_head = numbered(vec![
        implement_req(),
        att_start("att-0"),
        att_start("att-1"),
        att_start("att-2"),
        finish_with_model("att-0", 1, "m-a", 1e16_f64),
        finish_with_model("att-1", 1, "m-a", 1.0),
        finish_with_model("att-2", 1, "m-a", 1e16_f64),
        finish_with_model("att-0", 1, "m-a", 1.0),
    ]);
    let (_, acct_head, _) = fold_and_check(&mutate_head);
    assert_eq!(
        acct_head.model_usage.total().as_ref()["m-a"]
            .cost_usd
            .unwrap()
            .0
            .to_bits(),
        (1e16_f64 + 2.0).to_bits()
    );
}

/// Late checkpoints on earlier attempts touch logarithmic index paths
/// and still match the independent reference fold bit-for-bit.
#[test]
fn lagged_checkpoints_keep_model_index_work_bounded_and_bit_exact() {
    let mut evs = vec![implement_req(), att_start("att-0"), att_start("att-1")];
    for i in 2..500usize {
        evs.push(att_start(&format!("att-{i}")));
        evs.push(finish_with_model(&format!("att-{}", i - 2), 3, "m-a", 0.1));
    }
    let (_, acct, v) = fold_and_check(&numbered(evs));
    assert_eq!(v["output_tokens"], 498 * 3);
    let total = acct.model_usage.total();
    let mu = &total.as_ref()["m-a"];
    assert_eq!(mu.input_tokens, Some(498 * 3 * 11));
    assert_eq!(mu.output_tokens, Some(498 * 3));
    assert_eq!(mu.cache_read_tokens, Some(498 * 3 * 7));
    assert_eq!(mu.cache_write_tokens, Some(498 * 3 * 5));
    assert_eq!(mu.reasoning_output_tokens, Some(498 * 3 * 3));
    assert!(
        (498..30_000).contains(&acct.model_usage.site_comparisons()),
        "expected O(N log N) model site comparisons for lagged checkpoints, got {}",
        acct.model_usage.site_comparisons()
    );
    assert!(
        acct.model_usage.entry_writes > 0 && acct.model_usage.entry_writes < 5_000,
        "expected O(N) model entry writes for lagged checkpoints, got {}",
        acct.model_usage.entry_writes
    );
}

/// 500 lagged attempts each reporting a distinct model avoid `O(N*K)` full-map
/// clones and retained snapshots while keeping all 5 per-model token counters
/// and `cost_usd` bit-exact against the independent reference fold.
#[test]
fn distinct_models_lagged_checkpoints_avoid_quadratic_clones() {
    let mut evs = vec![implement_req(), att_start("att-0"), att_start("att-1")];
    for i in 2..500usize {
        let model = format!("m-{:03}", i - 2);
        evs.push(att_start(&format!("att-{i}")));
        evs.push(finish_with_model(&format!("att-{}", i - 2), 3, &model, 0.1));
    }
    let (_, acct, _) = fold_and_check(&numbered(evs));
    // fold_and_check reads one report from this fold, cloning each model once.
    assert_eq!(acct.model_usage.model_clones(), 498);
    let total = acct.model_usage.total();
    let models = total.as_ref();
    assert_eq!(models.len(), 498);
    let kept = ModelFold::from_kept(models.clone());
    assert!(matches!(kept.total(), ModelTotal::Borrowed(totals) if totals == models));
    for key in ["m-000", "m-497"] {
        let mu = &models[key];
        assert_eq!(mu.input_tokens, Some(33));
        assert_eq!(mu.output_tokens, Some(3));
        assert_eq!(mu.cache_read_tokens, Some(21));
        assert_eq!(mu.cache_write_tokens, Some(15));
        assert_eq!(mu.reasoning_output_tokens, Some(9));
    }
    assert!(
        (498..30_000).contains(&acct.model_usage.site_comparisons()),
        "expected O(N log N) model site comparisons for distinct models, got {}",
        acct.model_usage.site_comparisons()
    );
    assert!(
        acct.model_usage.entry_writes > 0 && acct.model_usage.entry_writes < 5_000,
        "expected O(N) model entry writes without full-map clones, got {}",
        acct.model_usage.entry_writes
    );
}

/// Replaying identical model usage leaves the index untouched. Signed-zero
/// changes are distinct and replace the old contribution.
#[test]
fn identical_model_usage_replay_leaves_the_index_untouched() {
    let mut acct = EffectAccounting::default();
    let mut att = AttemptState::default();
    let mut raw = vec![implement_req()];
    for i in 0..500usize {
        let id = format!("att-{i}");
        raw.push(att_start(&id));
        raw.push(finish_with_model(&id, 3, "m-a", 0.1));
    }
    let base = numbered(raw.clone());
    for ev in &base[1..] {
        acct.note(ev, &mut att);
    }
    let writes_before = acct.model_usage.entry_writes;
    let comparisons_before = acct.model_usage.site_comparisons();
    assert_eq!(writes_before, 500);

    for _ in 0..500 {
        let replay = finish_with_model("att-0", 3, "m-a", 0.1);
        acct.note(&replay, &mut att);
        raw.push(replay);
    }
    assert_eq!(acct.model_usage.entry_writes, writes_before);
    assert!(acct.model_usage.site_comparisons() - comparisons_before < 10_000);
    fold_and_check(&numbered(raw));

    // Replacing +0.0 with -0.0 also invalidates a report already read.
    let mut sign_acct = EffectAccounting::default();
    let mut sign_att = AttemptState::default();
    for ev in [
        att_start("att-0"),
        finish_with_model("att-0", 1, "m-a", 0.0),
        att_start("att-1"),
        finish_with_model("att-1", 1, "m-b", 0.0),
    ] {
        sign_acct.note(&ev, &mut sign_att);
    }
    assert_eq!(
        sign_acct.model_usage.total().as_ref()["m-a"]
            .cost_usd
            .unwrap()
            .0
            .to_bits(),
        0
    );
    sign_acct.note(&finish_with_model("att-0", 1, "m-a", -0.0), &mut sign_att);
    assert_eq!(sign_acct.model_usage.entry_writes, 3);
    assert_eq!(
        sign_acct.model_usage.total().as_ref()["m-a"]
            .cost_usd
            .unwrap()
            .0
            .to_bits(),
        (-0.0_f64).to_bits()
    );
}

/// 500 distinct members finishing inside ONE opening update `AttemptBucket`'s
/// inner `UsageTree` in `O(M log M)` (`< 10_000` node updates, not `125,250`).
#[test]
fn wide_single_opening_keeps_member_tree_updates_m_log_m() {
    let mut evs = vec![implement_req(), att_start("a1")];
    for i in 0..500u64 {
        let member = format!("m-{i:03}");
        if i % 2 == 0 {
            evs.push(att_cp(
                "a1",
                json!({"step": "seat-turn", "member": member, "turn": 1, "input_tokens": 10}),
            ));
        }
        evs.push(att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "member": member,
                "output_tokens": 5 + (i % 7)
            }),
        ));
    }
    let (att, _, v) = fold_and_check(&numbered(evs));
    assert_eq!(v["input_tokens"], 250 * 10);
    assert!(
        att.member_tree_updates() >= 500 && att.member_tree_updates() < 10_000,
        "expected non-zero O(M log M) member tree updates for wide opening, got {}",
        att.member_tree_updates()
    );
    assert_eq!(
        att.member_effective_evals(),
        750,
        "expected 1 effective_usage evaluation per member update (250 turns + 500 finishes), got {}",
        att.member_effective_evals()
    );
    assert!(
        att.bucket_summary_merges() >= 500 && att.bucket_summary_merges() < 12_000,
        "expected O(M log M) summary merges for wide opening, got {}",
        att.bucket_summary_merges()
    );
}

fn wide_model_opening(order: impl Iterator<Item = u64>) -> Vec<EventEnvelope> {
    let mut evs = vec![implement_req(), att_start("a1")];
    for i in order {
        let member = format!("m-{i:03}");
        let head_big_cost = if i == 0 { 1e16_f64 } else { 1.0 };
        let tail_big_cost = if i == 499 { 1e16_f64 } else { 1.0 };
        evs.push(att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "member": member,
                "output_tokens": 2,
                "model_usage": {
                    "m-head-big": {
                        "input_tokens": 10,
                        "output_tokens": 2,
                        "cost_usd": head_big_cost
                    },
                    "m-tail-big": {
                        "input_tokens": 5,
                        "output_tokens": 1,
                        "cost_usd": tail_big_cost
                    }
                }
            }),
        ));
    }
    numbered(evs)
}

/// Out-of-order finishes inside one wide opening keep logarithmic update
/// paths and preserve the independent ordered float fold.
#[test]
fn wide_single_opening_keeps_model_usage_m_log_m_and_bit_exact() {
    for values in [
        (0..500).collect::<Vec<_>>(),
        (0..500).rev().collect(),
        (0..500).map(|i| (i * 173) % 500).collect(),
    ] {
        let (_, acct, _) = fold_and_check(&wide_model_opening(values.into_iter()));
        let index = &acct.model_usage;
        let total = index.total();
        let models = total.as_ref();
        assert_eq!(
            models["m-head-big"].cost_usd.unwrap().0.to_bits(),
            1e16_f64.to_bits()
        );
        assert_eq!(
            models["m-tail-big"].cost_usd.unwrap().0.to_bits(),
            (499.0_f64 + 1e16_f64).to_bits()
        );
        assert_eq!(models["m-head-big"].output_tokens, Some(1000));
        assert!(
            (500..30_000).contains(&index.site_comparisons()),
            "expected O(M log M) model site comparisons, got {}",
            index.site_comparisons()
        );
        assert_eq!(index.entry_writes, 1000);
    }

    // Replacing an earlier member inside the same opening shifts the bit-exact non-associative left-to-right sum from
    // `1e16` to `1e16 + 2.0`.
    let member_finish = |member: &str, cost: f64| {
        att_cp(
            "a1",
            json!({
                "step": "claude-code-session-finished",
                "member": member,
                "output_tokens": 1,
                "model_usage": {"m-a": {"output_tokens": 1, "cost_usd": cost}}
            }),
        )
    };
    let mutate_in_opening = numbered(vec![
        implement_req(),
        att_start("a1"),
        member_finish("m-000", 1e16_f64),
        member_finish("m-001", 1.0),
        member_finish("m-002", 1e16_f64),
        member_finish("m-000", 1.0),
    ]);
    let (_, acct_mut, _) = fold_and_check(&mutate_in_opening);
    assert_eq!(acct_mut.model_usage.entry_writes, 4);
    assert_eq!(
        acct_mut.model_usage.total().as_ref()["m-a"]
            .cost_usd
            .unwrap()
            .0
            .to_bits(),
        (1e16_f64 + 2.0).to_bits()
    );
}

/// The independent reference fold matches production `AttemptState` and
/// `SeatRow` on Claude cache-write tier settlement/validation (unsplit turns,
/// refined turns, mismatched totals, invalid tier sums) and token-only turn
/// deduplication across differing `turn` numbers.
#[test]
fn cache_tier_settlement_and_turn_dedup_match_independent_reference() {
    let evs = numbered(vec![
        implement_req(),
        // Attempt 1: differing-turn / same-token checkpoint deduplication
        // (`turn: 2` repeats `turn: 1`'s tokens and must be deduped), followed
        // by a settling finish that strictly refines the 5m/1h cache tiers.
        att_start("att-1"),
        att_cp(
            "att-1",
            json!({
                "step": "seat-turn",
                "turn": 1,
                "input_tokens": 100,
                "output_tokens": 10,
                "cache_write_tokens": 40,
                "cache_write_5m_tokens": 25
            }),
        ),
        att_cp(
            "att-1",
            json!({
                "step": "seat-turn",
                "turn": 2,
                "input_tokens": 100,
                "output_tokens": 10,
                "cache_write_tokens": 40,
                "cache_write_5m_tokens": 25
            }),
        ),
        att_cp(
            "att-1",
            json!({
                "step": "seat-turn",
                "turn": 3,
                "input_tokens": 200,
                "output_tokens": 20,
                "cache_write_tokens": 60,
                "cache_write_5m_tokens": 25
            }),
        ),
        att_cp(
            "att-1",
            json!({
                "step": "claude-code-session-finished",
                "output_tokens": 35,
                "reasoning_output_tokens": 5,
                "cache_write_tokens": 100,
                "cache_write_5m_tokens": 60,
                "cache_write_1h_tokens": 40
            }),
        ),
        // Attempt 2: unsplit turns settled by a valid finishing tier split.
        att_start("att-2"),
        att_cp(
            "att-2",
            json!({
                "step": "seat-turn",
                "turn": 1,
                "input_tokens": 50,
                "cache_write_tokens": 30
            }),
        ),
        att_cp(
            "att-2",
            json!({
                "step": "claude-code-session-finished",
                "output_tokens": 12,
                "cache_write_tokens": 30,
                "cache_write_5m_tokens": 20,
                "cache_write_1h_tokens": 10
            }),
        ),
        // Attempt 3: mismatched finish total and invalid tier split must NOT
        // overwrite turn-measured cache-write counts.
        att_start("att-3"),
        att_cp(
            "att-3",
            json!({
                "step": "seat-turn",
                "turn": 1,
                "input_tokens": 20,
                "cache_write_tokens": 15,
                "cache_write_5m_tokens": 15
            }),
        ),
        att_cp(
            "att-3",
            json!({
                "step": "claude-code-session-finished",
                "output_tokens": 7,
                "cache_write_tokens": 99,
                "cache_write_5m_tokens": 80,
                "cache_write_1h_tokens": 40
            }),
        ),
    ]);
    let (_, acct, v) = fold_and_check(&evs);
    // att-1: input 300 (turn 2 deduped), output 35, cw 100 (5m: 60, 1h: 40), reasoning 5
    // att-2: input 50, output 12, cw 30 (5m: 20, 1h: 10)
    // att-3: input 20, output 7, cw 15 (5m: 15, 1h: None)
    assert_eq!(acct.turns_usage.input, Some(370));
    assert_eq!(acct.turns_usage.output, Some(54));
    assert_eq!(acct.turns_usage.cache_write, Some(145));
    assert_eq!(acct.turns_usage.cache_write_5m, Some(95));
    assert_eq!(acct.turns_usage.cache_write_1h, Some(50));
    assert_eq!(acct.turns_usage.reasoning, Some(5));
    assert_eq!(v["input_tokens"], 370);
    assert_eq!(v["cache_write_5m_tokens"], 95);
    assert_eq!(v["cache_write_1h_tokens"], 50);
}

#[test]
fn succeeded_without_metered_checkpoints_supplies_cache_tiers() {
    let events = numbered(vec![
        implement_req(),
        att_start("result-only"),
        event(
            EventType::EffectSucceeded,
            json!({
                "effect_id": "fx",
                "attempt_id": "result-only",
                "result": {
                    "cache_write_tokens": 12,
                    "cache_write_5m_tokens": 5,
                    "cache_write_1h_tokens": 7
                }
            }),
        ),
    ]);
    let (_, _, costs) = fold_and_check(&events);
    assert_eq!(costs["cache_write_tokens"], 12);
    assert_eq!(costs["cache_write_5m_tokens"], 5);
    assert_eq!(costs["cache_write_1h_tokens"], 7);
}
