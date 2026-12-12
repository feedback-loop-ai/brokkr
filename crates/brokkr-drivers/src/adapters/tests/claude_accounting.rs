//! Hermetic tests for Claude Code accounting: 5m/1h cache-write tier split,
//! bounded per-model `modelUsage` folding, `--resume` delta accounting against
//! `cost-state`, multi-result resumed sessions, and fail-closed hardening.

use std::collections::BTreeMap;

use super::super::claude_fold::Source::Claude;
use super::super::claude_fold::{
    cost_deltas_exceed_own, diff_cost, format_model_usage, restored_cost_state,
    ModelUsageFormatError, RawModelUsage,
};
use super::super::*;
use super::claude_usage::home_with;
#[cfg(unix)]
use super::executable;
#[cfg(unix)]
use crate::drivers::claude::seal_claude_work_site;
#[cfg(unix)]
use crate::env_guard::EnvGuard;

fn fold_events(fold: &mut ClaudeFold, events: &[Value]) -> Map<String, Value> {
    let mut meta = Map::new();
    let mut transcript = Transcript::resolve(TranscriptKind::ClaudeSession).unwrap();
    for event in events {
        fold_stream_event(
            &Row::new(event, &[]),
            Claude,
            fold,
            &mut meta,
            &mut transcript,
            &mut |_| {},
        );
    }
    meta
}

fn cost_state(session: &str, total_cost_usd: f64, model_usage: Value) -> String {
    json!({
        "type": "cost-state",
        "sessionId": session,
        "totalCostUSD": total_cost_usd,
        "modelUsage": model_usage
    })
    .to_string()
}

fn cost_state_with_unknown(
    session: &str,
    total_cost_usd: f64,
    unknown: Value,
    model_usage: Value,
) -> String {
    json!({
        "type": "cost-state",
        "sessionId": session,
        "totalCostUSD": total_cost_usd,
        "hasUnknownModelCost": unknown,
        "modelUsage": model_usage
    })
    .to_string()
}

fn model_entry(input: u64, output: u64, read: u64, write: u64, cost: f64) -> Value {
    json!({
        "inputTokens": input,
        "outputTokens": output,
        "cacheReadInputTokens": read,
        "cacheCreationInputTokens": write,
        "costUSD": cost
    })
}

fn assert_close(actual: &Value, expected: f64) {
    let got = actual.as_f64().expect("expected finite f64");
    assert!(
        (got - expected).abs() < 1e-9,
        "expected {expected}, got {got}"
    );
}

#[test]
fn cache_write_tiers_fold_sum_across_results_omit_zeros_and_fail_closed_on_overflow() {
    let r1 = json!({
        "type": "result",
        "num_turns": 2,
        "usage": {
            "input_tokens": 10,
            "output_tokens": 50,
            "cache_read_input_tokens": 1_000,
            "cache_creation_input_tokens": 3_000,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 1_000,
                "ephemeral_1h_input_tokens": 2_000
            }
        }
    });
    let r2 = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "input_tokens": 5,
            "output_tokens": 20,
            "cache_read_input_tokens": 500,
            "cache_creation_input_tokens": 4_000,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 0,
                "ephemeral_1h_input_tokens": 4_000
            }
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[r1, r2]);
    assert_eq!(meta["cache_write_tokens"], 7_000);
    assert_eq!(meta["cache_write_5m_tokens"], 1_000);
    assert_eq!(meta["cache_write_1h_tokens"], 6_000);

    // Zero-only tiers are omitted (absent, never zero).
    let zero_only = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "input_tokens": 10,
            "output_tokens": 5,
            "cache_creation_input_tokens": 500,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 0,
                "ephemeral_1h_input_tokens": 0
            }
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[zero_only]);
    assert_eq!(meta["cache_write_tokens"], 500);
    assert!(meta.get("cache_write_5m_tokens").is_none());
    assert!(meta.get("cache_write_1h_tokens").is_none());

    // Tier sum exceeding cache_write_tokens drops tiers fail-closed while
    // keeping cache_write_tokens intact.
    let overflow = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "input_tokens": 10,
            "output_tokens": 5,
            "cache_creation_input_tokens": 100,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 60,
                "ephemeral_1h_input_tokens": 50
            }
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[overflow]);
    assert_eq!(meta["cache_write_tokens"], 100);
    assert!(meta.get("cache_write_5m_tokens").is_none());
    assert!(meta.get("cache_write_1h_tokens").is_none());
}

#[test]
fn cold_multi_model_usage_preserves_subagents_normalizes_context_tag_and_caps_bounds() {
    let mut opus = model_entry(100, 4_000, 1_000_000, 200_000, 4.0063);
    opus["thinkingTokens"] = json!(1_500);
    let mut haiku = model_entry(500, 12_000, 400_000, 50_000, 1.2940);
    haiku["thinkingTokens"] = json!(99_999);
    let event = json!({
        "type": "result",
        "num_turns": 10,
        "total_cost_usd": 5.3003,
        "usage": {
            "input_tokens": 100,
            "output_tokens": 4_000,
            "cache_read_input_tokens": 1_000_000,
            "cache_creation_input_tokens": 200_000,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 0,
                "ephemeral_1h_input_tokens": 200_000
            }
        },
        "modelUsage": {
            "claude-opus-5-5[1m]": opus,
            "claude-haiku-4-5": haiku,
            "claude-unused-0": model_entry(0, 0, 0, 0, 0.0),
            "-bad hostile key": model_entry(999, 10, 0, 0, 9.99)
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[event]);
    assert_close(&meta["total_cost_usd"], 5.3003);
    assert_eq!(meta["cache_write_1h_tokens"], 200_000);
    let mu = meta["model_usage"].as_object().unwrap();
    assert_eq!(mu.len(), 2);
    assert_eq!(
        mu["claude-opus-5-5"],
        json!({
            "input_tokens": 1_000_100,
            "output_tokens": 4_000,
            "cache_read_tokens": 1_000_000,
            "cache_write_tokens": 200_000,
            "reasoning_output_tokens": 1_500,
            "cost_usd": 4.0063
        })
    );
    assert_eq!(
        mu["claude-haiku-4-5"],
        json!({
            "input_tokens": 400_500,
            "output_tokens": 12_000,
            "cache_read_tokens": 400_000,
            "cache_write_tokens": 50_000,
            "cost_usd": 1.2940
        })
    );

    // >16 models are deterministically capped at 16 (highest spend retained).
    let mut big = Map::new();
    for i in 0..20u64 {
        big.insert(
            format!("model-{i:02}"),
            model_entry(10 + i, 1, 0, 0, (i + 1) as f64 * 0.1),
        );
    }
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[json!({"type": "result", "modelUsage": big})]);
    let capped = meta["model_usage"].as_object().unwrap();
    assert_eq!(capped.len(), 16);
    assert!(capped.contains_key("model-19"));
    assert!(!capped.contains_key("model-00"));
}

#[test]
fn resume_deltas_visit2_and_visit3_against_cost_state_without_double_counting() {
    let id = "033c5cb0-c845-48ed-aeaa-8053e6003b54";
    let v1_opus = model_entry(58, 95_240, 2_454_100, 139_270, 3.5100);
    let v2_opus = model_entry(90, 118_570, 5_513_271, 211_012, 5.1625);
    let v1_state = cost_state(id, 3.5100, json!({"claude-opus-5-5": v1_opus}));
    let home = home_with(id, std::slice::from_ref(&v1_state));

    let v2_result = json!({
        "type": "result",
        "num_turns": 16,
        "total_cost_usd": 5.1625,
        "usage": {
            "input_tokens": 32,
            "cache_read_input_tokens": 3_059_171,
            "cache_creation_input_tokens": 71_742,
            "output_tokens": 23_330,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 0,
                "ephemeral_1h_input_tokens": 71_742
            }
        },
        "modelUsage": {"claude-opus-5-5": v2_opus.clone()}
    });
    let mut fold_v2 = ClaudeFold::rejoining(home.path(), Some(id));
    let meta_v2 = fold_events(&mut fold_v2, &[v2_result]);
    assert_eq!(meta_v2["input_tokens"], 3_059_203);
    assert_eq!(meta_v2["cache_read_tokens"], 3_059_171);
    assert_eq!(meta_v2["cache_write_tokens"], 71_742);
    assert_eq!(meta_v2["cache_write_1h_tokens"], 71_742);
    assert!(meta_v2.get("cache_write_5m_tokens").is_none());
    assert_eq!(meta_v2["output_tokens"], 23_330);
    assert_close(&meta_v2["total_cost_usd"], 1.6525);
    let mu_v2 = &meta_v2["model_usage"]["claude-opus-5-5"];
    assert_eq!(mu_v2["input_tokens"], 3_059_203);
    assert_eq!(mu_v2["output_tokens"], 23_330);
    assert_eq!(mu_v2["cache_read_tokens"], 3_059_171);
    assert_eq!(mu_v2["cache_write_tokens"], 71_742);
    assert_close(&mu_v2["cost_usd"], 1.6525);

    // Visit 3 chained after Visit 2 appends its own cost-state, plus a new Haiku subagent.
    let v2_state = cost_state(id, 5.1625, json!({"claude-opus-5-5": v2_opus}));
    let home_v3 = home_with(id, &[v1_state, v2_state]);
    let v3_result = json!({
        "type": "result",
        "num_turns": 4,
        "total_cost_usd": 6.0000,
        "usage": {
            "input_tokens": 10,
            "cache_read_input_tokens": 100_000,
            "cache_creation_input_tokens": 5_000,
            "output_tokens": 1_000
        },
        "modelUsage": {
            "claude-opus-5-5": model_entry(100, 119_570, 5_613_271, 216_012, 5.8000),
            "claude-haiku-4-5": model_entry(200, 2_000, 10_000, 0, 0.2000)
        }
    });
    let mut fold_v3 = ClaudeFold::rejoining(home_v3.path(), Some(id));
    let meta_v3 = fold_events(&mut fold_v3, &[v3_result]);
    assert_close(&meta_v3["total_cost_usd"], 0.8375);
    assert_eq!(
        meta_v3["model_usage"]["claude-opus-5-5"]["input_tokens"],
        100_010
    );
    assert_close(
        &meta_v3["model_usage"]["claude-opus-5-5"]["cost_usd"],
        0.6375,
    );
    assert_eq!(
        meta_v3["model_usage"]["claude-haiku-4-5"]["input_tokens"],
        10_200
    );
    assert_close(
        &meta_v3["model_usage"]["claude-haiku-4-5"]["cost_usd"],
        0.2000,
    );
}

#[test]
fn resumed_process_with_multiple_results_subtracts_baseline_once_and_replaces_cumulative() {
    let id = "11111111-2222-3333-4444-555555555555";
    let base_opus = model_entry(10, 1_000, 100_000, 10_000, 2.00);
    let home = home_with(
        id,
        &[cost_state(id, 2.00, json!({"claude-opus-5-5": base_opus}))],
    );

    let r1 = json!({
        "type": "result",
        "num_turns": 2,
        "total_cost_usd": 2.50,
        "usage": {
            "input_tokens": 5,
            "output_tokens": 400,
            "cache_read_input_tokens": 20_000,
            "cache_creation_input_tokens": 3_000,
            "cache_creation": {"ephemeral_1h_input_tokens": 3_000}
        },
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 1_400, 120_000, 13_000, 2.50)
        }
    });
    let r2 = json!({
        "type": "result",
        "num_turns": 1,
        "total_cost_usd": 2.75,
        "usage": {
            "input_tokens": 3,
            "output_tokens": 100,
            "cache_read_input_tokens": 10_000,
            "cache_creation_input_tokens": 1_000,
            "cache_creation": {"ephemeral_5m_input_tokens": 1_000}
        },
        "modelUsage": {
            "claude-opus-5-5": model_entry(18, 1_500, 130_000, 14_000, 2.75)
        }
    });
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1, r2]);
    assert_eq!(meta["num_turns"], 3);
    assert_eq!(meta["input_tokens"], 30_008);
    assert_eq!(meta["output_tokens"], 500);
    assert_eq!(meta["cache_write_tokens"], 4_000);
    assert_eq!(meta["cache_write_1h_tokens"], 3_000);
    assert_eq!(meta["cache_write_5m_tokens"], 1_000);
    assert_close(&meta["total_cost_usd"], 0.75);
    let opus = &meta["model_usage"]["claude-opus-5-5"];
    assert_eq!(opus["input_tokens"], 30_008);
    assert_eq!(opus["output_tokens"], 500);
    assert_eq!(opus["cache_read_tokens"], 30_000);
    assert_eq!(opus["cache_write_tokens"], 4_000);
    assert_close(&opus["cost_usd"], 0.75);
}

#[test]
fn resumed_process_fails_closed_on_missing_corrupt_or_regressed_cost_state() {
    let id = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let result = json!({
        "type": "result",
        "num_turns": 2,
        "total_cost_usd": 5.00,
        "usage": {
            "input_tokens": 20,
            "output_tokens": 300,
            "cache_read_input_tokens": 5_000,
            "cache_creation_input_tokens": 1_000,
            "cache_creation": {"ephemeral_1h_input_tokens": 1_000}
        },
        "modelUsage": {
            "claude-opus-5-5": model_entry(50, 1_000, 20_000, 5_000, 5.00)
        }
    });

    // 1. Missing/truncated cost-state: both total_cost_usd and model_usage omitted;
    // incremental usage stays intact.
    let truncated = home_with(id, &[r#"{"type":"cost-state","sessionId":"#.to_string()]);
    let mut fold = ClaudeFold::rejoining(truncated.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert!(meta.get("total_cost_usd").is_none());
    assert!(meta.get("model_usage").is_none());
    assert_eq!(meta["input_tokens"], 5_020);
    assert_eq!(meta["cache_write_1h_tokens"], 1_000);

    // 2. Legacy cost-state with totalCostUSD but no modelUsage:
    // total_cost_usd delta succeeds, model_usage fails closed.
    let legacy = json!({"type": "cost-state", "sessionId": id, "totalCostUSD": 3.50}).to_string();
    let legacy_home = home_with(id, &[legacy]);
    let mut fold = ClaudeFold::rejoining(legacy_home.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert_close(&meta["total_cost_usd"], 1.50);
    assert!(meta.get("model_usage").is_none());
    assert_eq!(meta["output_tokens"], 300);

    // 3. Counter regression (cumulative outputTokens < restored baseline):
    let regressed = cost_state(
        id,
        3.50,
        json!({"claude-opus-5-5": model_entry(50, 9_999, 20_000, 5_000, 3.50)}),
    );
    let regressed_home = home_with(id, &[regressed]);
    let mut fold = ClaudeFold::rejoining(regressed_home.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert!(meta.get("model_usage").is_none());
    assert_eq!(meta["input_tokens"], 5_020);

    // 4. Baseline model missing from resumed result.modelUsage: fails closed.
    let missing_model = cost_state(
        id,
        3.50,
        json!({
            "claude-opus-5-5": model_entry(30, 500, 10_000, 2_000, 3.00),
            "claude-haiku-4-5": model_entry(10, 100, 1_000, 0, 0.50)
        }),
    );
    let missing_home = home_with(id, &[missing_model]);
    let mut fold = ClaudeFold::rejoining(missing_home.path(), Some(id));
    let meta = fold_events(&mut fold, &[result]);
    assert!(meta.get("model_usage").is_none());
}

/// Removal-control invariant (decision 0071 ruling 9): `serde_json` numbers
/// are always finite, so `Value::as_f64` and `Row::number` never yield `NaN`
/// or infinity in `claude_fold` or `model_usage`.
#[test]
fn serde_json_numbers_are_always_finite() {
    assert!(serde_json::Number::from_f64(f64::NAN).is_none());
    assert!(serde_json::Number::from_f64(f64::INFINITY).is_none());
    assert!(serde_json::Number::from_f64(f64::NEG_INFINITY).is_none());
}

#[test]
fn cache_write_tiers_drop_on_multi_result_u64_overflow() {
    let half = u64::MAX / 2;
    let r1 = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "cache_creation_input_tokens": u64::MAX - 1,
            "cache_creation": {
                "ephemeral_5m_input_tokens": half,
                "ephemeral_1h_input_tokens": half
            }
        }
    });
    let r2 = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "cache_creation_input_tokens": 100,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 50,
                "ephemeral_1h_input_tokens": 50
            }
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[r1, r2]);
    assert_eq!(meta["cache_write_tokens"], u64::MAX);
    assert!(meta.get("cache_write_5m_tokens").is_none());
    assert!(meta.get("cache_write_1h_tokens").is_none());
}

#[test]
fn model_usage_merges_aliases_breaks_ties_and_handles_hostile_and_empty_inputs() {
    // Alias merging (`m` + `m[1m]`), omitted/negative costUSD, non-object
    // entry skipped on cold launch, and invalid key forms.
    let overlong = "a".repeat(81);
    let cold = json!({
        "type": "result",
        "modelUsage": {
            "claude-opus-5-5": {"inputTokens": 10, "outputTokens": 5},
            "claude-opus-5-5[1m]": {"inputTokens": 20, "outputTokens": 15, "costUSD": 0.5},
            "neg-cost": {"inputTokens": 1, "costUSD": -0.1},
            "not-obj": "oops",
            "": model_entry(1, 1, 0, 0, 0.1),
            overlong: model_entry(1, 1, 0, 0, 0.1),
            "bad key": model_entry(1, 1, 0, 0, 0.1),
            "claude-opus-5-5[]": model_entry(1, 1, 0, 0, 0.1),
            "claude-opus-5-5[1m!]": model_entry(1, 1, 0, 0, 0.1),
            "-bad[1m]": model_entry(1, 1, 0, 0, 0.1)
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[cold]);
    let mu = meta["model_usage"].as_object().unwrap();
    assert_eq!(mu.len(), 1);
    assert_eq!(mu["claude-opus-5-5"]["input_tokens"], 30);
    assert_eq!(mu["claude-opus-5-5"]["output_tokens"], 20);
    assert_close(&mu["claude-opus-5-5"]["cost_usd"], 0.5);

    // Zero-only modelUsage yields no model_usage field.
    let mut fold = ClaudeFold::default();
    let empty_meta = fold_events(
        &mut fold,
        &[
            json!({"type": "result", "modelUsage": {"claude-opus-5-5": model_entry(0, 0, 0, 0, 0.0)}}),
        ],
    );
    assert!(empty_meta.get("model_usage").is_none());

    // Cap tie-breakers: equal costUSD breaks by total_activity, then by name.
    let mut tied = Map::new();
    for i in 0..18u64 {
        let activity = if i < 2 { 5 } else { 10 };
        tied.insert(format!("m-{i:02}"), model_entry(activity, 0, 0, 0, 1.0));
    }
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[json!({"type": "result", "modelUsage": tied})]);
    let capped = meta["model_usage"].as_object().unwrap();
    assert_eq!(capped.len(), 16);
    assert!(!capped.contains_key("m-00"));
    assert!(!capped.contains_key("m-01"));
    assert!(capped.contains_key("m-02"));
    assert!(capped.contains_key("m-17"));

    // Activity tie-breaker uses `u128` (no `u64` saturation): equal-price models
    // with `inputTokens = u64::MAX` still rank `outputTokens: 2` ahead of `1`
    // even when the lower-activity model sorts first alphabetically (`m-00`).
    let big: Map<String, Value> = (0..17u64)
        .map(|i| {
            (
                format!("m-{i:02}"),
                model_entry(u64::MAX, if i == 0 { 1 } else { 2 }, 0, 0, 1.0),
            )
        })
        .collect();
    let big_meta = fold_events(
        &mut ClaudeFold::default(),
        &[json!({"type": "result", "modelUsage": big})],
    );
    let big_capped = big_meta["model_usage"].as_object().unwrap();
    assert_eq!(big_capped.len(), 16);
    assert!(!big_capped.contains_key("m-00"));
    assert!(big_capped.contains_key("m-16"));
}

#[test]
fn resumed_model_usage_edge_cases_fail_closed_without_double_counting() {
    let id = "bbbbbbbb-cccc-dddd-eeee-ffffffffffff";
    let result = json!({
        "type": "result",
        "total_cost_usd": 5.00,
        "modelUsage": {
            "claude-opus-5-5": model_entry(50, 1_000, 20_000, 5_000, 5.00)
        }
    });

    // 1. Positive totalCostUSD with empty modelUsage:{} fails closed on model_usage
    // (never treats {} as a zero baseline and double-counts Visit 1).
    let empty_baseline = home_with(id, &[cost_state(id, 3.50, json!({}))]);
    let mut fold = ClaudeFold::rejoining(empty_baseline.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert_close(&meta["total_cost_usd"], 1.50);
    assert!(meta.get("model_usage").is_none());

    // 2. Zero totalCostUSD with empty modelUsage:{} is a valid zero baseline.
    let zero_baseline = home_with(id, &[cost_state(id, 0.0, json!({}))]);
    let mut fold = ClaudeFold::rejoining(zero_baseline.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert_close(&meta["total_cost_usd"], 5.00);
    assert_eq!(
        meta["model_usage"]["claude-opus-5-5"]["output_tokens"],
        1_000
    );

    // 3. costUSD regression alone (token counts non-regressed) fails closed.
    let cost_regressed = home_with(
        id,
        &[cost_state(
            id,
            3.50,
            json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 100, 6.00)}),
        )],
    );
    let mut fold = ClaudeFold::rejoining(cost_regressed.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert!(meta.get("model_usage").is_none());

    // 4. Malformed non-object entry in resumed result.modelUsage fails closed (strict).
    let valid_base = home_with(
        id,
        &[cost_state(
            id,
            3.50,
            json!({
                "claude-opus-5-5": model_entry(10, 100, 0, 0, 0.0),
                "claude-opus-5-5[1m]": model_entry(10, 100, 0, 0, 3.50),
                "zero-only": model_entry(0, 0, 0, 0, 0.0)
            }),
        )],
    );
    let strict_bad = json!({
        "type": "result",
        "total_cost_usd": 5.00,
        "modelUsage": {
            "claude-opus-5-5": model_entry(50, 1_000, 20_000, 5_000, 5.00),
            "bad-entry": "not-an-object"
        }
    });
    let mut fold = ClaudeFold::rejoining(valid_base.path(), Some(id));
    let meta = fold_events(&mut fold, &[strict_bad]);
    assert!(meta.get("model_usage").is_none());

    // 5. Same baseline with valid resumed result merges cost-state aliases and
    // ignores absent zero-only baseline model.
    let mut fold = ClaudeFold::rejoining(valid_base.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert_eq!(meta["model_usage"]["claude-opus-5-5"]["output_tokens"], 800);
    assert_close(&meta["model_usage"]["claude-opus-5-5"]["cost_usd"], 1.50);

    // 6. Negative costUSD in cost-state modelUsage fails closed on model_usage.
    let neg_base = home_with(
        id,
        &[cost_state(
            id,
            3.50,
            json!({"claude-opus-5-5": {"inputTokens": 10, "costUSD": -1.0}}),
        )],
    );
    let mut fold = ClaudeFold::rejoining(neg_base.path(), Some(id));
    let meta = fold_events(&mut fold, &[result]);
    assert_close(&meta["total_cost_usd"], 1.50);
    assert!(meta.get("model_usage").is_none());
}

fn succeeded_result(
    kind: AdapterKind,
    extra: &[String],
    start: &Value,
    offer: Option<&str>,
) -> Value {
    let mut messages = Vec::new();
    run_seat_unread(kind, extra, start, offer, &mut |m| messages.push(m));
    match messages.pop() {
        Some(Body::Result {
            status: ResultStatus::Succeeded,
            result: Some(seat_result),
            ..
        }) => seat_result,
        other => panic!("expected succeeded Body::Result, got: {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn resumed_result_strips_forged_driver_accounting_fields_omitted_by_fold() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let result = dir.path().join("result.json");
    let offered = "033c5cb0-c845-48ed-aeaa-8053e6003b54";
    let version = "2.1.266";
    // Resumed launch with NO cost-state file in HOME: driver fold omits
    // cumulative `total_cost_usd` and `model_usage`, and the stream reports no
    // cache-write tiers or reasoning tokens. The child's result file attempts
    // to inject forged values for all of those driver-owned accounting fields.
    let forged = json!({
        "result": "complete",
        "notes": "legitimate seat note",
        "model_usage": {"forged-model": {"cost_usd": 3.5, "output_tokens": 999}},
        "total_cost_usd": 9.9,
        "cache_write_1h_tokens": 50,
        "cache_write_5m_tokens": 25,
        "reasoning_output_tokens": 7
    });
    let shim = executable(
        dir.path(),
        "claude-forged-result",
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then printf '{version} (Claude Code)\\n'; exit 0; fi\n\
             case \" $* \" in *\" --resume {offered} \"*) ;; *) echo 'expected the offered resume ID' >&2; exit 1 ;; esac\n\
             cat >/dev/null\n\
             printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{offered}\",\"model\":\"claude-opus-5-5\"}}\\n'\n\
             printf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m1\",\"model\":\"claude-opus-5-5\",\"content\":[{{\"type\":\"text\",\"text\":\"ok\"}}]}}}}\\n'\n\
             printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":1,\"total_cost_usd\":5.0,\"usage\":{{\"input_tokens\":10,\"output_tokens\":20,\"cache_read_input_tokens\":100}},\"modelUsage\":{{\"claude-opus-5-5\":{{\"inputTokens\":10,\"outputTokens\":20,\"cacheReadInputTokens\":100,\"cacheCreationInputTokens\":0,\"costUSD\":5.0}}}}}}\\n'\n\
             cat > {result} <<'EOF'\n{forged}\nEOF\n\
             exit 0\n",
            result = result.display()
        ),
    );
    env.set("HOME", home.path());
    env.set("BROKKR_CLAUDE_BIN", &shim);
    let extra = ["--permission-mode", "acceptEdits"].map(String::from);
    let mut cfg = seal_claude_work_site(version, dir.path().to_str().unwrap(), &extra, &[]);
    cfg["result_path"] = json!(result);
    let start = json!({"effect_id": "fx-forge", "attempt_id": "att-1", "input": cfg});
    let seat_result = succeeded_result(AdapterKind::Claude, &extra, &start, Some(offered));
    assert_eq!(seat_result["result"], "complete");
    assert_eq!(seat_result["notes"], "legitimate seat note");
    assert_eq!(seat_result["input_tokens"], 110);
    assert_eq!(seat_result["output_tokens"], 20);
    for stripped in [
        "model_usage",
        "total_cost_usd",
        "cache_write_1h_tokens",
        "cache_write_5m_tokens",
        "reasoning_output_tokens",
    ] {
        assert!(
            seat_result.get(stripped).is_none(),
            "driver-owned accounting field `{stripped}` survived into Body::Result: {seat_result}"
        );
    }
}

#[test]
fn exec_result_preserves_script_authored_accounting_fields() {
    let dir = tempfile::tempdir().unwrap();
    let result = dir.path().join("result.json");
    let authored = json!({
        "result": "complete",
        "notes": "exec script note",
        "output_tokens": 5,
        "total_cost_usd": 0.25
    });
    let shim = executable(
        dir.path(),
        "exec-accounting",
        &format!(
            "#!/bin/sh\n\
             cat > {result} <<'EOF'\n{authored}\nEOF\n\
             exit 0\n",
            result = result.display()
        ),
    );
    let start = json!({
        "effect_id": "fx-exec",
        "attempt_id": "att-1",
        "input": {
            "prompt": "run",
            "workdir": dir.path(),
            "result_path": result
        }
    });
    let extra = [shim.to_string_lossy().into_owned()];
    let seat_result = succeeded_result(AdapterKind::Exec, &extra, &start, None);
    assert_eq!(seat_result["result"], "complete");
    assert_eq!(seat_result["model"], MODEL_NOT_APPLICABLE);
    assert_eq!(seat_result["effort"], EFFORT_NOT_APPLICABLE);
    assert_eq!(seat_result["output_tokens"], 5);
    assert_eq!(seat_result["total_cost_usd"], 0.25);
}

#[test]
fn resumed_partial_cost_state_null_or_missing_counters_fail_closed() {
    let id = "cccccccc-dddd-eeee-ffff-111111111111";

    let partial = |output: Value, cost: Value| {
        json!({
            "inputTokens": 0,
            "outputTokens": output,
            "cacheReadInputTokens": 0,
            "cacheCreationInputTokens": 0,
            "costUSD": cost
        })
    };
    let v2 = json!({
        "type": "result",
        "total_cost_usd": 1.10,
        "modelUsage": {
            "claude-opus-5-5": model_entry(0, 110, 0, 0, 1.10)
        }
    });
    // 1. Visit 1 cost-state with null outputTokens (nonzero costUSD) or null
    // costUSD (nonzero outputTokens) must fail closed on resumed model_usage.
    for entry in [
        partial(Value::Null, json!(1.0)),
        partial(json!(100), Value::Null),
    ] {
        let home = home_with(
            id,
            &[cost_state(id, 1.0, json!({"claude-opus-5-5": entry}))],
        );
        let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
        let meta = fold_events(&mut fold, std::slice::from_ref(&v2));
        assert_close(&meta["total_cost_usd"], 0.10);
        assert!(meta.get("model_usage").is_none());
    }

    // 3. Unmeasured thinkingTokens in baseline allows 0 in Visit 2, but fails
    // closed if Visit 2 reports positive thinkingTokens.
    let no_thinking_home = home_with(
        id,
        &[cost_state(
            id,
            1.0,
            json!({"claude-opus-5-5": model_entry(0, 100, 0, 0, 1.0)}),
        )],
    );
    let mut v2_with_thinking = v2.clone();
    v2_with_thinking["modelUsage"]["claude-opus-5-5"]["thinkingTokens"] = json!(25);
    let mut fold = ClaudeFold::rejoining(no_thinking_home.path(), Some(id));
    let meta = fold_events(&mut fold, &[v2_with_thinking]);
    assert!(meta.get("model_usage").is_none());

    // 4. Alias merge with one unmeasured counter poisons that counter to None.
    let partial_alias_home = home_with(
        id,
        &[cost_state(
            id,
            1.0,
            json!({
                "claude-opus-5-5": model_entry(0, 100, 0, 0, 1.0),
                "claude-opus-5-5[1m]": {
                    "inputTokens": 0,
                    "outputTokens": null,
                    "cacheReadInputTokens": 0,
                    "cacheCreationInputTokens": 0,
                    "costUSD": null
                }
            }),
        )],
    );
    let mut fold = ClaudeFold::rejoining(partial_alias_home.path(), Some(id));
    let meta = fold_events(&mut fold, &[v2]);
    assert!(meta.get("model_usage").is_none());

    // 5. Unmeasured costUSD: null allows zero costUSD in Visit 2 (succeeds for
    // measured outputTokens), while malformed negative outputTokens fails closed.
    let zero_cost_v2 = json!({
        "type": "result",
        "total_cost_usd": 1.0,
        "modelUsage": {"claude-opus-5-5": model_entry(0, 110, 0, 0, 0.0)}
    });
    let null_cost_home = home_with(
        id,
        &[cost_state(
            id,
            1.0,
            json!({"claude-opus-5-5": partial(json!(100), Value::Null)}),
        )],
    );
    let mut fold = ClaudeFold::rejoining(null_cost_home.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&zero_cost_v2));
    assert_eq!(meta["model_usage"]["claude-opus-5-5"]["output_tokens"], 10);
    assert!(meta["model_usage"]["claude-opus-5-5"]
        .get("cost_usd")
        .is_none());

    let bad_count_home = home_with(
        id,
        &[cost_state(
            id,
            1.0,
            json!({"claude-opus-5-5": partial(json!(-5), json!(1.0))}),
        )],
    );
    let mut fold = ClaudeFold::rejoining(bad_count_home.path(), Some(id));
    let meta = fold_events(&mut fold, &[zero_cost_v2]);
    assert!(meta.get("model_usage").is_none());
}

#[test]
fn duplicate_session_transcripts_across_project_dirs_fail_closed() {
    let id = "dddddddd-eeee-ffff-1111-222222222222";
    let home = tempfile::tempdir().unwrap();
    let proj_a = home.path().join("proj-a");
    let proj_b = home.path().join("proj-b");
    std::fs::create_dir(&proj_a).unwrap();
    std::fs::create_dir(&proj_b).unwrap();
    let stale = cost_state(
        id,
        1.00,
        json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
    );
    let active = cost_state(
        id,
        3.00,
        json!({"claude-opus-5-5": model_entry(30, 300, 3_000, 0, 3.00)}),
    );
    std::fs::write(proj_a.join(format!("{id}.jsonl")), format!("{stale}\n")).unwrap();
    std::fs::write(proj_b.join(format!("{id}.jsonl")), format!("{active}\n")).unwrap();

    let result = json!({
        "type": "result",
        "total_cost_usd": 3.50,
        "modelUsage": {
            "claude-opus-5-5": model_entry(35, 350, 3_500, 0, 3.50)
        }
    });
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result));
    assert!(meta.get("total_cost_usd").is_none());
    assert!(meta.get("model_usage").is_none());

    // Single unreadable (non-UTF-8) transcript also fails closed.
    let bad_home = tempfile::tempdir().unwrap();
    let proj = bad_home.path().join("proj-only");
    std::fs::create_dir(&proj).unwrap();
    std::fs::write(proj.join(format!("{id}.jsonl")), [0xff, 0xfe]).unwrap();
    let mut fold = ClaudeFold::rejoining(bad_home.path(), Some(id));
    let meta = fold_events(&mut fold, &[result]);
    assert!(meta.get("total_cost_usd").is_none());
    assert!(meta.get("model_usage").is_none());
}

#[test]
fn queued_cumulative_result_regression_latches_fail_closed_while_monotonic_succeeds() {
    let id = "eeeeeeee-ffff-1111-2222-333333333333";
    let home = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
        )],
    );
    let r1 = json!({
        "type": "result",
        "total_cost_usd": 1.50,
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 150, 1_500, 0, 1.50)
        }
    });
    let r2_regressed = json!({
        "type": "result",
        "total_cost_usd": 1.40,
        "modelUsage": {
            "claude-opus-5-5": model_entry(14, 140, 1_400, 0, 1.40)
        }
    });
    let r3_higher = json!({
        "type": "result",
        "total_cost_usd": 1.80,
        "modelUsage": {
            "claude-opus-5-5": model_entry(18, 180, 1_800, 0, 1.80)
        }
    });

    // Regression above baseline (150 -> 140, $1.50 -> $1.40) latches fail-closed
    // even if a third result rises to (180, $1.80).
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1.clone(), r2_regressed, r3_higher.clone()]);
    assert!(meta.get("total_cost_usd").is_none());
    assert!(meta.get("model_usage").is_none());

    // Monotonic progression (150 -> 180, $1.50 -> $1.80) reports exact delta (80, $0.80).
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1.clone(), r3_higher.clone()]);
    assert_close(&meta["total_cost_usd"], 0.80);
    assert_eq!(meta["model_usage"]["claude-opus-5-5"]["output_tokens"], 80);
    assert_close(&meta["model_usage"]["claude-opus-5-5"]["cost_usd"], 0.80);

    // Dropping a previously reported nonzero model between queued results fails closed.
    let r1_two_models = json!({
        "type": "result",
        "total_cost_usd": 1.60,
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 150, 1_500, 0, 1.50),
            "claude-haiku-4-5": model_entry(5, 50, 500, 0, 0.10)
        }
    });
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1_two_models, r3_higher.clone()]);
    assert_close(&meta["total_cost_usd"], 0.80);
    assert!(meta.get("model_usage").is_none());

    // Malformed negative total_cost_usd latches inconsistent; absent total_cost_usd on
    // resumed launch clears any prior total_cost_usd.
    let r2_neg_cost = json!({"type": "result", "total_cost_usd": -0.5});
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1.clone(), r2_neg_cost, r3_higher]);
    assert!(meta.get("total_cost_usd").is_none());

    let r2_no_cost = json!({"type": "result"});
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1.clone(), r2_no_cost]);
    assert!(meta.get("total_cost_usd").is_none());

    // Token-only regression (costUSD non-decreasing, outputTokens regressed) fails closed.
    let r2_token_regressed = json!({
        "type": "result",
        "total_cost_usd": 1.50,
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 140, 1_500, 0, 1.50)
        }
    });
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[r1, r2_token_regressed]);
    assert_close(&meta["total_cost_usd"], 0.50);
    assert!(meta.get("model_usage").is_none());
}

#[test]
fn partial_cost_state_baseline_refuses_unlisted_nonzero_model_and_excess_delta_cost() {
    let id = "ffffffff-1111-2222-3333-444444444444";

    // 1. Partial cost-state where totalCostUSD ($3.50) exceeds listed models ($1.00):
    // an unlisted nonzero model (haiku, $2.50 from Visit 1) must fail closed rather
    // than attributing its full cumulative total to Visit 2.
    let partial_map = home_with(
        id,
        &[cost_state(
            id,
            3.50,
            json!({"claude-opus-5-5": model_entry(10, 100, 0, 0, 1.00)}),
        )],
    );
    // Even when result.total_cost_usd leaves enough room for the delta (or omits
    // cost), a partial cost-state baseline must refuse any unlisted nonzero model.
    let v2_with_haiku = json!({
        "type": "result",
        "total_cost_usd": 6.10,
        "modelUsage": {
            "claude-opus-5-5": model_entry(12, 120, 0, 0, 1.10),
            "claude-haiku-4-5": model_entry(50, 500, 0, 0, 2.50)
        }
    });
    let mut fold = ClaudeFold::rejoining(partial_map.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&v2_with_haiku));
    assert_close(&meta["total_cost_usd"], 2.60);
    assert!(meta.get("model_usage").is_none());

    // 2. Partial cost-state with a null core field (costUSD: null) rejects ANY
    // unlisted model (including an all-zero model) fail-closed.
    let null_cost_base = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({
                "claude-opus-5-5": {
                    "inputTokens": 0,
                    "outputTokens": 100,
                    "cacheReadInputTokens": 0,
                    "cacheCreationInputTokens": 0,
                    "costUSD": null
                }
            }),
        )],
    );
    let mut fold = ClaudeFold::rejoining(null_cost_base.path(), Some(id));
    let meta = fold_events(&mut fold, &[v2_with_haiku]);
    assert!(meta.get("model_usage").is_none());

    let v2_zero_unlisted = json!({
        "type": "result",
        "total_cost_usd": 1.00,
        "modelUsage": {
            "claude-opus-5-5": model_entry(0, 110, 0, 0, 0.0),
            "claude-haiku-4-5": model_entry(0, 0, 0, 0, 0.0)
        }
    });
    let mut fold = ClaudeFold::rejoining(null_cost_base.path(), Some(id));
    let meta = fold_events(&mut fold, &[v2_zero_unlisted]);
    assert!(meta.get("model_usage").is_none());

    // 3. Even against a complete baseline, if per-model delta cost exceeds the
    // visit's own total_cost_usd delta, fail closed on model_usage.
    let complete_base = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({"claude-opus-5-5": model_entry(10, 100, 0, 0, 1.00)}),
        )],
    );
    let inflated_new_model = json!({
        "type": "result",
        "total_cost_usd": 1.10,
        "modelUsage": {
            "claude-opus-5-5": model_entry(11, 105, 0, 0, 1.05),
            "claude-haiku-4-5": model_entry(50, 500, 0, 0, 0.50)
        }
    });
    let mut fold = ClaudeFold::rejoining(complete_base.path(), Some(id));
    let meta = fold_events(&mut fold, &[inflated_new_model]);
    assert_close(&meta["total_cost_usd"], 0.10);
    assert!(meta.get("model_usage").is_none());

    // 4. Against a complete baseline when result omits total_cost_usd, valid
    // modelUsage deltas still succeed without requiring a session cost cross-check.
    let no_total_cost = json!({
        "type": "result",
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 150, 0, 0, 1.25)
        }
    });
    let mut fold = ClaudeFold::rejoining(complete_base.path(), Some(id));
    let meta = fold_events(&mut fold, &[no_total_cost]);
    assert!(meta.get("total_cost_usd").is_none());
    assert_eq!(meta["model_usage"]["claude-opus-5-5"]["output_tokens"], 50);
    assert_close(&meta["model_usage"]["claude-opus-5-5"]["cost_usd"], 0.25);
}

#[test]
fn corrupt_newest_cost_state_fails_closed_instead_of_using_stale_older_baseline() {
    let id = "12121212-3434-5656-7878-909090909090";
    let older_valid = cost_state(
        id,
        1.00,
        json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
    );
    let result = json!({
        "type": "result",
        "total_cost_usd": 3.50,
        "modelUsage": {
            "claude-opus-5-5": model_entry(35, 350, 3_500, 0, 3.50)
        }
    });
    for newest_corrupt in [
        json!({"type": "cost-state", "sessionId": id, "totalCostUSD": -2.0}).to_string(),
        json!({"type": "cost-state", "sessionId": id, "totalCostUSD": "bad"}).to_string(),
        json!({"type": "cost-state", "totalCostUSD": 3.0}).to_string(),
        format!(r#"{{"type":"cost-state","sessionId":"{id}","totalCostUSD":3."#),
        format!(r#"{{"type":"cost\u002dstate","sessionId":"{id}","totalCostUSD":-2.0}}"#),
        format!(r#"{{"type":"\u0063ost-state","sessionId":"{id}","totalCostUSD":"bad"}}"#),
        format!(r#"{{"type":"cost\u002dstate","sessionId":"{id}","totalCostUSD":3."#),
    ] {
        let home = home_with(id, &[older_valid.clone(), newest_corrupt]);
        let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
        let meta = fold_events(&mut fold, std::slice::from_ref(&result));
        assert!(meta.get("total_cost_usd").is_none());
        assert!(meta.get("model_usage").is_none());
    }
}

#[test]
fn queued_result_omitting_model_usage_or_cost_latches_fail_closed_and_clears_stale_delta() {
    let id = "abababab-cdcd-efef-0101-232323232323";
    let r1 = json!({
        "type": "result",
        "total_cost_usd": 1.50,
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 150, 1_500, 0, 1.50)
        }
    });
    let r2_omits_both = json!({
        "type": "result",
        "usage": {"input_tokens": 5, "output_tokens": 20}
    });
    let r3_resumes_both = json!({
        "type": "result",
        "total_cost_usd": 1.80,
        "modelUsage": {
            "claude-opus-5-5": model_entry(18, 180, 1_800, 0, 1.80)
        }
    });

    // Cold launch: omission after a seen result clears stale figures and latches
    // fail-closed even if a third result reports them again.
    let mut cold = ClaudeFold::default();
    let meta = fold_events(&mut cold, &[r1.clone(), r2_omits_both.clone()]);
    assert!(meta.get("model_usage").is_none());
    assert!(meta.get("total_cost_usd").is_none());
    let meta = fold_events(&mut cold, std::slice::from_ref(&r3_resumes_both));
    assert!(meta.get("model_usage").is_none());
    assert!(meta.get("total_cost_usd").is_none());

    // Resumed launch: same fail-closed latch on omission after a seen result.
    let home = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
        )],
    );
    let mut resumed = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut resumed, &[r1, r2_omits_both, r3_resumes_both]);
    assert!(meta.get("model_usage").is_none());
    assert!(meta.get("total_cost_usd").is_none());
}

#[test]
fn regressing_total_cost_fails_closed_on_model_usage_even_when_model_usage_is_monotonic() {
    let id = "cdcdcdcd-1212-3434-5656-787878787878";
    let r1 = json!({
        "type": "result",
        "total_cost_usd": 1.50,
        "modelUsage": {
            "claude-opus-5-5": model_entry(15, 150, 1_500, 0, 1.50)
        }
    });
    let r2_regressed_cost = json!({
        "type": "result",
        "total_cost_usd": 1.40,
        "modelUsage": {
            "claude-opus-5-5": model_entry(16, 160, 1_600, 0, 1.60)
        }
    });

    // Cold launch: regressing total_cost_usd ($1.50 -> $1.40) omits both
    // total_cost_usd and model_usage fail-closed.
    let mut cold = ClaudeFold::default();
    let meta = fold_events(&mut cold, &[r1.clone(), r2_regressed_cost.clone()]);
    assert!(meta.get("total_cost_usd").is_none());
    assert!(meta.get("model_usage").is_none());

    // Resumed launch: same fail-closed omission even if a later result reports
    // a higher total_cost_usd again.
    let home = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
        )],
    );
    let r3_later = json!({
        "type": "result",
        "total_cost_usd": 1.80,
        "modelUsage": {
            "claude-opus-5-5": model_entry(18, 180, 1_800, 0, 1.80)
        }
    });
    let mut resumed = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut resumed, &[r1, r2_regressed_cost, r3_later]);
    assert!(meta.get("total_cost_usd").is_none());
    assert!(meta.get("model_usage").is_none());
}

#[test]
fn cost_state_with_unknown_model_cost_marks_baseline_incomplete_for_unlisted_models() {
    let id = "efefefef-1212-3434-5656-787878787878";
    let result_with_unlisted = json!({
        "type": "result",
        "total_cost_usd": 1.30,
        "modelUsage": {
            "claude-opus-5-5": model_entry(12, 120, 1_000, 0, 1.20),
            "claude-haiku-4-5": model_entry(5, 50, 0, 0, 0.10)
        }
    });

    // When `hasUnknownModelCost` is true or non-boolean, an unlisted model in
    // Visit 2 fails closed even when known baseline entries sum to totalCostUSD.
    for unknown_flag in [json!(true), json!("true"), json!(1)] {
        let state = json!({
            "type": "cost-state",
            "sessionId": id,
            "totalCostUSD": 1.00,
            "hasUnknownModelCost": unknown_flag,
            "modelUsage": {
                "claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)
            }
        })
        .to_string();
        let home = home_with(id, &[state]);
        let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
        let meta = fold_events(&mut fold, std::slice::from_ref(&result_with_unlisted));
        assert_close(&meta["total_cost_usd"], 0.30);
        assert!(meta.get("model_usage").is_none());
    }

    // Explicit `"hasUnknownModelCost": false` preserves complete baseline
    // attribution for genuinely new Visit 2 subagent models.
    let explicit_false = json!({
        "type": "cost-state",
        "sessionId": id,
        "totalCostUSD": 1.00,
        "hasUnknownModelCost": false,
        "modelUsage": {
            "claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)
        }
    })
    .to_string();
    let home = home_with(id, &[explicit_false]);
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[result_with_unlisted]);
    assert_close(&meta["total_cost_usd"], 0.30);
    assert_eq!(meta["model_usage"]["claude-haiku-4-5"]["output_tokens"], 50);
    assert_close(&meta["model_usage"]["claude-haiku-4-5"]["cost_usd"], 0.10);
}

#[test]
fn resumed_unnormalizable_model_key_fails_closed_on_model_usage() {
    let id = "12121212-3434-5656-7878-909090909090";
    let result = json!({
        "type": "result",
        "total_cost_usd": 1.30,
        "modelUsage": {
            "claude-opus-5-5": model_entry(12, 120, 1_000, 0, 1.20),
            "claude haiku": model_entry(5, 50, 0, 0, 0.10)
        }
    });

    // Resumed launch with `hasUnknownModelCost: true`: an unlisted
    // unnormalizable model key must fail closed on `model_usage` rather than
    // being skipped and publishing a partial breakdown, while retaining the
    // independently verified `total_cost_usd` delta.
    let state = json!({
        "type": "cost-state",
        "sessionId": id,
        "totalCostUSD": 1.00,
        "hasUnknownModelCost": true,
        "modelUsage": {
            "claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)
        }
    })
    .to_string();
    let home = home_with(id, &[state]);
    let mut resumed = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut resumed, std::slice::from_ref(&result));
    assert_close(&meta["total_cost_usd"], 0.30);
    assert!(meta.get("model_usage").is_none());

    // Cold launch (non-strict): valid keys are still kept while unnormalizable
    // keys are skipped.
    let mut cold = ClaudeFold::default();
    let cold_meta = fold_events(&mut cold, &[result]);
    assert_close(&cold_meta["total_cost_usd"], 1.30);
    assert_eq!(
        cold_meta["model_usage"]["claude-opus-5-5"]["output_tokens"],
        120
    );
    assert!(cold_meta["model_usage"].get("claude haiku").is_none());
}

#[test]
fn incomplete_baseline_fails_closed_on_unlisted_all_zero_model_while_complete_drops_it() {
    let id = "abababab-1212-3434-5656-787878787878";
    let result_with_zero_haiku = json!({
        "type": "result",
        "total_cost_usd": 1.30,
        "modelUsage": {
            "claude-opus-5-5": model_entry(12, 120, 1_000, 0, 1.20),
            "claude-haiku-4-5": model_entry(0, 0, 0, 0, 0.0)
        }
    });

    let opus_base = json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)});

    // Incomplete baseline (`hasUnknownModelCost: true`): even an unlisted
    // all-zero model must fail closed on `model_usage`, retaining the verified
    // `total_cost_usd` delta.
    let incomplete_state = cost_state_with_unknown(id, 1.00, json!(true), opus_base.clone());
    let home = home_with(id, &[incomplete_state]);
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, std::slice::from_ref(&result_with_zero_haiku));
    assert_close(&meta["total_cost_usd"], 0.30);
    assert!(meta.get("model_usage").is_none());

    // Complete baseline (`hasUnknownModelCost: false` and reconciled cost sum):
    // an unlisted all-zero model drops harmlessly while the listed delta stays.
    let complete_state = cost_state_with_unknown(id, 1.00, json!(false), opus_base);
    let home = home_with(id, &[complete_state]);
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(&mut fold, &[result_with_zero_haiku]);
    assert_close(&meta["total_cost_usd"], 0.30);
    assert_eq!(meta["model_usage"]["claude-opus-5-5"]["output_tokens"], 20);
    assert_close(&meta["model_usage"]["claude-opus-5-5"]["cost_usd"], 0.20);
    assert!(meta["model_usage"].get("claude-haiku-4-5").is_none());
}

#[test]
fn alias_cost_and_token_overflow_fail_closed_across_resumed_and_cold_folds() {
    let id = "cdcdcdcd-1212-3434-5656-787878787878";

    // 1. Resumed alias cost overflow (`1e308` + `1e308` = inf in baseline and
    // result) must omit `model_usage` fail-closed while retaining `total_cost_usd`.
    let overflow_base = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({
                "claude-opus-5-5": model_entry(10, 100, 0, 0, 1.0e308),
                "claude-opus-5-5[1m]": model_entry(10, 100, 0, 0, 1.0e308)
            }),
        )],
    );
    let overflow_result = json!({
        "type": "result",
        "total_cost_usd": 1.30,
        "modelUsage": {
            "claude-opus-5-5": model_entry(10, 101, 0, 0, 1.0e308),
            "claude-opus-5-5[1m]": model_entry(10, 101, 0, 0, 1.0e308)
        }
    });
    let mut resumed = ClaudeFold::rejoining(overflow_base.path(), Some(id));
    let meta = fold_events(&mut resumed, std::slice::from_ref(&overflow_result));
    assert_close(&meta["total_cost_usd"], 0.30);
    assert!(meta.get("model_usage").is_none());

    // 2. Cold alias cost overflow must omit `model_usage` fail-closed rather
    // than publishing partial tokens with cost silently dropped.
    let mut cold = ClaudeFold::default();
    let meta = fold_events(&mut cold, &[overflow_result]);
    assert_close(&meta["total_cost_usd"], 1.30);
    assert!(meta.get("model_usage").is_none());

    // 3. Resumed and cold alias `u64::MAX` token overflow must fail closed.
    let tok_overflow_base = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({
                "claude-opus-5-5": model_entry(u64::MAX, 10, 0, 0, 0.50),
                "claude-opus-5-5[1m]": model_entry(1, 10, 0, 0, 0.50)
            }),
        )],
    );
    let tok_overflow_result = json!({
        "type": "result",
        "total_cost_usd": 1.30,
        "modelUsage": {
            "claude-opus-5-5": model_entry(u64::MAX, 11, 0, 0, 0.65),
            "claude-opus-5-5[1m]": model_entry(1, 11, 0, 0, 0.65)
        }
    });
    let mut resumed = ClaudeFold::rejoining(tok_overflow_base.path(), Some(id));
    let meta = fold_events(&mut resumed, std::slice::from_ref(&tok_overflow_result));
    assert_close(&meta["total_cost_usd"], 0.30);
    assert!(meta.get("model_usage").is_none());

    let mut cold = ClaudeFold::default();
    let meta = fold_events(&mut cold, &[tok_overflow_result]);
    assert_close(&meta["total_cost_usd"], 1.30);
    assert!(meta.get("model_usage").is_none());
}

#[test]
fn distinct_model_inf_cost_sum_and_inclusive_input_overflow_fail_closed() {
    let id = "11111111-1111-4111-8111-111111111112";

    // 1. Distinct models whose baseline costs sum to `+inf` fail closed on
    // `model_usage` even for listed-model zero-cost token deltas, and on cold
    // launches as well, while retaining independently verified `total_cost_usd`.
    let inf_sum_base = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({
                "claude-opus-5-5": model_entry(1, 1, 0, 0, 1.0e308),
                "claude-sonnet-5-5": model_entry(1, 1, 0, 0, 1.0e308)
            }),
        )],
    );
    let restored = restored_cost_state(inf_sum_base.path(), id)
        .expect("valid totalCostUSD survives rejected modelUsage");
    assert_eq!(restored.total_cost_usd, 1.00);
    assert!(
        restored.model_usage.is_none(),
        "non-finite distinct-model baseline cost sum must discard baseline model_usage"
    );
    let listed_only_result = json!({
        "type": "result",
        "total_cost_usd": 1.30,
        "modelUsage": {
            "claude-opus-5-5": model_entry(1, 2, 0, 0, 1.0e308),
            "claude-sonnet-5-5": model_entry(1, 2, 0, 0, 1.0e308)
        }
    });
    let mut resumed = ClaudeFold::rejoining(inf_sum_base.path(), Some(id));
    let meta = fold_events(&mut resumed, std::slice::from_ref(&listed_only_result));
    assert_close(&meta["total_cost_usd"], 0.30);
    assert!(meta.get("model_usage").is_none());

    // Cold launch with two distinct models at `$1e308` also omits `model_usage`.
    let mut cold = ClaudeFold::default();
    let meta = fold_events(&mut cold, &[listed_only_result]);
    assert_close(&meta["total_cost_usd"], 1.30);
    assert!(meta.get("model_usage").is_none());

    // 2. Finite baseline (`2 * 8.9e307 = 1.78e308 < f64::MAX`) passes baseline
    // parsing, and finite per-model deltas (`0.1e307` each, sum `0.2e307`) would
    // pass `format_model_usage`, so `read_stream_model_usage`'s cumulative sum
    // guard is what rejects `2 * 9.0e307 = +inf`.
    let finite_base = home_with(
        id,
        &[cost_state(
            id,
            1.00,
            json!({
                "claude-opus-5-5": model_entry(1, 1, 0, 0, 8.9e307),
                "claude-sonnet-5-5": model_entry(1, 1, 0, 0, 8.9e307)
            }),
        )],
    );
    let restored_finite =
        restored_cost_state(finite_base.path(), id).expect("finite baseline loads");
    assert!(
        restored_finite.model_usage.is_some(),
        "finite 1.78e308 baseline must be accepted so stream guard is bound"
    );
    let stream_overflow = json!({
        "type": "result",
        "modelUsage": {
            "claude-opus-5-5": model_entry(1, 2, 0, 0, 9.0e307),
            "claude-sonnet-5-5": model_entry(1, 2, 0, 0, 9.0e307)
        }
    });
    let mut resumed_stream = ClaudeFold::rejoining(finite_base.path(), Some(id));
    let meta = fold_events(&mut resumed_stream, &[stream_overflow]);
    assert!(meta.get("model_usage").is_none());

    // 5. Inclusive `input_tokens = inputTokens + cacheReadInputTokens` uses
    // checked `u64` addition in both `model_usage` and `claude_usage`, failing
    // closed instead of clamping to `u64::MAX`.
    let mut cold_input_overflow = ClaudeFold::default();
    let meta = fold_events(
        &mut cold_input_overflow,
        &[json!({
            "type": "result",
            "total_cost_usd": 0.42,
            "usage": {
                "input_tokens": u64::MAX,
                "cache_read_input_tokens": 5,
                "output_tokens": 10
            },
            "modelUsage": {
                "claude-opus-5-5": model_entry(u64::MAX, 10, 5, 0, 0.42)
            }
        })],
    );
    assert_close(&meta["total_cost_usd"], 0.42);
    assert!(meta.get("model_usage").is_none());
    assert!(meta.get("input_tokens").is_none());
    assert!(meta.get("cache_read_tokens").is_none());
    assert_eq!(meta["output_tokens"], 10);
}

#[test]
fn non_finite_cost_guards_fail_closed_in_diff_cost_reconciliation_and_format() {
    assert_eq!(diff_cost(f64::INFINITY, Some(f64::INFINITY)), None);
    assert_eq!(diff_cost(f64::NAN, Some(0.0)), None);
    assert_eq!(diff_cost(-0.1, Some(0.0)), None);
    assert_eq!(diff_cost(1.0, Some(f64::INFINITY)), None);
    assert_eq!(diff_cost(1.0, Some(f64::NAN)), None);
    assert_eq!(diff_cost(1.0e308, Some(-1.0e308)), None);
    assert_eq!(diff_cost(0.0, None), Some(0.0));
    assert_eq!(diff_cost(0.5, None), None);
    assert_eq!(diff_cost(1.5, Some(1.0)), Some(0.5));

    let entry = |cost_usd: f64| RawModelUsage {
        output: 10,
        cost_usd,
        ..RawModelUsage::default()
    };
    let one = |cost_usd: f64| BTreeMap::from([("m".to_string(), entry(cost_usd))]);

    assert!(cost_deltas_exceed_own(1.3, 1.0, &one(f64::NAN)));
    assert!(cost_deltas_exceed_own(1.3, 1.0, &one(f64::INFINITY)));
    assert!(cost_deltas_exceed_own(f64::NAN, 1.0, &one(0.1)));
    assert!(cost_deltas_exceed_own(1.3, f64::INFINITY, &one(0.1)));
    assert!(cost_deltas_exceed_own(f64::MAX, 0.0, &one(0.1)));
    let inf_sum = BTreeMap::from([
        ("a".to_string(), entry(1.0e308)),
        ("b".to_string(), entry(1.0e308)),
    ]);
    assert!(cost_deltas_exceed_own(1.3, 1.0, &inf_sum));
    assert!(!cost_deltas_exceed_own(1.3, 1.0, &one(0.2)));
    assert!(cost_deltas_exceed_own(1.3, 1.0, &one(0.5)));

    // `format_model_usage` accepts valid maps and rejects invalid cost/input with typed causes.
    assert_eq!(
        format_model_usage(one(0.2)),
        Ok(Some(json!({"m": {"output_tokens": 10, "cost_usd": 0.2}})))
    );
    for bad in [f64::NAN, f64::INFINITY, -0.1] {
        let map = BTreeMap::from([
            ("good".to_string(), entry(0.2)),
            ("bad".to_string(), entry(bad)),
        ]);
        assert_eq!(
            format_model_usage(map),
            Err(ModelUsageFormatError::InvalidCost)
        );
    }
    assert_eq!(
        format_model_usage(inf_sum),
        Err(ModelUsageFormatError::InvalidCost)
    );
    let input_overflow = BTreeMap::from([(
        "m".to_string(),
        RawModelUsage {
            uncached_input: u64::MAX,
            cache_read: 5,
            cost_usd: 0.1,
            ..RawModelUsage::default()
        },
    )]);
    assert_eq!(
        format_model_usage(input_overflow),
        Err(ModelUsageFormatError::InputOverflow)
    );
}

#[test]
fn saturated_single_tier_cache_write_drops_tiers_matching_core() {
    let single = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "cache_creation_input_tokens": u64::MAX,
            "cache_creation": {
                "ephemeral_1h_input_tokens": 1
            }
        }
    });
    let mut fold = ClaudeFold::default();
    let meta = fold_events(&mut fold, &[single]);
    assert_eq!(meta["cache_write_tokens"], u64::MAX);
    assert!(meta.get("cache_write_5m_tokens").is_none());
    assert!(meta.get("cache_write_1h_tokens").is_none());

    let r1 = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "cache_creation_input_tokens": u64::MAX - 1
        }
    });
    let r2 = json!({
        "type": "result",
        "num_turns": 1,
        "usage": {
            "cache_creation_input_tokens": 1,
            "cache_creation": {
                "ephemeral_1h_input_tokens": 1
            }
        }
    });
    let mut fold2 = ClaudeFold::default();
    let meta2 = fold_events(&mut fold2, &[r1, r2]);
    assert_eq!(meta2["cache_write_tokens"], u64::MAX);
    assert!(meta2.get("cache_write_5m_tokens").is_none());
    assert!(meta2.get("cache_write_1h_tokens").is_none());
}

#[test]
fn escaped_newest_cost_state_wins_over_older_literal_baseline() {
    let id = "13131313-2424-3535-4646-575757575757";
    let older_literal = cost_state(
        id,
        1.00,
        json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
    );
    let newest_escaped = format!(
        r#"{{"type":"cost\u002dstate","sessionId":"{id}","totalCostUSD":2.0,"modelUsage":{{"claude-opus-5-5":{{"inputTokens":20,"outputTokens":200,"cacheReadInputTokens":2000,"cacheCreationInputTokens":0,"costUSD":2.0}}}}}}"#
    );
    let trailing_other = json!({"type": "assistant", "message": {"content": "done"}}).to_string();
    let home = home_with(
        id,
        &[
            older_literal,
            newest_escaped,
            trailing_other,
            "   ".to_string(),
        ],
    );
    let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
    let meta = fold_events(
        &mut fold,
        &[json!({
            "type": "result",
            "total_cost_usd": 3.50,
            "modelUsage": {"claude-opus-5-5": model_entry(35, 350, 3_500, 0, 3.50)}
        })],
    );
    assert_close(&meta["total_cost_usd"], 1.50);
    let opus = &meta["model_usage"]["claude-opus-5-5"];
    assert_eq!(opus["input_tokens"], 1_515);
    assert_eq!(opus["output_tokens"], 150);
    assert_eq!(opus["cache_read_tokens"], 1_500);
    assert_close(&opus["cost_usd"], 1.50);
}

#[test]
fn js_valid_non_cost_state_lines_rejected_by_serde_preserve_older_baseline() {
    let id = "14141414-2525-3636-4747-585858585858";
    let baseline = cost_state(
        id,
        1.00,
        json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
    );
    let deep_arrays = format!(
        r#"{{"type":"assistant","deep":{}{}}}"#,
        "[".repeat(200),
        "]".repeat(200)
    );
    let deep_objects = format!(
        r#"{{"type":"assistant","deep":{}{{}}{}}}"#,
        r#"{"a":"#.repeat(200),
        "}".repeat(200)
    );
    let valid_js_lines = [
        // Lone UTF-16 surrogate with all JSON value forms, escapes, nested `type: cost-state`,
        // empty containers, and prefix key/value coverage.
        r#" {"type":"assistant","ty":"\uD800","esc":"a\nb\"c","ok":true,"no":false,"nil":null,"z":0,"neg":-0.5e-2,"pos":12.34E+5,"arr":[1,[]],"obj":{},"inner":{"type":"cost-state","s":"\uD800"}} "#.to_string(),
        r#"{"type":"cost","s":"\uD800"}"#.to_string(),
        deep_arrays,
        deep_objects,
        r#"{"type":"assistant","n":1e9999}"#.to_string(),
    ];
    for line in valid_js_lines {
        let home = home_with(id, &[baseline.clone(), line.clone()]);
        let restored = restored_cost_state(home.path(), id)
            .unwrap_or_else(|| panic!("expected baseline preserved past valid JS line: {line}"));
        assert_eq!(restored.total_cost_usd, 1.00);
        assert!(restored.model_usage.is_some());
    }
}

#[test]
fn serde_rejected_cost_state_and_malformed_lines_fail_closed() {
    let id = "15151515-2626-3737-4848-595959595959";
    let baseline = cost_state(
        id,
        1.00,
        json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
    );
    let deep_cost_state_first = format!(
        r#"{{"type":"cost-state","deep":{}{}}}"#,
        "[".repeat(200),
        "]".repeat(200)
    );
    let deep_cost_state_after = format!(
        r#"{{"deep":{}{},"type":"cost-state"}}"#,
        "[".repeat(200),
        "]".repeat(200)
    );
    let fail_closed_lines = [
        // Cost-state lines rejected by serde_json must fail closed (never fall back to stale $1.00).
        r#"{"type":"cost-state","s":"\uD800"}"#.to_string(),
        r#"{"\u0074ype":"cost\u002dstate","s":"\uD800"}"#.to_string(),
        r#"{"type":"\u0063ost-state","s":"\uD800"}"#.to_string(),
        r#"{"type":"assistant","type":"cost\u002dstate","s":"\uD800"}"#.to_string(),
        deep_cost_state_first,
        deep_cost_state_after,
        r#"{"type":"cost-state","n":1e9999}"#.to_string(),
        // Non-object roots rejected by serde_json fail closed.
        r#"["\uD800"]"#.to_string(),
        r#""\uD800""#.to_string(),
        "1e9999".to_string(),
        // Malformed / truncated lines fail closed.
        r#"{"type":"assistant","s":"unterminated"#.to_string(),
        r#"{"type":"assistant","s":"dangling\"#.to_string(),
        r#"{"type":"assistant","s":"\uD800"} extra"#.to_string(),
        r#"{"type":"assistant" "s":"\uD800"}"#.to_string(),
        r#"{"type":"assistant","s":"\uD800",}"#.to_string(),
        r#"{"type" "assistant"}"#.to_string(),
        r#"{"type":"#.to_string(),
        r#"{"type": @}"#.to_string(),
        r#"{"type": t_bad}"#.to_string(),
        r#"{"type":"assistant","s":"\x20"}"#.to_string(),
        r#"{"type":"assistant","s":"\u12"}"#.to_string(),
        r#"{"type":"assistant","s":"\uZZZZ"}"#.to_string(),
        "{\"type\":\"assistant\",\"s\":\"\x01\"}".to_string(),
        r#"{"type":"assistant","a":[1,2}"#.to_string(),
        r#"{1:2}"#.to_string(),
        r#"{"n":-}"#.to_string(),
        r#"{"n":1.}"#.to_string(),
        r#"{"n":1e}"#.to_string(),
        r#"{"n":1e+}"#.to_string(),
        r#"{"n":01}"#.to_string(),
    ];
    for line in fail_closed_lines {
        let home = home_with(id, &[baseline.clone(), line.clone()]);
        assert_eq!(
            restored_cost_state(home.path(), id),
            None,
            "expected fail-closed None for line: {line}"
        );
    }
}

#[test]
fn restored_cost_state_rejects_non_rfc8259_whitespace_and_skips_json_ws() {
    let id = "26262626-3737-4848-5959-606060606060";
    let baseline = cost_state(
        id,
        1.00,
        json!({"claude-opus-5-5": model_entry(10, 100, 1_000, 0, 1.00)}),
    );
    // Pure RFC 8259 ASCII JSON whitespace blank lines are skipped, preserving baseline.
    let ok_home = home_with(id, &[baseline.clone(), " \t ".to_string()]);
    let restored = restored_cost_state(ok_home.path(), id)
        .expect("pure ASCII JSON whitespace blank line should be skipped");
    assert_eq!(restored.total_cost_usd, 1.00);
    assert!(restored.model_usage.is_some());

    // Non-RFC-8259 whitespace (NBSP, BOM, em space, form feed) must fail closed (`None`),
    // omitting both `total_cost_usd` and `model_usage`.
    for bad in ["\u{00a0}", "\u{feff}", "\u{2003}", "\x0c"] {
        let home = home_with(id, &[baseline.clone(), bad.to_string()]);
        assert_eq!(
            restored_cost_state(home.path(), id),
            None,
            "expected fail-closed None for non-JSON whitespace line: {bad:?}"
        );
        let result = json!({
            "type": "result",
            "session_id": id,
            "total_cost_usd": 1.25,
            "modelUsage": {
                "claude-opus-5-5": {
                    "inputTokens": 12,
                    "outputTokens": 120,
                    "cacheReadInputTokens": 1_000,
                    "cacheCreationInputTokens": 0,
                    "costUSD": 1.25
                }
            }
        });
        let mut fold = ClaudeFold::rejoining(home.path(), Some(id));
        let meta = fold_events(&mut fold, std::slice::from_ref(&result));
        assert!(
            meta.get("total_cost_usd").is_none(),
            "corrupt NBSP/BOM/ws baseline must omit total_cost_usd for {bad:?}"
        );
        assert!(
            meta.get("model_usage").is_none(),
            "corrupt NBSP/BOM/ws baseline must omit model_usage for {bad:?}"
        );
    }
}

#[test]
fn missing_model_usage_latches_independently_of_monotonic_total_cost() {
    let model_usage = json!({"claude-opus-5-5": model_entry(12, 8, 4, 0, 0.5)});
    let reported =
        |total| json!({"type": "result", "total_cost_usd": total, "modelUsage": model_usage});
    let mut fold = ClaudeFold::default();
    let mut meta = Map::new();
    fold.settle(&Row::new(&reported(0.5), &[]), &mut meta);
    let prior = meta["model_usage"].clone();

    let omitted = json!({"type": "result", "total_cost_usd": 0.75});
    fold.settle(&Row::new(&omitted, &[]), &mut meta);
    assert_eq!(meta.get("model_usage"), None);
    assert_eq!(meta.get("total_cost_usd"), Some(&json!(0.75)));

    // The fold also clears a preexisting breakdown when its latch is already set.
    meta.insert("model_usage".into(), prior);
    fold.settle(&Row::new(&reported(1.0), &[]), &mut meta);
    assert_eq!(meta.get("model_usage"), None);
    assert_eq!(meta.get("total_cost_usd"), Some(&json!(1.0)));
}

#[test]
fn a_transcript_with_only_skippable_lines_has_no_cost_state() {
    let session = "26262626-3737-4848-5959-606060606060";
    let home = home_with(
        session,
        &[json!({"type": "user"}).to_string(), " \t ".into()],
    );
    assert_eq!(restored_cost_state(home.path(), session), None);
}
