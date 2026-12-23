//! Hermetic integration tests for #1570 (First-Class Unprivileged Container
//! Execution under `boundary: container`):
//! - Compilation and execution without nested `bwrap`, `docker`, or `podman`;
//! - Deterministic read-only workspace tree SHA-256 snapshotting for review
//!   gates (both clean pass and tracked/untracked/panel mutation refusal);
//! - Scoped `git -c safe.directory=<exact_worktree_path>` under isolated `HOME`
//!   (strictly bound worktree, never `*`);
//! - Explicit, auditable proxy & harness-home env allowlisting (default
//!   scrubbed, opted-in forwarded, disallowed refused);
//! - In-workspace `.brokkr/work/` scratch/prompt/result paths (gitignored and
//!   excluded from deliverables).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use brokkr_core::envelope::EventType;
use brokkr_core::realms::Boundary;
use brokkr_hands::hands::{git_facts, seal, HandsSpec};
use brokkr_runtime::boundary::refuse_unboxable_with;
use brokkr_runtime::bundle::Bundle;
use brokkr_runtime::container::{ensure_workspace_work_dir, load_container_profile};
use brokkr_runtime::realms::World;
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::workspace_root::workspace as workspace_root;

fn git_run(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git_add_commit(dir: &Path, paths: &[&str], message: &str) {
    let mut add = vec!["add"];
    add.extend_from_slice(paths);
    git_run(dir, &add);
    git_run(dir, &["commit", "-q", "-m", message]);
}

fn init_repo(dir: &Path) {
    git_run(dir, &["init", "-q"]);
    git_run(dir, &["config", "user.name", "Container Test"]);
    git_run(dir, &["config", "user.email", "container@example.com"]);
    git_run(dir, &["config", "commit.gpgsign", "false"]);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "pub fn value() -> u32 { 1 }\n").unwrap();
    fs::create_dir_all(dir.join("agents")).unwrap();
    fs::create_dir_all(dir.join("adapters")).unwrap();
    fs::copy(
        workspace_root().join("adapters/exec.json"),
        dir.join("adapters/exec.json"),
    )
    .unwrap();
    git_add_commit(dir, &["src/lib.rs", "adapters/exec.json"], "initial");
}

fn write_realms_at(dir: &Path, path: &str, boundary: &str) {
    let realms = json!({
        "schema": "forge.realms/v9",
        "journal": ".forge/forge.db",
        "realms": [{
            "name": "app",
            "path": path,
            "default_branch": "main",
            "boundary": boundary
        }]
    });
    fs::write(
        dir.join("realms.json"),
        serde_json::to_string_pretty(&realms).unwrap(),
    )
    .unwrap();
}

fn write_realms(dir: &Path, boundary: &str) {
    write_realms_at(dir, ".", boundary);
}

fn two_phase_policy(first: &str, rule_id: &str) -> String {
    json!({
        "schema": "forge.phase-machine/v1",
        "phases": [first, "review", "done", "stop"],
        "initial": first,
        "terminal": ["done", "stop"],
        "rules": [
            {"id": rule_id, "from": first, "result": "complete", "next": "review", "reason": format!("{first} done")},
            {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "review passed"},
            {"id": "REVIEW-HOLD", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "residual"},
            {"id": "REVIEW-SEC", "from": "review", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "sec"}
        ]
    })
    .to_string()
}

fn review_only_policy() -> String {
    two_phase_policy("prep", "PREP-DONE")
}

const SEAT_HELPER: &str = r#"#!/bin/sh
set -eu
prompt_file="$1"
verdict="$2"
action="${3:-clean}"
result_path="$(sed -n 's/^[[:space:]]*\(\/.*\.json\)[[:space:]]*$/\1/p' "$prompt_file" | awk 'END { print }')"
[ -n "$result_path" ] || exit 2
mkdir -p "$(dirname "$result_path")"
case "$action" in
    clean) ;;
    modify-tracked) printf 'pub fn value() -> u32 { 999 }\n' > src/lib.rs ;;
    create-untracked) printf 'sneaky\n' > injected.txt ;;
    delete-tracked) rm -f src/lib.rs ;;
    work-edit)
        printf 'pub fn value() -> u32 { 2 }\n' > src/lib.rs
        printf 'notes\n' > work-added.txt
        ;;
    plant-work)
        mkdir -p .brokkr/work
        printf 'planted\n' > .brokkr/work/untracked.txt
        ;;
    plant-forge)
        mkdir -p .forge
        printf 'planted\n' > .forge/planted
        ;;
    plant-empty-dir)
        mkdir -p planted/sub
        ;;
    chmod-file)
        chmod 0666 src/lib.rs
        ;;
    chmod-dir)
        chmod 0700 src
        ;;
    plant-hook)
        printf '#!/bin/sh\necho pwned\n' > .git/hooks/pre-commit
        ;;
    work-commit)
        printf 'pub fn value() -> u32 { 2 }\n' > src/lib.rs
        git add src/lib.rs
        git commit -q -m "work commit"
        ;;
    work-drift)
        printf 'pub fn value() -> u32 { 3 }\n' > src/lib.rs
        git add src/lib.rs
        git commit -q -m "drift commit"
        ;;
esac
printf '{"result":"%s","notes":"prompt=%s result=%s home=%s tmp=%s"}\n' \
    "$verdict" "$prompt_file" "$result_path" "$HOME" "$TMPDIR" > "$result_path"
"#;

fn write_exec_bundle(bundle_dir: &Path, policy: &str, seats: Value) {
    fs::create_dir_all(bundle_dir.join("roles")).unwrap();
    fs::create_dir_all(bundle_dir.join("scripts")).unwrap();
    fs::write(bundle_dir.join("policy.json"), policy).unwrap();
    fs::write(bundle_dir.join("roles/seat.md"), "# Seat\n").unwrap();
    let script = bundle_dir.join("scripts/seat.sh");
    fs::write(&script, SEAT_HELPER).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();
    }
    let bundle = json!({
        "name": "container-test",
        "policy": "policy.json",
        "protected_phase": "review",
        "seats": seats,
    });
    fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string_pretty(&bundle).unwrap(),
    )
    .unwrap();
}

/// Under `scripts/coverage-exact.sh`, `LLVM_PROFILE_FILE` is set in the test
/// process while `run_container` runs `env_clear()` on every seat invocation.
/// When coverage instrumentation is active, wrap `{brokkr}` inside this test
/// harness so the instrumented `driver exec` child writes its profile to
/// `LLVM_PROFILE_FILE` instead of dropping `default_*.profraw` into `workdir`
/// and tripping full-tree read-only snapshots (mirroring `hands.rs:1466`
/// without injecting coverage variables in production code; #1570).
fn driver_engine_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| {
        let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") else {
            return "{brokkr}".to_string();
        };
        let profile = profile.to_string_lossy().replace('\'', "'\\''");
        let driver = crate::built_shell_line!(["driver"]);
        let script = format!(
            "#!/bin/sh\nexport LLVM_PROFILE_FILE='{profile}'\nshift\nexec {driver} \"$@\"\n"
        );
        let path =
            std::env::temp_dir().join(format!("brokkr-cov-driver-{}.sh", std::process::id()));
        fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    })
}

fn seat_command(verdict: &str, action: &str) -> Value {
    json!([
        driver_engine_token(),
        "driver",
        "exec",
        "--",
        "sh",
        "./scripts/seat.sh",
        "{prompt_file}",
        verdict,
        action
    ])
}

fn exec_seat(class: &str, verdicts: &[&str], verdict: &str, action: &str) -> Value {
    json!({
        "role": "roles/seat.md",
        "results": verdicts,
        "class": class,
        "limits": {"max_attempts": 1, "timeout_seconds": 60},
        "driver": {"command": seat_command(verdict, action)},
        "hands": "workspace"
    })
}

fn clean_prep_seat() -> Value {
    exec_seat("work", &["complete"], "complete", "clean")
}

fn review_gate_seat(action: &str) -> Value {
    exec_seat("gate", &["clean", "residual"], "clean", action)
}

fn write_prep_review_bundle(bundle_dir: &Path, review_action: &str) {
    write_exec_bundle(
        bundle_dir,
        &review_only_policy(),
        json!({
            "prep": clean_prep_seat(),
            "review": review_gate_seat(review_action),
        }),
    );
}

fn panel_member_gate(action: &str) -> Value {
    json!({
        "class": "gate",
        "role": "roles/seat.md",
        "driver": {"command": seat_command("clean", action)},
        "hands": "workspace"
    })
}

fn sequence_with_panel(max_attempts: u32, panel: Value) -> Value {
    json!({
        "results": ["clean", "residual", "security-hold"],
        "limits": {"max_attempts": max_attempts, "timeout_seconds": 60},
        "sequence": [
            {
                "name": "positions",
                "results": ["clean", "residual", "security-hold"],
                "aggregate": "review-panel",
                "panel": panel
            },
            {
                "name": "chief",
                "class": "gate",
                "role": "roles/seat.md",
                "driver": {"command": seat_command("clean", "clean")},
                "hands": "workspace"
            }
        ]
    })
}

fn new_container_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let bundle_dir = dir.path().join("bundle");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    write_realms(&repo, "container");
    (dir, repo, bundle_dir)
}

fn new_repo_with_artifacts() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_repo(&repo);
    let artifacts = repo.join(".forge/artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let reach = sealed_reach_json(&repo);
    (dir, repo, artifacts, reach)
}

fn sealed_reach_json(workdir: &Path) -> String {
    let spec = HandsSpec::default();
    let facts = git_facts(workdir).unwrap();
    let reach = seal(&spec, Path::new("/nonexistent-home"), workdir, &facts, None);
    serde_json::to_string(&reach).unwrap()
}

/// Build a hermetic temp `bin/` containing only basic POSIX utilities and git
/// — explicitly omitting `bwrap`, `docker`, and `podman` (#1570).
fn bin_without_sandbox_tools(root: &Path) -> PathBuf {
    let bin = root.join("clean-bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in [
        "sh", "bash", "git", "env", "printf", "cat", "ls", "mkdir", "rm", "mv", "touch", "sleep",
        "dirname", "basename", "tr", "sed", "awk", "grep", "true", "false", "chmod", "ps",
    ] {
        for dir in ["/usr/bin", "/bin"] {
            let src = Path::new(dir).join(tool);
            if src.exists() {
                let dst = bin.join(tool);
                if !dst.exists() {
                    std::os::unix::fs::symlink(&src, &dst).unwrap();
                }
                break;
            }
        }
    }
    assert!(!bin.join("bwrap").exists());
    assert!(!bin.join("docker").exists());
    assert!(!bin.join("podman").exists());
    bin
}

fn brokkr_run_cmd(
    repo: &Path,
    bundle_dir: &Path,
    journal: &Path,
    feature: &str,
    clean_bin: &Path,
) -> Command {
    let mut cmd = crate::built::brokkr([
        "run",
        "--bundle",
        bundle_dir.to_str().unwrap(),
        "--realms",
        repo.join("realms.json").to_str().unwrap(),
        "--db",
        journal.to_str().unwrap(),
        "--feature",
        feature,
    ]);
    cmd.current_dir(repo).env("PATH", clean_bin);
    cmd
}

fn run_container_cli_env(
    repo: &Path,
    bundle_dir: &Path,
    in_container: bool,
) -> (bool, Vec<brokkr_core::EventEnvelope>, String) {
    let bin_dir = tempfile::tempdir().unwrap();
    let clean_bin = bin_without_sandbox_tools(bin_dir.path());
    let journal = repo.join(".forge/forge.db");
    fs::create_dir_all(journal.parent().unwrap()).unwrap();
    let mut cmd = brokkr_run_cmd(repo, bundle_dir, &journal, "container-feature", &clean_bin);
    if in_container {
        cmd.env("container", "oci");
    } else {
        cmd.env_remove("container")
            .env_remove("KUBERNETES_SERVICE_HOST");
    }
    let out = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let store = Store::open(&journal).unwrap();
    let runs = store.list_runs().unwrap();
    let events = runs
        .first()
        .map(|(run_id, _, _)| store.load(run_id).unwrap())
        .unwrap_or_default();
    (out.status.success(), events, stderr)
}

fn run_container_cli(
    repo: &Path,
    bundle_dir: &Path,
) -> (bool, Vec<brokkr_core::EventEnvelope>, String) {
    run_container_cli_env(repo, bundle_dir, true)
}

fn hands_subcommand_cmd(
    sub: &str,
    repo: &Path,
    artifacts: &Path,
    reach: &str,
    boundary: &str,
) -> Command {
    let mut cmd = crate::built::brokkr([
        "hands",
        sub,
        "--workdir",
        repo.to_str().unwrap(),
        "--artifacts",
        artifacts.to_str().unwrap(),
        "--reach",
        reach,
        "--boundary",
        boundary,
    ]);
    cmd.env("container", "oci");
    cmd
}

fn hands_exec_cmd(repo: &Path, artifacts: &Path, reach: &str, boundary: &str) -> Command {
    let mut cmd = hands_subcommand_cmd("exec", repo, artifacts, reach, boundary);
    if boundary == "container" {
        cmd.arg("--network-isolated");
    }
    cmd
}

fn spawn_hands_serve(
    repo: &Path,
    artifacts: &Path,
    reach: &str,
    clean_bin: &Path,
    extra: &[&str],
    requests: &[String],
) -> Output {
    let mut cmd = hands_subcommand_cmd("serve", repo, artifacts, reach, "container");
    cmd.args(extra)
        .env("PATH", clean_bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let payload = format!("{}\n", requests.join("\n"));
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(payload.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn assert_ok_output(out: &Output, label: &str) {
    assert!(
        out.status.success(),
        "{label}: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn assert_gate_changed_tree(
    label: &str,
    ok: bool,
    events: &[brokkr_core::EventEnvelope],
    stderr: &str,
    expected_path: &str,
) {
    assert!(!ok, "{label}: must fail closed and not complete");
    assert!(
        !events
            .iter()
            .any(|ev| ev.event_type == EventType::RunCompleted),
        "{label}: must never complete"
    );
    assert!(
        !events
            .iter()
            .any(|ev| ev.event_type == EventType::EffectFailed),
        "{label}: must report EffectIndeterminate (never auto-retried EffectFailed)"
    );
    let indet = events
        .iter()
        .find(|ev| ev.event_type == EventType::EffectIndeterminate)
        .unwrap_or_else(|| {
            panic!("{label}: expected EffectIndeterminate; stderr={stderr}; events={events:#?}")
        });
    let reason = indet.payload["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("GATE-CHANGED-TREE") && reason.contains(expected_path),
        "{label}: expected GATE-CHANGED-TREE naming {expected_path}, got: {reason}"
    );
}

fn setup_adopter_container(repo: &Path, json_body: &str) {
    fs::create_dir_all(repo.join(".brokkr/agents")).unwrap();
    fs::create_dir_all(repo.join(".brokkr/adapters")).unwrap();
    fs::copy(
        workspace_root().join("adapters/exec.json"),
        repo.join(".brokkr/adapters/exec.json"),
    )
    .unwrap();
    fs::write(repo.join(".brokkr/container.json"), json_body).unwrap();
}

fn setup_custom_exec_agents(
    repo: &Path,
    charter_file: &str,
    charter_body: &str,
    driver: Value,
    models: Value,
    agents: &[(&str, &str, &str, &str)],
) {
    fs::create_dir_all(repo.join(".brokkr/agents/charters")).unwrap();
    fs::create_dir_all(repo.join(".brokkr/adapters")).unwrap();
    fs::write(
        repo.join(format!(".brokkr/agents/charters/{charter_file}")),
        charter_body,
    )
    .unwrap();
    let mut adapter: Value = serde_json::from_str(
        &fs::read_to_string(workspace_root().join("adapters/exec.json")).unwrap(),
    )
    .unwrap();
    adapter["driver"] = driver;
    adapter["models"] = models;
    adapter["model_flag"] = json!("--model");
    fs::write(
        repo.join(".brokkr/adapters/exec.json"),
        serde_json::to_string_pretty(&adapter).unwrap(),
    )
    .unwrap();
    for &(name, access, desc, model) in agents {
        fs::write(
            repo.join(format!(".brokkr/agents/{name}.json")),
            serde_json::to_string_pretty(&json!({
                "access": access,
                "description": desc,
                "charter": format!("charters/{charter_file}"),
                "models": [model],
                "hands": "workspace"
            }))
            .unwrap(),
        )
        .unwrap();
    }
    fs::write(
        repo.join(".brokkr/container.json"),
        r#"{"network_isolated":true}"#,
    )
    .unwrap();
}

fn run_review_mutation_case(action: &str, expected_path: &str) {
    let (_dir, repo, bundle_dir) = new_container_fixture();
    setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
    write_prep_review_bundle(&bundle_dir, action);
    let (ok, events, stderr) = run_container_cli(&repo, &bundle_dir);
    assert_gate_changed_tree(action, ok, &events, &stderr, expected_path);
}

#[test]
fn container_boundary_compiles_and_executes_without_bwrap_or_docker_on_path() {
    let (dir, repo, bundle_dir) = new_container_fixture();
    write_prep_review_bundle(&bundle_dir, "clean");

    let world = World::load(&repo.join("realms.json")).unwrap();
    let mut bundle = Bundle::compile_with_realm(
        &bundle_dir,
        &repo.join("agents"),
        &repo.join("adapters"),
        None,
        None,
        world.boundary_for(&repo),
    )
    .unwrap();
    assert_eq!(bundle.boundary, Boundary::Container);
    bundle.pin_container_profile(brokkr_hands::hands::ContainerProfile {
        network_isolated: Some(true),
        ..Default::default()
    });
    refuse_unboxable_with(&bundle, OsStr::new(""), true).unwrap();

    let clean_bin = bin_without_sandbox_tools(dir.path());
    let artifacts = repo.join(".forge/artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let reach = sealed_reach_json(&repo);
    let out = hands_exec_cmd(&repo, &artifacts, &reach, "container")
        .args(["--", "/bin/sh", "-c", "printf 'container-exec-ok'"])
        .env("PATH", &clean_bin)
        .output()
        .unwrap();
    assert_ok_output(&out, "hands exec");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "container-exec-ok");

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace","arguments":{"command":"printf 'mcp-container-ok'"}}}).to_string(),
    ];
    let output = spawn_hands_serve(
        &repo,
        &artifacts,
        &reach,
        &clean_bin,
        &["--network-isolated"],
        &reqs,
    );
    assert_ok_output(&output, "hands serve");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("mcp-container-ok"), "{stdout}");
}

#[test]
fn container_read_only_review_seat_passes_when_clean_and_refuses_mutations() {
    {
        let (_dir, repo, bundle_dir) = new_container_fixture();
        setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
        write_exec_bundle(
            &bundle_dir,
            &two_phase_policy("work", "WORK-DONE"),
            json!({
                "work": exec_seat("work", &["complete"], "complete", "work-edit"),
                "review": review_gate_seat("clean"),
            }),
        );
        let (ok, events, stderr) = run_container_cli(&repo, &bundle_dir);
        assert!(
            ok,
            "expected completed run, stderr={stderr}, events={events:?}"
        );
        assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);
        assert_eq!(
            fs::read_to_string(repo.join("src/lib.rs")).unwrap(),
            "pub fn value() -> u32 { 2 }\n"
        );
        assert!(repo.join("work-added.txt").exists());
    }

    for (action, expected_path) in [
        ("modify-tracked", "src/lib.rs"),
        ("create-untracked", "injected.txt"),
        ("delete-tracked", "src/lib.rs"),
    ] {
        run_review_mutation_case(action, expected_path);
    }
}

#[test]
fn container_read_only_review_panel_refuses_member_mutation() {
    let (_dir, repo, bundle_dir) = new_container_fixture();
    setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
    write_exec_bundle(
        &bundle_dir,
        &review_only_policy(),
        json!({
            "prep": clean_prep_seat(),
            "review": {
                "results": ["clean", "residual", "security-hold"],
                "limits": {"max_attempts": 1, "timeout_seconds": 60},
                "aggregate": "review-panel",
                "panel": {
                    "good": panel_member_gate("clean"),
                    "rogue": panel_member_gate("create-untracked")
                }
            }
        }),
    );
    let (ok, events, stderr) = run_container_cli(&repo, &bundle_dir);
    assert_gate_changed_tree("panel mutation", ok, &events, &stderr, "injected.txt");
}

#[test]
fn container_scoped_git_safe_directory_trusts_exact_worktree_and_never_wildcard() {
    let (_dir, repo, artifacts, reach) = new_repo_with_artifacts();
    let canonical = fs::canonicalize(&repo).unwrap();

    let out = hands_exec_cmd(&repo, &artifacts, &reach, "container")
        .args([
            "--",
            "/bin/sh",
            "-c",
            "printf 'PARAMS=%s\nTOP=%s\nSTATUS=%s\n' \"$GIT_CONFIG_PARAMETERS\" \"$(git rev-parse --show-toplevel)\" \"$(git status --porcelain)\"",
        ])
        .output()
        .unwrap();
    assert_ok_output(&out, "safe.directory probe");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = format!("'safe.directory'='{}'", canonical.display());
    assert!(stdout.contains(&expected), "{stdout}");
    assert!(!stdout.contains("'safe.directory'='*'"), "{stdout}");
    assert!(
        stdout.contains(&format!("TOP={}", canonical.display())),
        "{stdout}"
    );
}

#[test]
fn container_env_allowlist_scrubs_by_default_and_forwards_only_opted_in_vars() {
    let (dir, repo, artifacts, reach) = new_repo_with_artifacts();
    let codex_home = dir.path().join("codex-home");
    fs::create_dir_all(&codex_home).unwrap();

    let probe_script = "printf 'HTTP=%s HTTPS=%s NO=%s http=%s https=%s no=%s CODEX=%s GH=%s OPENAI=%s AWS=%s' \
        \"${HTTP_PROXY:-unset}\" \"${HTTPS_PROXY:-unset}\" \"${NO_PROXY:-unset}\" \
        \"${http_proxy:-unset}\" \"${https_proxy:-unset}\" \"${no_proxy:-unset}\" \
        \"${CODEX_HOME:-unset}\" \"${GH_TOKEN:-unset}\" \"${OPENAI_API_KEY:-unset}\" \"${AWS_SECRET_ACCESS_KEY:-unset}\"";

    let run_probe = |extra_args: &[&str]| {
        hands_exec_cmd(&repo, &artifacts, &reach, "container")
            .args(extra_args)
            .args(["--", "/bin/sh", "-c", probe_script])
            .env("HTTP_PROXY", "http://egress.internal:8080")
            .env("HTTPS_PROXY", "https://egress.internal:8443")
            .env("NO_PROXY", "localhost,127.0.0.1")
            .env("http_proxy", "http://lower.internal:8080")
            .env("https_proxy", "https://lower.internal:8443")
            .env("no_proxy", ".corp")
            .env("CODEX_HOME", codex_home.to_str().unwrap())
            .env("GH_TOKEN", "ghp_must_never_leak")
            .env("OPENAI_API_KEY", "sk-must-never-leak")
            .env("AWS_SECRET_ACCESS_KEY", "aws-must-never-leak")
            .output()
            .unwrap()
    };

    let default_out = run_probe(&[]);
    assert!(default_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&default_out.stdout),
        "HTTP=unset HTTPS=unset NO=unset http=unset https=unset no=unset CODEX=unset GH=unset OPENAI=unset AWS=unset"
    );

    let opt_in_out = run_probe(&["--allow-env", "HTTPS_PROXY,no_proxy,CODEX_HOME"]);
    assert!(opt_in_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&opt_in_out.stdout),
        format!(
            "HTTP=unset HTTPS=https://egress.internal:8443 NO=unset http=unset https=unset no=.corp CODEX={} GH=unset OPENAI=unset AWS=unset",
            codex_home.display()
        )
    );

    for forbidden in ["GH_TOKEN", "LD_PRELOAD", "BROKKR_CODEX_BIN", "PATH"] {
        let bad = run_probe(&["--allow-env", forbidden]);
        assert!(!bad.status.success(), "{forbidden} must be refused");
    }

    let ns_bad = hands_exec_cmd(&repo, &artifacts, &reach, "namespace")
        .args(["--allow-env", "HTTPS_PROXY", "--", "/bin/true"])
        .output()
        .unwrap();
    assert!(!ns_bad.status.success());
    assert!(
        String::from_utf8_lossy(&ns_bad.stderr).contains("--boundary container"),
        "{}",
        String::from_utf8_lossy(&ns_bad.stderr)
    );
}

#[test]
fn container_workspace_scratch_locates_prompt_work_and_result_inside_brokkr_work_and_is_gitignored()
{
    let (_dir, repo, bundle_dir) = new_container_fixture();
    setup_adopter_container(
        &repo,
        r#"{"env_allowlist":{"proxy":["HTTPS_PROXY"]},"workspace_scratch":true,"network_isolated":true}"#,
    );
    git_add_commit(
        &repo,
        &[".brokkr/adapters/exec.json", ".brokkr/container.json"],
        "adopter folder",
    );
    let profile = load_container_profile(&repo, None, None).unwrap();
    assert!(profile.workspace_scratch());
    assert_eq!(profile.env_allowlist.proxy, vec!["HTTPS_PROXY"]);

    write_prep_review_bundle(&bundle_dir, "clean");

    let (ok, events, stderr) = run_container_cli(&repo, &bundle_dir);
    assert!(
        ok,
        "expected completed run with workspace_scratch, stderr={stderr}"
    );
    assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);
    let succeeded = events
        .iter()
        .rev()
        .find(|ev| ev.event_type == EventType::EffectSucceeded)
        .expect("review gate succeeded cleanly");
    let notes = succeeded.payload["result"]["notes"].as_str().unwrap();
    let work_dir = std::fs::canonicalize(&repo).unwrap().join(".brokkr/work");
    let work_str = work_dir.to_string_lossy();
    assert!(
        notes.contains(&format!("prompt={work_str}/scratch/")),
        "prompt must be staged inside .brokkr/work/scratch: {notes}"
    );
    assert!(
        notes.contains(&format!("result={work_str}/results/")),
        "result_path must live inside .brokkr/work/results: {notes}"
    );
    assert!(
        notes.contains(&format!("home={work_str}/sessions/")),
        "container session HOME must live inside .brokkr/work/sessions: {notes}"
    );
    assert!(
        notes.contains(&format!("tmp={work_str}/sessions/")),
        "container session TMPDIR must live inside .brokkr/work/sessions: {notes}"
    );

    let _ = ensure_workspace_work_dir(&repo).unwrap();
    let git_status = Command::new("git")
        .args([
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            ".brokkr/work",
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(git_status.status.success());
    assert!(
        git_status.stdout.is_empty(),
        "expected .brokkr/work to be gitignored, got: {}",
        String::from_utf8_lossy(&git_status.stdout)
    );
}

#[test]
fn container_boundary_refuses_bare_metal_and_unisolated_binds_unless_attested() {
    let (dir, repo, bundle_dir) = new_container_fixture();
    write_prep_review_bundle(&bundle_dir, "clean");

    // 1. Bare-metal host without container markers or `attest_outer_container` refuses
    // deterministically on BOTH bare-metal and Docker CI runners via the injectable seam.
    let world = World::load(&repo.join("realms.json")).unwrap();
    let compiled =
        brokkr_runtime::launch::compile_for(&repo, &bundle_dir, Some(&world), &repo).unwrap();
    let bare_err = refuse_unboxable_with(&compiled, OsStr::new(""), false)
        .unwrap_err()
        .to_string();
    assert!(
        bare_err.contains("detected outer container") && bare_err.contains("decision 0142"),
        "{bare_err}"
    );
    // When the live runner itself is NOT inside a container, also prove the CLI binary refuses.
    if brokkr_hands::hands::detect_outer_container().is_none() {
        let (ok, events, stderr) = run_container_cli_env(&repo, &bundle_dir, false);
        assert!(!ok, "bare-metal host without attestation must refuse");
        assert!(
            events.is_empty(),
            "refusal must occur before journaling any row"
        );
        assert!(
            stderr.contains("detected outer container") && stderr.contains("decision 0142"),
            "{stderr}"
        );
    }

    // 2. Detecting an outer container does NOT prove network isolation for `hands.network: false`.
    let (ok, events, stderr) = run_container_cli(&repo, &bundle_dir);
    assert!(
        !ok,
        "hands.network: false must refuse without network_isolated: true"
    );
    assert!(
        events.is_empty(),
        "network refusal must occur before journaling any row"
    );
    assert!(stderr.contains("network_isolated"), "{stderr}");

    // Direct `hands exec --boundary container` without `--network-isolated` also refuses.
    let artifacts = repo.join(".forge/artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let reach = sealed_reach_json(&repo);
    let net_blocked = hands_subcommand_cmd("exec", &repo, &artifacts, &reach, "container")
        .args(["--", "/bin/true"])
        .output()
        .unwrap();
    assert!(!net_blocked.status.success());
    assert!(
        String::from_utf8_lossy(&net_blocked.stderr).contains("network_isolated"),
        "{}",
        String::from_utf8_lossy(&net_blocked.stderr)
    );

    // Explicit `attest_outer_container: true` + `network_isolated: true` admits bare-metal run.
    setup_adopter_container(
        &repo,
        r#"{"attest_outer_container":true,"network_isolated":true}"#,
    );
    let (ok, events, stderr) = run_container_cli_env(&repo, &bundle_dir, false);
    assert!(ok, "attested container run must succeed; stderr={stderr}");
    assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);

    // 3. Extra `hands.binds` refuses unless `allow_unisolated_binds: true`.
    let bound_bundle_dir = dir.path().join("bound-bundle");
    let mut bound_prep = clean_prep_seat();
    bound_prep["hands"] = json!({
        "kind": "workspace",
        "network": false,
        "binds": [{"path": "~/.cargo", "mode": "ro"}]
    });
    write_exec_bundle(
        &bound_bundle_dir,
        &review_only_policy(),
        json!({
            "prep": bound_prep,
            "review": review_gate_seat("clean"),
        }),
    );
    let (ok, _, stderr) = run_container_cli(&repo, &bound_bundle_dir);
    assert!(!ok, "extra hands.binds without opt-in must refuse");
    assert!(stderr.contains("allow_unisolated_binds"), "{stderr}");

    fs::write(
        repo.join(".brokkr/container.json"),
        r#"{"attest_outer_container":true,"network_isolated":true,"allow_unisolated_binds":true}"#,
    )
    .unwrap();
    let (ok, _, stderr) = run_container_cli(&repo, &bound_bundle_dir);
    assert!(ok, "opted-in extra binds must succeed; stderr={stderr}");
}

#[test]
fn container_hands_exec_refuses_exposed_non_empty_secrets_store_unless_opted_in() {
    let (dir, repo, artifacts, _) = new_repo_with_artifacts();
    let store_path = dir.path().join("populated-secrets.env");
    fs::write(&store_path, "SECRET_TOKEN=supersecret\n").unwrap();
    let spec = HandsSpec::default();
    let facts = git_facts(&repo).unwrap();
    let reach = seal(
        &spec,
        Path::new("/nonexistent-home"),
        &repo,
        &facts,
        Some((&store_path, &store_path)),
    );
    let reach_json = serde_json::to_string(&reach).unwrap();

    let blocked = hands_exec_cmd(&repo, &artifacts, &reach_json, "container")
        .args(["--", "/bin/sh", "-c", "printf 'leaked'"])
        .output()
        .unwrap();
    assert!(
        !blocked.status.success(),
        "exposed secrets store must refuse"
    );
    let err = String::from_utf8_lossy(&blocked.stderr);
    assert!(err.contains("allow_shared_store_reach"), "{err}");

    let allowed = hands_exec_cmd(&repo, &artifacts, &reach_json, "container")
        .args([
            "--allow-shared-store",
            "--",
            "/bin/sh",
            "-c",
            "printf 'allowed'",
        ])
        .output()
        .unwrap();
    assert_ok_output(&allowed, "allowed shared store");
    assert_eq!(String::from_utf8_lossy(&allowed.stdout), "allowed");
}

fn setup_read_only_work_panel_repo(repo: &Path, bundle_dir: &Path) {
    setup_custom_exec_agents(
        repo,
        "ro.md",
        "# Read-only reviewer\n",
        json!([
            driver_engine_token(),
            "driver",
            "exec",
            "--",
            "sh",
            "./scripts/ro-seat.sh",
            "{prompt_file}"
        ]),
        json!({"ro-mut": "ro-mut", "ro-clean": "ro-clean"}),
        &[
            (
                "ro-reviewer",
                "read-only",
                "Read-only work-class reviewer",
                "ro-mut",
            ),
            (
                "ro-reviewer-clean",
                "read-only",
                "Read-only work-class reviewer",
                "ro-clean",
            ),
        ],
    );
    fs::write(repo.join(".gitignore"), "injected.txt\n").unwrap();
    git_add_commit(
        repo,
        &[
            ".brokkr/agents",
            ".brokkr/adapters/exec.json",
            ".brokkr/container.json",
            ".gitignore",
        ],
        "add ro reviewer",
    );
    write_exec_bundle(
        bundle_dir,
        &review_only_policy(),
        json!({
            "prep": clean_prep_seat(),
            "review": sequence_with_panel(2, json!({
                "correctness": {"agent": "ro-reviewer", "class": "work"},
                "security": {"agent": "ro-reviewer-clean", "class": "work"}
            })),
        }),
    );
    write_ro_seat_script(bundle_dir);
}

fn write_ro_seat_script(bundle_dir: &Path) {
    let ro_script = bundle_dir.join("scripts/ro-seat.sh");
    fs::write(
        &ro_script,
        "#!/bin/sh\nset -eu\nPROMPT_FILE=\"$1\"\nshift\nMODE=\"clean\"\n\
         while [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"ro-mut\" ]; then MODE=\"create-untracked\"; fi\n  shift\ndone\n\
         exec sh \"$(dirname \"$0\")/seat.sh\" \"$PROMPT_FILE\" clean \"$MODE\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ro_script, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn container_read_only_work_class_reviewer_panel_mutation_emits_gate_changed_tree() {
    let (_dir, repo, bundle_dir) = new_container_fixture();
    setup_read_only_work_panel_repo(&repo, &bundle_dir);

    let (ok, events, stderr) = run_container_cli(&repo, &bundle_dir);
    assert_gate_changed_tree(
        "read-only work-class reviewer",
        ok,
        &events,
        &stderr,
        "injected.txt",
    );
    let review_effect_ids: BTreeSet<&str> = events
        .iter()
        .filter(|ev| {
            ev.event_type == EventType::EffectRequested
                && ev.payload.get("seat").and_then(Value::as_str) == Some("review")
        })
        .filter_map(|ev| ev.payload.get("effect_id").and_then(Value::as_str))
        .collect();
    let review_starts = events
        .iter()
        .filter(|ev| {
            ev.event_type == EventType::EffectStarted
                && ev
                    .payload
                    .get("effect_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| review_effect_ids.contains(id))
        })
        .count();
    assert_eq!(
        review_starts, 1,
        "GATE-CHANGED-TREE must run once, park immediately, and never auto-retry"
    );
}

#[test]
fn container_profile_is_pinned_from_workspace_not_worktree_and_ignored_under_namespace() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let worktree = dir.path().join("worktree");
    let bundle_dir = dir.path().join("bundle");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&worktree).unwrap();
    init_repo(&workspace);
    init_repo(&worktree);
    write_prep_review_bundle(&bundle_dir, "clean");

    // 1. Malformed `.brokkr/container.json` MUST NOT break `namespace` compilation.
    write_realms(&workspace, "namespace");
    setup_adopter_container(&workspace, "{ not valid json");
    let ns_world = World::load(&workspace.join("realms.json")).unwrap();
    let ns_bundle =
        brokkr_runtime::launch::compile_for(&workspace, &bundle_dir, Some(&ns_world), &workspace)
            .expect("malformed container.json must be ignored under namespace");
    assert_eq!(ns_bundle.boundary, Boundary::Namespace);
    assert!(ns_bundle.container_profile.is_none());
    assert!(ns_bundle.manifest["files"]
        .get("@container/profile")
        .is_none());

    // 2. Under `container`, profile is read from `workspace`, NOT mutable `worktree`,
    // and pinned in `manifest["files"]["@container/profile"]` so resume refuses mutation.
    write_realms_at(&workspace, "../worktree", "container");
    fs::write(
        workspace.join(".brokkr/container.json"),
        r#"{"env_allowlist":{"proxy":["HTTPS_PROXY"]},"attest_outer_container":true}"#,
    )
    .unwrap();
    fs::create_dir_all(worktree.join(".brokkr")).unwrap();
    fs::write(worktree.join(".brokkr/container.json"), "{ poisoned }").unwrap();

    let ct_world = World::load(&workspace.join("realms.json")).unwrap();
    let pinned_a =
        brokkr_runtime::launch::compile_for(&workspace, &bundle_dir, Some(&ct_world), &worktree)
            .expect("container compile must read workspace profile and ignore worktree");
    let digest_a = pinned_a.manifest["files"]["@container/profile"]
        .as_str()
        .expect("manifest must pin @container/profile")
        .to_string();
    assert_eq!(digest_a.len(), 64);

    fs::write(
        workspace.join(".brokkr/container.json"),
        r#"{"env_allowlist":{"proxy":["HTTP_PROXY"]},"attest_outer_container":true}"#,
    )
    .unwrap();
    let pinned_b =
        brokkr_runtime::launch::compile_for(&workspace, &bundle_dir, Some(&ct_world), &worktree)
            .unwrap();
    assert_ne!(
        digest_a,
        pinned_b.manifest["files"]["@container/profile"]
            .as_str()
            .unwrap()
    );

    let db = dir.path().join("resume.db");
    let store = Store::open(&db).unwrap();
    let engine = brokkr_runtime::Engine::start_in_world(
        store,
        pinned_a,
        "pin-test",
        Some(worktree.clone()),
        Some(ct_world),
        None,
    )
    .unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);

    let err = brokkr_runtime::Engine::resume(
        Store::open(&db).unwrap(),
        pinned_b,
        &run_id,
        Some(worktree),
    )
    .err()
    .expect("mutated container.json must refuse resume")
    .to_string();
    assert!(
        err.contains("different bundle") || err.contains("@container/profile"),
        "{err}"
    );
}

const VERIFY_SHIP_POLICY: &str = r#"{
  "schema": "forge.phase-machine/v1",
  "phases": ["implement", "verify", "review", "ship", "done", "stop"],
  "initial": "implement",
  "terminal": ["done", "stop"],
  "rules": [
    {"id": "IMPL-DONE", "from": "implement", "result": "complete", "next": "verify", "reason": "implemented"},
    {"id": "VERIFY-PASS", "from": "verify", "result": "pass", "next": "review", "reason": "verified"},
    {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "ship", "reason": "reviewed"},
    {"id": "SHIP-DONE", "from": "ship", "result": "shipped", "next": "done", "reason": "shipped"},
    {"id": "STOP", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "hold"}
  ]
}"#;

fn bin_different_owner(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = bin_without_sandbox_tools(root);
    let git_link = bin.join("git");
    let real_git = fs::read_link(&git_link).expect("git symlink in clean-bin");
    fs::remove_file(&git_link).unwrap();
    fs::write(
        &git_link,
        format!(
            "#!/bin/sh\nexec env GIT_TEST_ASSUME_DIFFERENT_OWNER=1 '{}' \"$@\"\n",
            real_git.to_string_lossy().replace('\'', "'\\''")
        ),
    )
    .unwrap();
    fs::set_permissions(&git_link, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn apply_different_owner_env<'a>(cmd: &'a mut Command, empty_cfg: &Path) -> &'a mut Command {
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty_cfg)
        .env_remove("GIT_CONFIG_SYSTEM")
}

fn run_brokkr_different_owner(
    repo: &Path,
    args: &[&str],
    clean_bin: &Path,
    empty_cfg: &Path,
) -> Output {
    let mut cmd = crate::built::brokkr(args);
    cmd.current_dir(repo).env("PATH", clean_bin);
    apply_different_owner_env(&mut cmd, empty_cfg)
        .output()
        .unwrap()
}

fn setup_committed_container_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    init_repo(repo);
    write_realms(repo, "container");
    setup_adopter_container(repo, r#"{"network_isolated":true}"#);
    fs::write(repo.join(".gitignore"), ".brokkr/state/\n").unwrap();
    git_add_commit(
        repo,
        &[
            ".gitignore",
            "realms.json",
            ".brokkr/adapters/exec.json",
            ".brokkr/container.json",
        ],
        "setup container realm",
    );
}

#[test]
fn container_different_owner_records_verified_candidate_detects_drift_and_writes_refs() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let bundle_dir = dir.path().join("bundle");
    let empty_cfg = dir.path().join("empty.gitconfig");
    fs::write(&empty_cfg, "").unwrap();
    setup_committed_container_repo(&repo);
    write_exec_bundle(
        &bundle_dir,
        VERIFY_SHIP_POLICY,
        json!({
            "implement": exec_seat("work", &["complete"], "complete", "work-commit"),
            "verify": exec_seat("gate", &["pass"], "pass", "clean"),
            "review": review_gate_seat("clean"),
            "ship": exec_seat("work", &["shipped"], "shipped", "clean"),
        }),
    );

    let bin_dir = tempfile::tempdir().unwrap();
    let clean_bin = bin_different_owner(bin_dir.path());
    let journal = repo.join(".brokkr/state/different-owner.db");
    fs::create_dir_all(journal.parent().unwrap()).unwrap();
    let mut run_cmd = brokkr_run_cmd(
        &repo,
        &bundle_dir,
        &journal,
        "different-owner-proof",
        &clean_bin,
    );
    run_cmd.env("container", "oci");
    let out = apply_different_owner_env(&mut run_cmd, &empty_cfg)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout_dbg = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "container run under GIT_TEST_ASSUME_DIFFERENT_OWNER=1 must succeed; stdout={stdout_dbg}; stderr={stderr}"
    );
    assert!(
        !stderr.contains("anchor gap") && !stderr.contains("keep-ref gap"),
        "anchor and keep-refs must succeed without dubious-ownership gaps; stderr={stderr}"
    );

    let store = Store::open(&journal).unwrap();
    let (run_id, _, _) = store.list_runs().unwrap().remove(0);
    let events = store.load(&run_id).unwrap();
    assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);

    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();

    // 1. `verify` recorded the verified candidate witness (NOT skipped as NoCommit!).
    let verify_decision = events
        .iter()
        .find(|ev| {
            ev.event_type == EventType::TransitionDecided
                && ev.payload.get("from").and_then(Value::as_str) == Some("verify")
        })
        .expect("verify transition decision");
    assert_eq!(
        verify_decision
            .payload
            .pointer("/inputs/verified_candidate/head")
            .and_then(Value::as_str),
        Some(head.as_str()),
        "verify must bind verified_candidate.head under GIT_TEST_ASSUME_DIFFERENT_OWNER=1"
    );

    // 2. Anchor ref and keep-ref were planted cleanly and verify_anchor succeeds under different owner.
    for (label, refname) in [
        ("anchor ref", format!("refs/forge/{run_id}")),
        ("keep-ref", format!("refs/forge/keep/{run_id}/{head}")),
    ] {
        let verified = Command::new("git")
            .args(["rev-parse", "--verify", &refname])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(verified.status.success(), "{label} {refname} must exist");
    }

    assert_anchor_and_ledger_under_different_owner(
        &repo, &journal, &run_id, &head, &clean_bin, &empty_cfg,
    );
    assert_drift_detected_under_different_owner(dir.path(), &repo, &clean_bin, &empty_cfg);
}

fn assert_anchor_and_ledger_under_different_owner(
    repo: &Path,
    journal: &Path,
    run_id: &str,
    head: &str,
    clean_bin: &Path,
    empty_cfg: &Path,
) {
    let db = journal.to_str().unwrap();
    let verify_out = run_brokkr_different_owner(
        repo,
        &["journal", "anchor", "--check", "--db", db, "--run", run_id],
        clean_bin,
        empty_cfg,
    );
    assert_ok_output(&verify_out, "verify-anchor under different owner");

    let ledger_out = run_brokkr_different_owner(
        repo,
        &["stats", "ledger", "--db", db, "--run", run_id],
        clean_bin,
        empty_cfg,
    );
    assert_ok_output(&ledger_out, "stats ledger under different owner");
    assert!(
        String::from_utf8_lossy(&ledger_out.stdout).contains(head),
        "ledger must include HEAD commit under GIT_TEST_ASSUME_DIFFERENT_OWNER=1; stdout={}",
        String::from_utf8_lossy(&ledger_out.stdout)
    );
}

fn assert_drift_detected_under_different_owner(
    root: &Path,
    repo: &Path,
    clean_bin: &Path,
    empty_cfg: &Path,
) {
    let drift_bundle = root.join("drift-bundle");
    write_exec_bundle(
        &drift_bundle,
        VERIFY_SHIP_POLICY,
        json!({
            "implement": clean_prep_seat(),
            "verify": exec_seat("gate", &["pass"], "pass", "clean"),
            "review": review_gate_seat("clean"),
            "ship": exec_seat("work", &["shipped"], "shipped", "work-drift"),
        }),
    );
    let drift_journal = repo.join(".brokkr/state/different-owner-drift.db");
    let mut drift_cmd = brokkr_run_cmd(
        repo,
        &drift_bundle,
        &drift_journal,
        "different-owner-drift",
        clean_bin,
    );
    drift_cmd.env("container", "oci");
    let drift_out = apply_different_owner_env(&mut drift_cmd, empty_cfg)
        .output()
        .unwrap();
    assert!(
        !drift_out.status.success(),
        "drift between verify and ship must park under GIT_TEST_ASSUME_DIFFERENT_OWNER=1"
    );
    let drift_store = Store::open(&drift_journal).unwrap();
    let (drift_run, _, _) = drift_store.list_runs().unwrap().remove(0);
    let drift_events = drift_store.load(&drift_run).unwrap();
    let ship_decision = drift_events
        .iter()
        .find(|ev| {
            ev.event_type == EventType::TransitionDecided
                && ev.payload.get("from").and_then(Value::as_str) == Some("ship")
        })
        .expect("ship transition decision");
    assert_eq!(
        ship_decision
            .payload
            .pointer("/inputs/drift_detected")
            .and_then(Value::as_bool),
        Some(true),
        "ship must detect drift under GIT_TEST_ASSUME_DIFFERENT_OWNER=1; payload={}",
        ship_decision.payload
    );
    assert!(
        ship_decision
            .payload
            .get("problem")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("candidate differs"),
        "verified candidate guard must also catch drift under GIT_TEST_ASSUME_DIFFERENT_OWNER=1; payload={}",
        ship_decision.payload
    );
}

fn setup_mixed_panel_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    init_repo(repo);
    write_realms(repo, "container");
    setup_custom_exec_agents(
        repo,
        "seat.md",
        "# Seat\n",
        seat_command("clean", "clean"),
        json!({"m": "m"}),
        &[
            ("ro-member", "read-only", "ro-member", "m"),
            ("rw-member", "writes", "rw-member", "m"),
        ],
    );
}

#[test]
fn container_refuses_mixed_read_only_and_writable_panels_standalone_and_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    setup_mixed_panel_repo(&repo);

    let panel_members = json!({
        "ro": {"agent": "ro-member", "class": "work"},
        "rw": {"agent": "rw-member", "class": "work"}
    });
    let mixed_panel = json!({
        "results": ["clean", "residual", "security-hold"],
        "limits": {"max_attempts": 1, "timeout_seconds": 60},
        "aggregate": "review-panel",
        "panel": panel_members
    });

    let mixed_work_policy = r#"{
  "schema": "forge.phase-machine/v1",
  "phases": ["work", "review", "done", "stop"],
  "initial": "work",
  "terminal": ["done", "stop"],
  "rules": [
    {"id": "WORK-CLEAN", "from": "work", "result": "clean", "next": "review", "reason": "work done"},
    {"id": "WORK-HOLD", "from": "work", "result": "residual", "next": "stop", "severity": "hard", "reason": "hold"},
    {"id": "WORK-SEC", "from": "work", "result": "security-hold", "next": "stop", "severity": "hard", "reason": "sec"},
    {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "review passed"},
    {"id": "REVIEW-HOLD", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "residual"}
  ]
}"#;

    // 1. Standalone mixed panel
    let standalone_bundle = dir.path().join("standalone-mixed");
    write_exec_bundle(
        &standalone_bundle,
        mixed_work_policy,
        json!({
            "work": mixed_panel,
            "review": review_gate_seat("clean"),
        }),
    );

    // 2. Sequence step mixed panel
    let seq_bundle = dir.path().join("sequence-mixed");
    write_exec_bundle(
        &seq_bundle,
        mixed_work_policy,
        json!({
            "work": sequence_with_panel(1, panel_members),
            "review": review_gate_seat("clean"),
        }),
    );

    assert_mixed_panel_refused(dir.path(), &repo, "standalone", &standalone_bundle);
    assert_mixed_panel_refused(dir.path(), &repo, "sequence", &seq_bundle);
}

fn assert_mixed_panel_refused(root: &Path, repo: &Path, label: &str, bdir: &Path) {
    let world = World::load(&repo.join("realms.json")).unwrap();
    let compiled = brokkr_runtime::launch::compile_for(repo, bdir, Some(&world), repo).unwrap();
    let err = refuse_unboxable_with(&compiled, OsStr::new(""), true)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("mixed read-only") && err.contains("ro") && err.contains("rw"),
        "{label}: expected ContainerMixedPanel refusal, got: {err}"
    );

    let (ok, events, stderr) = run_container_cli(repo, bdir);
    assert!(!ok, "{label}: mixed panel must refuse via CLI");
    assert!(
        events.is_empty(),
        "{label}: refusal must precede journaling any row"
    );
    assert!(stderr.contains("mixed read-only"), "{label}: {stderr}");

    let direct_db = root.join(format!("direct-{label}.db"));
    let mut engine = brokkr_runtime::Engine::start_in_world(
        Store::open(&direct_db).unwrap(),
        compiled,
        "direct-mixed",
        Some(repo.to_path_buf()),
        Some(World::load(&repo.join("realms.json")).unwrap()),
        None,
    )
    .unwrap();
    engine.set_container_profile(brokkr_hands::hands::ContainerProfile {
        attest_outer_container: Some(true),
        network_isolated: Some(true),
        ..Default::default()
    });
    let run_id = engine.run_id.clone();
    let end = engine.drive().unwrap();
    assert!(
        matches!(
            end.state.run,
            brokkr_core::fold::Run::AwaitingOperator { .. }
        ),
        "{label}: direct Engine must park on mixed panel, got {:?}",
        end.state.run
    );
    let evs = Store::open(&direct_db).unwrap().load(&run_id).unwrap();
    let parked = evs
        .iter()
        .find(|ev| ev.event_type == EventType::RunParked)
        .expect("RunParked");
    assert!(
        parked.payload["reason"]
            .as_str()
            .unwrap_or("")
            .contains("mixed read-only"),
        "{label}: {}",
        parked.payload
    );
}

#[test]
fn container_workspace_scratch_false_catches_work_forge_dirs_modes_and_git_hooks() {
    for (action, expected_path) in [
        ("plant-work", ".brokkr/work/untracked.txt"),
        ("plant-forge", ".forge/planted"),
        ("plant-empty-dir", "planted/sub"),
        ("chmod-file", "src/lib.rs"),
        ("chmod-dir", "src"),
        ("plant-hook", ".git/hooks/pre-commit"),
    ] {
        run_review_mutation_case(action, expected_path);
    }
}

#[test]
fn container_hands_serve_executes_workspace_tool_and_refuses_without_network_attestation() {
    let (dir, repo, artifacts, reach) = new_repo_with_artifacts();
    let clean_bin = bin_without_sandbox_tools(dir.path());
    let offline_spec = r#"{"kind":"workspace","network":false,"binds":[]}"#;

    // Without `--network-isolated`, `hands serve --boundary container` refuses offline spec.
    let refused = hands_subcommand_cmd("serve", &repo, &artifacts, &reach, "container")
        .args(["--spec", offline_spec])
        .env("PATH", &clean_bin)
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("network_isolated"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );

    // With `--network-isolated`, `hands serve --boundary container` serves MCP workspace calls.
    let reqs = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace","arguments":{"command":"printf serve-ok"}}}"#.to_string(),
    ];
    let out = spawn_hands_serve(
        &repo,
        &artifacts,
        &reach,
        &clean_bin,
        &["--spec", offline_spec, "--network-isolated"],
        &reqs,
    );
    assert_ok_output(&out, "hands serve with --network-isolated");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("serve-ok"),
        "expected MCP workspace call output; stdout={stdout}"
    );
}

mod trial_tests;
