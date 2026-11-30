//! Compile-time route-credential recording proofs (decision 0012 proposed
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
    let policy = r#"{
      "schema": "forge.phase-machine/v1",
      "phases": ["work", "review", "done"],
      "initial": "work",
      "terminal": ["done"],
      "shippable_from": ["review"],
      "rules": [
        {"id": "W-OK", "from": "work", "result": "built", "next": "review", "reason": "built"},
        {"id": "W-PASS", "from": "work", "result": "pass", "next": "review", "reason": "pass"},
        {"id": "W-FAIL", "from": "work", "result": "fail", "next": "work", "reason": "fail"},
        {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "clean"}
      ]
    }"#;
    std::fs::write(bundle.join("policy.json"), policy).unwrap();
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
    assert_eq!(cred.kind, Some(brokkr_protocol::adapters::AdapterKind::Dsh));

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

    // 4. Route with no credentials row -> None
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "unlisted-worker", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    assert_eq!(work_candidates(&bundle)[0].route_credential, None);

    // 5. Non-dsh candidate -> None
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "claude-worker", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    assert_eq!(work_candidates(&bundle)[0].route_credential, None);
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
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "dash-hands", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    assert!(bundle.seats["work"].secrets.is_empty());
    assert_eq!(
        work_candidates(&bundle)[0]
            .route_credential
            .as_ref()
            .map(|rc| rc.variable.as_str()),
        Some("DASHSCOPE_API_KEY")
    );

    let dir = tempfile::tempdir().unwrap();
    let err = compile(
        dir.path(),
        json!({"agent": "spark-hands", "results": ["built"], "secrets": ["SPARK_API_KEY"]}),
        default_credentials(),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("decision 0043"),
        "expected 0043 refusal, got: {err}"
    );

    let dir = tempfile::tempdir().unwrap();
    let err = compile(
        dir.path(),
        json!({"agent": "dash-worker", "results": ["built"], "secrets": ["DASHSCOPE_API_KEY"]}),
        default_credentials(),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("uncontracted") || err.to_string().contains("0036"),
        "expected 0036 ruling 4 refusal, got: {err}"
    );
}

#[test]
fn inline_dsh_site_records_route_credential_on_site_facts_and_handles_absent_cases() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({
            "role": "roles/role.md",
            "results": ["built"],
            "driver": {"command": ["{brokkr}", "driver", "dsh", "--", "--model", "dashscope/qwen4-max", "--effort", "high"]}
        }),
        default_credentials(),
    )
    .unwrap();
    let inline = bundle.sites["work"]
        .inline_route_credential
        .as_ref()
        .expect("inline dsh site");
    assert_eq!(inline.route, "dashscope");
    assert_eq!(inline.variable, "DASHSCOPE_API_KEY");
    assert_eq!(
        inline.kind,
        Some(brokkr_protocol::adapters::AdapterKind::Dsh)
    );

    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({
            "role": "roles/role.md",
            "results": ["built"],
            "driver": {"command": ["{brokkr}", "driver", "dsh", "--", "--model", "unlisted/m", "--effort", "high"]}
        }),
        default_credentials(),
    )
    .unwrap();
    assert_eq!(bundle.sites["work"].inline_route_credential, None);

    let mut sites = BTreeMap::new();
    record_inline(&bundle.seats, None, &mut sites);
    assert!(sites.is_empty());

    let (_, adapters_dir) = write_library(dir.path(), default_credentials());
    let adapters = Adapters::load(&adapters_dir).unwrap();
    assert_eq!(inline_credential(&["true".into()], &adapters), None);
    assert_eq!(
        inline_credential(
            &[
                "{brokkr}".into(),
                "driver".into(),
                "codex".into(),
                "--".into(),
                "--model".into(),
                "gpt-5".into()
            ],
            &adapters
        ),
        None
    );
    assert_eq!(
        inline_credential(
            &[
                "{brokkr}".into(),
                "driver".into(),
                "dsh".into(),
                "--".into()
            ],
            &adapters
        ),
        None
    );
}

#[test]
fn bundle_route_credential_sites_reports_agent_hands_non_hands_and_inline_sites() {
    // Hands agent site
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({"agent": "dash-hands", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    // Fallback chain mixing Some and None candidates exercises both arms
    let fb_dir = tempfile::tempdir().unwrap();
    let fb = compile(
        fb_dir.path(),
        json!({"agent": "fallback-worker", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    assert_eq!(
        fb.route_credential_sites(Some(Boundary::Namespace)).len(),
        2
    );

    assert_eq!(
        bundle.route_credential_sites(Some(Boundary::Namespace)),
        vec![RouteCredentialSite {
            site: "work".into(),
            candidate: Some("dash-hands (qwen4-max)".into()),
            route: "dashscope".into(),
            variable: "DASHSCOPE_API_KEY".into(),
            delivery: RouteCredentialDelivery::Delivered,
        }]
    );

    // Inline site without hands
    let dir = tempfile::tempdir().unwrap();
    let bundle = compile(
        dir.path(),
        json!({
            "role": "roles/role.md",
            "results": ["built"],
            "driver": {"command": ["{brokkr}", "driver", "dsh", "--", "--model", "dashscope/qwen4-max", "--effort", "high"]}
        }),
        default_credentials(),
    )
    .unwrap();
    assert_eq!(
        bundle.route_credential_sites(Some(Boundary::Namespace)),
        vec![RouteCredentialSite {
            site: "work".into(),
            candidate: None,
            route: "dashscope".into(),
            variable: "DASHSCOPE_API_KEY".into(),
            delivery: RouteCredentialDelivery::DeclaredNotDelivered(
                brokkr_protocol::adapters::NotDeliveredReason::NoHands,
            ),
        }]
    );
}

#[test]
fn bundle_route_credential_sites_follows_boundary_and_unproven_seal() {
    use brokkr_protocol::adapters::NotDeliveredReason;

    let dir = tempfile::tempdir().unwrap();
    let hands_bundle = compile(
        dir.path(),
        json!({"agent": "dash-hands", "results": ["built"]}),
        default_credentials(),
    )
    .unwrap();
    let check =
        |boundary: Option<Boundary>| hands_bundle.route_credential_sites(boundary)[0].delivery;
    assert_eq!(
        check(Some(Boundary::Namespace)),
        RouteCredentialDelivery::Delivered
    );
    assert_eq!(
        check(Some(Boundary::Harness)),
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(
            SealedBoundary::Harness,
        ))
    );
    assert_eq!(
        check(Some(Boundary::Open)),
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(
            SealedBoundary::Open,
        ))
    );
    assert_eq!(
        check(Some(Boundary::Seatbelt)),
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch)
    );
    assert_eq!(
        check(Some(Boundary::Container)),
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch)
    );
    assert_eq!(
        check(None),
        RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch)
    );
    assert_eq!(
        crate::boundary::resolved(None, dir.path()),
        Boundary::Namespace
    );
}
