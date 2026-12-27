//! Driver-side route-credential delivery, refusal, and layer-5 masking proofs
//! (decision 0012's 2026-11-30 addendum, #1461 item 5, R3–R5).

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;
use crate::adapter_data::NotDeliveredReason;
use crate::adapters::dsh_hands::tests::sealed;
#[cfg(target_os = "linux")]
use crate::adapters::dsh_hands::tests::{composed, dsh_shim_with, measured_dump};
#[cfg(target_os = "linux")]
use crate::adapters::dsh_launch::{invoke_dsh_launch_observed, DshCommand};
#[cfg(target_os = "linux")]
use crate::adapters::dsh_launch_with;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::{start::run_seat_with, LaunchTerminal};
#[cfg(target_os = "linux")]
use crate::env_guard::EnvGuard;
use crate::hands::HandsSpec;
use crate::native_controls::{SealedBoundary, SealedDialect, SealedServing, SERVING_INPUTS};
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

/// Fake `dsh` writing ONLY environment variable NAMES and argv (never values),
/// sharing the preamble in `dsh_hands::tests::dsh_shim_with`.
#[cfg(target_os = "linux")]
fn recording_dsh_shim(root: &Path, dump: &Path, observe: &Path, result_path: &Path) -> PathBuf {
    let body = r#"{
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
    dsh_shim_with(root, &body)
}

fn work_and_store(secret: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let store = root.join("secrets.env");
    store_set(&store, "DASHSCOPE_API_KEY", secret).unwrap();
    (dir, root, work, store)
}

#[cfg(target_os = "linux")]
struct DshTestEnv {
    _env: EnvGuard,
    _dir: tempfile::TempDir,
    root: PathBuf,
    work: PathBuf,
    store: PathBuf,
    observe: PathBuf,
    result_path: PathBuf,
}

#[cfg(target_os = "linux")]
impl DshTestEnv {
    fn setup(remove_env: &[&str]) -> Self {
        let mut env = EnvGuard::lock();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (home, work) = (root.join("home"), root.join("work"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        env.set("HOME", &home);
        env.remove("DSH_HOME");
        for name in remove_env {
            env.remove(name);
        }
        Self {
            _env: env,
            _dir: dir,
            store: root.join("secrets.env"),
            observe: root.join("observe.txt"),
            result_path: root.join("result.json"),
            root,
            work,
        }
    }

    fn measured_shim(&self) -> PathBuf {
        let dump = self.root.join("measured.yml");
        std::fs::write(
            &dump,
            composed::with_sandbox_mode(&measured_dump(), "workspace-write"),
        )
        .unwrap();
        recording_dsh_shim(&self.root, &dump, &self.observe, &self.result_path)
    }

    fn read_observe(&self) -> String {
        std::fs::read_to_string(&self.observe).unwrap()
    }
}

#[cfg(target_os = "linux")]
fn dashscope_extra() -> Vec<String> {
    vec![
        "--model".into(),
        "dashscope/qwen4-max".into(),
        "--patch".into(),
        "route.yml".into(),
    ]
}

fn run_dsh_seat<F>(effect_id: &str, input: Value, mut invoke: F) -> Vec<Body>
where
    F: FnMut(
        &str,
        &Value,
        &[BoundSecret],
        &mut dyn FnMut(&Emitted),
    ) -> Result<crate::adapters::Invocation, String>,
{
    let mut sent = Vec::new();
    let start = json!({"effect_id": effect_id, "attempt_id": "att-1", "input": input});
    run_seat_with(
        AdapterKind::Dsh,
        Ok(()),
        &start,
        &mut |body| sent.push(body),
        |prompt, start, bindings, emit| invoke(prompt, &start.input, bindings, emit),
    );
    sent
}

#[cfg(target_os = "linux")]
fn run_dsh_attempt(shim: &Path, extra: &[String], input: Value) -> Vec<Body> {
    run_dsh_seat("fx-1", input, |prompt, input, bindings, emit| {
        let workdir = input["workdir"].as_str().unwrap_or("");
        let launch = dsh_launch_with(shim.to_str().unwrap(), extra, workdir, None, input, |_| {
            panic!("cold launch recomputes no composite")
        })?;
        let mut command = launch.command.clone();
        command.push(prompt.to_string());
        let mut probe = crate::adapters::probe::ProbeAnswer::new(false);
        let mut forward = |data: &Emitted| emit(data);
        let mut observer = |_: &crate::adapters::DshObservation| {};
        invoke_dsh_launch_observed(
            launch,
            DshCommand::argv_only(command),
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
    })
}

#[cfg(target_os = "linux")]
fn assert_succeeded(sent: &[Body]) {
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
}

fn failed_error(sent: &[Body]) -> &str {
    sent.iter()
        .find_map(|b| match b {
            Body::Result {
                status: crate::ResultStatus::Failed,
                error: Some(error),
                ..
            } => Some(error.as_str()),
            _ => None,
        })
        .expect("failed result error")
}

/// One succeeding dashscope hands attempt against the context's store, and
/// the fake dsh's log after it.
#[cfg(target_os = "linux")]
fn succeeded_on_dashscope(ctx: &DshTestEnv, shim: &Path, extra: &[String]) -> String {
    let input = dsh_hands_input(
        &ctx.work,
        &ctx.result_path,
        &ctx.store,
        Some("DASHSCOPE_API_KEY"),
    );
    assert_succeeded(&run_dsh_attempt(shim, extra, input));
    ctx.read_observe()
}

#[cfg(target_os = "linux")]
#[test]
fn dsh_hands_probe_and_harness_receive_route_credential_in_env_and_never_in_argv() {
    let ctx = DshTestEnv::setup(&["DASHSCOPE_API_KEY"]);
    let fake_val = "fake?dashscope-cred*1461b-xyz";
    store_set(&ctx.store, "DASHSCOPE_API_KEY", fake_val).unwrap();
    let shim = ctx.measured_shim();
    let extra = dashscope_extra();

    let no_cred = dsh_hands_input(&ctx.work, &ctx.result_path, &ctx.store, None);
    assert!(resolve_attempt_bindings(AdapterKind::Dsh, &no_cred)
        .unwrap()
        .is_empty());

    let log = succeeded_on_dashscope(&ctx, &shim, &extra);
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
    let ctx = DshTestEnv::setup(&["DASHSCOPE_API_KEY"]);
    store_set(&ctx.store, "DASHSCOPE_API_KEY", "fake-no-hands-value-1461b").unwrap();
    let shim = ctx.measured_shim();
    let extra = vec!["--model".into(), "dashscope/qwen4-max".into()];
    let input = dsh_no_hands_input(&ctx.work, &ctx.result_path, &ctx.store, "DASHSCOPE_API_KEY");

    assert_succeeded(&run_dsh_attempt(&shim, &extra, input));
    let log = ctx.read_observe();
    assert!(log.contains("KIND=harness"), "{log}");
    assert!(
        !log.contains("DASHSCOPE_API_KEY"),
        "non-hands dsh seat must not receive route credential: {log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn fallback_candidate_on_another_route_gets_only_its_own_credential() {
    let ctx = DshTestEnv::setup(&["DASHSCOPE_API_KEY", "DEEPSEEK_API_KEY"]);
    store_set(&ctx.store, "DASHSCOPE_API_KEY", "fake-dash-val-1461b").unwrap();
    store_set(&ctx.store, "DEEPSEEK_API_KEY", "fake-deep-val-1461b").unwrap();
    let shim = ctx.measured_shim();

    let extra = vec!["--model".into(), "deepseek-v4-pro".into()];
    let mut input = dsh_hands_input(
        &ctx.work,
        &ctx.result_path,
        &ctx.store,
        Some("DEEPSEEK_API_KEY"),
    );
    input.as_object_mut().unwrap().remove("resume_context");
    assert_succeeded(&run_dsh_attempt(&shim, &extra, input));
    let log = ctx.read_observe();
    assert!(log.contains("DEEPSEEK_API_KEY"), "{log}");
    assert!(
        !log.contains("DASHSCOPE_API_KEY"),
        "fallback must not see primary route's credential: {log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn missing_variable_proceeds_and_broad_store_refuses_by_name() {
    let ctx = DshTestEnv::setup(&["DASHSCOPE_API_KEY"]);
    store_set(&ctx.store, "OTHER_API_KEY", "fake-other-val-1461b").unwrap();
    let shim = ctx.measured_shim();
    let extra = dashscope_extra();

    let log = succeeded_on_dashscope(&ctx, &shim, &extra);
    assert!(!log.contains("DASHSCOPE_API_KEY"), "{log}");
    assert!(!log.contains("OTHER_API_KEY"), "{log}");

    let missing_store = ctx.root.join("absent.env");
    let absent_input = dsh_hands_input(
        &ctx.work,
        &ctx.result_path,
        &missing_store,
        Some("DASHSCOPE_API_KEY"),
    );
    assert_succeeded(&run_dsh_attempt(&shim, &extra, absent_input));

    std::fs::set_permissions(&ctx.store, std::fs::Permissions::from_mode(0o644)).unwrap();
    let broad_sent = run_dsh_attempt(
        &shim,
        &extra,
        dsh_hands_input(
            &ctx.work,
            &ctx.result_path,
            &ctx.store,
            Some("DASHSCOPE_API_KEY"),
        ),
    );
    let err = failed_error(&broad_sent);
    assert!(
        err.contains("broader than 0600") && err.contains(&ctx.store.display().to_string()),
        "expected broad-mode refusal naming store, got: {err}"
    );
}

#[test]
fn route_credential_is_masked_in_result_stderr_and_checkpoint() {
    let fake_secret = "fake?mask-needle*1461b-secret";
    let (_dir, root, work, store) = work_and_store(fake_secret);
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
    let mut masked_stderr = String::new();
    let sent = run_dsh_seat("fx-1", input, |_prompt, _input, bindings, emit| {
        masked_stderr =
            crate::secret::mask_text(format!("stderr leaked {fake_secret}").as_bytes(), bindings);
        emit(&Emitted::new(
            Step::SeatTurn,
            json!({"summary": format!("checkpoint saw {fake_secret}")}),
        ));
        Ok(crate::adapters::Invocation {
            exit_code: 0,
            session_meta: serde_json::Map::new(),
            notes: String::new(),
            failure_diagnostic: String::new(),
            stderr: masked_stderr.clone(),
            state: None,
            refusal: None,
            refusal_after_start: None,
            answer: None,
            launch: LaunchTerminal::Cold,
            result_exists: Some(true),
        })
    });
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
    let fake_secret = "fake?mask-needle*1461b-secret";
    let (_dir, root, work, store) = work_and_store(fake_secret);
    let refusal_result_path = root.join("refusal-result.json");
    let input = dsh_hands_input(
        &work,
        &refusal_result_path,
        &store,
        Some("DASHSCOPE_API_KEY"),
    );
    let refusal_sent = run_dsh_seat("fx-2", input, |_prompt, _input, _bindings, _emit| {
        Ok(crate::adapters::Invocation {
            exit_code: 1,
            session_meta: serde_json::Map::new(),
            notes: String::new(),
            failure_diagnostic: String::new(),
            stderr: String::new(),
            state: None,
            refusal: Some(PreSessionRefusal::from_parts(
                RefusalClass::Other,
                format!("provider rejected key {fake_secret}"),
                None,
                None,
            )),
            refusal_after_start: None,
            answer: None,
            launch: LaunchTerminal::Cold,
            result_exists: Some(false),
        })
    });
    let refusal_text = failed_error(&refusal_sent);
    assert!(
        refusal_text.contains("[secret:DASHSCOPE_API_KEY]") && !refusal_text.contains(fake_secret),
        "{refusal_text}"
    );
}

#[test]
fn route_credential_edge_cases_deduplicate_ignore_non_dsh_and_fail_closed() {
    let (_dir, root, work, store) = work_and_store("fake-edge-val-1461b");
    let result_path = root.join("result.json");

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
    assert!(matches!(
        err,
        crate::secret::StoreError::Io { ref path, .. } if path == &dangling
    ));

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

/// #1461: a route credential naming a reserved variable refuses before
/// anything is invoked, so no child is ever handed what a store holds under
/// it. The store is written by hand: `brokkr system secrets set` refuses
/// these names.
#[test]
fn a_reserved_route_credential_name_refuses_before_any_spawn() {
    let (_dir, root, work, store) = work_and_store("fake-replaced-value-1461");
    let result_path = root.join("result.json");
    let reserved = crate::secret::DENYLIST.into_iter().chain([
        "BROKKR_DSH_BIN",
        "LD_PRELOAD",
        "LD_AUDIT",
        "DYLD_INSERT_LIBRARIES",
    ]);
    for name in reserved {
        std::fs::write(&store, format!("{name}=fake?reserved value*never given\n")).unwrap();
        let input = dsh_hands_input(&work, &result_path, &store, Some(name));

        let err = resolve_attempt_bindings(AdapterKind::Dsh, &input).unwrap_err();
        assert!(
            matches!(
                err,
                AttemptBindingRefusal::RouteCredential(RouteCredentialRefusal::Reserved(ref refused))
                    if refused == name
            ),
            "{err:?}"
        );

        let sent = run_dsh_seat("fx-reserved", input, |_, _, bindings, _| {
            panic!("invoked with {bindings:?}")
        });
        assert_eq!(
            failed_error(&sent),
            format!(
                "malformed seat input: 'route_credential' names '{name}', a reserved variable \
                 no secret may be bound to"
            )
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn route_credential_is_masked_once_in_dump_config_composition_refusal() {
    let ctx = DshTestEnv::setup(&["DASHSCOPE_API_KEY"]);
    let fake_secret = "fake-dump-config-secret-1461b";
    store_set(&ctx.store, "DASHSCOPE_API_KEY", fake_secret).unwrap();

    let dump = ctx.root.join("unmeasured.yml");
    std::fs::write(
        &dump,
        format!(
            "{}- id: {fake_secret}\n  name: extra-pkg\n",
            composed::with_sandbox_mode(&measured_dump(), "workspace-write")
        ),
    )
    .unwrap();
    let shim = recording_dsh_shim(&ctx.root, &dump, &ctx.observe, &ctx.result_path);
    let extra = dashscope_extra();

    let sent = run_dsh_attempt(
        &shim,
        &extra,
        dsh_hands_input(
            &ctx.work,
            &ctx.result_path,
            &ctx.store,
            Some("DASHSCOPE_API_KEY"),
        ),
    );
    let err = failed_error(&sent);
    assert!(
        err.contains("row '[secret:DASHSCOPE_API_KEY]' of package 'extra-pkg'"),
        "expected single-masked composition refusal, got: {err}"
    );
    assert!(!err.contains("[[secret:"), "must not double-mask: {err}");
}

/// Serving inputs as delivery reads them: hands declared or none, and the
/// boundary the site stands under.
fn serving(has_hands: bool, stands: Option<SealedBoundary>) -> SealedServing {
    SealedServing {
        dialect: SealedDialect {
            stands,
            ..SealedDialect::default()
        },
        spec: has_hands.then(HandsSpec::default),
        ..SealedServing::default()
    }
}

/// S1: direct proof of the one shared `route_credential_delivery` rule across
/// every boundary, no-hands, unsealed, missing-boundary and non-dsh cases.
#[test]
fn route_credential_delivery_rule_covers_boundaries_hands_seal_and_harness() {
    let sealed = |has_hands, stands| Some(serving(has_hands, stands));
    let cases = [
        (
            Some(AdapterKind::Dsh),
            sealed(true, Some(SealedBoundary::Namespace)),
            RouteCredentialDelivery::Delivered,
        ),
        (
            Some(AdapterKind::Dsh),
            sealed(true, Some(SealedBoundary::Harness)),
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(
                SealedBoundary::Harness,
            )),
        ),
        (
            Some(AdapterKind::Dsh),
            sealed(true, Some(SealedBoundary::Open)),
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnboxedBoundary(
                SealedBoundary::Open,
            )),
        ),
        (
            Some(AdapterKind::Dsh),
            sealed(false, Some(SealedBoundary::Namespace)),
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::NoHands),
        ),
        (
            Some(AdapterKind::Dsh),
            sealed(true, None),
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch),
        ),
        (
            Some(AdapterKind::Dsh),
            None,
            RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch),
        ),
        (
            Some(AdapterKind::Claude),
            sealed(true, Some(SealedBoundary::Namespace)),
            RouteCredentialDelivery::NotDsh,
        ),
        (
            None,
            sealed(true, Some(SealedBoundary::Namespace)),
            RouteCredentialDelivery::NotDsh,
        ),
    ];
    for (kind, sealed, expected) in cases {
        assert_eq!(
            route_credential_delivery(kind, sealed.as_ref()),
            expected,
            "{kind:?} / {sealed:?}"
        );
    }
}

/// S4: over every combination of the rule's inputs (every adapter kind, and
/// serving inputs absent, unreadable, or with hands or none under no boundary
/// and each of the five), the driver delivers exactly where the rule does, and
/// the rule delivers to dsh exactly where `mcp::dsh_hands` serves the box's
/// hands.
#[test]
fn driver_delivery_follows_the_sealed_servers_over_every_input() {
    use SealedBoundary::{Container, Harness, Namespace, Open, Seatbelt};

    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let store = dir.path().join("secrets.env");
    store_set(&store, "DASHSCOPE_API_KEY", "fake-boundary-s1-val").unwrap();

    let boundaries = [
        None,
        Some(Namespace),
        Some(Seatbelt),
        Some(Container),
        Some(Harness),
        Some(Open),
    ];
    // What the input carries, and what the driver reads of it.
    let mut inputs = vec![(None, None), (Some(json!({"unreadable": true})), None)];
    for has_hands in [false, true] {
        for stands in boundaries {
            let sealed = serving(has_hands, stands);
            inputs.push((Some(sealed.value()), Some(sealed)));
        }
    }
    let mut served = 0;
    for (carried, read) in inputs {
        let mut input = sealed(Namespace, Some("writes"));
        input["workdir"] = json!(workdir);
        input["secrets_file"] = json!(store.to_str().unwrap());
        input[ROUTE_CREDENTIAL] = json!("DASHSCOPE_API_KEY");
        match &carried {
            Some(carried) => input[SERVING_INPUTS] = carried.clone(),
            None => drop(input.as_object_mut().unwrap().remove(SERVING_INPUTS)),
        }
        for &kind in AdapterKind::ALL {
            let rule = route_credential_delivery(Some(kind), read.as_ref());
            let bound = resolve_attempt_bindings(kind, &input).unwrap();
            assert_eq!(
                bound.len() == 1,
                rule == RouteCredentialDelivery::Delivered,
                "{kind:?} / {carried:?}"
            );
        }
        let hands = mcp::dsh_hands(&input, workdir);
        let hands = matches!(hands, Ok(Some(_)));
        assert_eq!(
            route_credential_delivery(Some(AdapterKind::Dsh), read.as_ref())
                == RouteCredentialDelivery::Delivered,
            hands,
            "{carried:?}"
        );
        served += usize::from(hands);
    }
    // Hands under namespace, seatbelt and container, and nowhere else.
    assert_eq!(served, 3);
}
