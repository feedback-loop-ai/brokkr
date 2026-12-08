//! Bounded fallback and per-invocation provenance, driven end to end
//! (decision 0016; spec AC-6, AC-7, AC-14, AC-15, AC-16).
//!
//! Fallback is deliberately narrow. An attempt that FAILS TO START —
//! structurally: `Failed`, never `Accepted`, no checkpoint — retries on
//! the next model in the chain inside decision 0006's existing attempt
//! bounds. An attempt that accepted and then failed does NOT fall back:
//! it produced work and context a different model does not inherit, so
//! it follows 0006 unchanged. That boundary is enforced by the predicate
//! rather than described in a comment, and both sides of it are run here.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The companion effort every fixture candidate is hired at (decision
/// 0035 ruling 5). These providers all declare the same three-level
/// vocabulary, so the middle one stands for "the plainest reading of
/// what this seat does": the point under test here is fallback, and an
/// effort that varied per candidate would only add noise to it.
fn efforts_for(models: &Value) -> Value {
    Value::Object(
        models
            .as_array()
            .expect("a fixture chain is an array of candidate names")
            .iter()
            .map(|model| {
                (
                    model.as_str().expect("a candidate name").to_string(),
                    json!("medium"),
                )
            })
            .collect(),
    )
}

const POLICY: &str = r#"{
  "phases": ["implement", "review", "done", "stop"],
  "initial": "implement",
  "terminal": ["done", "stop"],
  "rules": [
    {"id": "IMPL-OK", "from": "implement", "result": "complete", "next": "review",
     "reason": "Implementation complete."},
    {"id": "IMPL-PASS", "from": "implement", "result": "pass", "next": "review",
     "reason": "The panel agreed."},
    {"id": "IMPL-FAIL", "from": "implement", "result": "fail", "next": "stop",
     "severity": "hard", "reason": "The panel did not agree."},
    {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done",
     "reason": "Clean review; done."}
  ]
}"#;

struct Workspace {
    dir: tempfile::TempDir,
}

impl Workspace {
    fn new() -> Workspace {
        let ws = Workspace {
            dir: crate::brokkr_folder::inline_work_seat(POLICY),
        };
        // A provider whose binary does not exist: every attempt on it
        // fails to spawn, which satisfies the structural predicate
        // trivially — nothing accepted, nothing checkpointed.
        ws.write(
            "adapters/absent.json",
            json!({
                "provider": "absent",
                "binary": "brokkr-absent-driver",
                "driver": ["brokkr-absent-driver-that-is-not-installed"],
                "models": {"first": "absent/first"},
                "model_flag": "--model",
                "efforts": ["low", "medium", "high"],
                "effort_flag": "--effort",
                "tool_permissions": "unsupported",
                "mcp": "unsupported",
            }),
        );
        ws.write("adapters/fake.json", ws.fake_adapter("fake", "second"));
        ws
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn db(&self) -> PathBuf {
        self.path().join("forge.db")
    }

    fn write(&self, relative: &str, body: Value) {
        std::fs::write(
            self.path().join(relative),
            serde_json::to_vec_pretty(&body).unwrap(),
        )
        .unwrap();
    }

    /// An adapter backed by the scripted fake driver, serving one
    /// abstract model name. Adding a provider is a file — there is no
    /// Rust edit anywhere in this test's diff that teaches the resolver
    /// about `fake`.
    fn fake_adapter(&self, provider: &str, model: &str) -> Value {
        crate::fake_office::fake_adapter(
            provider,
            json!({model: format!("{provider}/{model}")}),
            &self.path().join("script.json"),
            &self.path().join("state"),
        )
    }

    fn script(&self, body: Value) {
        self.write("script.json", body);
    }

    fn agent(&self, name: &str, models: Value, limits: Option<Value>) {
        let mut body = json!({
            "description": "a test agent",
            "charter": "charters/work.md",
            "efforts": efforts_for(&models),
            "models": models,
        });
        if let Some(limits) = limits {
            body["limits"] = limits;
        }
        self.write(&format!("agents/{name}.json"), body);
    }

    fn bundle(&self, seats: Value) {
        self.write(
            "bundle/bundle.json",
            json!({"name": "fallback", "policy": "policy.json", "seats": seats}),
        );
    }

    /// The inline review seat every fixture shares: it references no
    /// agent, so its journal gains no provenance field at all.
    fn inline_review(&self) -> Value {
        json!({
            "results": ["clean"],
            "role": "roles/work.md",
            "driver": crate::fake_office::inline(
                self.path(),
                &self.path().join("script.json"),
                &self.path().join("state"),
            ),
        })
    }

    /// The fixture's run, every fixture adapter measured first (U9b1).
    fn run(&self) -> String {
        crate::fake_office::measure_all(self.path());
        crate::engine::run_in(self.path(), "fallback", &self.db()).0
    }

    /// The journal, as the store holds it — read by a SECOND process, so
    /// every assertion below is about journaled facts rather than about
    /// anything the running engine kept in memory.
    fn events(&self, run_id: &str) -> Vec<Value> {
        crate::engine::printed_in(
            self.path(),
            &[
                "journal",
                "export",
                "--run",
                run_id,
                "--out",
                self.path().to_str().unwrap(),
                "--db",
                self.db().to_str().unwrap(),
            ],
        );
        std::fs::read_to_string(self.path().join(format!("{run_id}.ndjson")))
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

/// AC-6: the first candidate's binary is absent, so the attempt fails to
/// start; the switch is journaled as a fact and the NEXT model in the
/// chain runs, all inside the seat's `max_attempts`.
#[test]
fn a_fail_to_start_falls_back_to_the_next_model_within_the_bound() {
    let ws = Workspace::new();
    ws.script(json!({"seats": {
        "implement": [{"behavior": "succeed", "result": {"result": "complete"}}],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }}));
    ws.agent(
        "worker",
        json!(["first", "second"]),
        Some(json!({"max_attempts": 2, "timeout_seconds": 60})),
    );
    ws.bundle(json!({
        "implement": {"results": ["complete"], "agent": "worker"},
        "review": ws.inline_review(),
    }));
    let run_id = ws.run();
    let events = ws.events(&run_id);

    let started = of_type(&events, "effect/started");
    let implement: Vec<&&Value> = started
        .iter()
        .filter(|event| event["payload"]["provenance"].is_array())
        .collect();
    assert_eq!(implement.len(), 2, "two attempts, both agent-resolved");
    assert_eq!(implement[0]["payload"]["provenance"][0]["chain_index"], 0);
    assert_eq!(implement[0]["payload"]["provenance"][0]["model"], "first");
    assert_eq!(
        implement[0]["payload"]["provenance"][0]["provider"],
        "absent"
    );
    assert_eq!(implement[0]["payload"]["provenance"][0]["agent"], "worker");
    assert!(implement[0]["payload"]["provenance"][0]["member"].is_null());
    // The switch is journaled as a fact, then the next link runs.
    assert_eq!(implement[1]["payload"]["provenance"][0]["chain_index"], 1);
    assert_eq!(implement[1]["payload"]["provenance"][0]["model"], "second");
    assert_eq!(implement[1]["payload"]["provenance"][0]["provider"], "fake");

    let failed = of_type(&events, "effect/failed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["payload"]["start_failure"], json!(true));
    assert_eq!(failed[0]["payload"]["start_failure_sites"], json!([null]));

    // The whole sequence stayed inside max_attempts: the run reached
    // review rather than parking.
    assert_eq!(of_type(&events, "run/completed").len(), 1);
    // The pinned concrete id reached the driver, not just the argv.
    let pinned: Vec<&Value> = of_type(&events, "effect/checkpointed")
        .into_iter()
        .filter(|event| event["payload"]["checkpoint"]["step"] == "model-pinned")
        .collect();
    assert_eq!(pinned[0]["payload"]["checkpoint"]["model"], "fake/second");

    // The inline review seat's events carry no provenance at all.
    let review_started: Vec<&&Value> = started
        .iter()
        .filter(|event| event["payload"]["provenance"].is_null())
        .collect();
    assert_eq!(review_started.len(), 1);
}

/// AC-6's second half: exhausting the bound parks with the last error
/// rather than walking the chain forever.
#[test]
fn exhausting_the_bound_parks_with_the_last_error() {
    let ws = Workspace::new();
    ws.script(json!({"seats": {}}));
    ws.write("adapters/absent2.json", {
        let mut second = json!({
            "provider": "absent2",
            "binary": "brokkr-absent-driver",
            "driver": ["brokkr-absent-driver-that-is-not-installed-either"],
            "models": {"third": "absent2/third"},
            "model_flag": "--model",
            "efforts": ["low", "medium", "high"],
            "effort_flag": "--effort",
            "tool_permissions": "unsupported",
            "mcp": "unsupported",
        });
        second["provider"] = json!("absent2");
        second
    });
    ws.agent(
        "worker",
        json!(["first", "third"]),
        Some(json!({"max_attempts": 2, "timeout_seconds": 60})),
    );
    ws.bundle(json!({
        "implement": {"results": ["complete"], "agent": "worker"},
        "review": ws.inline_review(),
    }));
    let run_id = ws.run();
    let events = ws.events(&run_id);
    assert_eq!(of_type(&events, "effect/started").len(), 2);
    assert_eq!(of_type(&events, "effect/failed").len(), 2);
    let parked = of_type(&events, "run/parked");
    assert_eq!(parked.len(), 1);
    let reason = parked[0]["payload"]["reason"].as_str().unwrap();
    assert!(reason.contains("failed 2 of 2 attempt(s)"), "{reason}");
    assert!(reason.contains("did not spawn"), "{reason}");
}

/// Decision 0006's 2026-10-11 addendum (#434): a refusal before the
/// session, a handshake that never reached `start`, is known not to have
/// begun, so it still descends the chain within the bound. A driver that
/// hangs in the same handshake is killed at its deadline, and what it did
/// is unknown: it parks after its one attempt, and descends nowhere.
#[test]
fn a_refusal_before_the_session_still_descends_within_its_bound() {
    for (driver, completes) in [
        (
            "read -r hello; printf '%s\\n' 'not a protocol message'",
            true,
        ),
        ("read -r hello; sleep 300", false),
    ] {
        let ws = Workspace::new();
        let mut first = ws.fake_adapter("absent", "first");
        first["driver"] = json!(["sh", "-c", driver]);
        ws.write("adapters/absent.json", first);
        let succeeds =
            |result: &str| json!([{"behavior": "succeed", "result": {"result": result}}]);
        let seats = json!({"implement": succeeds("complete"), "review": succeeds("clean")});
        ws.script(json!({ "seats": seats }));
        let timeout = crate::engine::HANG_DEADLINE_SECONDS;
        let limits = json!({"max_attempts": 2, "timeout_seconds": timeout});
        ws.agent("worker", json!(["first", "second"]), Some(limits));
        let review = ws.inline_review();
        ws.bundle(
            json!({"implement": {"results": ["complete"], "agent": "worker"}, "review": review}),
        );
        let events = ws.events(&ws.run());
        let started = of_type(&events, "effect/started");
        let models: Vec<&Value> = started
            .iter()
            .map(|event| &event["payload"]["provenance"][0]["model"])
            .collect();
        // A chain other than the one pinned prints why each attempt failed.
        let failed = of_type(&events, "effect/failed");
        let why: Vec<&Value> = failed.iter().map(|event| &event["payload"]).collect();
        if completes {
            let chain = [&json!("first"), &json!("second"), &Value::Null];
            assert_eq!(models, chain, "{why:?}");
            assert_eq!(failed.len(), 1);
            assert_eq!(failed[0]["payload"]["start_failure"], json!(true));
            assert_eq!(of_type(&events, "run/completed").len(), 1);
        } else {
            assert_eq!(models, [&json!("first")], "{why:?}");
            assert_eq!(of_type(&events, "effect/indeterminate").len(), 1);
            assert_eq!(of_type(&events, "run/parked").len(), 1);
        }
    }
}

/// AC-7 and AC-14: a driver that ACCEPTS and then fails has produced
/// work and context a different model does not inherit. It retries on
/// the SAME candidate — fallback is unreachable once `accepted` arrives,
/// by construction rather than by convention.
#[test]
fn a_mid_session_failure_does_not_fall_back() {
    if !crate::engine::require_bwrap_or_skip() {
        return;
    }
    let ws = Workspace::new();
    for (prov, model) in [("fake", "second"), ("other", "third")] {
        let mut a = ws.fake_adapter(prov, model);
        a["hands"] = json!({"workspace": ["--mcp-config", "{hands_mcp_json}"]});
        ws.write(
            &format!("adapters/{prov}.json"),
            crate::fake_office::measured(a),
        );
    }
    ws.script(json!({"seats": {
        "implement": [
            {"behavior": "fail", "error": "quota wall at turn forty"},
            {"behavior": "succeed", "result": {"result": "complete"}},
        ],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }}));
    ws.agent(
        "worker",
        json!(["second", "third"]),
        Some(json!({"max_attempts": 2, "timeout_seconds": 60})),
    );
    let mut worker: Value = serde_json::from_str(
        &std::fs::read_to_string(ws.dir.path().join("agents/worker.json")).unwrap(),
    )
    .unwrap();
    worker["hands"] = json!({"kind": "workspace", "network": false});
    ws.write("agents/worker.json", worker);
    ws.bundle(json!({
        "implement": {"results": ["complete"], "agent": "worker"},
        "review": ws.inline_review(),
    }));
    let beside = tempfile::tempdir().unwrap();
    let (bundle, db) = (ws.path().join("bundle"), ws.db());
    let out = crate::engine::brokkr_in(
        ws.path(),
        &[
            "run",
            "--bundle",
            bundle.to_str().unwrap(),
            "--feature",
            "fallback",
            "--db",
            db.to_str().unwrap(),
        ],
    )
    .env("HOME", crate::engine::home_in(beside.path()))
    .env("TMPDIR", beside.path())
    .output()
    .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let run_id = stderr
        .lines()
        .find_map(|line| line.strip_prefix("run started: "))
        .unwrap_or_else(|| panic!("run id on stderr: {stderr}"))
        .trim()
        .to_string();
    let events = ws.events(&run_id);

    let attempts: Vec<&Value> = of_type(&events, "effect/started")
        .into_iter()
        .filter(|event| event["payload"]["provenance"].is_array())
        .collect();
    assert_eq!(attempts.len(), 2);
    for attempt in &attempts {
        assert_eq!(
            attempt["payload"]["provenance"][0]["chain_index"], 0,
            "a mid-session failure never advances the chain"
        );
        assert_eq!(attempt["payload"]["provenance"][0]["model"], "second");
    }
    let failed = of_type(&events, "effect/failed");
    assert_eq!(failed.len(), 1);
    assert!(
        failed[0]["payload"].get("start_failure").is_none(),
        "an accepted-then-failed attempt is not a fail-to-start"
    );
    assert_eq!(of_type(&events, "run/completed").len(), 1);
}

/// AC-16: provenance is per driver INVOCATION, not per attempt. A panel
/// of two members on two providers produces two records inside one
/// attempt, and each site walks its own chain index.
#[test]
fn a_two_provider_panel_produces_two_records_in_one_attempt() {
    let ws = Workspace::new();
    ws.write("adapters/fake.json", ws.fake_adapter("fake", "second"));
    ws.write("adapters/other.json", ws.fake_adapter("other", "third"));
    ws.script(json!({"seats": {
        "implement:a": [{"behavior": "succeed", "result": {"result": "pass"}}],
        "implement:b": [{"behavior": "succeed", "result": {"result": "pass"}}],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }}));
    ws.agent("left", json!(["second"]), None);
    ws.agent("right", json!(["third"]), None);
    ws.bundle(json!({
        "implement": {
            "results": ["complete", "pass", "fail"],
            "aggregate": "unanimous-pass",
            "panel": {"a": {"agent": "left"}, "b": {"agent": "right"}},
        },
        "review": ws.inline_review(),
    }));
    let run_id = ws.run();
    let events = ws.events(&run_id);
    let started = of_type(&events, "effect/started");
    let provenance = started
        .iter()
        .find_map(|event| event["payload"]["provenance"].as_array())
        .expect("the panel attempt carries provenance");
    assert_eq!(
        provenance.len(),
        2,
        "one record per invocation, not per attempt"
    );
    assert_eq!(provenance[0]["member"], "a");
    assert_eq!(provenance[0]["agent"], "left");
    assert_eq!(provenance[0]["provider"], "fake");
    assert_eq!(provenance[1]["member"], "b");
    assert_eq!(provenance[1]["agent"], "right");
    assert_eq!(provenance[1]["provider"], "other");
}

/// AC-16's sequence half plus the proof that the library is an OPTION:
/// one seat spans an agent-resolved step and an inline `exec` step, and
/// the readout reports them separately rather than as one label.
#[test]
fn a_sequence_reports_its_agent_step_and_its_inline_step_separately() {
    let ws = Workspace::new();
    ws.script(json!({"seats": {
        "implement:think": [{"behavior": "succeed", "result": {"result": "ok"}}],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }}));
    ws.agent("thinker", json!(["second"]), None);
    std::fs::write(
        ws.path().join("bundle/check.sh"),
        "#!/bin/sh\nprintf '%s' '{\"result\":\"complete\"}' > \"$1\"\n",
    )
    .unwrap();
    ws.bundle(json!({
        "implement": {
            "results": ["complete", "pass", "fail"],
            "limits": {"max_attempts": 1, "timeout_seconds": 60},
            "sequence": [
                {"name": "think", "results": ["complete", "broken"], "agent": "thinker"},
                {"name": "check", "role": "roles/work.md",
                 "driver": {"command": crate::built_argv!([
                     "driver", "exec", "--", "sh", "./check.sh", "{result_path}",
                 ])}},
            ],
        },
        "review": ws.inline_review(),
    }));
    let run_id = ws.run();
    let events = ws.events(&run_id);
    let provenance = of_type(&events, "effect/started")
        .iter()
        .find_map(|event| event["payload"]["provenance"].as_array().cloned())
        .expect("the sequence attempt carries provenance");
    // Exactly one record: the inline `exec` step contributes none,
    // because it names no agent and the machine does not invent one for it.
    assert_eq!(provenance.len(), 1);
    assert_eq!(provenance[0]["member"], "think");
    assert_eq!(provenance[0]["agent"], "thinker");
}

/// #372: a seat whose charter is gone by the time it runs refuses to
/// start, and the journal records the refusal as a failure to start with
/// the path in the error. The first seat deletes the second's charter
/// after compile admitted it; the claude binary is pinned to one that does
/// not exist, so no provider can run whatever the driver decides.
#[test]
fn a_seat_whose_charter_is_gone_is_journaled_as_a_failure_to_start() {
    let ws = Workspace::new();
    ws.script(json!({"seats": {}}));
    let charter = ws.path().join("agents/charters/review.md");
    std::fs::write(&charter, "# review\n").unwrap();
    ws.write(
        "adapters/claude.json",
        json!({
            "provider": "claude",
            "binary": crate::built::bare_path(),
            "driver": IntoIterator::into_iter([
                "env", "BROKKR_CLAUDE_BIN=brokkr-claude-that-is-not-installed",
            ])
                .map(str::to_owned)
                .chain(crate::built_argv!(["driver", "claude", "--"]))
                .collect::<Vec<_>>(),
            "models": {"reviewer-model": "claude/reviewer"},
            "model_flag": "--model",
            "efforts": ["low", "medium", "high"],
            "effort_flag": "--effort",
            "tool_permissions": "unsupported",
            "mcp": "unsupported",
        }),
    );
    ws.write(
        "agents/reviewer.json",
        json!({
            "description": "a reviewer whose charter goes missing",
            "charter": "charters/review.md",
            "efforts": {"reviewer-model": "medium"},
            "models": ["reviewer-model"],
            "limits": {"max_attempts": 1, "timeout_seconds": 60},
        }),
    );
    std::fs::write(
        ws.path().join("bundle/unlink.sh"),
        "#!/bin/sh\nrm \"$1\"\nout=$(sed -n 's|^    \\(/.*\\.json\\)$|\\1|p' \"$2\" | head -n 1)\n\
         printf '%s' '{\"result\":\"complete\"}' > \"$out\"\n",
    )
    .unwrap();
    ws.bundle(json!({
        "implement": {"results": ["complete"], "driver": {"command": crate::built_argv!([
            "driver", "exec", "--", "sh", "./unlink.sh",
            charter.to_string_lossy().as_ref(), "{prompt_file}",
        ])}},
        "review": {"results": ["clean"], "agent": "reviewer"},
    }));
    let run_id = ws.run();
    let events = ws.events(&run_id);
    assert!(!charter.exists(), "the first seat removed the charter");
    let failed = of_type(&events, "effect/failed");
    assert_eq!(failed.len(), 1, "{events:#?}");
    assert_eq!(
        failed[0]["payload"]["start_failure"],
        json!(true),
        "{events:#?}"
    );
    assert_eq!(failed[0]["payload"]["start_failure_sites"], json!([null]));
    // Decision 0066 ruling 5 (merged with #372): the charter is part of
    // the bundle's identity, so the dispatch door refuses the seat before
    // the adapter's own unreadable-charter refusal is reached, naming the
    // charter by its library path. It is still a failure to start.
    assert_eq!(
        failed[0]["payload"]["error"],
        "driver did not spawn: dispatch refused: a charter of agent 'reviewer' moved since \
         the compile (missing: review.md); what a seat is told must be the bytes the \
         bundle's identity names (decision 0066 ruling 5)"
    );
}

/// A sequence STEP that ran and failed before accepting is a
/// fail-to-start too, and it advances that step's own chain index — not
/// the whole seat's. The scripted driver writes a non-protocol line, so
/// the attempt fails with nothing accepted and nothing checkpointed:
/// the predicate holds without anyone reading stderr.
#[test]
fn a_sequence_step_that_never_accepts_advances_its_own_chain_index() {
    let ws = Workspace::new();
    // A driver that RUNS and then refuses the handshake: it never sends
    // `accepted` and never checkpoints, so the structural predicate holds
    // without anyone reading its stderr.
    ws.write(
        "adapters/rude.json",
        json!({
            "provider": "rude",
            "binary": "sh",
            "driver": ["sh", "-c", "read -r line; printf '%s\n' 'not a protocol message'"],
            "models": {"rude-model": "rude/1"},
            "model_flag": "--model",
            "efforts": ["low", "medium", "high"],
            "effort_flag": "--effort",
            "tool_permissions": "unsupported",
            "mcp": "unsupported",
        }),
    );
    ws.write("adapters/other.json", ws.fake_adapter("other", "third"));
    ws.script(json!({"seats": {
        "implement:think": [{"behavior": "succeed", "result": {"result": "complete"}}],
        "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
    }}));
    ws.agent("thinker", json!(["rude-model", "third"]), None);
    ws.bundle(json!({
        "implement": {
            "results": ["complete", "pass", "fail"],
            "limits": {"max_attempts": 2, "timeout_seconds": 60},
            "sequence": [
                {"name": "think", "results": ["complete", "broken"], "agent": "thinker"},
                {"name": "echo", "role": "roles/work.md", "driver": crate::fake_office::inline(
                    ws.path(), &ws.path().join("script.json"), &ws.path().join("state"))},
            ],
        },
        "review": ws.inline_review(),
    }));
    let run_id = ws.run();
    let events = ws.events(&run_id);

    let failed = of_type(&events, "effect/failed");
    assert_eq!(failed[0]["payload"]["start_failure"], json!(true));
    assert_eq!(
        failed[0]["payload"]["start_failure_sites"],
        json!(["think"]),
        "the STEP is what failed to start, and it is named"
    );
    let attempts: Vec<&Value> = of_type(&events, "effect/started")
        .into_iter()
        .filter(|event| event["payload"]["provenance"].is_array())
        .collect();
    assert_eq!(attempts[0]["payload"]["provenance"][0]["chain_index"], 0);
    assert_eq!(attempts[1]["payload"]["provenance"][0]["chain_index"], 1);
    assert_eq!(attempts[1]["payload"]["provenance"][0]["model"], "third");
}
