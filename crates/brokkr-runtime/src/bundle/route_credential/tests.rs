//! Compile-time route-credential recording proofs (decision 0012's
//! 2026-11-30 addendum, #1461 item 5, R1–R2).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;
use crate::bundle::{Bundle, CompileError, ExecutableBody, Invocation};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Write a fixture adapters + agents library under `dir` derived from the
/// shipped `adapters/dsh.json` and `adapters/claude.json`, with customisable
/// `dsh` `credentials`.
fn write_library(dir: &Path, credentials: Value) -> (PathBuf, PathBuf) {
    let adapters = dir.join("adapters");
    let agents = dir.join("agents");
    std::fs::create_dir_all(&adapters).unwrap();
    std::fs::create_dir_all(agents.join("roles")).unwrap();
    std::fs::write(agents.join("roles/worker.md"), "# worker\n").unwrap();

    let mut dsh: Value = serde_json::from_str(
        &std::fs::read_to_string(repo_root().join("adapters/dsh.json")).unwrap(),
    )
    .unwrap();
    dsh["credentials"] = credentials;
    dsh["models"]["unlisted-route"] = json!("other/model-1");
    std::fs::write(
        adapters.join("dsh.json"),
        serde_json::to_string_pretty(&dsh).unwrap(),
    )
    .unwrap();
    std::fs::copy(
        repo_root().join("adapters/claude.json"),
        adapters.join("claude.json"),
    )
    .unwrap();

    let write_agent = |name: &str, models: Value, efforts: Value, hands: bool| {
        let mut def = json!({
            "description": name,
            "charter": "roles/worker.md",
            "models": models,
            "efforts": efforts,
        });
        if hands {
            def["hands"] = json!({"kind": "workspace"});
        }
        std::fs::write(
            agents.join(format!("{name}.json")),
            serde_json::to_string_pretty(&def).unwrap(),
        )
        .unwrap();
    };
    write_agent(
        "dash-worker",
        json!(["qwen4-max"]),
        json!({"qwen4-max": "high"}),
        false,
    );
    write_agent(
        "dash-hands",
        json!(["qwen4-max"]),
        json!({"qwen4-max": "high"}),
        true,
    );
    write_agent("bare-worker", json!(["pro"]), json!({"pro": "high"}), false);
    write_agent(
        "unlisted-worker",
        json!(["unlisted-route"]),
        json!({"unlisted-route": "high"}),
        false,
    );
    write_agent(
        "claude-worker",
        json!(["sonnet"]),
        json!({"sonnet": "high"}),
        false,
    );
    write_agent(
        "fallback-worker",
        json!(["qwen4-max", "pro", "sonnet"]),
        json!({"qwen4-max": "high", "pro": "high", "sonnet": "high"}),
        false,
    );
    write_agent(
        "spark-worker",
        json!(["spark-flash"]),
        json!({"spark-flash": "high"}),
        false,
    );
    write_agent(
        "spark-hands",
        json!(["spark-flash"]),
        json!({"spark-flash": "high"}),
        true,
    );

    (agents, adapters)
}

fn default_credentials() -> Value {
    json!({
        "dashscope": "DASHSCOPE_API_KEY",
        "deepseek-official": "DEEPSEEK_API_KEY",
        "spark": "SPARK_API_KEY"
    })
}

fn write_bundle(dir: &Path, work: Value) -> PathBuf {
    let bundle = dir.join("bundle");
    std::fs::create_dir_all(bundle.join("roles")).unwrap();
    let mut policy: Value =
        serde_json::from_str(crate::bundle::secret_binding_tests::POLICY).unwrap();
    let rules = policy["rules"].as_array_mut().unwrap();
    rules.push(json!({"id": "W-PASS", "from": "work", "result": "pass", "next": "review", "reason": "pass"}));
    rules.push(
        json!({"id": "W-FAIL", "from": "work", "result": "fail", "next": "work", "reason": "fail"}),
    );
    std::fs::write(bundle.join("policy.json"), policy.to_string()).unwrap();
    std::fs::write(bundle.join("roles/role.md"), "# role\n").unwrap();
    let config = json!({
        "name": "route-cred-proof",
        "policy": "policy.json",
        "seats": {
            "work": work,
            "review": {
                "role": "roles/role.md",
                "results": ["clean"],
                "driver": {"command": ["true"]}
            }
        }
    });
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_string_pretty(&config).unwrap(),
    )
    .unwrap();
    bundle
}

fn compile(dir: &Path, work: Value, credentials: Value) -> Result<Bundle, CompileError> {
    let (agents, adapters) = write_library(dir, credentials);
    let bundle = write_bundle(dir, work);
    Bundle::compile_with(&bundle, &agents, &adapters)
}

fn compile_default(work: Value) -> Result<Bundle, CompileError> {
    let dir = tempfile::tempdir().unwrap();
    compile(dir.path(), work, default_credentials())
}

fn inline_dsh_work(model: &str) -> Value {
    json!({
        "role": "roles/role.md",
        "results": ["built"],
        "driver": {"command": ["{brokkr}", "driver", "dsh", "--", "--model", model, "--effort", "high"]}
    })
}

fn work_candidates(bundle: &Bundle) -> &[crate::agents::Candidate] {
    let (ExecutableBody::Invocation(Invocation::Single { candidates, .. }), _) =
        bundle.seats["work"].body.selected(None).unwrap()
    else {
        panic!("expected single invocation");
    };
    candidates
}

#[test]
fn dsh_prefixed_bare_unlisted_and_non_dsh_candidates_record_declared_credentials_only() {
    // 1. dashscope/qwen4-max -> DASHSCOPE_API_KEY
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "dash-worker", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    let cred = work_candidates(&bundle)[0]
        .route_credential
        .as_ref()
        .unwrap();
    assert_eq!(cred.route, "dashscope");
    assert_eq!(cred.variable, "DASHSCOPE_API_KEY");
    assert_eq!(
        cred.kind,
        Some(brokkr_protocol::adapter_data::AdapterKind::Dsh)
    );

    // 2. Bare dsh id (deepseek-v4-pro) -> deepseek-official row's name when present
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "bare-worker", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    let cred = work_candidates(&bundle)[0]
        .route_credential
        .as_ref()
        .unwrap();
    assert_eq!(cred.route, "deepseek-official");
    assert_eq!(cred.variable, "DEEPSEEK_API_KEY");

    // 3. Bare dsh id -> None when deepseek-official row is absent (R1: no default-key fallback)
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "bare-worker", "results": ["built"]}),
        json!({"dashscope": "DASHSCOPE_API_KEY"}),
    )
    .unwrap();
    assert_eq!(work_candidates(&bundle)[0].route_credential, None);

    // 4. Route with no credentials row -> None; 5. Non-dsh candidate -> None
    for agent in ["unlisted-worker", "claude-worker"] {
        let bundle = compile_default(json!({"agent": agent, "results": ["built"]})).unwrap();
        assert_eq!(
            work_candidates(&bundle)[0].route_credential,
            None,
            "{agent}"
        );
    }
}

#[test]
fn fallback_chain_and_panel_record_each_candidates_own_route_credential() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "fallback-worker", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    let vars: Vec<Option<&str>> = work_candidates(&bundle)
        .iter()
        .map(|c| c.route_credential.as_ref().map(|rc| rc.variable.as_str()))
        .collect();
    assert_eq!(
        vars,
        vec![Some("DASHSCOPE_API_KEY"), Some("DEEPSEEK_API_KEY"), None]
    );

    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({
            "results": ["pass", "fail"],
            "aggregate": "unanimous-pass",
            "panel": {
                "claude": {"agent": "claude-worker"},
                "dash": {"agent": "dash-worker"},
                "spark": {"agent": "spark-worker"}
            }
        }),
        default_credentials(),
    )
    .unwrap();
    let (ExecutableBody::Invocation(Invocation::Panel { members, .. }), _) =
        bundle.seats["work"].body.selected(None).unwrap()
    else {
        panic!("expected panel");
    };
    let member_vars: Vec<(&str, Option<&str>)> = members
        .iter()
        .map(|m| {
            (
                m.name.as_str(),
                m.candidates[0]
                    .route_credential
                    .as_ref()
                    .map(|rc| rc.variable.as_str()),
            )
        })
        .collect();
    assert_eq!(
        member_vars,
        vec![
            ("claude", None),
            ("dash", Some("DASHSCOPE_API_KEY")),
            ("spark", Some("SPARK_API_KEY"))
        ]
    );
}

#[test]
fn hands_and_uncontracted_route_credentials_compile_while_seat_secrets_still_refuse() {
    let bundle = compile_default(json!({"agent": "dash-hands", "results": ["built"]})).unwrap();
    assert!(bundle.seats["work"].secrets.is_empty());
    assert_eq!(
        work_candidates(&bundle)[0]
            .route_credential
            .as_ref()
            .map(|rc| rc.variable.as_str()),
        Some("DASHSCOPE_API_KEY")
    );

    let err = compile_default(
        json!({"agent": "spark-hands", "results": ["built"], "secrets": ["SPARK_API_KEY"]}),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("decision 0043"),
        "expected 0043 refusal, got: {err}"
    );

    let err = compile_default(
        json!({"agent": "dash-worker", "results": ["built"], "secrets": ["DASHSCOPE_API_KEY"]}),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("uncontracted") || err.to_string().contains("0036"),
        "expected 0036 ruling 4 refusal, got: {err}"
    );
}

#[test]
fn inline_dsh_site_records_route_credential_on_site_facts_and_handles_absent_cases() {
    let bundle = compile_default(inline_dsh_work("dashscope/qwen4-max")).unwrap();
    let inline = bundle.sites["work"]
        .inline_route_credential
        .as_ref()
        .expect("inline dsh site");
    assert_eq!(inline.route, "dashscope");
    assert_eq!(inline.variable, "DASHSCOPE_API_KEY");
    assert_eq!(
        inline.kind,
        Some(brokkr_protocol::adapter_data::AdapterKind::Dsh)
    );

    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        inline_dsh_work("unlisted/m"),
        default_credentials(),
    )
    .unwrap();
    assert_eq!(bundle.sites["work"].inline_route_credential, None);

    let mut sites = BTreeMap::new();
    record_inline(&bundle.seats, None, &mut sites).unwrap();
    assert!(sites.is_empty());

    let (_, adapters_dir) = write_library(dir.path(), default_credentials());
    let adapters = Adapters::load(&adapters_dir).unwrap();
    assert_eq!(
        inline_credential("work", &["true".into()], &adapters).unwrap(),
        None
    );
    assert_eq!(
        inline_credential(
            "work",
            &[
                "{brokkr}".into(),
                "driver".into(),
                "codex".into(),
                "--".into(),
                "--model".into(),
                "gpt-5".into()
            ],
            &adapters
        )
        .unwrap(),
        None
    );
    assert_eq!(
        inline_credential(
            "work",
            &[
                "{brokkr}".into(),
                "driver".into(),
                "dsh".into(),
                "--".into()
            ],
            &adapters
        )
        .unwrap(),
        None
    );
}

#[test]
fn bundle_route_credential_sites_reports_agent_hands_non_hands_and_inline_sites() {
    // Hands agent site
    let bundle = compile_default(json!({"agent": "dash-hands", "results": ["built"]})).unwrap();
    // Fallback chain mixing Some and None candidates exercises both arms
    let fb = compile_default(json!({"agent": "fallback-worker", "results": ["built"]})).unwrap();
    assert_eq!(fb.route_credential_sites().len(), 2);

    assert_eq!(
        bundle.route_credential_sites(),
        vec![RouteCredentialSite {
            site: "work".into(),
            candidate: Some("dash-hands (qwen4-max)".into()),
            route: "dashscope".into(),
            variable: "DASHSCOPE_API_KEY".into(),
            delivery: RouteCredentialDelivery::Delivered,
        }]
    );

    // Inline site without hands
    let bundle = compile_default(inline_dsh_work("dashscope/qwen4-max")).unwrap();
    assert_eq!(
        bundle.route_credential_sites(),
        vec![RouteCredentialSite {
            site: "work".into(),
            candidate: None,
            route: "dashscope".into(),
            variable: "DASHSCOPE_API_KEY".into(),
            delivery: RouteCredentialDelivery::DeclaredNotDelivered(
                brokkr_protocol::adapter_data::NotDeliveredReason::NoHands,
            ),
        }]
    );
}

#[test]
fn bundle_route_credential_sites_follows_boundary_and_unproven_seal() {
    use brokkr_protocol::adapter_data::NotDeliveredReason;

    let dir = tempfile::tempdir().unwrap();
    let mut hands_bundle =
        compile_default(json!({"agent": "dash-hands", "results": ["built"]})).unwrap();
    assert_eq!(hands_bundle.boundary, Boundary::Namespace);
    // The bundle's own boundary, the one the engine seals from, decides.
    let mut check = |boundary: Boundary| {
        hands_bundle.boundary = boundary;
        hands_bundle.route_credential_sites()[0].delivery
    };
    let unboxed = |boundary| {
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(boundary))
    };
    let unsealed =
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch);
    assert_eq!(
        check(Boundary::Namespace),
        RouteCredentialDelivery::Delivered
    );
    assert_eq!(check(Boundary::Harness), unboxed(SealedBoundary::Harness));
    assert_eq!(check(Boundary::Open), unboxed(SealedBoundary::Open));
    assert_eq!(check(Boundary::Seatbelt), unsealed);
    assert_eq!(check(Boundary::Container), unsealed);
    assert_eq!(
        crate::boundary::resolved(None, dir.path()),
        Boundary::Namespace
    );
}

#[test]
fn inline_route_credential_refuses_mismatched_adapter_driver() {
    let dir = tempfile::tempdir().unwrap();
    let adapters_dir = dir.path().join("adapters");
    std::fs::create_dir_all(&adapters_dir).unwrap();
    let mut bad = json!({
        "provider": "dsh",
        "binary": "/bin/sh",
        "driver": ["/bin/sh", "-c"],
        "models": {"qwen4-max": "dashscope/qwen4-max"},
        "model_flag": "--model",
        "efforts": ["low", "medium", "high"],
        "effort_flag": "--effort",
        "tool_permissions": "unsupported",
        "mcp": "unsupported",
        "credentials": {"dashscope": "DASHSCOPE_API_KEY"}
    });
    bad["trust_tier"] = json!("trusted");
    std::fs::write(
        adapters_dir.join("dsh.json"),
        serde_json::to_vec_pretty(&bad).unwrap(),
    )
    .unwrap();
    let adapters = Adapters::load(&adapters_dir).unwrap();
    let argv: Vec<String> = [
        "{brokkr}",
        "driver",
        "dsh",
        "--",
        "--model",
        "dashscope/qwen4-max",
        "--effort",
        "medium",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let err = inline_credential("work", &argv, &adapters).unwrap_err();
    assert_eq!(
        err.to_string(),
        "bundle: seat 'work': inline command dispatches driver 'dsh', but adapter 'dsh' declared driver reads as raw command; the adapter named 'dsh' must declare a driver that dispatches 'dsh', or be renamed so the inline seat does not borrow its facts"
    );

    let bundle = compile(
        dir.path(),
        inline_dsh_work("dashscope/qwen4-max"),
        default_credentials(),
    )
    .unwrap();
    let mut sites = BTreeMap::new();
    let rec_err = record_inline(&bundle.seats, Some(&adapters), &mut sites).unwrap_err();
    assert_eq!(rec_err.to_string(), err.to_string());
}
