//! Compiling adapters seals their distinct `measured_on.version` values into
//! `SealedIsolation.measured_versions`, and seals none when an adapter declares
//! no shapes (#1240).

use std::path::Path;

use brokkr_core::realms::Boundary;
use brokkr_runtime::bundle::{Bundle, SeatClass};
use brokkr_runtime::engine::{sealed_isolation, serving_inputs};
use serde_json::{json, Value};

fn write_json(root: &Path, rel: &str, value: &Value) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn write_text(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

fn synthetic_shape(harness: &str, invocation: &str, hands: &str, version: &str) -> Value {
    let host = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let unprobed = json!({"unmeasured": "synthetic fixture"});
    json!({
        "invocation": invocation,
        "hands": hands,
        "measured_on": {"harness": harness, "binary": harness, "version": version, "host": host},
        "ambient": {"measured": "synthetic"},
        "native_write": unprobed,
        "store_read": unprobed,
        "process_read": unprobed
    })
}

fn write_measured_fixture(root: &Path) {
    // Adapter 1 (claude): shapes of two distinct versions (and one duplicate).
    let mut claude: Value =
        serde_json::from_str(include_str!("../../../adapters/claude.json")).unwrap();
    claude["mcp"] = json!({
        "carriage": {"measured": "synthetic"},
        "shapes": [
            synthetic_shape("claude", "cold", "none", "2.1.308"),
            synthetic_shape("claude", "replacement", "none", "2.1.287"),
            synthetic_shape("claude", "cold", "boxed", "2.1.287")
        ]
    });
    claude["resume"] = json!({});
    write_json(root, "adapters/claude.json", &claude);

    // Adapter 2 (codex): shapes of a single different version.
    let mut codex: Value =
        serde_json::from_str(include_str!("../../../adapters/codex.json")).unwrap();
    codex["mcp"] = json!({
        "carriage": {"measured": "synthetic"},
        "shapes": [
            synthetic_shape("codex", "cold", "none", "0.164.0"),
            synthetic_shape("codex", "replacement", "none", "0.164.0")
        ]
    });
    codex["resume"] = json!({});
    write_json(root, "adapters/codex.json", &codex);

    // Adapter 3 (exec): inapplicable MCP — declares no shapes.
    write_text(
        root,
        "adapters/exec.json",
        include_str!("../../../adapters/exec.json"),
    );

    write_json(
        root,
        "agents/worker.json",
        &json!({
            "description": "worker fixture",
            "charter": "charters/worker.md",
            "models": ["opus", "astra"],
            "efforts": {"opus": "high", "astra": "high"}
        }),
    );
    write_text(root, "agents/charters/worker.md", "# worker\n");

    write_json(
        root,
        "recipe/policy.json",
        &json!({
            "schema": "forge.phase-machine/v2",
            "description": "synthetic policy",
            "phases": ["implement", "verify", "review", "done", "stop"],
            "initial": "implement",
            "terminal": ["done", "stop"],
            "shippable_from": ["review"],
            "rules": [
                {"id": "I-OK", "from": "implement", "result": "complete", "next": "verify", "severity": "normal", "reason": "ok"},
                {"id": "I-BAD", "from": "implement", "result": "broken", "next": "stop", "severity": "hard", "reason": "bad"},
                {"id": "V-OK", "from": "verify", "result": "pass", "next": "review", "severity": "normal", "reason": "ok"},
                {"id": "V-BAD", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "bad"},
                {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "severity": "normal", "reason": "ok"},
                {"id": "R-BAD", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "bad"}
            ]
        }),
    );
    write_json(
        root,
        "recipe/bundle.json",
        &json!({
            "name": "version-seal",
            "description": "synthetic version-sealing bundle",
            "cost": "low",
            "policy": "policy.json",
            "seats": {
                "implement": {"results": ["complete", "broken"], "class": "work", "agent": "worker"},
                "verify": {
                    "results": ["pass", "fail"],
                    "class": "work",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "/bin/true"]}
                },
                "review": {"results": ["clean", "residual"], "class": "gate", "agent": "worker"}
            }
        }),
    );
}

#[test]
fn compile_seals_distinct_measured_versions_from_adapter_shapes_and_none_when_absent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_measured_fixture(root);

    let bundle = Bundle::compile_with(
        &root.join("recipe"),
        &root.join("agents"),
        &root.join("adapters"),
    )
    .expect("bundle compiles");

    let work_facts = bundle.sites.get("implement").expect("implement site");
    assert_eq!(work_facts.chain.len(), 2);

    // Primary candidate (claude with shapes of 2.1.308 and 2.1.287) seals both,
    // distinct and sorted.
    let claude_link = &work_facts.chain[0];
    let claude_iso =
        sealed_isolation(Some(claude_link), Some(work_facts)).expect("claude isolation");
    assert_eq!(claude_iso.measured_versions, vec!["2.1.287", "2.1.308"]);
    let claude_serving = serving_inputs(
        Some(claude_link),
        Some(work_facts),
        Some(SeatClass::Work),
        Boundary::Open,
    )
    .expect("claude serving");
    assert_eq!(
        claude_serving.isolation.measured_versions,
        vec!["2.1.287", "2.1.308"]
    );

    // Fallback candidate (codex) seals its own version, never borrowing claude's.
    let codex_link = &work_facts.chain[1];
    let codex_iso = sealed_isolation(Some(codex_link), Some(work_facts)).expect("codex isolation");
    assert_eq!(codex_iso.measured_versions, vec!["0.164.0"]);

    // Exec site (inapplicable MCP) seals none.
    let verify_facts = bundle.sites.get("verify").expect("verify site");
    let verify_iso = sealed_isolation(None, Some(verify_facts)).expect("verify isolation");
    assert!(verify_iso.measured_versions.is_empty());

    // Shipped recipes/self also seals its adapters' distinct measured versions.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let shipped = Bundle::compile_with(
        &repo.join("recipes/self"),
        &repo.join("agents"),
        &repo.join("adapters"),
    )
    .expect("recipes/self compiles");
    let impl_facts = shipped.sites.get("implement").expect("implement site");
    let first = &impl_facts.chain[0];
    let first_iso = sealed_isolation(Some(first), Some(impl_facts)).expect("first isolation");
    assert!(
        !first_iso.measured_versions.is_empty(),
        "shipped model adapter must seal its measured versions"
    );
}
