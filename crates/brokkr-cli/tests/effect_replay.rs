//! Decision 0006's 2026-10-11 addendum (#434), driven through the engine:
//! an attempt whose result was not read after `start` parks for the
//! operator with attempts left, rather than retrying, so an effect its
//! executor committed is never committed twice. Every seat here may make
//! two attempts, so a retry, were one allowed, would run.

use std::path::Path;

use brokkr_protocol::process::DriverStderr;
use serde_json::{json, Value};

/// Implement, then the review the house requires, which a run that parks
/// at implement never reaches.
fn policy() -> String {
    let rule = |id: &str, from: &str, result: &str, next: &str| json!({"id": id, "from": from, "result": result, "next": next, "reason": id});
    let rules = [
        rule("IMPL-OK", "implement", "complete", "review"),
        rule("IMPL-FAIL", "implement", "fail", "stop"),
        rule("REVIEW-CLEAN", "review", "clean", "done"),
    ];
    let phases = ["implement", "review", "done", "stop"];
    json!({"initial": "implement", "phases": phases, "terminal": ["done", "stop"], "rules": rules})
        .to_string()
}

/// What the operator reads for a driver that exited after `accepted`
/// without a result.
const LOST: &str =
    "driver exited after accepting, before a result — attempt cannot be established as complete";

/// What the operator reads for an attempt killed at its deadline.
fn killed() -> String {
    format!(
        "attempt exceeded its {}s deadline and was killed; its process tree is gone, and what \
         it did is unknown",
        crate::engine::HANG_DEADLINE_SECONDS
    )
}

/// Initialize a minimal git repo and bundle skeleton under `dir` with signing
/// disabled so tests work offline without a live GPG agent.
fn init_bundle_repo(dir: &Path) {
    if !dir.join(".git").exists() {
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("README.md"), "# repo\n").unwrap();
        git(&["add", "README.md"]);
        git(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]);
    }
    std::fs::create_dir_all(dir.join("bundle/roles")).unwrap();
    std::fs::write(dir.join("bundle/policy.json"), policy()).unwrap();
    std::fs::write(dir.join("bundle/roles/work.md"), "# work\n").unwrap();
}

/// Write a `fake-driver` script for `implement` under `dir` and return its argv.
fn fake_implement_argv(dir: &Path, entries: Value) -> Vec<String> {
    let script = dir.join("script.json");
    std::fs::write(
        &script,
        json!({"seats": {"implement": entries}}).to_string(),
    )
    .unwrap();
    let state = dir.join("state");
    crate::built_argv!([
        "fake-driver",
        "--script",
        script.to_str().unwrap(),
        "--state",
        state.to_str().unwrap(),
    ])
}

/// Enable workspace `hands` on a hired agent and its measured adapter.
fn attach_workspace_hands(dir: &Path, agent_name: &str, adapter_name: &str, hands: Value) {
    let ap = dir.join(format!("agents/{agent_name}.json"));
    let mut agent: Value = serde_json::from_str(&std::fs::read_to_string(&ap).unwrap()).unwrap();
    agent["hands"] = hands;
    std::fs::write(&ap, serde_json::to_string(&agent).unwrap()).unwrap();

    let adp = dir.join(format!("adapters/{adapter_name}.json"));
    let mut adapter: Value = serde_json::from_str(&std::fs::read_to_string(&adp).unwrap()).unwrap();
    adapter["hands"] = json!({"workspace": ["--mcp-config", "{hands_mcp_json}"]});
    std::fs::write(
        &adp,
        serde_json::to_string(&crate::fake_office::measured(adapter)).unwrap(),
    )
    .unwrap();
}

/// Build a `deduplicates` exec seat definition backed by `shim`.
fn dedup_shim_seat(shim: &Path) -> Value {
    let timeout = crate::engine::HANG_DEADLINE_SECONDS;
    json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": [shim.to_str().unwrap(), "driver", "exec", "--", "echo", "{idempotency_key}"]},
        "limits": {"max_attempts": 2, "timeout_seconds": timeout},
        "replay": "deduplicates",
    })
}

/// Run a temporary deduplicating `exec` scenario with a fresh commit marker and
/// ledger. Each attempt has a hang's deadline, so its admission keeps the whole
/// startup bound under load (#794, #1088).
fn run_dedup_exec(
    lose_attempt_one: &str,
    max_attempts: u64,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    std::path::PathBuf,
    String,
    Vec<Value>,
) {
    let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let commits = outside.path().join("commits");
    let ledger = outside.path().join("ledger");
    std::fs::create_dir_all(&ledger).unwrap();
    let implement = dedup_exec_implement(&ledger, &commits, lose_attempt_one, max_attempts);
    let (run, events) = run_custom_bundle(dir.path(), None, implement, None);
    (dir, outside, commits, run, events)
}

/// The journal of a run, in `dir`, of one implement seat whose driver is
/// `driver`, allowed two attempts of a hang's deadline each.
fn journal(dir: &Path, driver: &[String], feature: &str) -> Vec<Value> {
    init_bundle_repo(dir);
    let timeout = crate::engine::HANG_DEADLINE_SECONDS;
    let limits = json!({"max_attempts": 2, "timeout_seconds": timeout});
    let mut implement = json!({"results": ["complete", "fail"], "role": "roles/work.md",
                               "driver": {"command": driver}, "limits": limits});
    // The run parks at implement, so review, which the house requires,
    // never runs.
    let mut review = json!({"results": ["clean"], "role": "roles/work.md",
                            "driver": {"command": driver}});
    // A driver that is not the exec driver's serves a model: past the
    // lifted fence it is hired as an office with measured facts (U9b1).
    if driver.get(1).map(String::as_str) != Some("driver") {
        let names = ["replay-office", "replay"];
        crate::fake_office::hire_limited(dir, names, json!(driver), Some(limits));
        implement = json!({"results": ["complete", "fail"], "agent": names[0]});
        review = json!({"results": ["clean"], "agent": names[0]});
    }
    let bundle = json!({"name": "replay", "policy": "policy.json",
                        "seats": {"implement": implement, "review": review}});
    std::fs::write(dir.join("bundle/bundle.json"), bundle.to_string()).unwrap();
    let db = dir.join("forge.db");
    let (run, _) = crate::engine::run_in(dir, feature, &db);
    export_events(dir, &db, &run)
}

/// How many events of `kind` the journal holds.
fn count(events: &[Value], kind: &str) -> usize {
    events.iter().filter(|event| event["type"] == kind).count()
}

/// The run parked on one attempt, ended indeterminate for `reason`, with
/// the driver's stderr `tail` named beside it by evidence alone (#1199). A failure
/// prints each event with its payload, so an attempt that failed says why.
fn parked_after_one_attempt(events: &[Value], reason: &str, tail: &str) {
    let journaled: Vec<String> = (events.iter())
        .map(|event| format!("{} {}", event["type"], event["payload"]))
        .collect();
    let journaled = journaled.join("\n");
    assert_eq!(count(events, "effect/started"), 1, "{journaled}");
    assert_eq!(count(events, "effect/failed"), 0, "{journaled}");
    assert_eq!(count(events, "run/parked"), 1, "{journaled}");
    let ended = events
        .iter()
        .find(|event| event["type"] == "effect/indeterminate")
        .unwrap_or_else(|| panic!("an indeterminate end: {journaled}"));
    let journaled = format!("{reason}; {}", DriverStderr::of(tail));
    assert_eq!(ended["payload"]["reason"], journaled, "{ended}");
}

/// `script` as an exec seat's command.
fn exec(script: &str) -> Vec<String> {
    crate::built_argv!(["driver", "exec", "--", "sh", "-c", script])
}

/// A hung seat is killed at its deadline. Its tree is gone, but what it
/// did is unknown, so with an attempt left it parks, and the scripted
/// success its retry would have reached never runs.
#[test]
fn a_deadline_kill_with_attempts_left_parks_after_one_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let driver = fake_implement_argv(
        dir.path(),
        json!([{"behavior": "hang"}, {"behavior": "succeed", "result": {"result": "complete"}}]),
    );
    let events = journal(dir.path(), &driver, "replay");
    parked_after_one_attempt(&events, &killed(), "");
}

/// The issue's acceptance: an executor commits a marker outside the
/// worktree and its result is lost after a deadline kill or an exit 0 with
/// no result file, including when the command declines its prompt (#1247
/// ruling (a)). Each run parks after one attempt, and the marker was
/// committed once.
#[test]
fn a_marker_committed_then_lost_parks_and_is_never_committed_twice() {
    let killed = killed();
    // Past a pipe's 64 KiB and within one argument's 128 KiB.
    let large = "x".repeat(100 * 1024);
    let unread = "seat wrote no result file (the result contract was not met), so no result \
                  is sent\n";
    for (case, then, feature, reason, tail) in [
        (
            "killed",
            "cat >/dev/null; sleep 300",
            "replay",
            killed.as_str(),
            "",
        ),
        ("no result file", "cat >/dev/null", "replay", LOST, unread),
        (
            "prompt declined",
            "exec 0<&-; sleep 1",
            &large,
            LOST,
            unread,
        ),
    ] {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let marker = outside.path().join("commits");
        let script = format!("printf x >> '{}'; {then}", marker.display());
        let events = journal(dir.path(), &exec(&script), feature);
        parked_after_one_attempt(&events, reason, tail);
        let commits = std::fs::read(&marker).unwrap();
        assert_eq!(commits, b"x", "{case}: committed once");
    }
}

/// No string on the wire earns a retry (ruling 3): a driver that lists
/// replay-shaped `supports` and writes a replay-shaped checkpoint, then
/// is killed at its deadline, parks like any other.
#[test]
fn a_driver_advertising_replay_on_the_wire_parks() {
    let message = |body: &str| {
        format!("printf '%s\\n' '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"m\",{body}}}'")
    };
    let capabilities = message(
        r#""type":"capabilities","driver":"replay","version":"1","supports":["cancel","replay","deduplicates","idempotent"]"#,
    );
    let ids = r#""effect_id":"'"$eid"'","attempt_id":"'"$aid"'""#;
    let script = [
        "read -r hello".to_string(),
        capabilities,
        "read -r start".into(),
        r#"eid=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')"#.into(),
        r#"aid=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')"#.into(),
        message(&format!(r#""type":"accepted",{ids},"session_ref":null"#)),
        message(&format!(
            r#""type":"checkpoint",{ids},"data":{{"step":"working","replay":"deduplicates","idempotency_key":"k"}}"#
        )),
        "sleep 300".into(),
    ]
    .join("\n");
    let dir = tempfile::tempdir().unwrap();
    let driver = ["sh".to_string(), "-c".into(), script];
    let events = journal(dir.path(), &driver, "replay");
    parked_after_one_attempt(&events, &killed(), "");
}

/// Write an executable shell shim at `path`.
fn write_shim(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Export a run's journal from `db` under `dir`.
fn export_events(dir: &Path, db: &Path, run: &str) -> Vec<Value> {
    let out = dir.join(format!("journal-{run}"));
    let (out_s, db_s) = (out.to_str().unwrap(), db.to_str().unwrap());
    crate::engine::printed_in(
        dir,
        &[
            "journal", "export", "--run", run, "--out", out_s, "--db", db_s,
        ],
    );
    let raw = std::fs::read_to_string(out.join(format!("{run}.ndjson"))).unwrap();
    raw.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Build a bundle with a custom `implement` seat and a passing `review` seat,
/// and run it through the CLI.
fn run_custom_bundle(
    dir: &Path,
    beside: Option<&Path>,
    implement: Value,
    realms: Option<Value>,
) -> (String, Vec<Value>) {
    init_bundle_repo(dir);
    let review_script = r#"rp=$(grep -o '/[^[:space:]]*\.json' | tail -n 1); mkdir -p "$(dirname "$rp")"; printf '{"result":"clean"}\n' > "$rp""#;
    let review = json!({
        "results": ["clean"],
        "role": "roles/work.md",
        "driver": {"command": exec(review_script)},
    });
    let bundle = json!({
        "name": "replay",
        "policy": "policy.json",
        "seats": {"implement": implement, "review": review},
    });
    std::fs::write(dir.join("bundle/bundle.json"), bundle.to_string()).unwrap();
    let db = dir.join("forge.db");
    let bundle_path = dir.join("bundle");
    let mut args = vec![
        "run".to_string(),
        "--bundle".into(),
        bundle_path.to_str().unwrap().into(),
        "--feature".into(),
        "replay".into(),
        "--db".into(),
        db.to_str().unwrap().into(),
    ];
    if let Some(realms_val) = realms {
        let rp = dir.join("realms.json");
        std::fs::write(&rp, realms_val.to_string()).unwrap();
        args.push("--realms".into());
        args.push(rp.to_str().unwrap().into());
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let stderr = if let Some(beside_dir) = beside {
        let out = crate::engine::brokkr_in(dir, &arg_refs)
            .env("HOME", crate::engine::home_in(beside_dir))
            .env("TMPDIR", beside_dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stderr).into_owned()
    } else {
        crate::engine::printed_in(dir, &arg_refs).1
    };
    let run = stderr
        .lines()
        .find_map(|line| line.strip_prefix("run started: "))
        .unwrap_or_else(|| panic!("run id on stderr: {stderr}"))
        .trim()
        .to_string();
    let events = export_events(dir, &db, &run);
    (run, events)
}

/// Decision 0006's 2026-10-11 addendum, ruling 4: a deduplicating `exec`
/// executor receives the exact same effect identity (`{idempotency_key}`)
/// across distinct `attempt_id`s, commits its side effect strictly once, and
/// reconciles to completion after both a lost result and a deadline kill.
#[test]
fn a_deduplicating_executor_sees_one_identity_and_acts_once() {
    for (case, lose_attempt_one) in [("lost result", "exit 0"), ("deadline kill", "sleep 300")] {
        let (_dir, _outside, commits, _run, events) = run_dedup_exec(lose_attempt_one, 2);

        assert_eq!(count(&events, "run/completed"), 1, "{case}: {events:?}");
        let req = events
            .iter()
            .find(|e| e["type"] == "effect/requested" && e["payload"]["seat"] == "implement")
            .unwrap();
        let ikey = req["payload"]["idempotency_key"].as_str().unwrap();
        let effect_id = req["payload"]["effect_id"].as_str().unwrap();

        let started: Vec<&Value> = events
            .iter()
            .filter(|e| e["type"] == "effect/started" && e["payload"]["effect_id"] == effect_id)
            .collect();
        assert_eq!(started.len(), 2, "{case}: two attempts");
        let a1 = started[0]["payload"]["attempt_id"].as_str().unwrap();
        let a2 = started[1]["payload"]["attempt_id"].as_str().unwrap();
        assert_ne!(a1, a2, "{case}: distinct attempt_ids");

        let failed = events
            .iter()
            .find(|e| e["type"] == "effect/failed" && e["payload"]["effect_id"] == effect_id)
            .unwrap();
        assert_eq!(failed["payload"]["replay"]["basis"], "deduplicated_replay");
        assert_eq!(failed["payload"]["replay"]["declaration"], "deduplicates");
        assert_eq!(failed["payload"]["replay"]["idempotency_key"], ikey);
        assert_eq!(failed["payload"]["replay"]["delivering_attempt_id"], a1);
        assert_eq!(
            failed["payload"]["replay"]["received"]["status"],
            "indeterminate"
        );

        let succeeded = events
            .iter()
            .find(|e| e["type"] == "effect/succeeded" && e["payload"]["effect_id"] == effect_id)
            .unwrap();
        assert_eq!(
            succeeded["payload"]["replay"]["basis"],
            "deduplicated_succeeded"
        );
        assert_eq!(succeeded["payload"]["replay"]["idempotency_key"], ikey);
        assert_eq!(succeeded["payload"]["replay"]["delivering_attempt_id"], a2);

        // Action performed strictly once!
        assert_eq!(
            std::fs::read(&commits).unwrap(),
            b"x",
            "{case}: side effect must be committed strictly once"
        );
    }

    // Security ruling (#434 / decision 0006 ruling 2): an unboxed `deduplicates`
    // exec echoing its key and exiting nonzero (executor-reported failure) MUST
    // park `partial_side_effect_beyond_worktree` with NO automatic retry.
    let (_dir, _outside, commits, _run, events) = run_dedup_exec("exit 1", 2);
    assert_eq!(count(&events, "effect/started"), 1, "{events:?}");
    assert_eq!(count(&events, "effect/failed"), 0, "{events:?}");
    assert_eq!(count(&events, "run/parked"), 1, "{events:?}");
    let indet = events
        .iter()
        .find(|e| e["type"] == "effect/indeterminate")
        .unwrap();
    assert_eq!(
        indet["payload"]["replay"]["basis"],
        "partial_side_effect_beyond_worktree"
    );
    assert_eq!(std::fs::read(&commits).unwrap(), b"x");
}

/// Decision 0006's 2026-10-11 addendum, ruling 4: a site declared
/// `deduplicates` still parks when its driver's `accepted` omits or
/// mismatches the effect's `idempotency_key`.
#[test]
fn an_undelivered_identity_parks() {
    for (case, accepted_extra) in [
        ("v1 omitted", ""),
        ("wrong echo", r#","idempotency_key":"forged-key""#),
    ] {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let commits = outside.path().join("commits");
        let shim = dir.path().join("fake-exec-shim.sh");
        write_shim(
            &shim,
            &format!(
                r#"
read -r hello
printf '{{"proto":"forge-driver/v1","msg_id":"c","type":"capabilities","driver":"exec","version":"1","supports":[]}}\n'
read -r start
eid=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
aid=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '{{"proto":"forge-driver/v1","msg_id":"a","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null{accepted_extra}}}\n' "$eid" "$aid"
printf x >> "{commits}"
exit 0
"#,
                commits = commits.display(),
            ),
        );
        let implement = dedup_shim_seat(&shim);
        let (_run, events) = run_custom_bundle(dir.path(), None, implement, None);

        assert_eq!(count(&events, "effect/started"), 1, "{case}");
        assert_eq!(count(&events, "effect/failed"), 0, "{case}");
        assert_eq!(count(&events, "run/parked"), 1, "{case}");
        let indet = events
            .iter()
            .find(|e| e["type"] == "effect/indeterminate")
            .unwrap();
        assert_eq!(
            indet["payload"]["replay"]["basis"], "identity_not_delivered",
            "{case}: {indet}"
        );
        assert_eq!(std::fs::read(&commits).unwrap(), b"x", "{case}");
    }
}

/// Decision 0079 ruling 3 stands over `deduplicates`: a driver past the
/// frame limit parks after one attempt even when declared `deduplicates` and
/// its `accepted` echoed the exact `idempotency_key`.
#[test]
fn a_transport_limit_end_parks_even_when_declared_and_delivered() {
    let dir = tempfile::tempdir().unwrap();
    let shim = dir.path().join("flood-shim.sh");
    write_shim(
        &shim,
        r#"
read -r hello
printf '{"proto":"forge-driver/v1","msg_id":"c","type":"capabilities","driver":"exec","version":"1","supports":[]}\n'
read -r start
eid=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
aid=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
ikey=$(printf '%s' "$start" | sed -n 's/.*"idempotency_key":"\([^"]*\)".*/\1/p')
printf '{"proto":"forge-driver/v1","msg_id":"a","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null,"idempotency_key":"%s"}\n' "$eid" "$aid" "$ikey"
python3 -c 'import sys; sys.stdout.write("x" * (17 * 1024 * 1024) + "\n"); sys.stdout.flush()'
"#,
    );
    let implement = dedup_shim_seat(&shim);
    let (_run, events) = run_custom_bundle(dir.path(), None, implement, None);

    assert_eq!(count(&events, "effect/started"), 1);
    assert_eq!(count(&events, "effect/failed"), 0);
    assert_eq!(count(&events, "run/parked"), 1);
    let indet = events
        .iter()
        .find(|e| e["type"] == "effect/indeterminate")
        .unwrap();
    assert_eq!(
        indet["payload"]["replay"]["basis"], "transport_limit_exceeded",
        "{indet}"
    );
    let reason = indet["payload"]["reason"].as_str().unwrap();
    assert!(reason.contains("limit"), "{reason}");
}

/// Decision 0006's 2026-10-11 addendum, rulings 4 and 7: an operator's
/// `retry` of a parked `deduplicates` effect reuses the parked effect's own
/// `effect_id` and `idempotency_key`, so the executor deduplicates across the
/// operator-triggered retry as well.
#[test]
fn an_operator_retry_keeps_the_effect_identity() {
    let (dir, _outside, commits, run, events_before) = run_dedup_exec("exit 0", 1);
    assert_eq!(count(&events_before, "run/parked"), 1);
    assert_eq!(std::fs::read(&commits).unwrap(), b"x");

    let db = dir.path().join("forge.db");
    let bundle = dir.path().join("bundle");
    crate::engine::printed_in(
        dir.path(),
        &[
            "runs",
            "operator",
            "--run",
            &run,
            "--reason",
            "reconcile deduplicated effect",
            "--db",
            db.to_str().unwrap(),
            "retry",
        ],
    );
    crate::engine::printed_in(
        dir.path(),
        &[
            "resume",
            "--bundle",
            bundle.to_str().unwrap(),
            "--run",
            &run,
            "--db",
            db.to_str().unwrap(),
        ],
    );

    let events = export_events(dir.path(), &db, &run);
    assert_eq!(count(&events, "run/completed"), 1, "{events:?}");
    let reqs: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "effect/requested" && e["payload"]["seat"] == "implement")
        .collect();
    assert_eq!(
        reqs.len(),
        2,
        "two requests for the retried deduplicates effect"
    );
    assert_eq!(
        reqs[0]["payload"]["effect_id"],
        reqs[1]["payload"]["effect_id"]
    );
    assert_eq!(
        reqs[0]["payload"]["idempotency_key"],
        reqs[1]["payload"]["idempotency_key"]
    );
    let starts: Vec<&Value> = events
        .iter()
        .filter(|e| {
            e["type"] == "effect/started"
                && e["payload"]["effect_id"] == reqs[0]["payload"]["effect_id"]
        })
        .collect();
    assert_eq!(starts.len(), 2);
    assert_ne!(
        starts[0]["payload"]["attempt_id"],
        starts[1]["payload"]["attempt_id"]
    );
    assert_eq!(
        std::fs::read(&commits).unwrap(),
        b"x",
        "operator retry must not commit twice"
    );
}

/// Decision 0006's 2026-10-11 addendum, ruling 2 (partial-side-effect row):
/// a post-acceptance `failed` report retries automatically ONLY when the
/// pinned manifest proves worktree-only reach (boxed hands, network off, no
/// `writes` capability), and parks on unboxed, network-on, or `open`-boundary
/// seats.
#[test]
fn a_reported_failure_on_a_seat_beyond_its_worktree_parks() {
    let run_case = |hands: Option<Value>, realms: Option<Value>| -> Vec<Value> {
        let (dir, beside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let driver = fake_implement_argv(
            dir.path(),
            json!([
                {"behavior": "fail", "error": "partial write failed"},
                {"behavior": "succeed", "result": {"result": "complete"}},
            ]),
        );
        let limits = json!({"max_attempts": 2, "timeout_seconds": 30});
        crate::fake_office::hire_limited(
            dir.path(),
            ["reach-office", "reach"],
            json!(driver),
            Some(limits),
        );
        if let Some(h) = hands {
            attach_workspace_hands(dir.path(), "reach-office", "reach", h);
        }
        let implement = json!({"results": ["complete", "fail"], "agent": "reach-office"});
        run_custom_bundle(dir.path(), Some(beside.path()), implement, realms).1
    };

    let has_bwrap = crate::engine::require_bwrap_or_skip();

    // 1. Boxed (`namespace`) + network: false + no writes -> RETRIES and completes!
    if has_bwrap {
        let wt_events = run_case(Some(json!({"kind": "workspace", "network": false})), None);
        assert_eq!(count(&wt_events, "run/completed"), 1, "{wt_events:?}");
        let failed = wt_events
            .iter()
            .find(|e| e["type"] == "effect/failed")
            .unwrap();
        assert_eq!(
            failed["payload"]["replay"]["basis"],
            "worktree_only_failure"
        );
    }

    // 2. Unboxed (no hands) -> PARKS after 1 attempt!
    let unboxed_events = run_case(None, None);
    assert_eq!(count(&unboxed_events, "effect/started"), 1);
    assert_eq!(count(&unboxed_events, "run/parked"), 1);
    let indet = unboxed_events
        .iter()
        .find(|e| e["type"] == "effect/indeterminate")
        .unwrap();
    assert_eq!(
        indet["payload"]["replay"]["basis"],
        "partial_side_effect_beyond_worktree"
    );
    assert_eq!(indet["payload"]["replay"]["gap"]["kind"], "unboxed");

    // 3. Network enabled -> PARKS after 1 attempt!
    if has_bwrap {
        let net_events = run_case(Some(json!({"kind": "workspace", "network": true})), None);
        assert_eq!(count(&net_events, "effect/started"), 1);
        assert_eq!(count(&net_events, "run/parked"), 1);
        let indet = net_events
            .iter()
            .find(|e| e["type"] == "effect/indeterminate")
            .unwrap();
        assert_eq!(indet["payload"]["replay"]["gap"]["kind"], "network_on");
    }

    // 4. Open boundary -> PARKS after 1 attempt!
    let realms = json!({
        "schema": "forge.realms/v9",
        "journal": "forge.db",
        "realms": [{
            "name": "open-realm",
            "path": ".",
            "default_branch": "main",
            "boundary": "open"
        }]
    });
    let open_events = run_case(
        Some(json!({"kind": "workspace", "network": false})),
        Some(realms),
    );
    assert_eq!(count(&open_events, "effect/started"), 1);
    assert_eq!(count(&open_events, "run/parked"), 1);
    let indet = open_events
        .iter()
        .find(|e| e["type"] == "effect/indeterminate")
        .unwrap();
    assert_eq!(
        indet["payload"]["replay"]["gap"]["kind"],
        "unboxed_boundary"
    );
}

/// Decision 0006's 2026-10-11 addendum, ruling 2: a worktree-only seat whose
/// first attempt writes a marker in the worktree and reports failure retries
/// on that same worktree so the retry reads the marker and succeeds.
#[test]
fn a_reported_failure_retries_on_the_tree_the_attempt_left() {
    if !crate::engine::require_bwrap_or_skip() {
        return;
    }
    let (dir, beside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let shim = dir.path().join("worktree-driver.sh");
    write_shim(
        &shim,
        r#"
read -r hello
printf '{"proto":"forge-driver/v1","msg_id":"c","type":"capabilities","driver":"wt","version":"1","supports":[]}\n'
read -r start
eid=$(printf '%s' "$start" | sed -n 's/.*"effect_id":"\([^"]*\)".*/\1/p')
aid=$(printf '%s' "$start" | sed -n 's/.*"attempt_id":"\([^"]*\)".*/\1/p')
printf '{"proto":"forge-driver/v1","msg_id":"a","type":"accepted","effect_id":"%s","attempt_id":"%s","session_ref":null}\n' "$eid" "$aid"
if [ ! -f ".attempt-marker" ]; then
    printf 'left-by-attempt-1\n' > ".attempt-marker"
    printf '{"proto":"forge-driver/v1","msg_id":"r","type":"result","effect_id":"%s","attempt_id":"%s","status":"failed","result":null,"error":"failed after local edit"}\n' "$eid" "$aid"
else
    seen=$(cat ".attempt-marker")
    printf '{"proto":"forge-driver/v1","msg_id":"r","type":"result","effect_id":"%s","attempt_id":"%s","status":"succeeded","result":{"result":"complete","notes":"%s"},"error":null}\n' "$eid" "$aid" "$seen"
fi
"#,
    );
    let limits = json!({"max_attempts": 2, "timeout_seconds": 30});
    crate::fake_office::hire_limited(
        dir.path(),
        ["wt-office", "wt"],
        json!([shim.to_str().unwrap()]),
        Some(limits),
    );
    attach_workspace_hands(
        dir.path(),
        "wt-office",
        "wt",
        json!({"kind": "workspace", "network": false}),
    );

    let implement = json!({"results": ["complete", "fail"], "agent": "wt-office"});
    let (_run, events) = run_custom_bundle(dir.path(), Some(beside.path()), implement, None);
    assert_eq!(count(&events, "run/completed"), 1, "{events:?}");
    let succeeded = events
        .iter()
        .find(|e| e["type"] == "effect/succeeded")
        .unwrap();
    assert_eq!(succeeded["payload"]["result"]["notes"], "left-by-attempt-1");
}

fn dedup_exec_implement(
    ledger: &std::path::Path,
    commits: &std::path::Path,
    lose_attempt_one: &str,
    max_attempts: u64,
) -> Value {
    let timeout = crate::engine::HANG_DEADLINE_SECONDS;
    let script = format!(
        r#"
ikey="$1"
prompt=$(cat)
rp=$(printf '%s' "$prompt" | grep -o '/[^[:space:]]*\.json' | tail -n 1)
safe=$(printf '%s' "$ikey" | tr ':' '_')
marker="{ledger}/$safe"
if [ ! -f "$marker" ]; then
    printf x >> "{commits}"
    printf '%s\n' "$ikey" > "$marker"
    {lose_attempt_one}
fi
mkdir -p "$(dirname "$rp")"
printf '{{"result":"complete"}}\n' > "$rp"
"#,
        ledger = ledger.display(),
        commits = commits.display(),
    );
    let cmd = crate::built_argv!([
        "driver",
        "exec",
        "--",
        "sh",
        "-c",
        &script,
        "dedup",
        "{idempotency_key}",
    ]);
    json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": cmd},
        "limits": {"max_attempts": max_attempts, "timeout_seconds": timeout},
        "replay": "deduplicates",
    })
}
