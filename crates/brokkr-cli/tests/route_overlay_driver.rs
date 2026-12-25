#![cfg(unix)]

//! A compiled route overlay, end to end: the adapter's route declares it,
//! the ENGINE binds it into the private start context, and the REAL
//! `{brokkr} driver dsh` reads that context and refuses a changed file
//! (its one read and digest equality) or an absent binding
//! (`PatchUnbound`). `route_overlay::claim` is private to
//! `brokkr-drivers`, so the honest cross-crate form is the driver the
//! engine actually spawns.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::realms::Boundary;
use brokkr_runtime::agents::{Candidate, Lowering};
use brokkr_runtime::bundle::SeatBody;
use brokkr_runtime::{Bundle, Engine, Invocation};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::qoder_driver::env_guard::EnvGuard;

/// The shipped route overlay the driver's own tests use, byte for byte.
const OVERLAY: &[u8] =
    include_bytes!("../../brokkr-drivers/src/adapters/route_overlay/spark_glm_route.yml");

const CONCRETE: &str = "spark-glm/GLM-5.3-Flash-EXL3";

/// Whether this test runs in an engine of its own (#403). Starting an engine
/// makes the process its attempts' child subreaper, so an in-process engine
/// would make the whole `it` binary one. The stray orphans other tests leave
/// on purpose (test_shards' leak stubs) would then stay this binary's
/// zombies, and read as still running. Each test here re-executes the
/// binary on its own full path, alone.
fn own_engine(test: &str) -> bool {
    brokkr_protocol::process::in_its_own_engine(&format!("route_overlay_driver::{test}"))
}

pub(crate) fn write(path: &Path, body: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

/// The one-step recipe's policy: `work` to `review` to `done`.
pub(crate) fn policy() -> Value {
    json!({
        "phases": ["work", "review", "done"],
        "initial": "work",
        "terminal": ["done"],
        "rules": [
            {"id": "advance", "from": "work", "result": "complete", "next": "review", "reason": "w"},
            {"id": "close", "from": "review", "result": "clean", "next": "done", "reason": "r"},
        ],
    })
}

/// A composed driver that logs the one `start` it is sent and answers it,
/// written with a shebang so the composed argv's first token can be this
/// file while the adapter's template still dispatches the `dsh` kind.
fn shim(root: &Path) -> PathBuf {
    let log = root.join("start.log");
    let path = root.join("shim");
    let body = format!(
        "#!/bin/sh\n\
         log={log}\n\
         read -r hello\n\
         printf '%s\\n' '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"cap\",\"type\":\"capabilities\",\"driver\":\"test\",\"version\":\"1\",\"supports\":[]}}'\n\
         while read -r line; do\n\
         printf '%s\\n' \"$line\" > \"$log\"\n\
         case \"$line\" in *start*) break ;; esac\n\
         done\n\
         eid=$(printf '%s' \"$line\" | sed 's/.*\"effect_id\":\"\\([^\"]*\\)\".*/\\1/')\n\
         aid=$(printf '%s' \"$line\" | sed 's/.*\"attempt_id\":\"\\([^\"]*\\)\".*/\\1/')\n\
         printf '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"a\",\"type\":\"accepted\",\"effect_id\":\"%s\",\"attempt_id\":\"%s\"}}\\n' \"$eid\" \"$aid\"\n\
         printf '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"c\",\"type\":\"checkpoint\",\"effect_id\":\"%s\",\"attempt_id\":\"%s\",\"data\":{{\"step\":\"session-started\",\"session_id\":\"s1\"}}}}\\n' \"$eid\" \"$aid\"\n\
         printf '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"r\",\"type\":\"result\",\"effect_id\":\"%s\",\"attempt_id\":\"%s\",\"status\":\"succeeded\",\"result\":{{\"result\":\"complete\"}}}}\\n' \"$eid\" \"$aid\"\n\
         read -r done\n",
        log = shell_quote(&log),
    );
    std::fs::write(&path, body).unwrap();
    make_executable(&path);
    path
}

pub(crate) fn make_executable(path: &Path) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).unwrap();
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

/// The shipped adapter's measured MCP carriage is what admits a strict
/// gate seat; only its provider row and invocation move for this fixture.
fn adapter() -> Value {
    let shipped = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/dsh.json"),
    )
    .unwrap();
    let mut adapter: Value = serde_json::from_str(&shipped).unwrap();
    adapter["models"] = json!({"spark": CONCRETE});
    adapter["routes"]["spark-glm"] = json!({
        "egress": "local",
        "overlay": {
            "file": "overlays/spark_glm_route.yml",
            "sha256": sha256_bytes(OVERLAY),
        },
    });
    adapter
}

/// The adapter declaring the overlay, an agent pinned through the route,
/// and a one-step recipe.
fn tree(root: &Path) -> PathBuf {
    write(&root.join("adapters/overlays/spark_glm_route.yml"), OVERLAY);
    write(&root.join("agents/charters/tester.md"), b"# tester\n");
    write(
        &root.join("agents/tester.json"),
        &serde_json::to_vec(&json!({
            "description": "the route's tester",
            "charter": "charters/tester.md",
            "models": ["spark"],
            "efforts": {},
            "limits": {"max_attempts": 1, "timeout_seconds": 5},
        }))
        .unwrap(),
    );
    write(
        &root.join("adapters/dsh.json"),
        &serde_json::to_vec(&adapter()).unwrap(),
    );
    let recipe = root.join("recipe");
    write(
        &recipe.join("policy.json"),
        &serde_json::to_vec(&policy()).unwrap(),
    );
    write(
        &recipe.join("bundle.json"),
        &serde_json::to_vec(&json!({
            "name": "route",
            "policy": "policy.json",
            "seats": {
                "work": {
                    "results": ["complete"],
                    "agent": "tester",
                    "limits": {"max_attempts": 1, "timeout_seconds": 5},
                },
                "review": {
                    "results": ["clean"],
                    "agent": "tester",
                    "limits": {"max_attempts": 1, "timeout_seconds": 5},
                },
            },
        }))
        .unwrap(),
    );
    recipe
}

fn patch_words(words: &mut [String], from: &str, to: &str) {
    for part in words.iter_mut() {
        if part == from {
            *part = to.to_string();
        }
    }
}

fn patch_candidate(candidate: &mut Candidate, from: &str, to: &str) {
    patch_words(&mut candidate.argv, from, to);
    if let Lowering::Composed(composition) = &mut candidate.lowering {
        for segment in composition.segments.iter_mut() {
            patch_words(&mut segment.argv, from, to);
        }
    }
}

/// Point every composed `{brokkr}` at `to`: the compiler expanded it to
/// this test's executable, and the run needs either the driver shim or
/// the built binary.
pub(crate) fn patch(bundle: &mut Bundle, to: &str) {
    let from = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    for seat in bundle.seats.values_mut() {
        match &mut seat.body {
            SeatBody::Invocation(Invocation::Single {
                command,
                candidates,
                ..
            }) => {
                patch_words(command, &from, to);
                for candidate in candidates.iter_mut() {
                    patch_candidate(candidate, &from, to);
                }
            }
            SeatBody::Invocation(Invocation::Panel { members, .. }) => {
                for member in members.iter_mut() {
                    patch_words(&mut member.command, &from, to);
                    for candidate in member.candidates.iter_mut() {
                        patch_candidate(candidate, &from, to);
                    }
                }
            }
            SeatBody::Sequence { .. } | SeatBody::Select { .. } => {}
        }
    }
}

fn compile(root: &Path, recipe: &Path, to: &str) -> Bundle {
    let mut bundle = Bundle::compile_with_realm(
        recipe,
        &root.join("agents"),
        &root.join("adapters"),
        None,
        None,
        Boundary::Namespace,
    )
    .expect("the declaring recipe compiles");
    patch(&mut bundle, to);
    bundle
}

/// The overlay fixture driven by the logging shim, which reports the
/// private context the engine built.
fn shim_fixture() -> (tempfile::TempDir, PathBuf, Bundle) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let shim = shim(&root);
    let recipe = tree(&root);
    let bundle = compile(&root, &recipe, shim.to_str().unwrap());
    (home, root, bundle)
}

/// The same fixture driven by the built binary, so the real dsh driver
/// claims the overlay the engine bound.
fn real_fixture() -> (tempfile::TempDir, PathBuf, Bundle) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let recipe = tree(&root);
    let bundle = compile(&root, &recipe, crate::built::bare_path());
    (home, root, bundle)
}

/// Run `bundle` from `run` and return its journal. How the drive ended and
/// what the journal holds are printed, which libtest shows only for a test
/// that fails, so a failure says why its run ended (#1082).
fn run(run: &Path, bundle: Bundle) -> Vec<brokkr_core::envelope::EventEnvelope> {
    // This test runs in its own engine process. Give its broker a private
    // coordination root so other test engines cannot spend its admission budget.
    let home = tempfile::tempdir().unwrap();
    let mut env = EnvGuard::lock();
    env.set("HOME", home.path().canonicalize().unwrap());
    std::fs::create_dir_all(run.join("work")).unwrap();
    let store = Store::open(&run.join("forge.db")).unwrap();
    let mut engine = Engine::start(store, bundle, "route", Some(run.to_path_buf())).unwrap();
    let driven = engine.drive();
    let events = engine.store.load(&engine.run_id).unwrap();
    let journal: Vec<_> = events
        .iter()
        .map(|event| (event.seq, event.event_type))
        .collect();
    eprintln!(
        "the drive ended {driven:?}; the journal holds {journal:?}; its last reason: {:?}",
        failure(&events)
    );
    events
}

/// The private start context the logging shim received.
fn start_context(root: &Path) -> Value {
    let logged = std::fs::read_to_string(root.join("start.log"))
        .expect("the shim logs one start (the drive's end is printed above)");
    let start: Value = serde_json::from_str(logged.trim()).expect("the logged line is a message");
    start["input"]["resume_context"].clone()
}

/// The failure text the run journaled, if any.
fn failure(events: &[brokkr_core::envelope::EventEnvelope]) -> String {
    events
        .iter()
        .rev()
        .find_map(|event| event.payload.get("reason").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string()
}

#[test]
fn a_compiled_declaring_adapter_binds_its_route_overlay_at_the_private_context() {
    if !own_engine("a_compiled_declaring_adapter_binds_its_route_overlay_at_the_private_context") {
        return;
    }
    let (_home, root, bundle) = shim_fixture();
    let _ = run(&root, bundle);
    assert_eq!(
        start_context(&root)["route_overlay"],
        json!({
            "value": "adapters/overlays/spark_glm_route.yml",
            "digest": sha256_bytes(OVERLAY),
        })
    );
}

/// The engine never re-hashes the declared file: a byte changed after the
/// compile still travels with the adapter's declared digest, which is the
/// digest the driver's one read must reproduce.
#[test]
fn a_declared_overlay_changed_after_the_compile_still_carries_the_declared_digest() {
    if !own_engine("a_declared_overlay_changed_after_the_compile_still_carries_the_declared_digest")
    {
        return;
    }
    let (_home, root, bundle) = shim_fixture();
    let declared = sha256_bytes(OVERLAY);
    let changed = b"- id: llm-pi-ai\n  config:\n    providers: {}\n";
    std::fs::write(root.join("adapters/overlays/spark_glm_route.yml"), changed).unwrap();
    assert_ne!(
        sha256_bytes(changed),
        declared,
        "the changed bytes are not the declared digest, so the driver's equality refuses"
    );
    let _ = run(&root, bundle);
    assert_eq!(start_context(&root)["route_overlay"]["digest"], declared);
}

#[test]
fn a_changed_declared_overlay_is_refused_by_the_drivers_digest_check() {
    if !own_engine("a_changed_declared_overlay_is_refused_by_the_drivers_digest_check") {
        return;
    }
    let (_home, root, bundle) = real_fixture();
    std::fs::write(
        root.join("adapters/overlays/spark_glm_route.yml"),
        b"- id: llm-pi-ai\n  config:\n    providers: {}\n",
    )
    .unwrap();
    let said = failure(&run(&root, bundle));
    assert!(
        said.contains("do not hash to the bound manifest digest"),
        "the driver's digest refusal is the run's outcome: {said}"
    );
}

#[test]
fn a_library_outside_the_run_tree_refuses_the_start_with_patch_unbound() {
    if !own_engine("a_library_outside_the_run_tree_refuses_the_start_with_patch_unbound") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let (run_root, library) = (root.join("run"), root.join("library"));
    std::fs::create_dir_all(&run_root).unwrap();
    let recipe = tree(&library);
    let bundle = compile(&library, &recipe, crate::built::bare_path());
    let said = failure(&run(&run_root, bundle));
    assert!(
        said.contains("a `--patch` with no bound route overlay"),
        "the driver's PatchUnbound refusal is the run's outcome: {said}"
    );
    assert!(!said.contains("do not hash"), "{said}");
}

/// Second model's overlay on the same `spark-glm` route for per-model R4/R5
/// tests (#1588): same measured route, distinct model id and byte content.
const OVERLAY_B: &[u8] = concat!(
    "- id: llm-pi-ai\n",
    "  config:\n",
    "    providers:\n",
    "      spark-glm:\n",
    "        displayName: DGX Spark vLLM (GLM Pro)\n",
    "        apiKeyEnv: SPARK_API_KEY\n",
    "        api: openai-completions\n",
    "        baseURL: http://host:8888/v1\n",
    "        models:\n",
    "          - id: GLM-5.4-Pro\n",
    "            contextWindow: 131072\n",
    "            maxTokens: 16384\n",
)
.as_bytes();

const MODEL_A: &str = "GLM-5.3-Flash-EXL3";
const MODEL_B: &str = "GLM-5.4-Pro";

fn per_model_adapter(overlay_a: (&str, &[u8]), overlay_b: (&str, &[u8])) -> Value {
    let mut base = adapter();
    base["models"] = json!({
        "model-a": format!("spark-glm/{MODEL_A}"),
        "model-b": format!("spark-glm/{MODEL_B}"),
    });
    base["routes"]["spark-glm"] = json!({
        "egress": "local",
        "overlays": {
            MODEL_A: {"file": overlay_a.0, "sha256": sha256_bytes(overlay_a.1)},
            MODEL_B: {"file": overlay_b.0, "sha256": sha256_bytes(overlay_b.1)},
        },
    });
    base
}

fn seat_ref(result: &str, agent: &str) -> Value {
    json!({
        "results": [result],
        "agent": agent,
        "limits": {"max_attempts": 1, "timeout_seconds": 10},
    })
}

fn per_model_tree(root: &Path, dsh: Value, work_agent: &str, review_agent: &str) -> PathBuf {
    write(&root.join("adapters/overlays/model_a.yml"), OVERLAY);
    write(&root.join("adapters/overlays/model_b.yml"), OVERLAY_B);
    write(&root.join("agents/charters/tester.md"), b"# tester\n");
    for (name, alias) in [("tester-a", "model-a"), ("tester-b", "model-b")] {
        let spec = json!({
            "description": format!("tester for {alias}"),
            "charter": "charters/tester.md",
            "models": [alias],
            "efforts": {},
            "limits": {"max_attempts": 1, "timeout_seconds": 10},
        });
        write(
            &root.join(format!("agents/{name}.json")),
            &serde_json::to_vec(&spec).unwrap(),
        );
    }
    write(
        &root.join("adapters/dsh.json"),
        &serde_json::to_vec(&dsh).unwrap(),
    );
    let recipe = root.join("recipe");
    write(
        &recipe.join("policy.json"),
        &serde_json::to_vec(&policy()).unwrap(),
    );
    let manifest = json!({
        "name": "route",
        "policy": "policy.json",
        "seats": {
            "work": seat_ref("complete", work_agent),
            "review": seat_ref("clean", review_agent),
        },
    });
    write(
        &recipe.join("bundle.json"),
        &serde_json::to_vec(&manifest).unwrap(),
    );
    recipe
}

/// Wrapper around the real `brokkr` binary pointing `BROKKR_DSH_BIN` at a
/// fake `dsh` script, isolating `HOME` and `DSH_HOME`.
fn wrapped_real_driver(root: &Path, dsh_script: &str) -> PathBuf {
    let dsh = root.join("fake/dsh");
    write(&dsh, dsh_script.as_bytes());
    make_executable(&dsh);
    let home = root.join("fake/home");
    std::fs::create_dir_all(&home).unwrap();
    let wrapper = root.join("fake/brokkr");
    let body = format!(
        "#!/bin/sh\n\
         unset DSH_HOME\n\
         export HOME={home} BROKKR_DSH_BIN={dsh}\n\
         exec {brokkr} \"$@\"\n",
        home = shell_quote(&home),
        dsh = shell_quote(&dsh),
        brokkr = shell_quote(Path::new(crate::built::bare_path())),
    );
    write(&wrapper, body.as_bytes());
    make_executable(&wrapper);
    wrapper
}

#[test]
fn two_models_on_one_route_start_through_the_driver_with_their_own_overlay_bytes() {
    if !own_engine("two_models_on_one_route_start_through_the_driver_with_their_own_overlay_bytes")
    {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let captured_a = root.join("captured_a.yml");
    let captured_b = root.join("captured_b.yml");
    let fake_dsh = format!(
        "#!/bin/sh\n\
         case \"$1\" in --version|-V|-v) printf '0.2.1-rc.2\\n'; exit 0 ;; esac\n\
         patch_file=\n\
         prev=\n\
         last=\n\
         for a in \"$@\"; do\n\
           if [ \"$prev\" = --patch ]; then patch_file=\"$a\"; fi\n\
           prev=\"$a\"\n\
           last=\"$a\"\n\
         done\n\
         [ \"$last\" = - ] || exit 5\n\
         result_file=$(cat | grep -oE '/[^[:space:]]+/\\.forge/results/[^[:space:]]+\\.json' | head -n 1)\n\
         if grep -q 'model: {MODEL_A}' \"$patch_file\"; then\n\
           cp \"$patch_file\" {captured_a}\n\
           printf '{{\"result\":\"complete\",\"notes\":\"model a\"}}' > \"$result_file\"\n\
         elif grep -q 'model: {MODEL_B}' \"$patch_file\"; then\n\
           cp \"$patch_file\" {captured_b}\n\
           printf '{{\"result\":\"clean\",\"notes\":\"model b\"}}' > \"$result_file\"\n\
         else\n\
           exit 9\n\
         fi\n",
        captured_a = shell_quote(&captured_a),
        captured_b = shell_quote(&captured_b),
    );
    let wrapper = wrapped_real_driver(&root, &fake_dsh);
    let adapter = per_model_adapter(
        ("overlays/model_a.yml", OVERLAY),
        ("overlays/model_b.yml", OVERLAY_B),
    );
    let recipe = per_model_tree(&root, adapter, "tester-a", "tester-b");
    let bundle = compile(&root, &recipe, wrapper.to_str().unwrap());
    let events = run(&root, bundle);
    let succeeded = events
        .iter()
        .filter(|e| e.event_type == brokkr_core::envelope::EventType::EffectSucceeded)
        .count();
    assert_eq!(
        succeeded,
        2,
        "both per-model seats must start and succeed; last failure: {}",
        failure(&events)
    );

    let bytes_a = std::fs::read_to_string(&captured_a).expect("seat A staged patch");
    let bytes_b = std::fs::read_to_string(&captured_b).expect("seat B staged patch");
    let overlay_a_text = std::str::from_utf8(OVERLAY).unwrap();
    let overlay_b_text = std::str::from_utf8(OVERLAY_B).unwrap();
    assert!(
        bytes_a.contains(overlay_a_text),
        "seat A's staged --patch must carry model A's overlay:\n{bytes_a}"
    );
    assert!(
        !bytes_a.contains(MODEL_B) && !bytes_a.contains("131072"),
        "seat A's staged --patch must not carry model B's overlay:\n{bytes_a}"
    );
    assert!(
        bytes_b.contains(overlay_b_text),
        "seat B's staged --patch must carry model B's overlay:\n{bytes_b}"
    );
    assert!(
        !bytes_b.contains(MODEL_A) && !bytes_b.contains("200000"),
        "seat B's staged --patch must not carry model A's overlay:\n{bytes_b}"
    );
}

#[test]
fn swapped_per_model_overlay_entries_refuse_both_seats_with_unpinned_model() {
    if !own_engine("swapped_per_model_overlay_entries_refuse_both_seats_with_unpinned_model") {
        return;
    }
    for (label, work_agent) in [("seat-a", "tester-a"), ("seat-b", "tester-b")] {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let started = root.join("dsh_started");
        let fake_dsh = format!(
            "#!/bin/sh\n\
             touch {started}\n\
             exit 0\n",
            started = shell_quote(&started),
        );
        let wrapper = wrapped_real_driver(&root, &fake_dsh);
        // Swapped: MODEL_A points to model_b.yml and MODEL_B points to model_a.yml.
        let swapped = per_model_adapter(
            ("overlays/model_b.yml", OVERLAY_B),
            ("overlays/model_a.yml", OVERLAY),
        );
        let recipe = per_model_tree(&root, swapped, work_agent, work_agent);
        let bundle = compile(&root, &recipe, wrapper.to_str().unwrap());
        let said = failure(&run(&root, bundle));
        assert!(
            said.contains("the route names a model the seat did not pin"),
            "{label}: expected driver UnpinnedModel refusal, got: {said}"
        );
        assert!(
            !started.exists(),
            "{label}: swapped overlay must refuse before launching dsh"
        );
    }
}

#[test]
fn per_model_overlay_pin_behavior_and_unrelated_recipe_identity() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let adapter = per_model_adapter(
        ("overlays/model_a.yml", OVERLAY),
        ("overlays/model_b.yml", OVERLAY_B),
    );
    let recipe_a = per_model_tree(&root, adapter, "tester-a", "tester-a");

    // An unrelated recipe hiring a model on `claude` (no model on `dsh`).
    let claude =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/claude.json"))
            .unwrap();
    write(&root.join("adapters/claude.json"), &claude);
    write(
        &root.join("agents/unrelated-agent.json"),
        &serde_json::to_vec(&json!({
            "description": "unrelated claude agent",
            "charter": "charters/tester.md",
            "models": ["sonnet"],
            "efforts": {"sonnet": "medium"},
            "limits": {"max_attempts": 1, "timeout_seconds": 5},
        }))
        .unwrap(),
    );
    let unrelated = root.join("unrelated");
    write(
        &unrelated.join("policy.json"),
        &serde_json::to_vec(&policy()).unwrap(),
    );
    write(
        &unrelated.join("bundle.json"),
        &serde_json::to_vec(&json!({
            "name": "unrelated",
            "policy": "policy.json",
            "seats": {
                "work": seat_ref("complete", "unrelated-agent"),
                "review": seat_ref("clean", "unrelated-agent"),
            },
        }))
        .unwrap(),
    );

    let compile_digest = |recipe: &Path| {
        Bundle::compile_with_realm(
            recipe,
            &root.join("agents"),
            &root.join("adapters"),
            None,
            None,
            Boundary::Namespace,
        )
        .map(|b| b.manifest_digest().to_string())
    };

    let base_a = compile_digest(&recipe_a).expect("initial compile of recipe hiring model A");
    let base_unrelated = compile_digest(&unrelated).expect("initial compile of unrelated recipe");

    // Changing model B's file without updating dsh.json refuses at adapter load.
    let overlay_b_v2 = std::str::from_utf8(OVERLAY_B)
        .unwrap()
        .replace("16384", "8192")
        .into_bytes();
    write(&root.join("adapters/overlays/model_b.yml"), &overlay_b_v2);
    assert!(
        compile_digest(&recipe_a).is_err(),
        "stale sha256 on sibling entry refuses adapter load"
    );

    // Updating dsh.json with model B's new sha256 moves adapter.digest -> moves
    // recipe_a's manifest digest, while the unrelated recipe keeps its identity.
    let updated_b = per_model_adapter(
        ("overlays/model_a.yml", OVERLAY),
        ("overlays/model_b.yml", overlay_b_v2.as_slice()),
    );
    write(
        &root.join("adapters/dsh.json"),
        &serde_json::to_vec(&updated_b).unwrap(),
    );
    let after_b = compile_digest(&recipe_a).expect("compiles after updating model B sha256");
    assert_ne!(
        after_b, base_a,
        "adapter_digest hashes the consulted dsh.json file, so updating a sibling entry's sha256 moves it"
    );
    assert_eq!(
        compile_digest(&unrelated).unwrap(),
        base_unrelated,
        "a recipe hiring no model on the route keeps its identity when dsh.json changes"
    );

    // Changing model A's own overlay + sha256 moves recipe_a's digest too.
    let overlay_a_v2 = std::str::from_utf8(OVERLAY)
        .unwrap()
        .replace("32768", "16384")
        .into_bytes();
    write(&root.join("adapters/overlays/model_a.yml"), &overlay_a_v2);
    let updated_a = per_model_adapter(
        ("overlays/model_a.yml", overlay_a_v2.as_slice()),
        ("overlays/model_b.yml", overlay_b_v2.as_slice()),
    );
    write(
        &root.join("adapters/dsh.json"),
        &serde_json::to_vec(&updated_a).unwrap(),
    );
    let after_a = compile_digest(&recipe_a).expect("compiles after updating model A sha256");
    assert_ne!(after_a, after_b);
    assert_eq!(compile_digest(&unrelated).unwrap(), base_unrelated);
}
