//! Driver-side route-credential delivery, refusal, and layer-5 masking proofs
//! (decision 0012 proposed 2026-11-30 addendum, #1461 item 5, R3–R5).

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;
use crate::adapters::dsh_hands::tests::{composed, measured_dump, sealed};
use crate::adapters::dsh_launch::invoke_dsh_launch_observed;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::{dsh_launch_with, run_seat_with, LaunchTerminal};
use crate::env_guard::EnvGuard;
use crate::native_controls::SealedBoundary;
use crate::secret::store_set;
use crate::Body;
use crate::{PreSessionRefusal, RefusalClass};

fn dsh_hands_input(
    work: &Path,
    result_path: &Path,
    store: &Path,
    route_credential: Option<&str>,
) -> Value {
    use sha2::Digest as _;
    let role = work.join("role.md");
    std::fs::write(&role, "# role\n").unwrap();
    let route_yml = "\
- id: llm-pi-ai
  config:
    providers:
      dashscope:
        apiKeyEnv: DASHSCOPE_API_KEY
        api: openai-completions
        baseURL: https://dashscope.invalid/v1
        models:
          - id: qwen4-max
";
    std::fs::write(work.join("route.yml"), route_yml).unwrap();
    let digest = hex::encode(sha2::Sha256::digest(route_yml.as_bytes()));
    let mut input = sealed(SealedBoundary::Namespace, Some("writes"));
    input["role_path"] = json!(role.to_str().unwrap());
    input["workdir"] = json!(work.to_str().unwrap());
    input["result_path"] = json!(result_path.to_str().unwrap());
    input["serving_inputs"]["isolation"]["fence"] = json!("lifted");
    input["serving_inputs"]["isolation"]["cold"] = json!("measured");
    input["serving_inputs"]["isolation"]["replacement"] = json!("measured");
    input["serving_inputs"]["isolation"]["servers"] = json!("hands");
    input["resume_context"] = json!({"route_overlay": {"value": "route.yml", "digest": digest}});
    input["secrets_file"] = json!(store.to_str().unwrap());
    if let Some(name) = route_credential {
        input[ROUTE_CREDENTIAL] = json!(name);
    }
    input
}

fn dsh_no_hands_input(
    work: &Path,
    result_path: &Path,
    store: &Path,
    route_credential: &str,
) -> Value {
    let role = work.join("role.md");
    std::fs::write(&role, "# role\n").unwrap();
    json!({
        "role_path": role.to_str().unwrap(),
        "workdir": work.to_str().unwrap(),
        "result_path": result_path.to_str().unwrap(),
        "secrets_file": store.to_str().unwrap(),
        ROUTE_CREDENTIAL: route_credential,
    })
}

/// Fake `dsh` writing ONLY environment variable NAMES and argv (never values).
fn recording_dsh_shim(root: &Path, dump: &Path, observe: &Path, result_path: &Path) -> PathBuf {
    let script = r#"#!/bin/sh
case "$1" in
  --version|-V|-v) printf '0.2.1-rc.2\n'; exit 0 ;;
esac
probe=0
for a in "$@"; do
  [ "$a" = --dump-config ] && probe=1
done
{
  if [ "$probe" = 1 ]; then
    printf 'KIND=probe\n'
  else
    printf 'KIND=harness\n'
  fi
  printf 'ARGV='
  for a in "$@"; do
    printf '%s|' "$a"
  done
  printf '\n'
  printf 'ENV_NAMES='
  env | cut -d= -f1 | sort | tr '\n' ','
  printf '\n===END_BLOCK===\n'
} >> 'OBSERVE'
if [ "$probe" = 1 ]; then
  cat 'DUMP'
  exit 0
fi
printf '{"result":"built","notes":"ok"}\n' > 'RESULT'
exit 0
"#
    .replace("DUMP", dump.to_str().unwrap())
    .replace("OBSERVE", observe.to_str().unwrap())
    .replace("RESULT", result_path.to_str().unwrap());
    crate::adapters::tests::executable(root, "dsh", &script)
}

fn write_measured_dump(root: &Path) -> PathBuf {
    let dump = root.join("measured.yml");
    std::fs::write(
        &dump,
        composed::with_sandbox_mode(&measured_dump(), "workspace-write"),
    )
    .unwrap();
    dump
}

fn run_dsh_attempt(shim: &Path, extra: &[String], input: Value) -> Vec<Body> {
    let mut sent = Vec::new();
    let start = json!({"effect_id": "fx-1", "attempt_id": "att-1", "input": input});
    run_seat_with(
        AdapterKind::Dsh,
        Ok(()),
        &start,
        &mut |body| sent.push(body),
        |prompt, input, bindings, emit| {
            let workdir = input["workdir"].as_str().unwrap_or("");
            let launch =
                dsh_launch_with(shim.to_str().unwrap(), extra, workdir, None, input, |_| {
                    panic!("cold launch recomputes no composite")
                })?;
            let mut command = launch.command.clone();
            command.push(prompt.to_string());
            let mut probe = crate::adapters::probe::ProbeAnswer::new(false);
            let mut forward = |data: &Emitted| emit(data);
            let mut observer = |_: &crate::adapters::DshObservation| {};
            invoke_dsh_launch_observed(
                launch,
                command,
                bindings,
                &mut probe,
                &mut forward,
                |child| {
                    child
                        .try_wait()
                        .map(|s| s.map(crate::adapters::lost::exit_code))
                },
                &mut observer,
            )
        },
    );
    sent
}

#[cfg(target_os = "linux")]
#[test]
fn dsh_hands_probe_and_harness_receive_route_credential_in_env_and_never_in_argv() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, work) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    env.set("HOME", &home);
    env.remove("DSH_HOME");
    env.remove("DASHSCOPE_API_KEY");

    let store = root.join("secrets.env");
    let fake_val = "fake-dashscope-cred-1461b-xyz";
    store_set(&store, "DASHSCOPE_API_KEY", fake_val).unwrap();

    let observe = root.join("observe.txt");
    let result_path = root.join("result.json");
    let dump = write_measured_dump(&root);
    let shim = recording_dsh_shim(&root, &dump, &observe, &result_path);
    let extra = vec![
        "--model".into(),
        "dashscope/qwen4-max".into(),
        "--patch".into(),
        "route.yml".into(),
    ];
    let no_cred = dsh_hands_input(&work, &result_path, &store, None);
    assert!(resolve_attempt_bindings(AdapterKind::Dsh, &no_cred)
        .unwrap()
        .is_empty());

    let input = dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY"));

    let sent = run_dsh_attempt(&shim, &extra, input);
    assert!(
        sent.iter().any(|b| matches!(
            b,
            Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "expected succeeded result, got: {sent:?}"
    );
    let log = std::fs::read_to_string(&observe).unwrap();
    let blocks: Vec<&str> = log
        .split("===END_BLOCK===\n")
        .filter(|s| !s.trim().is_empty())
        .collect();
    assert_eq!(blocks.len(), 2, "expected probe + harness blocks: {log}");
    assert!(blocks[0].contains("KIND=probe"), "{}", blocks[0]);
    assert!(blocks[1].contains("KIND=harness"), "{}", blocks[1]);
    for block in &blocks {
        assert!(
            block.contains(",DASHSCOPE_API_KEY,") || block.contains("ENV_NAMES=DASHSCOPE_API_KEY,"),
            "expected DASHSCOPE_API_KEY in env names: {block}"
        );
        assert!(
            !block.contains(fake_val),
            "argv or observation must never hold secret value: {block}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn dsh_seat_without_hands_does_not_receive_route_credential() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, work) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    env.set("HOME", &home);
    env.remove("DSH_HOME");
    env.remove("DASHSCOPE_API_KEY");

    let store = root.join("secrets.env");
    store_set(&store, "DASHSCOPE_API_KEY", "fake-no-hands-value-1461b").unwrap();

    let observe = root.join("observe.txt");
    let result_path = root.join("result.json");
    let dump = write_measured_dump(&root);
    let shim = recording_dsh_shim(&root, &dump, &observe, &result_path);
    let extra = vec!["--model".into(), "dashscope/qwen4-max".into()];
    let input = dsh_no_hands_input(&work, &result_path, &store, "DASHSCOPE_API_KEY");

    let sent = run_dsh_attempt(&shim, &extra, input);
    assert!(
        sent.iter().any(|b| matches!(
            b,
            Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "expected succeeded result, got: {sent:?}"
    );
    let log = std::fs::read_to_string(&observe).unwrap();
    assert!(log.contains("KIND=harness"), "{log}");
    assert!(
        !log.contains("DASHSCOPE_API_KEY"),
        "non-hands dsh seat must not receive route credential: {log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn fallback_candidate_on_another_route_gets_only_its_own_credential() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, work) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    env.set("HOME", &home);
    env.remove("DSH_HOME");
    env.remove("DASHSCOPE_API_KEY");
    env.remove("DEEPSEEK_API_KEY");

    let store = root.join("secrets.env");
    store_set(&store, "DASHSCOPE_API_KEY", "fake-dash-val-1461b").unwrap();
    store_set(&store, "DEEPSEEK_API_KEY", "fake-deep-val-1461b").unwrap();

    let observe = root.join("observe.txt");
    let result_path = root.join("result.json");
    let dump = write_measured_dump(&root);
    let shim = recording_dsh_shim(&root, &dump, &observe, &result_path);

    let extra = vec!["--model".into(), "deepseek-v4-pro".into()];
    let mut input = dsh_hands_input(&work, &result_path, &store, Some("DEEPSEEK_API_KEY"));
    input.as_object_mut().unwrap().remove("resume_context");
    let sent = run_dsh_attempt(&shim, &extra, input);
    assert!(
        sent.iter().any(|b| matches!(
            b,
            Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "expected succeeded result: {sent:?}"
    );
    let log = std::fs::read_to_string(&observe).unwrap();
    assert!(log.contains("DEEPSEEK_API_KEY"), "{log}");
    assert!(
        !log.contains("DASHSCOPE_API_KEY"),
        "fallback must not see primary route's credential: {log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn missing_variable_proceeds_and_broad_store_refuses_by_name() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, work) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    env.set("HOME", &home);
    env.remove("DSH_HOME");
    env.remove("DASHSCOPE_API_KEY");

    let store = root.join("secrets.env");
    store_set(&store, "OTHER_API_KEY", "fake-other-val-1461b").unwrap();
    let observe = root.join("observe.txt");
    let result_path = root.join("result.json");
    let dump = write_measured_dump(&root);
    let shim = recording_dsh_shim(&root, &dump, &observe, &result_path);
    let extra = vec![
        "--model".into(),
        "dashscope/qwen4-max".into(),
        "--patch".into(),
        "route.yml".into(),
    ];

    let sent = run_dsh_attempt(
        &shim,
        &extra,
        dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY")),
    );
    assert!(
        sent.iter().any(|b| matches!(
            b,
            Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "{sent:?}"
    );
    let log = std::fs::read_to_string(&observe).unwrap();
    assert!(!log.contains("DASHSCOPE_API_KEY"), "{log}");
    assert!(!log.contains("OTHER_API_KEY"), "{log}");

    let missing_store = root.join("absent.env");
    let sent = run_dsh_attempt(
        &shim,
        &extra,
        dsh_hands_input(
            &work,
            &result_path,
            &missing_store,
            Some("DASHSCOPE_API_KEY"),
        ),
    );
    assert!(
        sent.iter().any(|b| matches!(
            b,
            Body::Result {
                status: crate::ResultStatus::Succeeded,
                ..
            }
        )),
        "{sent:?}"
    );

    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o644)).unwrap();
    let sent = run_dsh_attempt(
        &shim,
        &extra,
        dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY")),
    );
    let err = sent
        .iter()
        .find_map(|b| match b {
            Body::Result {
                status: crate::ResultStatus::Failed,
                error: Some(error),
                ..
            } => Some(error.as_str()),
            _ => None,
        })
        .expect("broad store must refuse");
    assert!(
        err.contains("broader than 0600") && err.contains(&store.display().to_string()),
        "expected broad-mode refusal naming store, got: {err}"
    );
}

#[test]
fn route_credential_is_masked_in_result_stderr_and_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let store = root.join("secrets.env");
    let fake_secret = "fake-mask-needle-1461b-secret";
    store_set(&store, "DASHSCOPE_API_KEY", fake_secret).unwrap();

    let result_path = root.join("result.json");
    std::fs::write(
        &result_path,
        serde_json::to_string(&json!({
            "result": "built",
            "notes": format!("echoed {fake_secret} in result")
        }))
        .unwrap(),
    )
    .unwrap();
    let input = dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY"));
    let mut sent = Vec::new();
    let mut masked_stderr = String::new();
    let start = json!({"effect_id": "fx-1", "attempt_id": "att-1", "input": input});
    run_seat_with(
        AdapterKind::Dsh,
        Ok(()),
        &start,
        &mut |body| sent.push(body),
        |_prompt, _input, bindings, emit| {
            masked_stderr = crate::secret::mask_text(
                format!("stderr leaked {fake_secret}").as_bytes(),
                bindings,
            );
            emit(&Emitted::new(
                Step::SeatTurn,
                json!({"summary": format!("checkpoint saw {fake_secret}")}),
            ));
            Ok(crate::adapters::Invocation {
                exit_code: 0,
                session_meta: serde_json::Map::new(),
                notes: String::new(),
                stderr: masked_stderr.clone(),
                state: None,
                refusal: None,
                answer: None,
                launch: LaunchTerminal::Cold,
                result_exists: Some(true),
            })
        },
    );
    assert!(
        masked_stderr.contains("[secret:DASHSCOPE_API_KEY]")
            && !masked_stderr.contains(fake_secret),
        "{masked_stderr}"
    );
    let checkpoint_json = sent
        .iter()
        .find_map(|b| match b {
            Body::Checkpoint { data, .. } if data["step"] == "seat-turn" => {
                Some(serde_json::to_string(data).unwrap())
            }
            _ => None,
        })
        .expect("assistant checkpoint");
    assert!(
        checkpoint_json.contains("[secret:DASHSCOPE_API_KEY]")
            && !checkpoint_json.contains(fake_secret),
        "{checkpoint_json}"
    );
    let result_json = sent
        .iter()
        .find_map(|b| match b {
            Body::Result {
                result: Some(result),
                ..
            } => Some(serde_json::to_string(result).unwrap()),
            _ => None,
        })
        .expect("result payload");
    assert!(
        result_json.contains("[secret:DASHSCOPE_API_KEY]") && !result_json.contains(fake_secret),
        "{result_json}"
    );
}

#[test]
fn route_credential_is_masked_in_provider_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let store = root.join("secrets.env");
    let fake_secret = "fake-mask-needle-1461b-secret";
    store_set(&store, "DASHSCOPE_API_KEY", fake_secret).unwrap();

    let refusal_result_path = root.join("refusal-result.json");
    let input = dsh_hands_input(
        &work,
        &refusal_result_path,
        &store,
        Some("DASHSCOPE_API_KEY"),
    );
    let mut refusal_sent = Vec::new();
    let start = json!({"effect_id": "fx-2", "attempt_id": "att-1", "input": input});
    run_seat_with(
        AdapterKind::Dsh,
        Ok(()),
        &start,
        &mut |body| refusal_sent.push(body),
        |_prompt, _input, _bindings, _emit| {
            Ok(crate::adapters::Invocation {
                exit_code: 1,
                session_meta: serde_json::Map::new(),
                notes: String::new(),
                stderr: String::new(),
                state: None,
                refusal: Some(PreSessionRefusal::from_parts(
                    RefusalClass::Other,
                    format!("provider rejected key {fake_secret}"),
                    None,
                    None,
                )),
                answer: None,
                launch: LaunchTerminal::Cold,
                result_exists: Some(false),
            })
        },
    );
    let refusal_text = refusal_sent
        .iter()
        .find_map(|b| match b {
            Body::Result {
                error: Some(error), ..
            } => Some(error.clone()),
            _ => None,
        })
        .expect("refusal result");
    assert!(
        refusal_text.contains("[secret:DASHSCOPE_API_KEY]") && !refusal_text.contains(fake_secret),
        "{refusal_text}"
    );
}

#[test]
fn route_credential_edge_cases_deduplicate_ignore_non_dsh_and_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let result_path = root.join("result.json");
    let store = root.join("secrets.env");
    store_set(&store, "DASHSCOPE_API_KEY", "fake-edge-val-1461b").unwrap();

    let input = dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY"));
    assert!(resolve_attempt_bindings(AdapterKind::Claude, &input)
        .unwrap()
        .is_empty());

    let mut dup = dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY"));
    dup["secrets"] = json!(["DASHSCOPE_API_KEY"]);
    let bound = resolve_attempt_bindings(AdapterKind::Dsh, &dup).unwrap();
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].name(), "DASHSCOPE_API_KEY");

    let mut bad_type = dsh_hands_input(&work, &result_path, &store, None);
    bad_type[ROUTE_CREDENTIAL] = json!(123);
    let err = resolve_attempt_bindings(AdapterKind::Dsh, &bad_type).unwrap_err();
    assert!(matches!(
        err,
        AttemptBindingRefusal::RouteCredential(RouteCredentialRefusal::NotString)
    ));
    assert_eq!(
        err.to_string(),
        RouteCredentialRefusal::NotString.to_string()
    );

    let bad_name = dsh_hands_input(&work, &result_path, &store, Some("bad-name"));
    let err = resolve_attempt_bindings(AdapterKind::Dsh, &bad_name).unwrap_err();
    assert!(matches!(
        err,
        AttemptBindingRefusal::RouteCredential(RouteCredentialRefusal::InvalidName)
    ));
    assert_eq!(
        err.to_string(),
        RouteCredentialRefusal::InvalidName.to_string()
    );

    let mut no_store = dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY"));
    no_store.as_object_mut().unwrap().remove("secrets_file");
    let err = resolve_attempt_bindings(AdapterKind::Dsh, &no_store).unwrap_err();
    assert!(matches!(
        err,
        AttemptBindingRefusal::RouteCredential(RouteCredentialRefusal::MissingStore)
    ));
    assert_eq!(
        err.to_string(),
        RouteCredentialRefusal::MissingStore.to_string()
    );

    let dangling = root.join("dangling.env");
    std::os::unix::fs::symlink(root.join("nonexistent-target.env"), &dangling).unwrap();
    let err = crate::secret::resolve_optional_binding(&dangling, "DASHSCOPE_API_KEY").unwrap_err();
    assert!(matches!(err, crate::secret::StoreError::Io { ref path, .. } if path == &dangling));

    let locked_dir = root.join("locked");
    std::fs::create_dir_all(&locked_dir).unwrap();
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let locked_path = locked_dir.join("secrets.env");
    let res = crate::secret::resolve_optional_binding(&locked_path, "DASHSCOPE_API_KEY");
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(
        res.unwrap_err(),
        crate::secret::StoreError::Io { ref path, .. } if path == &locked_path
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn route_credential_is_masked_once_in_dump_config_composition_refusal() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, work) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    env.set("HOME", &home);
    env.remove("DSH_HOME");
    env.remove("DASHSCOPE_API_KEY");

    let store = root.join("secrets.env");
    // Using "secret" proves the mask runs once: a second pass would turn
    // `[secret:DASHSCOPE_API_KEY]` into `[[secret:DASHSCOPE_API_KEY]:DASHSCOPE_API_KEY]`.
    let fake_secret = "secret";
    store_set(&store, "DASHSCOPE_API_KEY", fake_secret).unwrap();

    let dump = root.join("unmeasured.yml");
    std::fs::write(
        &dump,
        format!(
            "{}- id: {fake_secret}\n  name: extra-pkg\n",
            composed::with_sandbox_mode(&measured_dump(), "workspace-write")
        ),
    )
    .unwrap();
    let observe = root.join("observe.log");
    let result_path = root.join("result.json");
    let shim = recording_dsh_shim(&root, &dump, &observe, &result_path);
    let extra = vec![
        "--model".into(),
        "dashscope/qwen4-max".into(),
        "--patch".into(),
        "route.yml".into(),
    ];

    let sent = run_dsh_attempt(
        &shim,
        &extra,
        dsh_hands_input(&work, &result_path, &store, Some("DASHSCOPE_API_KEY")),
    );
    let err = sent
        .iter()
        .find_map(|b| match b {
            Body::Result {
                status: crate::ResultStatus::Failed,
                error: Some(error),
                ..
            } => Some(error.as_str()),
            _ => None,
        })
        .expect("composition refusal result");
    assert!(
        err.contains("row '[secret:DASHSCOPE_API_KEY]' of package 'extra-pkg'"),
        "expected single-masked composition refusal, got: {err}"
    );
    assert!(!err.contains("[[secret:"), "must not double-mask: {err}");
}

/// S1: direct proof of the one shared `route_credential_delivery` rule across
/// every boundary, no-hands, unsealed, missing-boundary and non-dsh cases.
#[test]
fn route_credential_delivery_rule_covers_boundaries_hands_seal_and_harness() {
    let cases = [
        (
            Some(AdapterKind::Dsh),
            LaunchHands::Sealed {
                has_hands: true,
                boundary: Some(SealedBoundary::Namespace),
            },
            RouteCredentialDelivery::Delivered,
        ),
        (
            Some(AdapterKind::Dsh),
            LaunchHands::Sealed {
                has_hands: true,
                boundary: Some(SealedBoundary::Harness),
            },
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(
                SealedBoundary::Harness,
            )),
        ),
        (
            Some(AdapterKind::Dsh),
            LaunchHands::Sealed {
                has_hands: true,
                boundary: Some(SealedBoundary::Open),
            },
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(
                SealedBoundary::Open,
            )),
        ),
        (
            Some(AdapterKind::Dsh),
            LaunchHands::Sealed {
                has_hands: false,
                boundary: Some(SealedBoundary::Namespace),
            },
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::NoHands),
        ),
        (
            Some(AdapterKind::Dsh),
            LaunchHands::Sealed {
                has_hands: true,
                boundary: None,
            },
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch),
        ),
        (
            Some(AdapterKind::Dsh),
            LaunchHands::Unsealed,
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch),
        ),
        (
            Some(AdapterKind::Claude),
            LaunchHands::Sealed {
                has_hands: true,
                boundary: Some(SealedBoundary::Namespace),
            },
            RouteCredentialDelivery::NotDsh,
        ),
        (
            None,
            LaunchHands::Sealed {
                has_hands: true,
                boundary: Some(SealedBoundary::Namespace),
            },
            RouteCredentialDelivery::NotDsh,
        ),
    ];
    for (kind, hands, expected) in cases {
        assert_eq!(
            route_credential_delivery(kind, hands),
            expected,
            "{kind:?} / {hands:?}"
        );
    }
}

/// S1: driver delivery across every built boundary (`namespace`, `harness`,
/// `open`) and a sealed site without hands agrees with `mcp::dsh_hands`.
#[test]
fn driver_delivers_for_namespace_hands_only_not_harness_open_or_no_hands() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("secrets.env");
    store_set(&store, "DASHSCOPE_API_KEY", "fake-boundary-s1-val").unwrap();

    for (stands, should_deliver) in [
        (SealedBoundary::Namespace, true),
        (SealedBoundary::Harness, false),
        (SealedBoundary::Open, false),
    ] {
        let mut input = sealed(stands, Some("writes"));
        input["workdir"] = json!(dir.path().to_str().unwrap());
        input["secrets_file"] = json!(store.to_str().unwrap());
        input[ROUTE_CREDENTIAL] = json!("DASHSCOPE_API_KEY");
        let resolved = resolve_attempt_bindings(AdapterKind::Dsh, &input).unwrap();
        assert_eq!(
            resolved.len() == 1,
            should_deliver,
            "boundary {stands:?} delivery mismatch"
        );
        let dsh_hands_active = mcp::dsh_hands(&input, dir.path().to_str().unwrap())
            .unwrap()
            .is_some();
        assert_eq!(
            dsh_hands_active, should_deliver,
            "mcp::dsh_hands {stands:?}"
        );
    }

    // Sealed launch whose site has no hands (`spec: none`, `stands: none`).
    let mut no_hands = sealed(SealedBoundary::Namespace, None);
    no_hands["serving_inputs"]["spec"] = json!({"kind": "none"});
    no_hands["serving_inputs"]["dialect"]["stands"] = json!({"kind": "none"});
    no_hands["workdir"] = json!(dir.path().to_str().unwrap());
    no_hands["secrets_file"] = json!(store.to_str().unwrap());
    no_hands[ROUTE_CREDENTIAL] = json!("DASHSCOPE_API_KEY");
    assert!(resolve_attempt_bindings(AdapterKind::Dsh, &no_hands)
        .unwrap()
        .is_empty());
    assert!(mcp::dsh_hands(&no_hands, dir.path().to_str().unwrap())
        .unwrap()
        .is_none());
}
