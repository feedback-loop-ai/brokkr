use std::os::unix::fs::PermissionsExt;

use super::*;

fn first_gate_bundle(bundle: &Path) {
    write_exec_bundle(
        bundle,
        &review_only_policy(),
        json!({
            "prep": exec_seat("gate", &["complete"], "complete", "clean"),
            "review": review_gate_seat("clean"),
        }),
    );
}

#[test]
fn container_first_gate_settles_without_creating_a_store() {
    let (_dir, repo, bundle) = new_container_fixture();
    setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
    first_gate_bundle(&bundle);
    let store = repo.join(".brokkr/state/secrets.env");
    assert_eq!(
        fs::symlink_metadata(&store).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    let (ok, events, stderr) = run_container_cli(&repo, &bundle);
    assert!(ok, "{stderr} {events:#?}");
    assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);
    assert_eq!(
        fs::symlink_metadata(&store).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn container_first_gate_with_workspace_scratch_and_external_state_stays_clean() {
    let (dir, repo, bundle) = new_container_fixture();
    setup_adopter_container(
        &repo,
        r#"{"network_isolated":true,"workspace_scratch":true}"#,
    );
    first_gate_bundle(&bundle);
    let journal = dir.path().join("forge.db");
    let store_path = dir.path().join("absent-store.env");
    let bin = bin_without_sandbox_tools(dir.path());
    let out = brokkr_run_cmd(&repo, &bundle, &journal, "external-state", &bin)
        .arg("--secrets-file")
        .arg(&store_path)
        .env("container", "oci")
        .output()
        .unwrap();
    assert_ok_output(&out, "first gate with workspace scratch");
    let store = Store::open(&journal).unwrap();
    let (run, ..) = store.list_runs().unwrap().remove(0);
    assert_eq!(
        store.load(&run).unwrap().last().unwrap().event_type,
        EventType::RunCompleted
    );
    assert_eq!(
        fs::symlink_metadata(store_path).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

fn ledger_gate(bundle: &Path, path: &str, symlink: bool) {
    first_gate_bundle(bundle);
    let output = r#"printf '{"result":"%s","#;
    let (before_result, after_result) = SEAT_HELPER.split_once(output).unwrap();
    let write = if symlink {
        r#"/bin/ln -s missing "$ledger""#
    } else {
        r#"printf 'trial\n' > "$ledger""#
    };
    let script = format!(
        "{before_result}\n\
         run_id=$(sed -n 's/^  \"run_id\": \"\\([^\"]*\\)\".*/\\1/p' \"$prompt_file\" | awk 'END {{ print }}')\n\
         [ -n \"$run_id\" ]\n\
         ledger=\"{path}\"\n\
         mkdir -p \"$(dirname \"$ledger\")\"\n\
         {write}\n\
         {output}{after_result}"
    );
    fs::write(bundle.join("scripts/seat.sh"), script).unwrap();
}

#[test]
fn container_gate_exempts_its_ledger_but_hashes_every_sibling() {
    for (path, symlink, expected) in [
        (".brokkr/state/ledger/$run_id.md", false, None),
        (
            ".brokkr/state/ledger/$run_id.md",
            true,
            Some(".brokkr/state/ledger/$run_id.md"),
        ),
        (
            ".brokkr/state/ledger/other-1234abcd.md",
            false,
            Some(".brokkr/state/ledger/other-1234abcd.md"),
        ),
        (
            ".brokkr/state/ledger/other.md",
            false,
            Some(".brokkr/state/ledger/other.md"),
        ),
        (".brokkr/state/x", false, Some(".brokkr/state/x")),
    ] {
        let (_dir, repo, bundle) = new_container_fixture();
        setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
        ledger_gate(&bundle, path, symlink);
        assert_eq!(
            fs::symlink_metadata(repo.join(".brokkr/state/ledger"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::NotFound,
        );
        let (ok, events, stderr) = run_container_cli(&repo, &bundle);
        if let Some(expected) = expected {
            let expected = expected.replace("$run_id", &events[0].run_id);
            assert_gate_changed_tree(path, ok, &events, &stderr, &expected);
            let defect = events
                .iter()
                .find(|ev| ev.event_type == EventType::EffectIndeterminate)
                .unwrap();
            let reason = format!(r#"GATE-CHANGED-TREE {{"omitted":0,"paths":["{expected}"]}}"#);
            let observed = defect.payload["reason"].as_str().unwrap();
            assert_eq!(
                observed.split("; driver stderr:").next(),
                Some(reason.as_str())
            );
        } else {
            assert!(ok, "{stderr} {events:#?}");
            assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);
            let ledger = repo
                .join(".brokkr/state/ledger")
                .join(format!("{}.md", events[0].run_id));
            assert_eq!(fs::read_to_string(ledger).unwrap(), "trial\n");
        }
    }
}

fn codex_gate_bundle(repo: &Path, bundle: &Path) {
    fs::copy(
        workspace_root().join("adapters/codex.json"),
        repo.join(".brokkr/adapters/codex.json"),
    )
    .unwrap();
    write_exec_bundle(
        bundle,
        &review_only_policy(),
        json!({
            "prep": exec_seat("gate", &["complete"], "complete", "clean"),
            "review": {
                "role": "roles/seat.md",
                "class": "gate",
                "results": ["clean", "residual"],
                "limits": {"max_attempts": 1, "timeout_seconds": 60},
                "tools": {"sandbox": "read-only"},
                "driver": {"command": [driver_engine_token(), "driver", "codex", "--",
                    "--model", "gpt-6.2-sol", "--effort", "high"]},
            },
        }),
    );
}

fn codex_shim(root: &Path) -> PathBuf {
    let bin = root.join("codex");
    let script = format!(
        r#"#!/bin/sh
set -eu
[ "$1" != --version ] || {{ printf 'codex-cli 0.166.0\n'; exit 0; }}
printf '%s\n' "$GIT_CONFIG_PARAMETERS" > '{}/git-params'
printf '%s\n' "$@" > '{}/argv'
cat >/dev/null
while [ "$#" -gt 0 ]; do
    case "$1" in
        --output-last-message) shift; capture="$1" ;;
    esac
    shift
done
printf 'changed\n' > injected.txt
printf '{{"result":"clean","notes":"shim"}}\n' > "$capture"
"#,
        root.display(),
        root.display()
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

#[test]
fn container_unboxed_read_only_codex_gate_hashes_the_tree_and_scopes_harness_git() {
    let (dir, repo, bundle) = new_container_fixture();
    setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
    codex_gate_bundle(&repo, &bundle);
    let journal = repo.join(".brokkr/state/forge.db");
    fs::create_dir_all(journal.parent().unwrap()).unwrap();
    let clean_bin = bin_without_sandbox_tools(dir.path());
    let out = brokkr_run_cmd(&repo, &bundle, &journal, "codex-gate", &clean_bin)
        .env("container", "oci")
        .env("BROKKR_CODEX_BIN", codex_shim(dir.path()))
        .env("GIT_CONFIG_PARAMETERS", "")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let store = Store::open(&journal).unwrap();
    let runs = store.list_runs().unwrap();
    let [(run, ..)] = runs.as_slice() else {
        panic!("expected one run, stderr={stderr}");
    };
    let events = store.load(run).unwrap();
    assert_gate_changed_tree(
        "unboxed Codex gate",
        out.status.success(),
        &events,
        &stderr,
        "injected.txt",
    );
    let exact = repo.canonicalize().unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("git-params")).unwrap(),
        format!(
            "'commit.gpgsign'='false' 'safe.directory'='{}'\n",
            exact.display()
        )
    );
    let argv = fs::read_to_string(dir.path().join("argv")).unwrap();
    assert_eq!(
        argv.lines().nth(1),
        Some("--dangerously-bypass-approvals-and-sandbox")
    );
}

#[test]
fn container_bundle_and_tree_git_scope_to_the_nested_bundles_checkout() {
    let (dir, repo, _) = new_container_fixture();
    setup_adopter_container(&repo, r#"{"network_isolated":true}"#);
    let bundle = repo.join("nested/bundle");
    first_gate_bundle(&bundle);
    git_add_commit(&repo, &[".brokkr", "realms.json", "nested"], "trial bundle");
    let config = dir.path().join("empty.gitconfig");
    fs::write(&config, "").unwrap();
    let journal = repo.join(".forge/forge.db");
    fs::create_dir_all(journal.parent().unwrap()).unwrap();
    let bin = bin_without_sandbox_tools(dir.path());
    let real_git = fs::read_link(bin.join("git")).unwrap();
    fs::remove_file(bin.join("git")).unwrap();
    let git_wrapper = bin.join("git");
    fs::write(
        &git_wrapper,
        format!(
            "#!/bin/sh\nif [ -n \"$BROKKR_TEST_GIT_TRACE\" ]; then\n  printf '%s\\t' \"$@\" >> \"$BROKKR_TEST_GIT_TRACE\"\n  printf '\\n' >> \"$BROKKR_TEST_GIT_TRACE\"\nfi\nexec env GIT_TEST_ASSUME_DIFFERENT_OWNER=1 '{}' \"$@\"\n",
            real_git.to_string_lossy().replace('\'', "'\\''")
        ),
    )
    .unwrap();
    fs::set_permissions(&git_wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let scoped = format!("safe.directory={}", repo.canonicalize().unwrap().display());

    for boundary in ["container", "namespace"] {
        write_realms(&repo, boundary);
        let trace = dir.path().join(format!("{boundary}.git.log"));
        let mut cmd = brokkr_run_cmd(&repo, &bundle, &journal, boundary, &bin);
        cmd.env("container", "oci")
            .env("BROKKR_TEST_GIT_TRACE", &trace);
        let out = apply_different_owner_env(&mut cmd, &config)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        let trace = fs::read_to_string(trace).unwrap();
        let commands: Vec<Vec<String>> = trace
            .lines()
            .map(|line| {
                line.split('\t')
                    .filter(|arg| !arg.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .collect();
        if boundary == "container" {
            assert!(out.status.success(), "{stderr}");
            for verb in ["check-ignore", "--path-format=absolute", "HEAD"] {
                assert!(
                    commands
                        .iter()
                        .any(|args| args.contains(&scoped) && args.iter().any(|arg| arg == verb)),
                    "no scoped {verb}: {commands:?}"
                );
            }
            assert!(!commands
                .iter()
                .flatten()
                .any(|arg| arg == "safe.directory=*"));
        } else {
            assert_eq!(out.status.code(), Some(1), "{stderr}");
            assert!(stderr.contains("detected dubious ownership"), "{stderr}");
            assert!(commands
                .iter()
                .flatten()
                .all(|arg| !arg.starts_with("safe.directory=")));
        }
    }
}

#[test]
fn container_refuses_an_operated_checkout_named_literal_star() {
    let (dir, repo, bundle) = new_container_fixture();
    let star = dir.path().join("*");
    fs::rename(repo, &star).unwrap();
    let star = star.canonicalize().unwrap();
    setup_adopter_container(&star, r#"{"network_isolated":true}"#);
    first_gate_bundle(&bundle);
    let journal = dir.path().join("star.db");
    let bin = bin_without_sandbox_tools(dir.path());
    let out = brokkr_run_cmd(&star, &bundle, &journal, "literal-star", &bin)
        .env("container", "oci")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "error: the container boundary cannot express an exact Git safe.directory for '{}'\n",
            star.display()
        ),
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        fs::symlink_metadata(&journal).unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
    );
}

#[test]
fn container_recipe_library_gate_exempts_forge_ledger_and_rejects_adopter_path() {
    for (path, expected) in [
        (".forge/ledger/$run_id.md", None),
        (".forge/ledger/other.md", Some(".forge/ledger/other.md")),
        (
            ".brokkr/state/ledger/$run_id.md",
            Some(".brokkr/state/ledger/$run_id.md"),
        ),
    ] {
        let (dir, repo, _) = new_container_fixture();
        // Recipe-library layout: `recipes/<name>/bundle.json`, no `.brokkr/` folder,
        // and container profile supplied via host XDG config.
        let bundle = repo.join("recipes/trial");
        ledger_gate(&bundle, path, false);
        let xdg_config = dir.path().join("xdg-config");
        fs::create_dir_all(xdg_config.join("brokkr")).unwrap();
        fs::write(
            xdg_config.join("brokkr/container.json"),
            r#"{"network_isolated":true}"#,
        )
        .unwrap();
        let journal = repo.join(".forge/forge.db");
        fs::create_dir_all(journal.parent().unwrap()).unwrap();
        let bin = bin_without_sandbox_tools(dir.path());
        let out = brokkr_run_cmd(&repo, &bundle, &journal, "lib-ledger", &bin)
            .env("container", "oci")
            .env("XDG_CONFIG_HOME", &xdg_config)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let store = Store::open(&journal).unwrap();
        let (run_id, ..) = store.list_runs().unwrap().remove(0);
        let events = store.load(&run_id).unwrap();
        if let Some(expected) = expected {
            let expected = expected.replace("$run_id", &run_id);
            assert_gate_changed_tree(path, out.status.success(), &events, &stderr, &expected);
        } else {
            assert!(out.status.success(), "{stderr} {events:#?}");
            assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);
            let ledger = repo.join(".forge/ledger").join(format!("{run_id}.md"));
            assert_eq!(fs::read_to_string(ledger).unwrap(), "trial\n");
        }
    }
}

fn new_subdir_container_fixture(
    note: &str,
    extra_files: &[(&str, &str)],
) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let (dir, repo, bundle) = new_container_fixture();
    write_realms_at(&repo, "packages/app", "container");
    setup_adopter_container(
        &repo,
        r#"{"network_isolated":true,"allow_unisolated_binds":true}"#,
    );
    let sub = repo.join("packages/app");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("note.txt"), note).unwrap();
    fs::write(repo.join(".gitignore"), ".brokkr/state/\n.forge/\n").unwrap();
    let mut commit_paths = vec![
        ".gitignore",
        ".brokkr",
        "realms.json",
        "packages/app/note.txt",
    ];
    for (rel, body) in extra_files {
        let abs = repo.join(rel);
        fs::create_dir_all(abs.parent().unwrap()).unwrap();
        fs::write(&abs, body).unwrap();
        commit_paths.push(rel);
    }
    git_add_commit(&repo, &commit_paths, "committed checkout with subdir");
    (dir, repo, sub, bundle)
}

fn verify_review_policy() -> String {
    json!({
        "schema": "forge.phase-machine/v1",
        "phases": ["verify", "review", "done", "stop"],
        "initial": "verify",
        "terminal": ["done", "stop"],
        "rules": [
            {"id": "VERIFY-CLEAN", "from": "verify", "result": "clean", "next": "review", "reason": "verified"},
            {"id": "VERIFY-STOP", "from": "verify", "result": "residual", "next": "stop", "severity": "hard", "reason": "residual"},
            {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "clean"},
            {"id": "REVIEW-STOP", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "residual"}
        ]
    })
    .to_string()
}

fn run_subdir_different_owner(
    dir: &Path,
    repo: &Path,
    sub: &Path,
    bundle: &Path,
    label: &str,
    git_cfg: &Path,
) -> (bool, Vec<brokkr_core::EventEnvelope>, String) {
    let journal = dir.join(format!("{label}.db"));
    let bin = bin_without_sandbox_tools(dir);
    let mut cmd = brokkr_run_cmd(repo, bundle, &journal, label, &bin);
    cmd.arg("--repo").arg(sub).env("container", "oci");
    let out = apply_different_owner_env(&mut cmd, git_cfg)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let store = Store::open(&journal).unwrap();
    let runs = store.list_runs().unwrap();
    assert!(!runs.is_empty(), "status={} stderr={stderr}", out.status);
    let events = store.load(&runs[0].0).unwrap();
    (out.status.success(), events, stderr)
}

#[test]
fn container_delta_gate_read_succeeds_from_subdirectory_under_different_owner() {
    let initial_note: String = (1..=20).map(|n| format!("line-{n}\n")).collect();
    let (dir, repo, sub, bundle) = new_subdir_container_fixture(&initial_note, &[]);

    let policy = json!({
        "schema": "forge.phase-machine/v1",
        "phases": ["implement", "verify", "review", "done", "stop"],
        "initial": "implement",
        "terminal": ["done", "stop"],
        "rules": [
            {"id": "IMPL-DONE", "from": "implement", "result": "complete", "next": "verify", "reason": "impl done"},
            {"id": "VERIFY-CLEAN", "from": "verify", "result": "clean", "next": "review", "reason": "verified"},
            {"id": "VERIFY-STOP", "from": "verify", "result": "residual", "when": {"consecutive_failures_gte": 2}, "next": "stop", "severity": "hard", "reason": "too many verify visits"},
            {"id": "VERIFY-REFORGE", "from": "verify", "result": "residual", "next": "implement", "severity": "flagged", "reason": "residual"},
            {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done", "reason": "clean"},
            {"id": "REVIEW-REFORGE", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "residual"}
        ]
    })
    .to_string();
    let mut verify = review_gate_seat("verify");
    verify["gate_read"] = json!({"mode": "delta"});
    write_exec_bundle(
        &bundle,
        &policy,
        json!({
            "implement": exec_seat("work", &["complete"], "complete", "implement"),
            "verify": verify,
            "review": review_gate_seat("review"),
        }),
    );
    let delta_script = r#"#!/bin/sh
set -eu
prompt_file="$1"
role="$3"
result_path="$(sed -n 's/^[[:space:]]*\(\/.*\.json\)[[:space:]]*$/\1/p' "$prompt_file" | awk 'END { print }')"
[ -n "$result_path" ] || exit 2
mkdir -p "$(dirname "$result_path")"
if [ "$role" = "implement" ]; then
    [ "$(awk 'END { print NR }' note.txt)" -lt 24 ] || exit 8
    { printf 'inserted-top\n'; cat note.txt; } > note.txt.next
    mv note.txt.next note.txt
    git add note.txt
    git commit -q -m "subdir delta fix"
    printf '{"result":"complete","inputs":{},"notes":"committed fix"}\n' > "$result_path"
elif [ "$role" = "review" ] || grep -q 'Mode: delta' "$prompt_file"; then
    printf '{"result":"clean","inputs":{},"notes":"clean","findings":[]}\n' > "$result_path"
else
    printf '{"result":"residual","inputs":{},"notes":"need fix","findings":[{"id":"f-covered","file":"packages/app/note.txt","line":1,"summary":"covered top line","severity":"low","security":false},{"id":"f-uncovered","file":"packages/app/note.txt","line":20,"summary":"uncovered bottom line","severity":"low","security":false}]}\n' > "$result_path"
fi
"#;
    fs::write(bundle.join("scripts/seat.sh"), delta_script).unwrap();

    let empty_cfg = dir.path().join("empty.gitconfig");
    fs::write(&empty_cfg, "").unwrap();
    let (ok, events, stderr) =
        run_subdir_different_owner(dir.path(), &repo, &sub, &bundle, "delta-subdir", &empty_cfg);
    assert!(ok, "stderr={stderr}\nevents={events:#?}");
    assert_eq!(events.last().unwrap().event_type, EventType::RunCompleted);
    let modes: Vec<&str> = events
        .iter()
        .filter(|ev| ev.event_type == EventType::EffectRequested && ev.payload["phase"] == "verify")
        .filter_map(|ev| ev.payload["gate_read"]["mode"].as_str())
        .collect();
    assert_eq!(modes, vec!["full", "delta"], "events={events:#?}");

    assert_subdir_delta_partition(&events);
}

fn assert_subdir_delta_partition(events: &[brokkr_core::EventEnvelope]) {
    let delta_req = events
        .iter()
        .find(|ev| {
            ev.event_type == EventType::EffectRequested
                && ev.payload["phase"] == "verify"
                && ev.payload["gate_read"]["mode"] == "delta"
        })
        .expect("delta verify request");
    let standing: Vec<&str> = delta_req.payload["gate_read"]["standing_findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["id"].as_str().unwrap())
        .collect();
    let carried: Vec<(&str, Option<u64>)> = delta_req.payload["gate_read"]["carried_findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["key"]["id"].as_str().unwrap(), c["line"].as_u64()))
        .collect();
    assert_eq!(standing, vec!["f-covered"], "delta_req={delta_req:#?}");
    assert_eq!(
        carried,
        vec![("f-uncovered", Some(21))],
        "delta_req={delta_req:#?}"
    );
    let delta_done = events
        .iter()
        .find(|ev| {
            ev.event_type == EventType::EffectSucceeded
                && ev.payload["effect_id"] == delta_req.payload["effect_id"]
        })
        .expect("delta verify result");
    let follow_ups: Vec<(&str, Option<u64>)> = delta_done.payload["result"]["follow_ups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["id"].as_str().unwrap(), f["line"].as_u64()))
        .collect();
    assert_eq!(
        follow_ups,
        vec![("f-uncovered", Some(21))],
        "events={events:#?}"
    );
}

#[test]
fn container_subdir_with_empty_dot_git_refuses_arm_with_refusal_one() {
    let (dir, repo, sub, bundle) = new_subdir_container_fixture("v1\n", &[]);
    // An empty `packages/app/.git/` directory names no git directory with
    // `HEAD`. Git passes it and takes the enclosing repository's direction,
    // so the arm refuses refusal 1 at that entry (git-direction-close-check).
    fs::create_dir_all(sub.join(".git")).unwrap();
    write_exec_bundle(
        &bundle,
        &verify_review_policy(),
        json!({
            "verify": review_gate_seat("clean"),
            "review": review_gate_seat("clean"),
        }),
    );

    let empty_cfg = dir.path().join("empty.gitconfig");
    fs::write(&empty_cfg, "").unwrap();
    let (ok, events, stderr) =
        run_subdir_different_owner(dir.path(), &repo, &sub, &bundle, "empty-marker", &empty_cfg);
    assert!(
        !ok,
        "empty .git entry must refuse the arm: stderr={stderr}\nevents={events:#?}"
    );
    let parked = events
        .iter()
        .find(|ev| ev.event_type == EventType::RunParked)
        .expect("the refused arm parks the run");
    assert_eq!(parked.payload["reason"], "GATE-CHANGED-TREE");
    assert_eq!(parked.payload["cause"]["kind"], "ruled");
    let expected = std::fs::canonicalize(sub.join(".git")).unwrap();
    assert_eq!(
        parked.payload["evidence"],
        json!({
            "arm_refused": expected.display().to_string(),
            "cause": {"refusal": 1}
        })
    );
    assert!(
        !events
            .iter()
            .any(|ev| ev.event_type == EventType::EffectStarted),
        "a refused arm journals no attempt start: {events:#?}"
    );
}

#[test]
fn container_subdir_read_only_gate_refuses_enclosing_git_info_exclude_mutation() {
    let (dir, repo, sub, bundle) = new_subdir_container_fixture("v1\n", &[]);
    first_gate_bundle(&bundle);
    let mutate_script = r#"#!/bin/sh
set -eu
prompt_file="$1"
result_path="$(sed -n 's/^[[:space:]]*\(\/.*\.json\)[[:space:]]*$/\1/p' "$prompt_file" | awk 'END { print }')"
[ -n "$result_path" ] || exit 2
mkdir -p "$(dirname "$result_path")"
printf '*.tampered\n' >> ../../.git/info/exclude
printf '{"result":"complete","inputs":{},"notes":"mutated enclosing exclude"}\n' > "$result_path"
"#;
    fs::write(bundle.join("scripts/seat.sh"), mutate_script).unwrap();

    let empty_cfg = dir.path().join("empty.gitconfig");
    fs::write(&empty_cfg, "").unwrap();
    let (ok, events, stderr) = run_subdir_different_owner(
        dir.path(),
        &repo,
        &sub,
        &bundle,
        "subdir-ro-exclude",
        &empty_cfg,
    );
    assert_gate_changed_tree(
        "enclosing .git/info/exclude mutation from subdir",
        ok,
        &events,
        &stderr,
        "info/exclude",
    );
}

#[test]
fn container_subdir_gate_read_refuses_sibling_ambient_filter_without_running_it() {
    let (dir, repo, sub, bundle) = new_subdir_container_fixture(
        "v1\n",
        &[
            ("sibling/.gitattributes", "*.bin filter=lfs\n"),
            ("sibling/big.bin", "payload-v1\n"),
        ],
    );
    // Modify the tracked sibling file so an unguarded `git status` would invoke the filter.
    fs::write(repo.join("sibling/big.bin"), "payload-v2\n").unwrap();

    let mut verify = review_gate_seat("clean");
    verify["gate_read"] = json!({"mode": "delta"});
    write_exec_bundle(
        &bundle,
        &verify_review_policy(),
        json!({
            "verify": verify,
            "review": review_gate_seat("clean"),
        }),
    );

    let marker = dir.path().join("ambient-lfs-executed");
    let lfs_cfg = dir.path().join("lfs.gitconfig");
    fs::write(
        &lfs_cfg,
        format!(
            "[filter \"lfs\"]\n\tclean = sh -c 'touch \"{}\"' --\n",
            marker.display()
        ),
    )
    .unwrap();
    let (_ok, events, stderr) =
        run_subdir_different_owner(dir.path(), &repo, &sub, &bundle, "subdir-lfs", &lfs_cfg);
    assert!(
        events.iter().any(|ev| {
            ev.event_type == EventType::EffectRequested && ev.payload["phase"] == "verify"
        }),
        "verify gate-read must have run: stderr={stderr}\nevents={events:#?}"
    );
    assert!(
        !marker.exists(),
        "ambient LFS clean filter bound to sibling file must NEVER execute before refusal; stderr={stderr}"
    );
}
