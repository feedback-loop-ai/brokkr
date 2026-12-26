//! Compile-time admission of Claude gates under the `harness` boundary (#920).

use std::path::{Path, PathBuf};

use brokkr_core::realms::Boundary;
use brokkr_runtime::bundle::{Bundle, CompileError};
use serde_json::{json, Value};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct HarnessFixture {
    dir: tempfile::TempDir,
}

impl HarnessFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for sub in [
            "bundle/roles",
            "bundle/scripts",
            "agents/charters",
            "adapters",
        ] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        std::fs::write(root.join("bundle/roles/reviewer.md"), "# reviewer\n").unwrap();
        std::fs::write(root.join("bundle/scripts/gate.sh"), "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(root.join("agents/charters/reviewer.md"), "# reviewer\n").unwrap();
        for adapter in ["claude.json", "codex.json", "exec.json"] {
            std::fs::copy(
                workspace_root().join("adapters").join(adapter),
                root.join("adapters").join(adapter),
            )
            .unwrap();
        }
        Self { dir }
    }

    fn write_json(&self, rel: &str, value: &Value) {
        std::fs::write(
            self.dir.path().join(rel),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }

    fn edit_claude_adapter(&self, edit: impl FnOnce(&mut Value)) {
        let path = self.dir.path().join("adapters/claude.json");
        let mut adapter: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        edit(&mut adapter);
        std::fs::write(&path, serde_json::to_vec_pretty(&adapter).unwrap()).unwrap();
    }

    fn compile(&self, review: Value, boundary: Boundary) -> Result<Bundle, CompileError> {
        let policy = json!({
            "phases": ["work", "review", "done", "stop"],
            "initial": "work",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "W", "from": "work", "result": "complete", "next": "review", "reason": "work"},
                {"id": "R1", "from": "review", "result": "clean", "next": "done", "reason": "done"},
                {"id": "R2", "from": "review", "result": "residual", "next": "stop", "reason": "residual"},
                {"id": "R3", "from": "review", "result": "security-hold", "next": "stop", "reason": "hold"}
            ]
        });
        let config = json!({
            "name": "harness-gate-fixture",
            "policy": "policy.json",
            "seats": {
                "work": {
                    "role": "roles/reviewer.md",
                    "results": ["complete"],
                    "class": "work",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}
                },
                "review": review
            }
        });
        self.write_json("bundle/policy.json", &policy);
        self.write_json("bundle/bundle.json", &config);
        Bundle::compile_under(
            &self.dir.path().join("bundle"),
            &self.dir.path().join("agents"),
            &self.dir.path().join("adapters"),
            boundary,
        )
    }
}

fn inline_claude_seat(class: &str, tools: Option<Value>) -> Value {
    let mut seat = json!({
        "role": "roles/reviewer.md",
        "results": ["clean"],
        "class": class,
        "driver": {
            "command": [
                "{brokkr}", "driver", "claude", "--",
                "--model", "claude-opus-5-5", "--effort", "high"
            ]
        }
    });
    if let Some(tools) = tools {
        seat["tools"] = tools;
    }
    seat
}

#[test]
fn inline_claude_gate_without_write_permission_is_refused_under_harness() {
    let fixture = HarnessFixture::new();
    let refusal = fixture
        .compile(inline_claude_seat("gate", None), Boundary::Harness)
        .expect_err("bare inline claude gate under harness has no result delivery door")
        .to_string();
    assert_eq!(
        refusal,
        "bundle: seat 'review' is an inline 'claude' gate under the `harness` boundary with no \
         hands and no composed write permission or result delivery door (provider 'claude' \
         declares no `hands.harness.gate` fragment); headless 'claude' runs in its default \
         permission mode and cannot write the result file. Seat it through an agent, declare \
         `tools.allow` so the adapter's permission template is composed, switch to a harness with \
         a measured `hands.harness.gate` fragment, or run the realm under a boxed boundary \
         (decision 0046 ruling 4)"
    );

    // Non-gate work seats, non-harness boundaries, and inline pinned exec gates stay admitted.
    fixture
        .compile(inline_claude_seat("work", None), Boundary::Harness)
        .expect("work seat is not subject to the gate refusal");
    fixture
        .compile(inline_claude_seat("gate", None), Boundary::Namespace)
        .expect("namespace boundary is unchanged");
    fixture
        .compile(inline_claude_seat("gate", None), Boundary::Open)
        .expect("open boundary is unchanged");
    fixture
        .compile(
            json!({
                "role": "roles/reviewer.md",
                "results": ["clean"],
                "class": "gate",
                "hands": {"kind": "workspace", "network": false, "binds": []},
                "driver": {"command": ["{brokkr}", "driver", "exec", "--", "sh", "./scripts/gate.sh"]}
            }),
            Boundary::Harness,
        )
        .expect("pinned inline exec gate has no permission-mode grammar");
}

#[test]
fn inline_claude_gate_refusal_reports_measured_gap_and_unlowered_fragment() {
    let fixture = HarnessFixture::new();
    fixture.edit_claude_adapter(|adapter| {
        adapter["hands"]["harness"] = json!({
            "gate": {"unsupported": "claude 2.1.312 refuses Write without permission"}
        });
    });
    let with_gap = fixture
        .compile(inline_claude_seat("gate", None), Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert!(
        with_gap.contains(
            "provider 'claude' declares no `hands.harness.gate` fragment (claude 2.1.312 refuses \
             Write without permission)"
        ),
        "{with_gap}"
    );

    fixture.edit_claude_adapter(|adapter| {
        adapter["hands"]["harness"] = json!({
            "gate": ["--permission-mode", "plan"]
        });
    });
    let unlowered = fixture
        .compile(inline_claude_seat("gate", None), Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert!(
        unlowered.contains(
            "the engine does not lower `hands.harness.gate` onto an inline 'claude' command"
        ),
        "{unlowered}"
    );
}

#[test]
fn inline_claude_gate_in_panel_and_sequence_names_the_nested_site() {
    let fixture = HarnessFixture::new();
    let panel = json!({
        "results": ["clean", "residual", "security-hold"],
        "aggregate": "review-panel",
        "panel": {
            "a": {
                "role": "roles/reviewer.md",
                "class": "gate",
                "driver": {
                    "command": [
                        "{brokkr}", "driver", "claude", "--",
                        "--model", "claude-opus-5-5", "--effort", "high"
                    ]
                }
            },
            "b": {
                "role": "roles/reviewer.md",
                "class": "gate",
                "tools": {"allow": ["git"]},
                "driver": {
                    "command": [
                        "{brokkr}", "driver", "claude", "--",
                        "--model", "claude-opus-5-5", "--effort", "high"
                    ]
                }
            }
        }
    });
    let panel_err = fixture
        .compile(panel, Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert!(
        panel_err
            .contains("seat 'review:a' is an inline 'claude' gate under the `harness` boundary"),
        "{panel_err}"
    );

    let sequence = json!({
        "results": ["clean"],
        "sequence": [
            {
                "name": "prep",
                "results": ["clean"],
                "role": "roles/reviewer.md",
                "class": "work",
                "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}
            },
            {
                "name": "judge",
                "role": "roles/reviewer.md",
                "class": "gate",
                "driver": {
                    "command": [
                        "{brokkr}", "driver", "claude", "--",
                        "--model", "claude-opus-5-5", "--effort", "high"
                    ]
                }
            }
        ]
    });
    let seq_err = fixture
        .compile(sequence, Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert!(
        seq_err.contains(
            "seat 'review:judge' is an inline 'claude' gate under the `harness` boundary"
        ),
        "{seq_err}"
    );
}

#[test]
fn inline_claude_gate_with_tools_allow_requires_write_granting_template() {
    let fixture = HarnessFixture::new();
    let allow = Some(json!({"allow": ["git"]}));
    fixture
        .compile(inline_claude_seat("gate", allow.clone()), Boundary::Harness)
        .expect("shipped claude adapter composes --permission-mode acceptEdits");

    // Inline Codex gate with read-only sandbox keeps compiling under harness.
    let codex_gate = json!({
        "role": "roles/reviewer.md",
        "results": ["clean"],
        "class": "gate",
        "tools": {"sandbox": "read-only"},
        "driver": {
            "command": [
                "{brokkr}", "driver", "codex", "--",
                "--model", "gpt-6.2-sol", "--effort", "high"
            ]
        }
    });
    fixture
        .compile(codex_gate, Boundary::Harness)
        .expect("inline codex gate lowers onto hands.harness.gate");

    for (label, driver) in [
        (
            "empty template",
            json!(["{brokkr}", "driver", "claude", "--"]),
        ),
        (
            "non-write mode",
            json!([
                "{brokkr}",
                "driver",
                "claude",
                "--",
                "--permission-mode",
                "plan"
            ]),
        ),
        (
            "non-permission flag",
            json!(["{brokkr}", "driver", "claude", "--", "--verbose"]),
        ),
        (
            "malformed template",
            json!(["{brokkr}", "driver", "claude", "--", "--permission-mode"]),
        ),
    ] {
        fixture.edit_claude_adapter(|adapter| {
            adapter["driver"] = driver;
        });
        let err = fixture
            .compile(inline_claude_seat("gate", allow.clone()), Boundary::Harness)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("seat 'review' is an inline 'claude' gate under the `harness` boundary"),
            "{label}: {err}"
        );
    }

    fixture.edit_claude_adapter(|adapter| {
        adapter["driver"] = json!([
            "{brokkr}",
            "driver",
            "claude",
            "--",
            "--permission-mode=acceptEdits"
        ]);
    });
    fixture
        .compile(inline_claude_seat("gate", allow), Boundary::Harness)
        .expect("acceptEdits grants headless write");
}

/// The final launch check admits `acceptEdits` alone in a permission template
/// (`native_controls`, and `final_check::tests::plans`), so a gate that
/// composes `bypassPermissions` is refused at compile, not at launch (#1788).
#[test]
fn a_gate_composing_bypass_permissions_is_refused_at_compile() {
    let fixture = HarnessFixture::new();
    fixture.write_json(
        "agents/reviewer.json",
        &json!({
            "description": "unboxed reviewer",
            "charter": "charters/reviewer.md",
            "models": ["sol", "opus"],
            "efforts": {"sol": "high", "opus": "high"},
            "limits": {"max_attempts": 2, "timeout_seconds": 60}
        }),
    );
    let inline = inline_claude_seat("gate", Some(json!({"allow": ["git"]})));
    let agent = json!({"agent": "reviewer", "class": "gate", "results": ["clean"]});
    let refusal = |site: &str| {
        format!(
            "bundle: seat {site} composes `--permission-mode bypassPermissions` from the \
             'claude' adapter's driver template, which every launch refuses. Set the template's \
             mode to `acceptEdits`, the one permission mode a launch admits (decision 0046 \
             ruling 4)"
        )
    };
    for modes in [
        vec!["--permission-mode", "bypassPermissions"],
        vec!["--permission-mode=bypassPermissions"],
    ] {
        fixture.edit_claude_adapter(|adapter| {
            let mut driver = vec!["{brokkr}", "driver", "claude", "--"];
            driver.extend(&modes);
            adapter["driver"] = json!(driver);
        });
        for (seat, site) in [(&inline, "'review'"), (&agent, "'review' gate link 2")] {
            let err = fixture
                .compile(seat.clone(), Boundary::Harness)
                .expect_err("bypassPermissions can never launch")
                .to_string();
            assert_eq!(err, refusal(site), "{modes:?}");
        }
    }
}

#[test]
fn agent_claude_gate_without_hands_requires_write_granting_driver_template() {
    let fixture = HarnessFixture::new();
    fixture.write_json(
        "agents/reviewer.json",
        &json!({
            "description": "unboxed reviewer",
            "charter": "charters/reviewer.md",
            "models": ["sol", "opus"],
            "efforts": {"sol": "high", "opus": "high"},
            "limits": {"max_attempts": 2, "timeout_seconds": 60}
        }),
    );
    let agent_seat = json!({
        "agent": "reviewer",
        "class": "gate",
        "results": ["clean"]
    });
    fixture
        .compile(agent_seat.clone(), Boundary::Harness)
        .expect("shipped claude driver composes acceptEdits");

    // Untemplated claude adapter on link 2 (behind codex link 1) without a measured gap.
    fixture.edit_claude_adapter(|adapter| {
        adapter["driver"] = json!(["{brokkr}", "driver", "claude", "--"]);
    });
    let no_gap = fixture
        .compile(agent_seat.clone(), Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert!(
        no_gap.contains(
            "seat 'review' gate link 2 resolves to provider 'claude' under the `harness` \
             boundary, whose driver template grants no headless write permission and declares no \
             `hands.harness.gate` fragment;"
        ),
        "{no_gap}"
    );

    // Same refusal with a measured gap reason.
    fixture.edit_claude_adapter(|adapter| {
        adapter["hands"]["harness"] = json!({
            "gate": {"unsupported": "no headless write door"}
        });
    });
    let err = fixture
        .compile(agent_seat.clone(), Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "bundle: seat 'review' gate link 2 resolves to provider 'claude' under the `harness` \
         boundary, whose driver template grants no headless write permission and declares no \
         `hands.harness.gate` fragment (no headless write door); headless 'claude' runs in its \
         default permission mode and cannot write the result file. Configure a permission \
         template on the adapter, declare hands on a harness with a measured `hands.harness.gate` \
         fragment, or run the realm under a boxed boundary (decision 0046 ruling 4)"
    );

    // Even if hands.harness.gate is declared, a hands-free agent seat does not invoke it.
    fixture.edit_claude_adapter(|adapter| {
        adapter["hands"]["harness"] = json!({
            "gate": ["--permission-mode", "plan"]
        });
    });
    let err = fixture
        .compile(agent_seat, Boundary::Harness)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("and this seat declares no hands to invoke `hands.harness.gate`"),
        "{err}"
    );
}

#[test]
fn agent_gate_with_hands_or_opaque_driver_passes_harness_gate_check() {
    let fixture = HarnessFixture::new();
    // A hands gate on Codex compiles (hits the agent_hands early return).
    fixture.write_json(
        "agents/codex-boxed.json",
        &json!({
            "description": "codex harness reviewer",
            "charter": "charters/reviewer.md",
            "models": ["sol"],
            "efforts": {"sol": "high"},
            "hands": {"kind": "workspace", "network": false, "binds": []},
            "limits": {"max_attempts": 2, "timeout_seconds": 60}
        }),
    );
    fixture
        .compile(
            json!({"agent": "codex-boxed", "class": "gate", "results": ["clean"]}),
            Boundary::Harness,
        )
        .expect("codex hands gate declares hands.harness.gate");

    // An opaque custom trusted driver (no `{brokkr} driver <kind>` dispatch) is untouched.
    fixture.write_json(
        "adapters/custom.json",
        &json!({
            "provider": "custom",
            "trust_tier": "trusted",
            "egress": "contracted",
            "binary": "custom-judge",
            "driver": ["custom-judge", "--"],
            "models": {"judge": "custom-1"},
            "judges": ["judge"],
            "model_flag": "--model",
            "efforts": ["high"],
            "effort_flag": "--effort",
            "tool_permissions": "unsupported",
            "mcp": "unsupported",
            "hands": "unsupported"
        }),
    );
    fixture.write_json(
        "agents/custom-reviewer.json",
        &json!({
            "description": "custom reviewer",
            "charter": "charters/reviewer.md",
            "models": ["judge"],
            "efforts": {"judge": "high"},
            "limits": {"max_attempts": 2, "timeout_seconds": 60}
        }),
    );
    let custom_err = fixture
        .compile(
            json!({"agent": "custom-reviewer", "class": "gate", "results": ["clean"]}),
            Boundary::Harness,
        )
        .expect_err("reaches the later MCP isolation check after passing harness_gate");
    assert!(
        matches!(custom_err, CompileError::Capability(ref msg) if msg.contains("strict MCP")),
        "expected later MCP refusal, got: {custom_err}"
    );
}
