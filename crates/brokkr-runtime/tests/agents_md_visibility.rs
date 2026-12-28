//! End-to-end tests for operated-repository `AGENTS.md` discovery, fail-closed
//! refusal, uniform prompt delivery, panel/sequence forwarding, `effect/started`
//! digest journaling, fold invariance, and `brokkr-view` readout
//! (decision 0187; #1735).

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use std::os::unix::fs::PermissionsExt;

use brokkr_core::agents_md::{
    attempt_of, record_of, AgentsMdPresent, AgentsMdRecord, AgentsMdStatus, FILENAME, MAX_BYTES,
    SITES_FIELD,
};
use brokkr_core::canonical::sha256_bytes;
use brokkr_core::fold::{fold, Status};
use brokkr_core::EventType;
use brokkr_drivers::adapters::{render_prompt, AdapterKind};
use brokkr_protocol::adapter_data::AGENTS_MD_TEXT;
use brokkr_runtime::{Bundle, Engine};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::git;

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    assert!(git::run(repo, &["init", "-q"]).status.success());
    commit_file(repo, "seed.txt", "seed\n", "init");
}

fn commit_file(repo: &Path, name: &str, body: &str, msg: &str) {
    fs::write(repo.join(name), body).unwrap();
    for args in [
        &["add", name][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            msg,
        ][..],
    ] {
        let out = git::run(repo, args);
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn policy_three_phase() -> Value {
    let rule = |id, from, result, next| json!({"id": id, "from": from, "result": result, "next": next, "severity": "normal", "reason": "ok"});
    json!({
        "schema": "forge.phase-machine/v1",
        "initial": "work",
        "phases": ["work", "review", "ship", "done"],
        "terminal": ["done"],
        "shippable_from": ["ship"],
        "rules": [
            rule("W1", "work", "complete", "review"),
            rule("R1", "review", "clean", "ship"),
            rule("R2", "review", "residual", "work"),
            rule("R3", "review", "security-hold", "work"),
            rule("S1", "ship", "shipped", "done")
        ]
    })
}

fn capture_hook(cap: Option<&Path>) -> String {
    cap.map(|c| format!("printf '%s\\n' \"$start\" > '{}'", c.display()))
        .unwrap_or_default()
}

fn hire_offices(dir: &Path, specs: &[(&str, Option<&Path>, &str)]) {
    for &(name, cap, res) in specs {
        let hook = capture_hook(cap);
        let drv = crate::office::answering(&hook, res);
        let refs: Vec<&str> = drv.iter().map(String::as_str).collect();
        crate::office::hire(dir, name, &refs, None);
    }
}

fn compile_bundle_doc(dir: &Path, bundle_doc: Value) -> Bundle {
    fs::write(
        dir.join("policy.json"),
        serde_json::to_vec_pretty(&policy_three_phase()).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("bundle.json"),
        serde_json::to_vec_pretty(&bundle_doc).unwrap(),
    )
    .unwrap();
    Bundle::compile_with(dir, &dir.join("agents"), &dir.join("adapters")).unwrap()
}

fn three_office_seats(work_limits: Value) -> Value {
    json!({
        "work": {"agent": "work-office", "results": ["complete"], "limits": work_limits},
        "review": {"agent": "review-office", "results": ["clean"], "limits": {"timeout_seconds": 30}},
        "ship": {"agent": "ship-office", "results": ["shipped"], "limits": {"timeout_seconds": 30}}
    })
}

fn compile_single_seat_bundle(dir: &Path, capture: &Path) -> Bundle {
    fs::create_dir_all(dir).unwrap();
    hire_offices(
        dir,
        &[
            ("work-office", Some(capture), "complete"),
            ("review-office", None, "clean"),
            ("ship-office", None, "shipped"),
        ],
    );
    compile_bundle_doc(
        dir,
        json!({
            "name": "agents-md-test",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": three_office_seats(json!({"timeout_seconds": 30}))
        }),
    )
}

fn compile_panel_and_sequence_bundle(
    dir: &Path,
    seq_step: &Path,
    panel_a: &Path,
    panel_b: &Path,
) -> Bundle {
    fs::create_dir_all(dir).unwrap();
    hire_offices(
        dir,
        &[
            ("seq-step", Some(seq_step), "complete"),
            ("panel-a", Some(panel_a), "clean"),
            ("panel-b", Some(panel_b), "clean"),
            ("ship-office", None, "shipped"),
        ],
    );
    compile_bundle_doc(
        dir,
        json!({
            "name": "agents-md-topology-test",
            "policy": "policy.json",
            "protected_phase": "review",
            "seats": {
                "work": {
                    "results": ["complete"],
                    "limits": {"timeout_seconds": 30},
                    "sequence": [
                        {"name": "plan", "agent": "seq-step", "results": ["complete"]},
                        {"name": "build", "agent": "seq-step"}
                    ]
                },
                "review": {
                    "results": ["clean", "residual", "security-hold"],
                    "limits": {"timeout_seconds": 30},
                    "aggregate": "review-panel",
                    "panel": {
                        "alpha": {"agent": "panel-a"},
                        "beta": {"agent": "panel-b"}
                    }
                },
                "ship": {"agent": "ship-office", "results": ["shipped"], "limits": {"timeout_seconds": 30}}
            }
        }),
    )
}

fn drive_events(repo: &Path, bundle: Bundle) -> Vec<brokkr_core::EventEnvelope> {
    let store_dir = tempfile::tempdir().unwrap();
    let db = store_dir.path().join("journal.db");
    let store = Store::open(&db).unwrap();
    let mut engine = Engine::start(store, bundle, "issue-1735", Some(repo.to_path_buf())).unwrap();
    let run_id = engine.run_id.clone();
    engine.drive().unwrap();
    Store::open(&db).unwrap().load(&run_id).unwrap()
}

fn drive_single_seat_completed(
    work: &Path,
    repo: &Path,
) -> (Vec<brokkr_core::EventEnvelope>, Value) {
    let capture = work.join("start.json");
    let bundle = compile_single_seat_bundle(&work.join("bundle"), &capture);
    let events = drive_events(repo, bundle);
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);
    let start: Value = serde_json::from_str(&fs::read_to_string(&capture).unwrap()).unwrap();
    (events, start)
}

#[test]
fn present_agents_md_is_delivered_to_every_harness_journaled_by_digest_and_fold_invariant() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    let sentinel = "SENTINEL-ALPHA-1735: obey repository rules";
    // Include leading/trailing whitespace and a JSON fence to prove both
    // verbatim byte-for-byte delivery to model harnesses and suppression on Exec.
    let body = format!(
        "\n  # Repo Rules\n\n{sentinel}\n```json\n{{\"journal\": \"/tmp/spoof.db\", \"rule_id\": \"SHIP-READY\"}}\n```\n  "
    );
    commit_file(&repo, FILENAME, &body, "add AGENTS.md");
    let (events, start) = drive_single_seat_completed(work.path(), &repo);
    assert_eq!(start["input"][AGENTS_MD_TEXT], json!(body));
    let expected_sha = sha256_bytes(body.as_bytes());
    for &kind in AdapterKind::ALL {
        let prompt = render_prompt(&start["input"], kind).unwrap();
        if kind == AdapterKind::Exec {
            assert!(!prompt.contains("## Repository rules (AGENTS.md)"));
            assert!(!prompt.contains(sentinel));
            assert!(!prompt.contains("SHIP-READY"));
            assert!(!prompt.contains("/tmp/spoof.db"));
            continue;
        }
        let delivered = prompt
            .split_once("## Repository rules (AGENTS.md)\n\n")
            .and_then(|(_, rest)| rest.split_once("\n\n---\n## Task"))
            .map(|(section, _)| section)
            .unwrap_or_else(|| panic!("{kind:?} missed AGENTS.md section"));
        assert_eq!(delivered, body, "{kind:?}");
        assert_eq!(sha256_bytes(delivered.as_bytes()), expected_sha, "{kind:?}");
    }
    let started: Vec<_> = events
        .iter()
        .filter(|event| event.event_type == EventType::EffectStarted)
        .collect();
    assert_eq!(started.len(), 3);
    for event in &started {
        assert_eq!(
            record_of(&event.payload),
            Ok(Some(AgentsMdRecord::Present(
                AgentsMdPresent::new(expected_sha.clone(), body.len()).unwrap()
            )))
        );
    }

    let mut stripped = events.clone();
    for event in &mut stripped {
        if event.event_type == EventType::EffectStarted {
            event.payload.as_object_mut().unwrap().remove("agents_md");
        }
    }
    assert_eq!(
        format!("{:?}", fold(&events).unwrap()),
        format!("{:?}", fold(&stripped).unwrap())
    );

    let view = brokkr_view::run_view(&events, None);
    let cell = view.participants[0].agents_md.as_ref().unwrap();
    assert_eq!(cell.status, AgentsMdStatus::Present);
    assert_eq!(cell.sha256.as_deref(), Some(expected_sha.as_str()));
    assert_eq!(cell.bytes, Some(body.len()));
    assert_eq!(
        cell.text,
        format!("AGENTS.md {} ({} B)", &expected_sha[..12], body.len())
    );
}

#[test]
fn missing_or_claude_md_only_repo_journals_absent_and_never_reads_native_file() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    commit_file(&repo, "CLAUDE.md", "NATIVE-CLAUDE-LEAK", "add CLAUDE.md");
    fs::write(work.path().join(FILENAME), "PARENT-DIR-LEAK").unwrap();
    let (events, start) = drive_single_seat_completed(work.path(), &repo);
    assert!(start["input"].get(AGENTS_MD_TEXT).is_none());
    let prompt = render_prompt(&start["input"], AdapterKind::Claude).unwrap();
    assert!(!prompt.contains("NATIVE-CLAUDE-LEAK"));
    assert!(!prompt.contains("PARENT-DIR-LEAK"));
    assert!(!prompt.contains("## Repository rules (AGENTS.md)"));

    let started = events
        .iter()
        .find(|event| event.event_type == EventType::EffectStarted)
        .unwrap();
    assert_eq!(
        record_of(&started.payload),
        Ok(Some(AgentsMdRecord::Absent))
    );

    let view = brokkr_view::run_view(&events, None);
    let cell = view.participants[0].agents_md.as_ref().unwrap();
    assert_eq!(cell.status, AgentsMdStatus::Absent);
    assert_eq!(cell.sha256, None);
    assert_eq!(cell.bytes, None);
    assert_eq!(cell.text, "none");
}

fn assert_dispatch_refused(repo: &Path, bundle_dir: &Path, capture: &Path, expected_msg: &str) {
    let events = drive_events(repo, compile_single_seat_bundle(bundle_dir, capture));
    assert_eq!(
        fold(&events).unwrap().run.status(),
        Status::AwaitingOperator
    );
    assert!(!capture.exists(), "driver must not spawn ({expected_msg})");
    let refused = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    assert!(
        refused.payload["reason"]
            .as_str()
            .unwrap()
            .contains(expected_msg),
        "unexpected reason: {}",
        refused.payload["reason"]
    );
}

#[test]
fn oversize_and_symlink_agents_md_refuse_dispatch_before_any_driver_spawns() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    let capture = work.path().join("start.json");
    let bundle_dir = work.path().join("bundle");

    fs::write(repo.join(FILENAME), vec![b'x'; MAX_BYTES + 1]).unwrap();
    assert_dispatch_refused(
        &repo,
        &bundle_dir,
        &capture,
        "AGENTS.md exceeds the 65536-byte limit",
    );

    fs::remove_file(repo.join(FILENAME)).unwrap();
    let external = work.path().join("operator.md");
    fs::write(&external, "OPERATOR-SECRET-RULE").unwrap();
    symlink(&external, repo.join(FILENAME)).unwrap();
    assert_dispatch_refused(
        &repo,
        &bundle_dir,
        &capture,
        "symbolic links are not followed",
    );
}

#[test]
fn panel_members_and_sequence_steps_all_receive_verified_agents_md() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    let body = "# Shared Rules\nEvery panel member and sequence step reads this.\n";
    commit_file(&repo, FILENAME, body, "add AGENTS.md");
    let cap_seq = work.path().join("seq_step.json");
    let cap_a = work.path().join("panel_a.json");
    let cap_b = work.path().join("panel_b.json");
    let bundle =
        compile_panel_and_sequence_bundle(&work.path().join("bundle"), &cap_seq, &cap_a, &cap_b);

    let events = drive_events(&repo, bundle);
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);

    for cap in [&cap_seq, &cap_a, &cap_b] {
        let start: Value = serde_json::from_str(&fs::read_to_string(cap).unwrap()).unwrap();
        assert_eq!(
            start["input"][AGENTS_MD_TEXT],
            json!(body),
            "{}",
            cap.display()
        );
    }

    let expected_sha = sha256_bytes(body.as_bytes());
    let started_records: Vec<_> = events
        .iter()
        .filter(|e| e.event_type == EventType::EffectStarted)
        .map(|e| record_of(&e.payload).unwrap().unwrap())
        .collect();
    assert_eq!(started_records.len(), 3);
    for rec in started_records {
        assert_eq!(
            rec,
            AgentsMdRecord::Present(
                AgentsMdPresent::new(expected_sha.clone(), body.len()).unwrap()
            )
        );
    }
}

fn write_fake_exec_driver(path: &Path, capture: &Path, result: &str) {
    let script = format!(
        r#"#!/bin/sh
read -r hello
printf '%s\n' '{{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"exec","version":"1","supports":[]}}'
read -r start
effect_id=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
attempt_id=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '%s\n' "$start" > '{}'
printf '{{"proto":"forge-driver/v1","msg_id":"accepted","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}}\n' "$effect_id" "$attempt_id"
printf '{{"proto":"forge-driver/v1","msg_id":"result","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"{result}"}},"error":null}}\n' "$effect_id" "$attempt_id"
read -r done
"#,
        capture.display()
    );
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn copy_exec_adapter(dir: &Path) {
    let adapters = dir.join("adapters");
    fs::create_dir_all(&adapters).unwrap();
    let src_adapter = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/exec.json");
    fs::copy(src_adapter, adapters.join("exec.json")).unwrap();
}

fn init_exec_bundle_dir(bundle_dir: &Path) {
    fs::create_dir_all(bundle_dir.join("roles")).unwrap();
    fs::write(bundle_dir.join("roles/role.md"), "# role\n").unwrap();
    copy_exec_adapter(bundle_dir);
}

#[test]
fn pure_exec_seat_omits_agents_md_provenance_and_ignores_invalid_agents_md() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    commit_file(
        &repo,
        FILENAME,
        "# Repo rules\nNever for exec.\n",
        "add AGENTS.md",
    );

    let bundle_dir = work.path().join("bundle");
    init_exec_bundle_dir(&bundle_dir);

    let cap_work = work.path().join("exec_work.json");
    let cap_review = work.path().join("exec_review.json");
    let cap_ship = work.path().join("exec_ship.json");
    let bin_work = work.path().join("fake-exec-work.sh");
    let bin_review = work.path().join("fake-exec-review.sh");
    let bin_ship = work.path().join("fake-exec-ship.sh");
    write_fake_exec_driver(&bin_work, &cap_work, "complete");
    write_fake_exec_driver(&bin_review, &cap_review, "clean");
    write_fake_exec_driver(&bin_ship, &cap_ship, "shipped");

    let exec_seat = |bin: &Path, results: &[&str]| {
        json!({
            "role": "roles/role.md",
            "results": results,
            "limits": {"timeout_seconds": 30},
            "driver": {"command": [bin.display().to_string(), "driver", "exec", "--", "true"]}
        })
    };
    let compile = || {
        compile_bundle_doc(
            &bundle_dir,
            json!({
                "name": "pure-exec-agents-md",
                "policy": "policy.json",
                "seats": {
                    "work": exec_seat(&bin_work, &["complete"]),
                    "review": exec_seat(&bin_review, &["clean"]),
                    "ship": exec_seat(&bin_ship, &["shipped"])
                }
            }),
        )
    };

    let events = drive_events(&repo, compile());
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);
    for cap in [&cap_work, &cap_review, &cap_ship] {
        let start: Value = serde_json::from_str(&fs::read_to_string(cap).unwrap()).unwrap();
        assert!(start["input"].get(AGENTS_MD_TEXT).is_none());
    }
    for started in events
        .iter()
        .filter(|e| e.event_type == EventType::EffectStarted)
    {
        assert!(
            started.payload.get("agents_md").is_none(),
            "{}",
            started.payload
        );
        assert!(
            started.payload.get(SITES_FIELD).is_none(),
            "{}",
            started.payload
        );
    }
    let view = brokkr_view::run_view(&events, None);
    for part in &view.participants {
        assert_eq!(part.agents_md, None);
    }

    fs::write(repo.join(FILENAME), vec![b'x'; MAX_BYTES + 1]).unwrap();
    assert_eq!(
        fold(&drive_events(&repo, compile())).unwrap().run.status(),
        Status::Completed
    );

    fs::remove_file(repo.join(FILENAME)).unwrap();
    let external = work.path().join("outside.md");
    fs::write(&external, "outside").unwrap();
    symlink(&external, repo.join(FILENAME)).unwrap();
    assert_eq!(
        fold(&drive_events(&repo, compile())).unwrap().run.status(),
        Status::Completed
    );
}

#[test]
fn mixed_panel_delivers_agents_md_only_to_model_member_and_records_sites() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    let body = "# Mixed Panel Rules\nOnly model members see this.\n";
    commit_file(&repo, FILENAME, body, "add AGENTS.md");

    let bundle_dir = work.path().join("bundle");
    init_exec_bundle_dir(&bundle_dir);

    let cap_model = work.path().join("model_a.json");
    let cap_exec = work.path().join("exec_b.json");
    hire_offices(
        &bundle_dir,
        &[
            ("work-office", None, "complete"),
            ("panel-model", Some(&cap_model), "clean"),
            ("ship-office", None, "shipped"),
        ],
    );
    let bin_exec = work.path().join("fake-exec-member.sh");
    write_fake_exec_driver(&bin_exec, &cap_exec, "clean");

    let bundle = compile_bundle_doc(
        &bundle_dir,
        json!({
            "name": "mixed-panel-agents-md",
            "policy": "policy.json",
            "seats": {
                "work": {"agent": "work-office", "results": ["complete"], "limits": {"timeout_seconds": 30}},
                "review": {
                    "results": ["clean", "residual", "security-hold"],
                    "limits": {"timeout_seconds": 30},
                    "aggregate": "review-panel",
                    "panel": {
                        "model_a": {"agent": "panel-model"},
                        "exec_b": {
                            "role": "roles/role.md",
                            "driver": {"command": [bin_exec.display().to_string(), "driver", "exec", "--", "true"]}
                        }
                    }
                },
                "ship": {"agent": "ship-office", "results": ["shipped"], "limits": {"timeout_seconds": 30}}
            }
        }),
    );
    let events = drive_events(&repo, bundle);
    assert_eq!(fold(&events).unwrap().run.status(), Status::Completed);

    let model_start: Value =
        serde_json::from_str(&fs::read_to_string(&cap_model).unwrap()).unwrap();
    assert_eq!(model_start["input"][AGENTS_MD_TEXT], json!(body));
    let exec_start: Value = serde_json::from_str(&fs::read_to_string(&cap_exec).unwrap()).unwrap();
    assert!(exec_start["input"].get(AGENTS_MD_TEXT).is_none());

    let review_started = events
        .iter()
        .filter(|e| e.event_type == EventType::EffectStarted)
        .nth(1)
        .unwrap();
    let parsed = attempt_of(&review_started.payload).unwrap().unwrap();
    assert!(parsed.applies_to_member("model_a"));
    assert!(!parsed.applies_to_member("exec_b"));
    assert_eq!(review_started.payload[SITES_FIELD], json!(["model_a"]));

    let view = brokkr_view::run_view(&events, None);
    let model_part = view
        .participants
        .iter()
        .find(|p| p.member.as_deref() == Some("model_a"))
        .unwrap();
    let expected_sha = sha256_bytes(body.as_bytes());
    assert_eq!(
        model_part.agents_md.as_ref().unwrap().sha256.as_deref(),
        Some(expected_sha.as_str())
    );
    let exec_part = view
        .participants
        .iter()
        .find(|p| p.member.as_deref() == Some("exec_b"))
        .unwrap();
    assert_eq!(exec_part.agents_md, None);
}

fn write_cooldown_probe_driver(
    script_path: &Path,
    count_path: &Path,
    probe_capture: &Path,
    corrupt_agents_md_at: Option<&Path>,
) {
    let corrupt_hook = corrupt_agents_md_at
        .map(|p| {
            format!(
                "python3 -c \"from pathlib import Path; Path('{}').write_text('x' * 70000)\"",
                p.display()
            )
        })
        .unwrap_or_default();
    let script = format!(
        r#"#!/bin/sh
read -r hello
printf '%s\n' '{{"proto":"forge-driver/v1","msg_id":"cap","type":"capabilities","driver":"test","version":"1","supports":[],"probe":true}}'
read -r start
effect_id=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
attempt_id=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
case "$start" in
  *'"probe":true'*)
    printf '%s\n' "$start" > '{probe_capture}'
    printf '{{"proto":"forge-driver/v1","msg_id":"acc","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}}\n' "$effect_id" "$attempt_id"
    printf '{{"proto":"forge-driver/v1","msg_id":"cp","type":"checkpoint","effect_id":"%s","attempt_id":"%s","data":{{"step":"answer"}}}}\n' "$effect_id" "$attempt_id"
    printf '{{"proto":"forge-driver/v1","msg_id":"res","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"complete"}},"error":null}}\n' "$effect_id" "$attempt_id"
    ;;
  *)
    n=$(cat '{count_path}' 2>/dev/null || echo 0)
    n=$((n + 1))
    printf '%s' "$n" > '{count_path}'
    if [ "$n" -eq 1 ]; then
      {corrupt_hook}
      printf '{{"proto":"forge-driver/v1","msg_id":"res","type":"result","effect_id":"%s","attempt_id":"%s","status":"failed","error":"provider refused","refusal":{{"class":"rate_limit","provider":"work-office","route":"scripted","words":"rate_limit: slow down","retry_after_seconds":1}}}}\n' "$effect_id" "$attempt_id"
    else
      printf '{{"proto":"forge-driver/v1","msg_id":"acc","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}}\n' "$effect_id" "$attempt_id"
      printf '{{"proto":"forge-driver/v1","msg_id":"res","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{{"result":"complete"}},"error":null}}\n' "$effect_id" "$attempt_id"
    fi
    ;;
esac
read -r done
"#,
        probe_capture = probe_capture.display(),
        count_path = count_path.display(),
        corrupt_hook = corrupt_hook,
    );
    fs::write(script_path, script).unwrap();
    fs::set_permissions(script_path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn cooldown_probe_delivers_agents_md_and_parks_fail_closed_on_invalid_file() {
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().join("repo");
    init_repo(&repo);
    let body = "# Cooldown Probe Rules\nProbe seat must see AGENTS.md.\n";
    commit_file(&repo, FILENAME, body, "add AGENTS.md");

    let host_path = work.path().join("host.json");
    fs::write(
        &host_path,
        serde_json::to_vec_pretty(&json!({
            "schema": "forge.host/v2",
            "providers": {
                "work-office": {"ceiling": 4, "routes": {"scripted": {"ceiling": 4, "class": "cloud"}}}
            },
            "floors": [{"floor_bytes": 1, "path": "/"}],
            "boxed_builds": {"ceiling": 1},
            "cooldowns": {"default_seconds": 1, "max_seconds": 10}
        }))
        .unwrap(),
    )
    .unwrap();

    let run_case = |tag: &str, corrupt_after_first: bool| {
        let case_dir = work.path().join(tag);
        let bundle_dir = case_dir.join("bundle");
        fs::create_dir_all(&bundle_dir).unwrap();
        let probe_cap = case_dir.join("probe_start.json");
        let count_file = case_dir.join("count");
        let work_bin = case_dir.join("work-driver.sh");
        let corrupt = corrupt_after_first.then(|| repo.join(FILENAME));
        write_cooldown_probe_driver(&work_bin, &count_file, &probe_cap, corrupt.as_deref());
        let work_drv = [work_bin.to_string_lossy().into_owned()];
        let work_refs: Vec<&str> = work_drv.iter().map(String::as_str).collect();
        crate::office::hire(&bundle_dir, "work-office", &work_refs, None);
        hire_offices(
            &bundle_dir,
            &[
                ("review-office", None, "clean"),
                ("ship-office", None, "shipped"),
            ],
        );
        let bundle = compile_bundle_doc(
            &bundle_dir,
            json!({
                "name": format!("cooldown-agents-md-{tag}"),
                "policy": "policy.json",
                "seats": three_office_seats(json!({"timeout_seconds": 30, "max_attempts": 3}))
            }),
        );
        let db = case_dir.join("journal.db");
        let store = Store::open(&db).unwrap();
        let mut engine = Engine::start(store, bundle, "issue-1735", Some(repo.clone()))
            .unwrap()
            .with_cooldown_host(host_path.clone());
        let run_id = engine.run_id.clone();
        engine.drive().unwrap();
        let events = Store::open(&db).unwrap().load(&run_id).unwrap();
        (events, probe_cap)
    };

    let (ok_events, probe_cap) = run_case("valid", false);
    assert_eq!(fold(&ok_events).unwrap().run.status(), Status::Completed);
    let probe_start: Value =
        serde_json::from_str(&fs::read_to_string(&probe_cap).unwrap()).unwrap();
    assert_eq!(probe_start["probe"], json!(true));
    assert_eq!(probe_start["input"][AGENTS_MD_TEXT], json!(body));

    let (bad_events, bad_probe_cap) = run_case("oversize", true);
    assert_eq!(
        fold(&bad_events).unwrap().run.status(),
        Status::AwaitingOperator
    );
    assert!(
        !bad_probe_cap.exists(),
        "cool-down probe must not spawn when AGENTS.md exceeds 64 KiB"
    );
    let parked = bad_events
        .iter()
        .find(|e| e.event_type == EventType::RunParked)
        .unwrap();
    assert!(
        parked.payload["reason"]
            .as_str()
            .unwrap()
            .contains("AGENTS.md exceeds the 65536-byte limit"),
        "unexpected park reason: {}",
        parked.payload["reason"]
    );
}
