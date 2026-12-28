#![cfg(unix)]

//! `brokkr driver qoder`, end to end (#1178): Qoder's example adapter in a
//! world that lists its office, a compiled seat hiring `qoder-fast`, the
//! engine's own start, and the real driver over a fake `qodercli` that
//! prints one of Qoder CLI 1.1's recorded turns and exits with its code.

use std::path::{Path, PathBuf};

use brokkr_core::realms::Boundary;
use brokkr_runtime::agents::{Candidate, Lowering};
use brokkr_runtime::bundle::{RealmLaw, SeatBody};
use brokkr_runtime::{Bundle, Engine, Invocation};
use brokkr_store::Store;
use serde_json::{json, Value};

#[path = "../../../tests/support/env_guard.rs"]
pub(super) mod env_guard;
use env_guard::EnvGuard;

const TOOL_LESS: &str =
    include_str!("../../../docs/evidence/adapters/qoder-cli-1-1/tool-less-turn.ndjson");
const UNKNOWN_MODEL: &str =
    include_str!("../../../docs/evidence/adapters/qoder-cli-1-1/unknown-model-fallback.ndjson");

/// `body` at `path`, its directories made, under `mode`.
pub(super) fn write_mode(path: &Path, body: &[u8], mode: u32) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut options = std::fs::OpenOptions::new();
    let file = options.write(true).create_new(true).mode(mode).open(path);
    file.and_then(|mut file| file.write_all(body)).unwrap();
}

pub(super) fn write(path: &Path, body: &[u8]) {
    write_mode(path, body, 0o644);
}

/// A fake `qodercli` that logs its argv, copies the MCP file the engine
/// names after `--mcp-config`, writes the seat's result where the prompt
/// names it if it `delivers`, prints `stdout` and exits 0. A seat stopped
/// after its CLI delivered and exited on its own ends lost, not refused
/// (#1178 H3), so a stream the driver stops delivers nothing.
fn fake_qoder(root: &Path, stdout: &str, delivers: bool) -> PathBuf {
    write(&root.join("recorded.ndjson"), stdout.as_bytes());
    let undelivered = if delivers { "" } else { "target=\n" };
    let body = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = --version ]; then printf '1.2.1\\n'; exit 0; fi\n\
         printf '%s\\n' \"$@\" > '{root}/argv.log'\n\
         prev=; for a in \"$@\"; do [ \"$prev\" = --mcp-config ] && cat \"$a\" > '{root}/mcp.log'; \
         prev=$a; done\n\
         prompt=$(cat)\n\
         target=$(printf '%s\\n' \"$prompt\" | sed -n 's/^    \\(.*\\.json\\)$/\\1/p' | head -1)\n\
         {undelivered}\
         [ -n \"$target\" ] && printf '{{\"result\":\"complete\"}}' > \"$target\"\n\
         session=; prev=; for a in \"$@\"; do \
         if [ \"$prev\" = --session-id ] || [ \"$prev\" = --resume ]; then session=\"$a\"; fi; \
         prev=$a; done\n\
         sed \"s/[0-9a-f]\\{{8\\}}-[0-9a-f]\\{{4\\}}-[0-9a-f]\\{{4\\}}-[0-9a-f]\\{{4\\}}-[0-9a-f]\\{{12\\}}/$session/g\" \\
         '{root}/recorded.ndjson'\n",
        root = root.display()
    );
    // Written before the engine starts, in a process that runs this test
    // alone, so no forked child holds it open for writing when it runs.
    let path = root.join("qodercli");
    write_mode(&path, body.as_bytes(), 0o755);
    path
}

/// Qoder's example adapter copied as the guide ships it, its own `mcp`
/// block included, a `tinker` office hiring `qoder-fast` at `low` with one
/// grant, and a recipe whose work seat it holds.
fn tree(root: &Path) -> PathBuf {
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/adapters/qoder.json");
    write(
        &root.join("adapters/qoder.json"),
        &std::fs::read(example).unwrap(),
    );
    let exec = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/exec.json");
    write(
        &root.join("adapters/exec.json"),
        &std::fs::read(exec).unwrap(),
    );
    write(&root.join("agents/charters/tinker.md"), b"# tinker\n");
    let agent = json!({
        "description": "the qoder tinker", "charter": "charters/tinker.md",
        "models": ["qoder-fast"], "efforts": {"qoder-fast": "low"},
        "tools": {"allow": ["git"]},
        "limits": {"max_attempts": 1, "timeout_seconds": 20},
    });
    write(
        &root.join("agents/tinker.json"),
        &serde_json::to_vec(&agent).unwrap(),
    );
    let recipe = root.join("recipe");
    let policy = json!({
        "phases": ["work", "review", "done"], "initial": "work", "terminal": ["done"],
        "rules": [
            {"id": "advance", "from": "work", "result": "complete", "next": "review", "reason": "w"},
            {"id": "close", "from": "review", "result": "complete", "next": "done", "reason": "r"},
        ],
    });
    write(
        &recipe.join("policy.json"),
        &serde_json::to_vec(&policy).unwrap(),
    );
    let bundle = json!({
        "name": "qoder", "policy": "policy.json",
        "seats": {
            "work": {"results": ["complete"], "agent": "tinker"},
            // A provisional model holds no gate.
            "review": {"results": ["complete"],
                       "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}},
        },
    });
    write(
        &recipe.join("bundle.json"),
        &serde_json::to_vec(&bundle).unwrap(),
    );
    recipe
}

/// Every composed `{brokkr}`, which the compiler expanded to this test's
/// executable, pointed at the built binary.
pub(super) fn patch(bundle: &mut Bundle) {
    let from = std::env::current_exe().unwrap();
    let from = from.to_string_lossy();
    let retarget = |words: &mut [String]| {
        let engine = words.iter_mut().filter(|part| **part == from);
        engine.for_each(|part| *part = crate::built::bare_path().to_owned());
    };
    let singles = bundle
        .seats
        .values_mut()
        .filter_map(|seat| match &mut seat.body {
            SeatBody::Invocation(Invocation::Single {
                command,
                candidates,
                ..
            }) => Some((command, candidates)),
            _ => None,
        });
    for (command, candidates) in singles {
        retarget(command);
        for candidate in candidates.iter_mut() {
            retarget(&mut candidate.argv);
            segments(candidate).for_each(|argv| retarget(argv));
        }
    }
}

/// The argv of each segment a composed candidate carries.
fn segments(candidate: &mut Candidate) -> impl Iterator<Item = &mut Vec<String>> {
    let composed = match &mut candidate.lowering {
        Lowering::Composed(composition) => Some(composition.segments.iter_mut()),
        _ => None,
    };
    composed
        .into_iter()
        .flatten()
        .map(|segment| &mut segment.argv)
}

/// The recipe compiled on the example where the world lists `tinker`.
fn compile(root: &Path) -> Result<Bundle, brokkr_runtime::bundle::CompileError> {
    let recipe = tree(root);
    let law = RealmLaw {
        boundary: Boundary::Namespace,
        provisional_offices: vec!["tinker".to_string()],
    };
    Bundle::compile_under(&recipe, &root.join("agents"), &root.join("adapters"), law)
}

/// The recipe compiled on the example and run once over `stdout` in
/// `root`, its fake delivering where it `delivers`. The checkpoints the
/// journal kept are returned.
fn run(root: &Path, stdout: &str, delivers: bool) -> Vec<Value> {
    let mut bundle = compile(root).expect("a qoder seat in a listed office compiles");
    patch(&mut bundle);
    let mut env = EnvGuard::lock();
    env.set("BROKKR_QODER_BIN", fake_qoder(root, stdout, delivers));
    env.set("HOME", root);
    std::fs::create_dir_all(root.join("work")).unwrap();
    let store = Store::open(&root.join("forge.db")).unwrap();
    let mut engine = Engine::start(store, bundle, "qoder", Some(root.join("work"))).unwrap();
    let driven = engine.drive();
    let events = engine.store.load(&engine.run_id).unwrap();
    eprintln!("the drive ended {driven:?}");
    events
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .inspect(|event| eprintln!("{event}"))
        .collect()
}

/// The checkpoints among `events`.
pub(super) fn checkpoints(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter_map(|event| event["payload"].get("checkpoint"))
        .collect()
}

/// A canonical, owner-only temporary root for one run.
pub(super) fn root() -> (tempfile::TempDir, PathBuf) {
    // On macOS, `$TMPDIR` (`/var/folders/...`) pushes the kept config path
    // past the 256-byte seat-record home bound; `/tmp` stays well under it.
    #[cfg(target_os = "macos")]
    let home = tempfile::tempdir_in("/tmp").unwrap();
    #[cfg(not(target_os = "macos"))]
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    rustix::fs::chmod(&root, rustix::fs::Mode::RWXU).unwrap();
    (home, root)
}

/// What `brokkr stats costs` prints of the tool-less run journaled in
/// `root`: its credits, and no dollar or token as 0.
fn assert_costs_print_credits(root: &Path) {
    let db = root.join("forge.db");
    let args = [
        "stats",
        "costs",
        "--run",
        "latest",
        "--db",
        db.to_str().unwrap(),
    ];
    let (out, err, ok) = crate::boundary_readouts::brokkr(root, &args);
    assert!(ok, "{err}");
    let costs: Value = serde_json::from_str(&out).unwrap();
    let spent = json!({"fast": 0.018466066114285713});
    assert_eq!(costs["credits_by_model"], spent);
    assert_eq!(costs["total_credits"], spent["fast"]);
    assert_eq!(costs["total_cost_usd"], "not reported");
    let seat = &costs["seats"]["work"];
    let printed = ["credits", "billed_requests", "context_usage_ratio"].map(|key| &seat[key]);
    assert_eq!(json!(printed), json!([spent["fast"], 1, 0.018415]));
    for key in ["cost_usd", "input_tokens", "output_tokens"] {
        assert_eq!(seat[key], "not reported", "{key}");
    }
}

/// That a kept launch's transcript row names its session in `config_dir`.
fn assert_kept_transcript(transcript: &Value, config_dir: &str, session_id: &str) {
    assert_eq!(transcript["kind"], "qoder-session");
    assert_eq!(transcript["home"], config_dir);
    let locator = transcript["locator"].as_str().unwrap();
    assert!(locator.len() <= 80, "{locator}");
    assert!(
        locator == format!("{session_id}.jsonl")
            || (locator.starts_with("projects/")
                && locator.ends_with(&format!("/{session_id}.jsonl"))),
        "{locator}"
    );
}

#[test]
fn an_engine_run_of_a_qoder_seat_launches_its_pin_and_journals_the_served_model() {
    // In an engine of its own (#403): an engine is its attempts' subreaper.
    let test = "qoder_driver::an_engine_run_of_a_qoder_seat_launches_its_pin_and_journals_the_served_model";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_home, root) = root();
    let events = run(&root, TOOL_LESS, true);
    let checkpoints = checkpoints(&events);
    let argv = std::fs::read_to_string(root.join("argv.log")).unwrap();
    let mut argv: Vec<String> = argv.lines().map(str::to_string).collect();
    assert_eq!(argv[3], "--config-dir");
    let config_dir = argv[4].clone();
    assert!(Path::new(&config_dir).starts_with(&root), "{config_dir}");
    assert_eq!(argv[5], "--session-id");
    let session_id = argv[6].clone();
    assert!(brokkr_core::seat::is_qoder_session_id(&session_id));
    let at = argv.iter().position(|part| part == "--mcp-config").unwrap() + 1;
    let file = argv[at].clone();
    assert!(file.ends_with("/mcp.json"), "{file}");
    assert!(!Path::new(&file).exists(), "{file}");
    argv[at] = "<file>".into();
    argv[4] = "<config>".into();
    argv[6] = "<uuid>".into();
    assert_eq!(
        std::fs::read_to_string(root.join("mcp.log")).unwrap(),
        r#"{"mcpServers":{}}"#
    );
    assert_eq!(
        argv,
        [
            "-p",
            "--output-format",
            "stream-json",
            "--config-dir",
            "<config>",
            "--session-id",
            "<uuid>",
            "--permission-mode",
            "accept_edits",
            "-m",
            "Fast",
            "--reasoning-effort",
            "low",
            "--allowed-tools",
            "Bash(git:*)",
            "--strict-mcp-config",
            "--mcp-config",
            "<file>",
            "--setting-sources",
            "",
            "--tools",
            "Read",
            "Edit",
            "Write",
            "Glob",
            "Grep",
            "Bash",
            "--disallowed-tools",
            "mcp_call,mcp_get,mcp_list",
        ]
    );
    let started = checkpoints
        .iter()
        .find(|row| row["step"] == "harness-started")
        .expect("the kept launch was journaled");
    assert_eq!(started["launch"], "cold");
    // `docs/examples/adapters/qoder.json` measures kept-session isolation on Linux only.
    #[cfg(target_os = "linux")]
    {
        assert_eq!(started["root_session"]["kind"], "qoder-session");
        assert_eq!(started["root_session"]["id"], session_id);
        assert_eq!(started["root_session"]["harness_version"], "1.2.1");
    }
    #[cfg(not(target_os = "linux"))]
    assert!(started.get("root_session").is_none());
    let finished = checkpoints
        .iter()
        .find(|row| row["step"] == "qoder-cli-session-finished")
        .expect("the seat finished");
    assert_eq!(finished["model"], "Fast");
    assert_eq!(finished["effort"], "not reported");
    assert_kept_transcript(&finished["transcript"], &config_dir, &session_id);
    for absent in [
        "total_cost_usd",
        "input_tokens",
        "output_tokens",
        "root_session",
        "capture",
    ] {
        assert_eq!(finished.get(absent), None, "{absent}");
    }
    assert_eq!(finished["total_credits"], 0.018466066114285713);
    let turn = checkpoints
        .iter()
        .find(|row| row["step"] == "seat-turn")
        .expect("the turn was journaled");
    assert_eq!(turn["credits"], finished["total_credits"]);
    crate::driver_dispatch::assert_v10_checkpoint(turn);
    assert_costs_print_credits(&root);
}

#[test]
fn an_engine_run_of_a_qoder_seat_served_another_model_journals_no_turn() {
    let test = "qoder_driver::an_engine_run_of_a_qoder_seat_served_another_model_journals_no_turn";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_home, root) = root();
    let events = run(&root, UNKNOWN_MODEL, false);
    assert_eq!(checkpoints(&events), Vec::<&Value>::new());
    let failed = events
        .iter()
        .find(|event| event["type"] == "effect/failed")
        .expect("the seat failed");
    assert_eq!(
        (
            &failed["payload"]["error"],
            &failed["payload"]["start_failure"]
        ),
        (
            &json!(
                "provider refused before the first turn: model_substituted: the seat pinned \
                 'Fast' and Qoder served 'Auto'; driver stderr: empty"
            ),
            &json!(true)
        )
    );
}

#[cfg(unix)]
#[test]
fn qoder_driver_transcript_discovery_reads_the_kept_uuid_jsonl() {
    use brokkr_view::transcript::Unavailable;
    use brokkr_view::transcript::{LegacyProvenance, TranscriptKind};
    use brokkr_view::{Subject, Transcript};

    let (_temp, root) = root();
    let home = root.join("kept");
    let projects = home.join("projects/-tmp-work");
    std::fs::create_dir_all(&projects).unwrap();
    let id = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let locator = format!("projects/-tmp-work/{id}.jsonl");
    let body = format!(
        "{{\"type\":\"assistant\",\"session_id\":\"{id}\",\"timestamp\":\"2026-12-20T00:00:01Z\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"answer\"}},{{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{{\"file_path\":\"src/lib.rs\"}}}},{{\"type\":\"tool_result\",\"is_error\":false,\"content\":\"ok\"}}]}}}}\n"
    );
    let subject = |reference: Transcript| {
        let held = Some(reference);
        Subject {
            key: "work".into(),
            run: "recorded-qoder".into(),
            reference: held,
            provenance: LegacyProvenance::Other,
            legacy_id: None,
            tab: 0,
            realm: None,
            working: false,
        }
    };
    let reference = Transcript {
        kind: "qoder-session".into(),
        locator: locator.clone(),
        home: home.to_str().unwrap().into(),
    };
    assert_eq!(
        brokkr_cli::read_local(&subject(reference.clone()), None).unavailable,
        Some(Unavailable::NotFound)
    );
    std::fs::write(projects.join(format!("{id}.jsonl")), &body).unwrap();
    let missing_dir = Transcript {
        kind: "qoder-session".into(),
        locator: format!("no-such-dir/{id}.jsonl"),
        home: home.to_str().unwrap().into(),
    };
    assert_eq!(
        brokkr_cli::read_local(&subject(missing_dir), None).unavailable,
        Some(Unavailable::NotFound)
    );
    let read = brokkr_cli::read_local(&subject(reference.clone()), None);
    assert_eq!(read.kind, Some(TranscriptKind::QoderSession));
    assert_eq!(read.unavailable, None);
    assert_eq!(read.turns.len(), 1);
    assert_eq!(read.turns[0].blocks[0].text, "answer");
    assert_eq!(read.turns[0].blocks[1].text, "Read · src/lib.rs");
    assert_eq!(read.turns[0].blocks[2].text, "tool result (ok): ok");

    // Malformed bytes fail closed.
    std::fs::write(projects.join(format!("{id}.jsonl")), "junk\n").unwrap();
    let malformed = brokkr_cli::read_local(&subject(reference.clone()), None);
    assert_eq!(malformed.unavailable, Some(Unavailable::UnsupportedFormat));
    assert_eq!(malformed.turns.len(), 0);

    // A symlinked locator subtree is refused as unsafe.
    let real = projects.join(format!("{id}.jsonl"));
    std::fs::write(&real, &body).unwrap();
    let linked = root.join("linked");
    std::fs::create_dir(&linked).unwrap();
    std::fs::write(linked.join(format!("{id}.jsonl")), &body).unwrap();
    let linked_reference = Transcript {
        kind: "qoder-session".into(),
        locator: "linked/linked.jsonl".into(),
        home: home.to_str().unwrap().into(),
    };
    // A wrong locator filename is invalid before discovery.
    assert_eq!(
        brokkr_cli::read_local(&subject(linked_reference), None).unavailable,
        Some(Unavailable::InvalidReference)
    );
    std::fs::remove_dir_all(home.join("projects")).unwrap();
    std::os::unix::fs::symlink(&linked, home.join("projects")).unwrap();
    let unsafe_ref = Transcript {
        kind: "qoder-session".into(),
        locator: format!("projects/{id}.jsonl"),
        home: home.to_str().unwrap().into(),
    };
    assert_eq!(
        brokkr_cli::read_local(&subject(unsafe_ref), None).unavailable,
        Some(Unavailable::UnsafePath)
    );
}
