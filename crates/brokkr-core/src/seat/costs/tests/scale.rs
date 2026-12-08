//! Scale, complexity, and independent-reference parity tests for
//! [`super::super::AttemptState`] and [`super::super::EffectAccounting`].

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{att_cp, att_start, implement_req, numbered, verify_row_parity};
use crate::envelope::{EventEnvelope, EventType};
use crate::seat::costs::{AttemptState, EffectAccounting};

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
    last_turn: Option<(Option<u64>, [Option<u64>; 7])>,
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
    let tokens = read_u64s(cp, TOKEN_KEYS);
    if matches!(step, Some("seat-turn" | "turn-completed")) {
        let turn = cp.get("turn").and_then(Value::as_u64);
        if turn.is_some() || tokens.iter().any(Option::is_some) {
            let entry = buckets[pos].1.entry(key).or_default();
            if entry.last_turn != Some((turn, tokens)) {
                entry.last_turn = Some((turn, tokens));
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
            _ => {}
        }
    }
    let mut counts = [None; 7];
    let mut models: BTreeMap<String, RefModel<f64>> = BTreeMap::new();
    for (_, bucket) in &buckets {
        for member in bucket.values() {
            let eff = if member.turns.iter().any(Option::is_some) {
                let mut out = member.turns;
                if member.settling {
                    out[1] = member.finishing[1];
                    out[6] = member.finishing[6];
                }
                out
            } else {
                member.finishing
            };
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
/// insertion order across both straight folds and partial prefix rollbacks.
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
        acct.model_usage["m-a"].cost_usd.unwrap().0.to_bits()
    };
    // (1e16 + 1.0) + 1.0 == 1e16, while (1.0 + 1.0) + 1e16 == 1e16 + 2.0.
    assert_eq!(run_order([1e16_f64, 1.0, 1.0]), 1e16_f64.to_bits());
    assert_eq!(run_order([1.0, 1.0, 1e16_f64]), (1e16_f64 + 2.0).to_bits());

    // Lagged mutation of a middle bucket rolls back only to that index and keeps
    // the exact left-to-right insertion-order sum.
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
        acct_mid.model_usage["m-a"].cost_usd.unwrap().0.to_bits(),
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
        acct_head.model_usage["m-a"].cost_usd.unwrap().0.to_bits(),
        (1e16_f64 + 2.0).to_bits()
    );
}

/// Lagged late checkpoints (`att-(i-2)` arriving after `att-i` starts) roll
/// back only to the mutated bucket, keeping bucket visits `O(N)` instead of
/// `O(N^2)` while staying bit-exact with the independent reference fold.
#[test]
fn lagged_checkpoints_keep_model_bucket_visits_linear_and_bit_exact() {
    let mut evs = vec![implement_req(), att_start("att-0"), att_start("att-1")];
    for i in 2..500usize {
        evs.push(att_start(&format!("att-{i}")));
        evs.push(finish_with_model(&format!("att-{}", i - 2), 3, "m-a", 0.1));
    }
    let (att, acct, v) = fold_and_check(&numbered(evs));
    assert_eq!(v["output_tokens"], 498 * 3);
    let mu = &acct.model_usage["m-a"];
    assert_eq!(mu.input_tokens, Some(498 * 3 * 11));
    assert_eq!(mu.output_tokens, Some(498 * 3));
    assert_eq!(mu.cache_read_tokens, Some(498 * 3 * 7));
    assert_eq!(mu.cache_write_tokens, Some(498 * 3 * 5));
    assert_eq!(mu.reasoning_output_tokens, Some(498 * 3 * 3));
    assert!(
        att.model_bucket_visits() < 5_000,
        "expected O(N) model bucket visits for lagged checkpoints, got {}",
        att.model_bucket_visits()
    );
    assert!(
        att.model_entry_writes() > 0 && att.model_entry_writes() < 5_000,
        "expected O(N) model entry writes for lagged checkpoints, got {}",
        att.model_entry_writes()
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
    let (att, acct, _) = fold_and_check(&numbered(evs));
    assert_eq!(acct.model_usage.len(), 498);
    for key in ["m-000", "m-497"] {
        let mu = &acct.model_usage[key];
        assert_eq!(mu.input_tokens, Some(33));
        assert_eq!(mu.output_tokens, Some(3));
        assert_eq!(mu.cache_read_tokens, Some(21));
        assert_eq!(mu.cache_write_tokens, Some(15));
        assert_eq!(mu.reasoning_output_tokens, Some(9));
    }
    assert!(
        att.model_bucket_visits() < 5_000,
        "expected O(N) model bucket visits for distinct models, got {}",
        att.model_bucket_visits()
    );
    assert!(
        att.model_entry_writes() > 0 && att.model_entry_writes() < 5_000,
        "expected O(N) model entry writes without full-map clones, got {}",
        att.model_entry_writes()
    );
    assert!(
        att.frozen_model_undo_len() <= 500,
        "expected O(N) retained undo entries, got {}",
        att.frozen_model_undo_len()
    );
    let clones = att.frozen_model_clones(&acct);
    assert!(
        (497..5_000).contains(&clones),
        "expected O(N) ModelUsage clones without full-map snapshots, got {clones}"
    );
}

/// Replaying an identical non-empty `model_usage` map on an earlier attempt
/// triggers zero prefix rollbacks and zero extra bucket visits, while a
/// bit-level `cost_usd` difference (`0.0` vs `-0.0`) still registers as a change.
#[test]
fn identical_model_usage_replay_causes_zero_rollbacks_and_zero_extra_visits() {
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
    let resets_before = att.frozen_model_resets();
    let visits_before = att.model_bucket_visits();
    assert_eq!(resets_before, 0);

    for _ in 0..500 {
        let replay = finish_with_model("att-0", 3, "m-a", 0.1);
        acct.note(&replay, &mut att);
        raw.push(replay);
    }
    assert_eq!(att.frozen_model_resets(), resets_before);
    assert_eq!(att.model_bucket_visits(), visits_before);
    fold_and_check(&numbered(raw));

    // Bit-exactness check: `0.0` vs `-0.0` differs by sign bit and triggers rollback.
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
    assert_eq!(sign_att.frozen_model_resets(), 0);
    sign_acct.note(&finish_with_model("att-0", 1, "m-a", -0.0), &mut sign_att);
    assert_eq!(sign_att.frozen_model_resets(), 1);
    assert_eq!(
        sign_acct.model_usage["m-a"].cost_usd.unwrap().0.to_bits(),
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
