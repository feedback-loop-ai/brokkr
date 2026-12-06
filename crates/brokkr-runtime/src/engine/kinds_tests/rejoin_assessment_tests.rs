//! H2 (#1492, decision 0075 addendum of 2026-12-01, rule R5): for an adapter
//! that declares `record_kinds.resume_shape`, a shape of its `resume` that
//! `resume_shape` does not name does not exist for rejoin downstream of the
//! loader — neither at the offer nor in the assessment the engine hands a
//! driver, enforced in one place from the same rejoin set (`AdapterKinds`). An
//! adapter that declares no `record_kinds` (every built-in) keeps its full
//! assessment unchanged.

use std::collections::BTreeSet;
use std::path::Path;

use brokkr_core::realms::Boundary;
use brokkr_store::Store;
use serde_json::{json, Value};

use super::super::tests::{git_commit, own_engine};
use super::super::Engine;
use super::{driver, received, write, Visit};
use crate::agents::kinds::tests::shipped_agy_example;
use crate::bundle::{Bundle, RealmLaw};

/// Current host word for synthetic boxed MCP rows so the test compiles on both
/// supported hosts (Linux and macOS).
fn test_host() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

struct SeatFixture<'a> {
    adapter_name: &'a str,
    adapter_json: Value,
    model_alias: &'a str,
    effort: &'a str,
    boxed: bool,
    max_attempts: u32,
}

fn run_engine_with_adapter(
    dir: &Path,
    mut fixture: SeatFixture<'_>,
    visits: &[Visit],
) -> Vec<Value> {
    let (repo, bundle, agents, adapters) = (
        dir.join("repo"),
        dir.join("bundle"),
        dir.join("agents"),
        dir.join("adapters"),
    );
    for made in [&repo, &bundle, &agents.join("charters"), &adapters] {
        std::fs::create_dir_all(made).unwrap();
    }
    git_commit(&repo, "base");

    let script = driver(&dir.join("driver"), visits);
    fixture.adapter_json["driver"] = json!(["sh", "-c", script]);
    write(
        &adapters.join(format!("{}.json", fixture.adapter_name)),
        &fixture.adapter_json,
    );

    std::fs::write(agents.join("charters/worker.md"), "# worker\n").unwrap();
    let mut worker = json!({
        "description": "fixture worker",
        "charter": "charters/worker.md",
        "models": [fixture.model_alias],
        "efforts": { fixture.model_alias: fixture.effort },
        "limits": { "max_attempts": fixture.max_attempts },
    });
    if fixture.boxed {
        worker["hands"] = json!({"kind": "workspace"});
    }
    write(&agents.join("worker.json"), &worker);

    write(
        &bundle.join("policy.json"),
        &json!({
            "schema": "forge.phase-machine/v1",
            "phases": ["work", "review", "done"],
            "initial": "work",
            "terminal": ["done"],
            "shippable_from": ["review"],
            "rules": [
                {"id": "W", "from": "work", "result": "complete", "next": "review", "reason": "w"},
                {"id": "R", "from": "review", "result": "clean", "next": "done", "reason": "r"}
            ]
        }),
    );
    std::fs::write(bundle.join("review.md"), "# review\n").unwrap();
    write(
        &bundle.join("bundle.json"),
        &json!({
            "name": "rejoin-assessment",
            "description": "h2 assessment narrowing test",
            "cost": "test",
            "policy": "policy.json",
            "seats": {
                "work": {"results": ["complete"], "class": "work", "agent": "worker"},
                "review": {
                    "results": ["clean"],
                    "class": "work",
                    "role": "review.md",
                    "driver": {"command": ["no-such-review-driver"]}
                }
            }
        }),
    );

    let law = RealmLaw {
        boundary: Boundary::Namespace,
        provisional_offices: Vec::new(),
    };
    let compiled = Bundle::compile_under(&bundle, &agents, &adapters, law).unwrap();
    let store = Store::open(&dir.join("forge.db")).unwrap();
    let mut engine = Engine::start(store, compiled, "h2", Some(repo)).unwrap();
    engine.drive().unwrap();
    received(&dir.join("driver"))
}

fn assessment_keys(input: &Value) -> BTreeSet<String> {
    input["resume_context"]["assessment"]
        .as_object()
        .expect("assessment object")
        .keys()
        .cloned()
        .collect()
}

fn single_visit_assessment(fixture: SeatFixture<'_>, model: &str) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let visits = [Visit {
        checkpoints: vec![],
        result: Some(json!({
            "result": "complete",
            "model": model,
            "transcript": {"kind": "none"},
        })),
        unresolved: false,
    }];
    let messages = run_engine_with_adapter(dir.path(), fixture, &visits);
    messages.into_iter().find(|m| m["type"] == "start").unwrap()["input"].clone()
}

/// Load the shipped `agy` example adapted for an opaque wrapper driver
/// (`sh -c ...`): `mcp.shapes` rows target `<custom>` on this host (with
/// `adjust_shape` applied to each row), and `web-search` ON is declared
/// `unsupported` because a wrapper command does not run `brokkr driver agy`'s
/// gate and declares no `selection` list flags.
fn wrapped_agy_example(mut adjust_shape: impl FnMut(&mut Value)) -> Value {
    let mut adapter = shipped_agy_example();
    for row in adapter["mcp"]["shapes"].as_array_mut().unwrap() {
        row["measured_on"]["harness"] = json!("<custom>");
        row["measured_on"]["host"] = json!(test_host());
        adjust_shape(row);
    }
    adapter["native_capabilities"]["known"]["web-search"]["on"] = json!({
        "unsupported": "opaque wrapper command does not run brokkr driver agy's gate and declares no selection list flags"
    });
    adapter
}

/// H2 (#1492): reviewer's construction at the engine boundary — an opaque
/// adapter command (`["sh", "-c", ...]`) on a boxed work seat (`namespace`,
/// `boxed`) whose `record_kinds.resume_shape` names only `stream-work-site`
/// (hand-edited to cover `namespace`/`boxed`) while `stream-work-site-boxed` is
/// declared `supported` at `1.5.20` with its measured MCP row and NOT named.
/// The engine's generic arm offers the kept root by the named entry, and the
/// assessment it builds into `Start.input` holds ONLY `stream-work-site`.
#[test]
fn h2_opaque_wrapper_offers_named_shape_and_drops_unnamed_shape_from_assessment() {
    own_engine!();
    let mut adapter = wrapped_agy_example(|row| {
        if row["invocation"].get("resume").and_then(Value::as_str) == Some("stream-work-site") {
            row["hands"] = json!("boxed");
        }
    });
    adapter["record_kinds"]["resume_shape"] = json!("stream-work-site");
    adapter["resume"]["stream-work-site"]["boundaries"] = json!(["namespace"]);
    adapter["resume"]["stream-work-site"]["hands"] = json!("boxed");

    let uuid = "ed1b5fb6-2b56-4c0c-afb1-2056bb534763";
    let home = "/h/.local/state/brokkr/agy-conversations";
    let first_row = json!({
        "step": "harness-started",
        "launch": "cold",
        "model": "gemini-4-neon",
        "transcript": {"kind": "agy-conversation", "locator": uuid, "home": home},
        "root_session": {
            "kind": "agy-conversation",
            "id": uuid,
            "harness_version": "1.5.20",
            "persistent": true,
        }
    });
    let done = json!({
        "result": "complete",
        "model": "gemini-4-neon",
        "transcript": {"kind": "agy-conversation", "locator": uuid, "home": home},
    });
    let visits = [
        Visit {
            checkpoints: vec![first_row.clone()],
            result: None,
            unresolved: false,
        },
        Visit {
            checkpoints: vec![first_row],
            result: Some(done),
            unresolved: false,
        },
    ];

    let dir = tempfile::tempdir().unwrap();
    let messages = run_engine_with_adapter(
        dir.path(),
        SeatFixture {
            adapter_name: "agy",
            adapter_json: adapter,
            model_alias: "agy-neon",
            effort: "low",
            boxed: true,
            max_attempts: 2,
        },
        &visits,
    );
    let resumes: Vec<&Value> = messages.iter().filter(|m| m["type"] == "resume").collect();
    let starts: Vec<&Value> = messages.iter().filter(|m| m["type"] == "start").collect();
    assert_eq!(starts.len(), 2, "retried once");
    assert_eq!(resumes.len(), 1, "engine offered kept root by named entry");
    assert_eq!(resumes[0]["session_ref"], uuid);

    let second_input = &starts[1]["input"];
    assert_eq!(second_input["boundary"], "namespace");
    assert_eq!(second_input["hands"], "boxed");
    assert_eq!(
        second_input["resume_context"]["owned_target"]["provider_id"],
        uuid
    );
    assert_eq!(
        assessment_keys(second_input),
        BTreeSet::from(["stream-work-site".to_string()]),
        "unnamed stream-work-site-boxed must not reach the driver: {second_input:?}"
    );
}

/// H2 (#1492): for the shipped `docs/examples/adapters/agy.json` example, the
/// assessment the engine hands the driver holds exactly its two named shapes
/// (`stream-work-site` and `stream-work-site-boxed`).
#[test]
fn shipped_agy_example_assessment_holds_exactly_its_two_named_shapes() {
    own_engine!();
    let adapter = wrapped_agy_example(|_| {});
    let input = single_visit_assessment(
        SeatFixture {
            adapter_name: "agy",
            adapter_json: adapter,
            model_alias: "agy-neon",
            effort: "low",
            boxed: false,
            max_attempts: 1,
        },
        "gemini-4-neon",
    );
    assert_eq!(
        assessment_keys(&input),
        BTreeSet::from([
            "stream-work-site".to_string(),
            "stream-work-site-boxed".to_string(),
        ])
    );
}

/// H2 (#1492): an adapter declaring no `record_kinds` (every built-in) is
/// handed its full resume assessment unchanged — including non-`supported`
/// entries that a `resume_shape`-filtered adapter would drop.
#[test]
fn builtin_adapter_without_record_kinds_hands_full_assessment_unchanged() {
    own_engine!();
    let adapter = json!({
        "provider": "codex",
        "trust_tier": "trusted",
        "egress": "contracted",
        "binary": "sh",
        "driver": ["sh", "-c", "true"],
        "models": {"codex-1": "gpt-5.4"},
        "model_flag": "--model",
        "efforts": ["high"],
        "effort_flag": "--effort",
        "tool_permissions": "unsupported",
        "mcp": "unsupported",
        "resume": {
            "work-site": {
                "status": "supported",
                "identity": {"version": "1.0.0", "applies_to": "1.0.0"},
                "classes": ["work"],
                "boundaries": ["not applicable"],
                "hands": "none",
                "evidence": {
                    "interface": "fixture",
                    "restrictions": "fixture",
                    "root": "fixture",
                    "accounting": "fixture"
                }
            },
            "gate-site": {
                "status": "unsupported",
                "identity": {"unknown": "fixture"},
                "classes": ["gate"],
                "boundaries": ["not applicable"],
                "hands": "none",
                "reason": "fixture: gates never rejoin"
            }
        }
    });
    let input = single_visit_assessment(
        SeatFixture {
            adapter_name: "codex",
            adapter_json: adapter,
            model_alias: "codex-1",
            effort: "high",
            boxed: false,
            max_attempts: 1,
        },
        "gpt-5.4",
    );
    assert_eq!(
        assessment_keys(&input),
        BTreeSet::from(["work-site".to_string(), "gate-site".to_string()])
    );
    let assessment = &input["resume_context"]["assessment"];
    assert_eq!(assessment["work-site"]["status"], "supported");
    assert_eq!(assessment["gate-site"]["status"], "unsupported");
    assert_eq!(
        assessment["gate-site"]["reason"],
        "fixture: gates never rejoin"
    );
}
