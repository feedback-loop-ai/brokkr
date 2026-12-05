//! Hermetic tests for Claude Code accounting: 5m/1h cache-write tier split,
//! bounded per-model `modelUsage` folding, `--resume` delta accounting against
//! `cost-state`, multi-result resumed sessions, and fail-closed hardening.

use super::super::claude_fold::Source::Claude;
use super::super::*;
use super::claude_usage::home_with;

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
    // Alias merging (`m` + `m[1m]`), infinite-sum cost guard, omitted/negative
    // costUSD, non-object entry skipped on cold launch, and invalid key forms.
    let overlong = "a".repeat(81);
    let cold = json!({
        "type": "result",
        "modelUsage": {
            "claude-opus-5-5": {"inputTokens": 10, "outputTokens": 5},
            "claude-opus-5-5[1m]": {"inputTokens": 20, "outputTokens": 15, "costUSD": 0.5},
            "overflow-m": {"inputTokens": 1, "costUSD": 1.0e308},
            "overflow-m[1m]": {"inputTokens": 1, "costUSD": 1.0e308},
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
    assert_eq!(mu.len(), 2);
    assert_eq!(mu["claude-opus-5-5"]["input_tokens"], 30);
    assert_eq!(mu["claude-opus-5-5"]["output_tokens"], 20);
    assert_close(&mu["claude-opus-5-5"]["cost_usd"], 0.5);
    assert_eq!(mu["overflow-m"]["input_tokens"], 2);
    assert!(mu["overflow-m"].get("cost_usd").is_none());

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
                "claude-opus-5-5": {"inputTokens": 10, "outputTokens": 100},
                "claude-opus-5-5[1m]": {"inputTokens": 10, "outputTokens": 100, "costUSD": 3.50},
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
