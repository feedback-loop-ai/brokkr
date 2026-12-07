//! A declared route overlay's composition: exactly one `--patch` on the
//! route that declares it, none on a near-named route, the working-
//! directory-relative value, and the two-overlay refusal.

use crate::agents::tests::Tree;
use crate::agents::ResolveError;
use brokkr_core::canonical::sha256_bytes;
use brokkr_core::realms::Boundary;
use serde_json::{json, Value};
use std::path::Path;
fn body(driver: Value, routes: Value) -> Value {
    crate::dsh_adapter::with_measured_web(json!({
        "provider": "dsh",
        "binary": "dsh",
        "driver": driver,
        "models": {"qwen": "dashscope/qwen3.8-max"},
        "model_flag": "--model",
        "efforts": ["low", "medium", "high"],
        "effort_flag": "--effort",
        "tool_permissions": "unsupported",
        "mcp": "unsupported",
        "routes": routes,
    }))
}

fn tree(adapter: Value, overlay: &str) -> Tree {
    tree_declaring(adapter, overlay, "dashscope")
}

fn tree_declaring(adapter: Value, overlay: &str, route: &str) -> Tree {
    let tree = Tree::new();
    std::fs::create_dir_all(tree.root.join("adapters/overlays")).unwrap();
    tree.raw("adapters/overlays/spark.yml", overlay);
    let digest = sha256_bytes(overlay.as_bytes());
    let mut adapter = adapter;
    let mut routes = serde_json::Map::new();
    routes.insert(
        route.to_string(),
        json!({
            "egress": "local",
            "overlay": {"file": "overlays/spark.yml", "sha256": digest},
        }),
    );
    adapter["routes"] = Value::Object(routes);
    tree.write("adapters/dsh.json", &adapter);
    tree.write(
        "agents/tester.json",
        &json!({
            "description": "a test agent",
            "charter": "charters/c.md",
            "models": ["qwen"],
            "efforts": {"qwen": "high"},
            "limits": {"max_attempts": 2, "timeout_seconds": 60},
        }),
    );
    tree
}

fn composed_in(tree: &Tree, concrete: &str, workdir: &std::path::Path) -> Vec<String> {
    let adapters = tree.adapters();
    let adapter = adapters.adapter("dsh").unwrap();
    let declared = adapters.route_overlay("dsh", concrete);
    let library = tree.library();
    let agent = library.agent("tester").unwrap();
    super::compose(
        agent,
        adapter,
        "qwen",
        concrete,
        Boundary::Namespace,
        declared,
        workdir,
    )
    .expect("the composition succeeds")
    .argv()
}

fn composed(tree: &Tree, concrete: &str) -> Vec<String> {
    composed_in(tree, concrete, &tree.root)
}

/// The composition of a seat carrying both overlays, refused.
fn conflict_error(tree: &Tree) -> crate::agents::ResolveError {
    let adapters = tree.adapters();
    let adapter = adapters.adapter("dsh").unwrap();
    let declared = adapters.route_overlay("dsh", "dashscope/qwen3.8-max");
    let library = tree.library();
    let agent = library.agent("tester").unwrap();
    super::compose(
        agent,
        adapter,
        "qwen",
        "dashscope/qwen3.8-max",
        Boundary::Namespace,
        declared,
        &tree.root,
    )
    .expect_err("two overlays refuse")
}

fn patches(argv: &[String]) -> Vec<&str> {
    argv.iter()
        .enumerate()
        .filter(|(_, token)| token.as_str() == "--patch")
        .filter_map(|(at, _)| argv.get(at + 1).map(String::as_str))
        .collect()
}

#[test]
fn a_seat_on_the_declaring_route_gets_exactly_one_patch() {
    let tree = tree(
        body(json!(["{brokkr}", "driver", "dsh", "--"]), json!({})),
        "a: b\n",
    );
    let argv = composed(&tree, "dashscope/qwen3.8-max");
    assert_eq!(
        patches(&argv),
        vec!["adapters/overlays/spark.yml"],
        "{argv:?}"
    );
}

#[test]
fn a_seat_on_a_near_named_route_gets_none_because_the_route_is_its_prefix() {
    // The declared route is `dash`; the pinned concrete id is on
    // `dashscope`. Decision 0036 ruling 2 splits at the first `/`, so the
    // lookup asks for `dashscope` and finds nothing — a prefix test would
    // find `dash` and compose a patch the route never declared.
    let tree = tree_declaring(
        body(json!(["{brokkr}", "driver", "dsh", "--"]), json!({})),
        "a: b\n",
        "dash",
    );
    let argv = composed(&tree, "dashscope/qwen3.8-max");
    assert!(patches(&argv).is_empty(), "{argv:?}");
    // The same adapter composes on the route it actually declares.
    let argv = composed(&tree, "dash/qwen3.8-max");
    assert_eq!(
        patches(&argv),
        vec!["adapters/overlays/spark.yml"],
        "{argv:?}"
    );
}

#[test]
fn a_seat_with_both_a_declared_overlay_and_an_authored_patch_refuses() {
    let tree = tree(
        body(
            json!(["{brokkr}", "driver", "dsh", "--", "--patch", "authored.yml"]),
            json!({}),
        ),
        "a: b\n",
    );
    let error = conflict_error(&tree);
    assert_eq!(
        error,
        ResolveError::RouteOverlayConflict {
            agent: "tester".into(),
            declared: "overlays/spark.yml".into(),
            authored: "--patch authored.yml".into(),
        }
    );
    let message = error.to_string();
    assert!(message.contains("overlays/spark.yml"), "{message}");
    assert!(message.contains("--patch"), "{message}");
}

#[test]
fn the_resolved_candidate_carries_the_declared_overlay_and_its_relative_patch() {
    let tree = tree(
        body(json!(["{brokkr}", "driver", "dsh", "--"]), json!({})),
        "a: b\n",
    );
    let report = crate::agents::report_narrowed_in(
        &tree.library(),
        &tree.adapters(),
        &crate::agents::Availability::unspecified(),
        "tester",
        Boundary::Namespace,
        &crate::agents::LocalTools::unspecified(),
        &tree.root,
    )
    .expect("the report composes");
    let resolution = crate::agents::resolve_report(report, &tree.adapters()).unwrap();
    let candidate = &resolution.candidates[0];
    assert_eq!(
        patches(&candidate.argv),
        vec!["adapters/overlays/spark.yml"],
        "{:?}",
        candidate.argv
    );
    assert_eq!(
        candidate
            .route_overlay
            .as_ref()
            .map(|overlay| overlay.file.as_str()),
        Some("overlays/spark.yml")
    );
}

#[test]
fn a_declared_overlay_outside_the_run_tree_keeps_its_adapter_relative_spelling() {
    let tree = tree(
        body(json!(["{brokkr}", "driver", "dsh", "--"]), json!({})),
        "a: b\n",
    );
    let argv = composed_in(&tree, "dashscope/qwen3.8-max", Path::new("/nonexistent"));
    assert_eq!(patches(&argv), vec!["overlays/spark.yml"], "{argv:?}");
}

#[test]
fn an_equals_joined_authored_patch_is_named_whole_in_the_refusal() {
    let tree = tree(
        body(
            json!(["{brokkr}", "driver", "dsh", "--", "--patch=authored.yml"]),
            json!({}),
        ),
        "a: b\n",
    );
    let error = conflict_error(&tree);
    let message = error.to_string();
    assert!(message.contains("--patch=authored.yml"), "{message}");
}

#[test]
fn an_effort_flag_that_spells_patch_is_the_second_overlay_and_refuses() {
    // The authored check runs again behind the effort pin: a provider
    // whose declared effort flag is `--patch` composes a second overlay
    // there, which the refusal names whole rather than leaving the seat
    // to bind nothing and fail at start.
    let mut adapter = body(json!(["{brokkr}", "driver", "dsh", "--"]), json!({}));
    adapter["effort_flag"] = json!("--patch");
    let tree = tree(adapter, "a: b\n");
    let error = conflict_error(&tree);
    assert_eq!(
        error,
        ResolveError::RouteOverlayConflict {
            agent: "tester".into(),
            declared: "overlays/spark.yml".into(),
            authored: "--patch high".into(),
        }
    );
}

/// Removal-control invariant for `bundle::reference::check_report_dispatch`
/// (#1481, decision 0071 ruling 9): every loaded adapter declares a non-empty
/// `driver` (≥ 1 token) and `compose` places `[model_flag, concrete]` (2
/// tokens) directly behind it, so every later segment (`route_overlay`,
/// `effort_flag`, `hands.workspace`, `tool_permissions`) always lands at
/// index ≥ 3 and cannot alter tokens 1–2.
#[test]
fn later_composition_segments_cannot_reach_dispatch_head() {
    let mut adapter = body(json!(["custom-bin"]), json!({"spark": "contracted"}));
    adapter["models"] = json!({"m": "spark/x"});
    adapter["effort_flag"] = json!("driver");
    adapter["efforts"] = json!(["exec"]);
    adapter["hands"] = json!({"workspace": ["driver", "exec", "{hands_mcp_json}"]});
    adapter["tool_permissions"] = json!({
        "flag": "driver",
        "separator": ",",
        "names": {"git": "exec"}
    });
    let tree = Tree::new();
    tree.write("adapters/dsh.json", &adapter);
    for (name, extra) in [
        (
            "with-allow",
            json!({"tools": {"allow": ["git"], "mcp": []}}),
        ),
        (
            "with-hands",
            json!({"hands": {"kind": "workspace", "network": false, "binds": []}}),
        ),
    ] {
        let mut agent = json!({
            "description": "t",
            "charter": "charters/c.md",
            "models": ["m"],
            "efforts": {"m": "exec"},
        });
        for (k, v) in extra.as_object().unwrap() {
            agent[k] = v.clone();
        }
        tree.write(&format!("agents/{name}.json"), &agent);
    }
    let library = tree.library();
    let adapters = tree.adapters();
    for (name, tail) in [
        ("with-allow", &["driver", "exec"][..]),
        ("with-hands", &["driver", "exec", "{hands_mcp_json}"][..]),
    ] {
        let report = crate::agents::report_narrowed_in(
            &library,
            &adapters,
            &crate::agents::Availability::unspecified(),
            name,
            Boundary::Namespace,
            &crate::agents::LocalTools::default(),
            &tree.root,
        )
        .unwrap();
        let entry = &report.entries[0];
        let crate::agents::Lowering::Composed(composition) = &entry.lowering else {
            panic!("expected composed lowering for {name}");
        };
        assert_eq!(composition.segments[0].argv, ["custom-bin"]);
        assert_eq!(composition.segments[1].argv, ["--model", "spark/x"]);
        assert_eq!(composition.segments[2].argv, ["driver", "exec"]);
        assert_eq!(composition.segments[3].argv, tail);
        let prefix_len = composition.segments[0].argv.len() + composition.segments[1].argv.len();
        assert!(
            prefix_len >= 3,
            "driver + model pin must occupy indices 0..3 so later segments land at >= 3"
        );
        assert_eq!(
            crate::argv::DispatchKind::of(&entry.argv),
            crate::argv::DispatchKind::Raw,
            "later segments spelling 'driver'/'exec' cannot change dispatch kind for {name}"
        );
    }
}

fn per_model_agent(models: &[&str]) -> Value {
    let efforts: serde_json::Map<String, Value> = models
        .iter()
        .map(|m| ((*m).to_string(), json!("high")))
        .collect();
    json!({
        "description": "per-model tester",
        "charter": "charters/c.md",
        "models": models,
        "efforts": efforts,
    })
}

fn per_model_tree(
    driver: Value,
    models: Value,
    agents: &[(&str, &[&str])],
) -> (Tree, String, String) {
    let tree = Tree::new();
    let (text_a, text_b) = (
        "provider:\n  model: glm-5.4\n",
        "provider:\n  model: qwen3.8-max\n",
    );
    std::fs::create_dir_all(tree.root.join("adapters/overlays")).unwrap();
    tree.raw("adapters/overlays/glm54.yml", text_a);
    tree.raw("adapters/overlays/qwen38.yml", text_b);
    let (digest_a, digest_b) = (
        sha256_bytes(text_a.as_bytes()),
        sha256_bytes(text_b.as_bytes()),
    );
    let mut adapter = body(
        driver,
        json!({
            "dashscope": {
                "egress": "uncontracted",
                "overlays": {
                    "glm-5.4": {"file": "overlays/glm54.yml", "sha256": digest_a},
                    "qwen3.8-max": {"file": "overlays/qwen38.yml", "sha256": digest_b},
                },
            },
        }),
    );
    adapter["models"] = models;
    tree.write("adapters/dsh.json", &adapter);
    for (name, chain) in agents {
        tree.write(&format!("agents/{name}.json"), &per_model_agent(chain));
    }
    (tree, digest_a, digest_b)
}

fn per_model_report(tree: &Tree, agent: &str) -> (crate::agents::Report, crate::agents::Adapters) {
    let library = tree.library();
    let adapters = tree.adapters();
    let report = crate::agents::report_narrowed_in(
        &library,
        &adapters,
        &crate::agents::Availability::unspecified(),
        agent,
        Boundary::Namespace,
        &crate::agents::LocalTools::unspecified(),
        &tree.root,
    )
    .expect("report walks the chain");
    (report, adapters)
}

fn missing_overlay_error(agent: &str) -> ResolveError {
    ResolveError::Capability {
        agent: agent.into(),
        provider: "dsh".into(),
        model: "uncovered".into(),
        capability: Box::new(crate::agents::CapabilityGap::RouteOverlayMissing {
            route: "dashscope".into(),
            model: "qwen3.6-flash".into(),
        }),
    }
}

#[test]
fn two_models_on_one_overlays_route_compose_their_own_patch_and_digest() {
    let (tree, digest_a, digest_b) = per_model_tree(
        json!(["{brokkr}", "driver", "dsh", "--"]),
        json!({"glm54": "dashscope/glm-5.4", "qwen38": "dashscope/qwen3.8-max"}),
        &[("seat-a", &["glm54"]), ("seat-b", &["qwen38"])],
    );
    let (rep_a, adapters) = per_model_report(&tree, "seat-a");
    let res_a = crate::agents::resolve_report(rep_a, &adapters).unwrap();
    let (rep_b, adapters) = per_model_report(&tree, "seat-b");
    let res_b = crate::agents::resolve_report(rep_b, &adapters).unwrap();
    let (cand_a, cand_b) = (&res_a.candidates[0], &res_b.candidates[0]);
    assert_eq!(patches(&cand_a.argv), vec!["adapters/overlays/glm54.yml"]);
    assert_eq!(patches(&cand_b.argv), vec!["adapters/overlays/qwen38.yml"]);
    let overlay_a = cand_a.route_overlay.as_ref().expect("model A overlay");
    let overlay_b = cand_b.route_overlay.as_ref().expect("model B overlay");
    assert_eq!(
        (overlay_a.file.as_str(), overlay_a.sha256.as_str()),
        ("overlays/glm54.yml", digest_a.as_str())
    );
    assert_eq!(
        (overlay_b.file.as_str(), overlay_b.sha256.as_str()),
        ("overlays/qwen38.yml", digest_b.as_str())
    );
    assert_ne!(overlay_a.sha256, overlay_b.sha256);
}

fn per_model_catalogue(agents: &[(&str, &[&str])]) -> Tree {
    per_model_tree(
        json!(["{brokkr}", "driver", "dsh", "--"]),
        json!({
            "glm54": "dashscope/glm-5.4",
            "qwen38": "dashscope/qwen3.8-max",
            "uncovered": "dashscope/qwen3.6-flash",
        }),
        agents,
    )
    .0
}

#[test]
fn a_hired_model_with_no_entry_on_an_overlays_route_is_refused_at_compose() {
    let tree = per_model_catalogue(&[("tester", &["uncovered"])]);
    let (report, adapters) = per_model_report(&tree, "tester");
    let entry = &report.entries[0];
    assert!(entry.argv.is_empty(), "refused entry carries no argv");
    assert!(
        entry.route_overlay.is_none(),
        "refused entry borrows no other model's overlay"
    );
    assert!(matches!(
        entry.lowering,
        crate::agents::Lowering::Refused(_)
    ));
    let expected = missing_overlay_error("tester");
    assert_eq!(entry.gap.as_ref(), Some(&expected));
    let resolved = crate::agents::resolve_report(report, &adapters).unwrap_err();
    assert_eq!(resolved, expected);
    assert_eq!(
        resolved.to_string(),
        "agent 'tester' cannot be served by provider 'dsh' on model 'uncovered': route 'dashscope' declares per-model overlays and has no entry for 'qwen3.6-flash'. A capability the provider cannot express fails compilation here rather than degrading silently at run time"
    );
}

#[test]
fn a_model_chain_with_a_missing_per_model_overlay_refuses_in_either_position() {
    let tree = per_model_catalogue(&[
        ("fallback-missing", &["glm54", "uncovered"]),
        ("primary-missing", &["uncovered", "glm54"]),
    ]);
    for (agent_name, missing_idx, covered_idx) in
        [("fallback-missing", 1, 0), ("primary-missing", 0, 1)]
    {
        let (report, adapters) = per_model_report(&tree, agent_name);
        assert!(report.entries[covered_idx].gap.is_none());
        assert_eq!(
            patches(&report.entries[covered_idx].argv),
            vec!["adapters/overlays/glm54.yml"]
        );
        assert!(report.entries[missing_idx].argv.is_empty());
        let expected = missing_overlay_error(agent_name);
        assert_eq!(report.entries[missing_idx].gap.as_ref(), Some(&expected));
        assert_eq!(
            crate::agents::resolve_report(report, &adapters).unwrap_err(),
            expected
        );
    }
}

#[test]
fn a_per_model_overlay_still_refuses_an_authored_patch() {
    let (tree, _, _) = per_model_tree(
        json!(["{brokkr}", "driver", "dsh", "--", "--patch", "authored.yml"]),
        json!({"glm54": "dashscope/glm-5.4"}),
        &[("tester", &["glm54"])],
    );
    let (report, adapters) = per_model_report(&tree, "tester");
    assert_eq!(
        crate::agents::resolve_report(report, &adapters).unwrap_err(),
        ResolveError::RouteOverlayConflict {
            agent: "tester".into(),
            declared: "overlays/glm54.yml".into(),
            authored: "--patch authored.yml".into(),
        }
    );
}
