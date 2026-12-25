//! One local derivation across the surfaces (#222, decision
//! 0055; design D11). A synthetic source of each kind is read once
//! through `brokkr_cli::read_local`; the command's text and JSON, the
//! TUI pane keys and both doors, the browser's transcript route (the
//! command's JSON less its trailing newline, #352) and the browser participant
//! presentation are then compared against that one result. The
//! presentation transport is asserted prose-free.

use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use brokkr_store::Store;
use brokkr_view::transcript::{LegacyProvenance, TranscriptRead, Turn};
use serde_json::{json, Value};

/// `HOME` is process-global and the in-process browser routes resolve it
/// (for legacy synthesis) even when the selected reference carries its own
/// home, so every test in this file holds the binary's environment guard.
#[path = "../../../tests/support/env_guard.rs"]
mod env_guard;

#[path = "support/built.rs"]
mod built;
#[path = "../../../tests/support/fresh_value.rs"]
mod fresh_value;
use env_guard::EnvGuard;
use fresh_value::{assert_no_path_holds, fresh_value};

struct World {
    dir: tempfile::TempDir,
    db: PathBuf,
    home: PathBuf,
    reference: brokkr_view::Transcript,
    path: String,
}

/// Materialize one synthetic source of `kind` under `home` and return the
/// recorded reference and the confirmed path.
fn source(home: &Path, kind: &str, locator: &str, body: &str) -> (brokkr_view::Transcript, String) {
    match kind {
        "claude-session" => {
            let projects = home.join(".claude").join("projects");
            let dir = projects.join("project");
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join(format!("{locator}.jsonl"));
            std::fs::write(&file, body).unwrap();
            (
                brokkr_view::Transcript {
                    kind: kind.to_string(),
                    locator: locator.to_string(),
                    home: projects.to_str().unwrap().to_string(),
                },
                format!(
                    "{}/project/{locator}.jsonl",
                    projects.canonicalize().unwrap().display()
                ),
            )
        }
        "codex-thread" => {
            let dir = home.join("sessions");
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join(format!("rollout-{locator}.jsonl"));
            std::fs::write(&file, body).unwrap();
            (
                brokkr_view::Transcript {
                    kind: kind.to_string(),
                    locator: locator.to_string(),
                    home: home.to_str().unwrap().to_string(),
                },
                format!(
                    "{}/sessions/rollout-{locator}.jsonl",
                    home.canonicalize().unwrap().display()
                ),
            )
        }
        "dsh-session" => {
            let dir = home.join(locator).join("project").join("seat");
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("session.jsonl");
            std::fs::write(&file, body).unwrap();
            (
                brokkr_view::Transcript {
                    kind: kind.to_string(),
                    locator: locator.to_string(),
                    home: home.to_str().unwrap().to_string(),
                },
                format!(
                    "{}/{locator}/project/seat/session.jsonl",
                    home.canonicalize().unwrap().display()
                ),
            )
        }
        "agy-conversation" => {
            let root = home.join(".local/state/brokkr/agy-conversations");
            let dir = root.join(locator);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("transcript.jsonl");
            std::fs::write(&file, body).unwrap();
            (
                brokkr_view::Transcript {
                    kind: kind.to_string(),
                    locator: locator.to_string(),
                    home: root.to_str().unwrap().to_string(),
                },
                format!(
                    "{}/{locator}/transcript.jsonl",
                    root.canonicalize().unwrap().display()
                ),
            )
        }
        "pi-session" => {
            let home = home.canonicalize().unwrap();
            let file = home.join(locator);
            std::fs::write(&file, body).unwrap();
            let reference = brokkr_view::Transcript {
                kind: kind.to_string(),
                locator: locator.to_string(),
                home: home.to_str().unwrap().to_string(),
            };
            (reference, file.to_str().unwrap().to_string())
        }
        other => panic!("unknown kind {other}"),
    }
}

/// A one-participant run whose checkpoint carries the reference.
fn make_world(kind: &str, locator: &str, body: &str) -> World {
    make_world_named(kind, locator, body, "home")
}

/// The same world under a chosen (possibly hostile) home directory name.
fn make_world_named(kind: &str, locator: &str, body: &str, home_name: &str) -> World {
    make_world_with_manifest(kind, locator, body, home_name, json!({"files": {}}))
}

fn make_world_with_manifest(
    kind: &str,
    locator: &str,
    body: &str,
    home_name: &str,
    manifest: Value,
) -> World {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let home = dir.path().join(home_name);
    std::fs::create_dir_all(&home).unwrap();
    let (reference, path) = source(&home, kind, locator, body);
    journal_with_manifest(
        &db,
        manifest,
        json!({"effect_id": "eff1", "attempt_id": "att0"}),
        json!({"step": "session-finished", "transcript": reference}),
    );
    World {
        dir,
        db,
        home,
        reference,
        path,
    }
}

/// The one-participant run every world records at `db`, its seat's last
/// checkpoint being `checkpoint`.
fn journal(db: &Path, checkpoint: Value) {
    journal_started(
        db,
        json!({"effect_id": "eff1", "attempt_id": "att0"}),
        checkpoint,
    );
}

/// The one-participant run at `db`, its seat started by `started` and its
/// last checkpoint being `checkpoint`.
fn journal_started(db: &Path, started: Value, checkpoint: Value) {
    journal_with_manifest(db, json!({"files": {}}), started, checkpoint);
}

fn journal_with_manifest(db: &Path, manifest: Value, started: Value, checkpoint: Value) {
    let mut store = Store::open(db).unwrap();
    store.create_run("r222", "feat", "self", &manifest).unwrap();
    let opening = [
        (EventType::PhaseEntered, r#"{"phase":"intake"}"#),
        (
            EventType::EffectRequested,
            r#"{"effect_id":"eff1","seat":"review","phase":"intake"}"#,
        ),
    ];
    let run_started = (
        EventType::RunStarted,
        json!({"feature": "feat", "manifest": manifest}),
    );
    let checkpointed = json!({"effect_id": "eff1", "attempt_id": "att0", "checkpoint": checkpoint});
    let opening =
        opening.map(|(event_type, payload)| (event_type, serde_json::from_str(payload).unwrap()));
    for (event_type, payload) in std::iter::once(run_started).chain(opening).chain([
        (EventType::EffectStarted, started),
        (EventType::EffectCheckpointed, checkpointed),
    ]) {
        store
            .append_next("r222", event_type, payload, None, None)
            .unwrap();
    }
}

/// The shared reader's result for `world`'s recorded reference. A
/// recorded reference needs no projects home, so the shell passes none.
/// The one masked notice for `names`, naming the store beside `world`'s
/// journal.
fn masked_notice(world: &World, names: &str) -> String {
    format!(
        "secrets masked against current values from {} for {names}; a value rotated or removed \
         since the run is not masked",
        world.db.with_file_name("secrets.env").display()
    )
}

fn world_subject(world: &World) -> brokkr_view::Subject {
    brokkr_view::Subject {
        run: "r222".to_string(),
        key: "eff1".to_string(),
        reference: Some(world.reference.clone()),
        provenance: LegacyProvenance::Absent,
        legacy_id: None,
        working: false,
        tab: 0,
        realm: None,
    }
}

fn shared_read(world: &World) -> TranscriptRead {
    brokkr_cli::read_local(&world_subject(world), None)
}

fn command(world: &World, extra: &[&str]) -> std::process::Output {
    command_under(world, &world.home, extra)
}

/// The command run with `home` as its `HOME`.
fn command_under(world: &World, home: &Path, extra: &[&str]) -> std::process::Output {
    let mut args = vec!["runs", "transcript", "--run", "r222", "--seat", "eff1"];
    args.extend_from_slice(extra);
    crate::built::brokkr(args)
        .arg("--db")
        .arg(&world.db)
        .env("HOME", home)
        .current_dir(world.dir.path())
        .output()
        .unwrap()
}

fn parse(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not one JSON document: {error}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// The browser's transcript route serves `brokkr runs transcript --json`'s
/// document byte for byte, for every kind (#352): the command prints the
/// same bytes and a newline. A refused read keeps its document under a 404.
fn same_bytes_in_the_browser(world: &World, command: &std::process::Output, status: &str) {
    let response = brokkr_cli::handle(&world.db, "/api/transcript/r222/eff1");
    assert_eq!(response.status, status, "{}", response.body);
    assert_eq!(
        format!("{}\n", response.body),
        String::from_utf8_lossy(&command.stdout),
        "{}",
        world.reference.kind
    );
}

/// A `brokkr system ui` child serving `world`'s journal on an ephemeral port. It is
/// killed when dropped, so a failed assertion leaves no server behind; its
/// stderr stays open for the child's lifetime.
struct Server {
    child: std::process::Child,
    _stderr: std::io::BufReader<std::process::ChildStderr>,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(world: &World) -> Self {
        use std::io::BufRead;
        let mut child = crate::built::brokkr(["system", "ui", "--port", "0", "--db"])
            .arg(&world.db)
            .env("HOME", &world.home)
            .current_dir(world.dir.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = std::io::BufReader::new(child.stderr.take().unwrap());
        // "brokkr system ui: http://127.0.0.1:<port>/ (read-only; Ctrl-C to stop)"
        let mut line = String::new();
        let _ = stderr.read_line(&mut line);
        let port = line
            .split_once("127.0.0.1:")
            .and_then(|(_, rest)| rest.split_once('/'))
            .and_then(|(port, _)| port.parse().ok());
        let server = Server {
            child,
            _stderr: stderr,
            port: port.unwrap_or_default(),
        };
        assert!(port.is_some(), "no bound url: {line}");
        server
    }

    /// The raw response to one GET, split at the blank line.
    fn get(&self, path: &str) -> (String, Vec<u8>) {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("a head and a body");
        let head = String::from_utf8(response[..split].to_vec()).unwrap();
        (head, response[split + 4..].to_vec())
    }
}

/// Decision 0073 ruling 1 on the wire: `/api/transcript/<run>/<key>`,
/// served by `brokkr system ui` over TCP, carries exactly the document `brokkr
/// transcript --json` prints, which ends in the one newline the command
/// adds, readable (Claude, 200) or refused (non-UTF-8 Codex, 404).
#[test]
fn the_wire_body_is_the_commands_stdout_without_its_newline() {
    let _env = EnvGuard::lock();
    let claude = make_world(
        "claude-session",
        "abcd-1234",
        "{\"type\":\"assistant\",\"message\":{\"content\":\"on the wire\"}}\n",
    );
    let codex = make_world("codex-thread", "0199wire", "");
    std::fs::write(&codex.path, [0xff, 0xfe]).unwrap();
    for (world, exit, status) in [(&claude, 0, "200 OK"), (&codex, 1, "404 Not Found")] {
        let stdout = command(world, &["--json"]);
        assert_eq!(stdout.status.code(), Some(exit), "{}", world.reference.kind);
        let (head, body) = Server::start(world).get("/api/transcript/r222/eff1");
        assert!(
            head.starts_with(&format!("HTTP/1.1 {status}\r\n")),
            "{head}"
        );
        assert_eq!([&body[..], b"\n"].concat(), stdout.stdout, "{head}");
        assert!(
            head.contains(&format!("\r\nContent-Length: {}\r\n", body.len())),
            "{head}"
        );
    }
}

/// Compare every surface against one shared read, for one source.
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn compare(world: &World, read: &TranscriptRead, selected: Option<usize>) {
    // No secrets store sits beside the world's journal, so every surface
    // that masks says it masked nothing and names where it looked (#380).
    let mut read = read.clone();
    if !read.turns.is_empty() {
        read.notices.push(format!(
            "secrets not masked: no values found in {}; a value bound from another store, or \
             removed since the run, is shown as written",
            world.dir.path().join("secrets.env").display()
        ));
    }
    let read = &read;

    // The browser participant presentation carries only the shared
    // metadata, never transcript prose.
    let response = brokkr_cli::handle(&world.db, "/api/presentation/r222/eff1");
    assert_eq!(response.status, "200 OK");
    let presentation: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(presentation["admitted"], read.is_readable());
    assert_eq!(presentation["path"], json!(read.path));
    assert_eq!(presentation["hint"], json!(read.full_session));
    assert_eq!(
        presentation["reason"],
        json!(read.unavailable.map(|reason| reason.as_str()))
    );
    assert!(presentation.get("turns").is_none(), "{presentation}");
    assert!(presentation.get("blocks").is_none(), "{presentation}");
    for turn in &read.turns {
        for block in &turn.blocks {
            // Only text long enough to BE evidence is searched for. A one- or
            // two-character block is a substring of almost any JSON document —
            // including the temporary path this response legitimately carries —
            // so asserting its absence tests the platform's mkdtemp, not the
            // transport. macOS and Windows failed here where Linux passed for
            // exactly that reason: their temp paths happened to contain the
            // letter.
            if block.text.chars().count() < 4 {
                continue;
            }
            assert!(
                !response.body.contains(&block.text),
                "the browser transport must not carry prose: {presentation}"
            );
        }
    }

    // The TUI pane enumerates the same turns; both doors carry the same
    // turn text, one-based numbering, notices and hint through the real
    // renderers.
    let (keys, selected_door, whole_door) =
        brokkr_cli::transcript_surfaces_for_test(read, selected);
    assert_eq!(keys.len(), read.turns.len());
    for index in 0..read.turns.len() {
        assert!(keys.contains(&index.to_string()));
    }
    for (index, turn) in read.turns.iter().enumerate() {
        let header = format!("#{} {}  {}", index + 1, turn.role.into_wire(), turn.ts);
        assert!(whole_door.contains(&header), "{whole_door}");
        for block in &turn.blocks {
            assert!(whole_door.contains(&block.text), "{whole_door}");
        }
    }
    for notice in &read.notices {
        assert!(whole_door.contains(notice), "{whole_door}");
    }
    if let Some(hint) = &read.full_session {
        assert!(whole_door.contains(hint), "{whole_door}");
    }
    if let Some(index) = selected.filter(|index| *index < read.turns.len()) {
        let turn = &read.turns[index];
        let header = format!("#{} {}  {}", index + 1, turn.role.into_wire(), turn.ts);
        assert!(selected_door.contains(&header), "{selected_door}");
        for block in &turn.blocks {
            assert!(selected_door.contains(&block.text), "{selected_door}");
        }
        for notice in &read.notices {
            assert!(selected_door.contains(notice), "{selected_door}");
        }
    }

    // The whole command agrees with the same fields.
    let whole = command(world, &["--json"]);
    assert!(
        whole.status.success(),
        "{}",
        String::from_utf8_lossy(&whole.stderr)
    );
    let document = parse(&whole);
    assert_eq!(
        document["turns"],
        serde_json::to_value(&read.turns).unwrap()
    );
    assert_eq!(document["truncated"], read.truncated);
    assert_eq!(document["skipped_lines"], read.skipped_lines);
    assert_eq!(document["unrecognized_records"], read.unrecognized_records);
    assert_eq!(
        document["notices"],
        serde_json::to_value(&read.notices).unwrap()
    );
    assert_eq!(document["path"], json!(read.path));
    assert_eq!(document["full_session"], json!(read.full_session));
    // A readable derivation is never an unavailable one.
    assert_eq!(document["unavailable"], Value::Null);
    same_bytes_in_the_browser(world, &whole, "200 OK");

    // The text command carries the same one-based numbering, roles,
    // stamps, blocks, notices and hint as the pane and the JSON face.
    let whole_text = command(world, &[]);
    assert!(
        whole_text.status.success(),
        "{}",
        String::from_utf8_lossy(&whole_text.stderr)
    );
    let rendered = String::from_utf8_lossy(&whole_text.stdout);
    for (index, turn) in read.turns.iter().enumerate() {
        assert_rendered_turn(&rendered, index, turn);
    }
    for notice in &read.notices {
        assert!(rendered.contains(notice), "{rendered}");
    }
    if let Some(hint) = &read.full_session {
        assert!(rendered.contains(hint), "{rendered}");
    }

    // The selected command changes only the turn and keeps the whole
    // read's numbering, metadata and notices; its text face carries only
    // the requested turn's prose.
    if let Some(index) = selected.filter(|index| *index < read.turns.len()) {
        let selected_command = command(world, &["--json", "--turn", &(index + 1).to_string()]);
        assert!(selected_command.status.success());
        let document = parse(&selected_command);
        assert_eq!(
            document["turns"],
            serde_json::to_value(vec![read.turns[index].clone()]).unwrap()
        );
        assert_eq!(document["turn"], index + 1);
        assert_eq!(document["truncated"], read.truncated);
        assert_eq!(
            document["notices"],
            serde_json::to_value(&read.notices).unwrap()
        );

        let selected_text = command(world, &["--turn", &(index + 1).to_string()]);
        assert!(selected_text.status.success());
        let rendered = String::from_utf8_lossy(&selected_text.stdout);
        let turn = &read.turns[index];
        assert_rendered_turn(&rendered, index, turn);
        for notice in &read.notices {
            assert!(rendered.contains(notice), "{rendered}");
        }
        for (other_index, other) in read.turns.iter().enumerate() {
            if other_index == index {
                continue;
            }
            for block in &other.blocks {
                if !turn.blocks.iter().any(|own| own.text == block.text) {
                    assert!(
                        !rendered.contains(&block.text),
                        "the selected read leaked turn {}: {rendered}",
                        other_index + 1
                    );
                }
            }
        }
    }
}

/// Assert that `rendered` carries `turn`'s one-based header and every block.
fn assert_rendered_turn(rendered: &str, index: usize, turn: &Turn) {
    let header = format!(
        "turn {} · {} · {}",
        index + 1,
        turn.role.into_wire(),
        turn.ts
    );
    assert!(rendered.contains(header.trim_end()), "{rendered}");
    for block in &turn.blocks {
        assert!(rendered.contains(&block.text), "{rendered}");
    }
}

/// One unavailable read reaches the TUI seam and the command with the
/// same unavailability, path, hint, notices and counts — the refusal half
/// of the one-derivation proof (task 11.2).
fn compare_refusal(world: &World, read: &TranscriptRead, expected: &str) {
    assert_eq!(
        read.unavailable.map(|reason| reason.as_str()),
        Some(expected),
        "the shared read carries the expected refusal"
    );

    // The TUI seam: no turn key and no selected door, and the openable
    // whole-transcript explanation carries the retained notices and hint
    // without any refused source prose.
    let (keys, selected_door, whole_door) = brokkr_cli::transcript_surfaces_for_test(read, None);
    assert!(keys.is_empty(), "{expected}: a refusal has no turn keys");
    assert!(
        selected_door.is_empty(),
        "{expected}: a refusal has no selected door"
    );
    for notice in &read.notices {
        assert!(whole_door.contains(notice), "{expected}: {whole_door}");
    }
    if let Some(hint) = &read.full_session {
        assert!(whole_door.contains(hint), "{expected}: {whole_door}");
    }

    // The command's whole read agrees on every failure-state field.
    let whole = command(world, &["--json"]);
    assert!(
        !whole.status.success(),
        "{expected}: a refusal exits nonzero"
    );
    assert_eq!(whole.status.code(), Some(1), "{expected}: exact exit code");
    let document = parse(&whole);
    assert_eq!(document["unavailable"], expected);
    assert_eq!(document["turns"], json!([]));
    same_bytes_in_the_browser(world, &whole, "404 Not Found");
    assert_eq!(document["path"], json!(read.path));
    assert_eq!(document["full_session"], json!(read.full_session));
    assert_eq!(document["truncated"], read.truncated);
    assert_eq!(document["skipped_lines"], read.skipped_lines);
    assert_eq!(document["unrecognized_records"], read.unrecognized_records);
    assert_eq!(
        document["notices"],
        serde_json::to_value(&read.notices).unwrap()
    );

    // Text mode writes no body and names the same sanitized reason.
    let text = command(world, &[]);
    assert!(!text.status.success());
    assert_eq!(text.status.code(), Some(1), "{expected}: exact exit code");
    assert!(
        text.stdout.is_empty(),
        "{expected}: text refusals write no body"
    );
    let stderr = String::from_utf8_lossy(&text.stderr);
    assert!(stderr.contains(expected), "{expected}: {stderr:?}");
}

/// One synthetic source of each kind flows through every surface, plus a
/// readable zero-turn source, a truncated source, a counted omission and
/// each DSH refusal.
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn one_derivation_reaches_every_surface() {
    let mut env = EnvGuard::lock();
    for (kind, locator, body) in [
        (
            "claude-session",
            "abcd-1234",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":\"claude says hi\"}}\n\
             {\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":\"claude says bye\"}}\n",
        ),
        (
            "codex-thread",
            "0199mine",
            "{\"timestamp\":\"2026-01-01T00:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"codex asks\"}]}}\n\
             {\"timestamp\":\"2026-01-01T00:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"codex answers\"}]}}\n",
        ),
        (
            "dsh-session",
            "sessions/one",
            "{\"type\":\"session\",\"version\":0}\n\
             {\"type\":\"user/message\",\"data\":{\"content\":[{\"type\":\"text\",\"text\":\"dsh asks\"}]},\"time\":1000}\n\
             {\"type\":\"assistant/message\",\"data\":{\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"dsh answers\"}]}},\"time\":2000}\n",
        ),
    ] {
        let world = make_world(kind, locator, body);
        // The in-process handler and the child process must agree on the
        // local projects root for the Claude drill.
        env.set("HOME", &world.home);
        let read = shared_read(&world);
        assert!(read.is_readable(), "{kind}: {read:?}");
        assert_eq!(read.path.as_deref(), Some(world.path.as_str()));
        let selected = (read.turns.len() >= 2).then_some(1);
        compare(&world, &read, selected);
    }

    // A readable zero-turn source.
    let world = make_world("codex-thread", "0199zero", "{\"type\":\"turn_context\"}\n");
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert!(read.is_readable() && read.turns.is_empty());
    compare(&world, &read, None);

    // A truncated source: three retained turns, then one over the display
    // budget, and one counted unknown record.
    let huge = "x".repeat(4_000_001);
    let body = format!(
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":\"one\"}}}}\n\
         {{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":\"two\"}}}}\n\
         {{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":\"three\"}}}}\n\
         {{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":\"{huge}\"}}}}\n\
         {{\"type\":\"future-record\"}}\n"
    );
    let world = make_world("claude-session", "abcd-1234", &body);
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert!(read.truncated && read.unrecognized_records == 1, "{read:?}");
    compare(&world, &read, Some(1));

    // A safe counted omission that still reads.
    let world = make_world(
        "dsh-session",
        "sessions/one",
        "{\"type\":\"session\",\"version\":0}\n\
         {\"type\":\"future/event\",\"ignorable\":true}\n",
    );
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert!(
        read.is_readable() && read.unrecognized_records == 1,
        "{read:?}"
    );
    compare(&world, &read, None);

    // A DSH header-version refusal is a body-stage refusal: the browser
    // presentation's discovery-stage facts stay honest while no surface
    // invents prose, and the command refuses.
    let world = make_world(
        "dsh-session",
        "sessions/one",
        "{\"type\":\"session\",\"version\":1}\n\
         {\"type\":\"user/message\",\"data\":{\"content\":[{\"type\":\"text\",\"text\":\"hidden\"}]}}\n",
    );
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert_eq!(
        read.unavailable,
        Some(brokkr_view::transcript::Unavailable::UnsupportedFormat)
    );
    let response = brokkr_cli::handle(&world.db, "/api/presentation/r222/eff1");
    let presentation: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(presentation["admitted"], true, "discovery owns the file");
    assert_eq!(presentation["path"], json!(read.path));
    assert_eq!(presentation["hint"], json!(read.full_session));
    assert!(presentation["reason"].is_null());
    assert!(!response.body.contains("hidden"), "{presentation}");
    compare_refusal(&world, &read, "unsupported-format");

    // A DSH ownership refusal is a lookup refusal every surface shares.
    let world = make_world(
        "dsh-session",
        "sessions/one",
        "{\"type\":\"session\",\"delegationDepth\":1,\"version\":0}\n",
    );
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert_eq!(
        read.unavailable,
        Some(brokkr_view::transcript::Unavailable::NotFound)
    );
    let response = brokkr_cli::handle(&world.db, "/api/presentation/r222/eff1");
    let presentation: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(presentation["admitted"], false);
    assert_eq!(presentation["reason"], "not-found");
    assert_eq!(
        presentation["explanation"],
        "no valid depth-zero DSH session header"
    );
    assert!(presentation["path"].is_null());
    assert!(presentation.get("turns").is_none(), "{presentation}");
    compare_refusal(&world, &read, "not-found");
}

/// Operator ruling 2026-09-27 (decision 0073 rulings 3 and 4): the browser
/// reads what the command reads. A Claude reference recorded under a home
/// that is not the local projects home gets the command's bytes.
#[test]
fn a_foreign_home_claude_reference_reads_the_same_bytes_in_the_browser() {
    let mut env = EnvGuard::lock();
    let world = make_world(
        "claude-session",
        "abcd-1234",
        "{\"type\":\"assistant\",\"message\":{\"content\":\"from another home\"}}\n",
    );
    let local = world.dir.path().join("local");
    std::fs::create_dir_all(local.join(".claude").join("projects")).unwrap();
    env.set("HOME", &local);
    let whole = command_under(&world, &local, &["--json"]);
    assert_eq!(whole.status.code(), Some(0), "the command reads it");
    assert_eq!(
        parse(&whole)["turns"][0]["blocks"][0]["text"],
        "from another home"
    );
    same_bytes_in_the_browser(&world, &whole, "200 OK");
}

/// The same ruling for a legacy flat id whose local projects home does not
/// exist: the command refuses the read with its document, and the browser
/// serves that document, not a refusal of its own.
#[test]
fn a_legacy_id_under_a_missing_projects_home_reads_the_same_bytes_in_the_browser() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    // No provider provenance and no common reference: the pre-provider
    // Claude era, whose flat id is synthesized under the local projects
    // home, which this home does not hold.
    let db = dir.path().join("forge.db");
    journal(
        &db,
        json!({"step": "session-started", "session_id": "abcd-1234"}),
    );
    let projects = home.join(".claude").join("projects");
    let world = World {
        reference: brokkr_view::Transcript {
            kind: "claude-session".into(),
            locator: "abcd-1234".into(),
            home: projects.to_str().unwrap().into(),
        },
        path: String::new(),
        dir,
        db,
        home,
    };
    env.set("HOME", &world.home);
    let whole = command(&world, &["--json"]);
    assert_eq!(whole.status.code(), Some(1), "the command refuses the read");
    let document = parse(&whole);
    assert_eq!(
        (&document["legacy"], &document["unavailable"]),
        (&json!(true), &json!("not-found"))
    );
    same_bytes_in_the_browser(&world, &whole, "404 Not Found");
}

/// `brokkr runs transcript` reads its participant through the pages (decision
/// 0089 slice 3), and the browser serves the same bytes: a seat a Codex
/// plan started, recording the legacy Claude session `abcd-1234`, selects
/// no reference while the run read whole and its pages agree; once the
/// event index keys its start as a checkpoint, the pages read no plan, and
/// the legacy id selects the session on this machine.
#[test]
fn the_command_reads_its_participant_through_the_pages() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let said = "{\"type\":\"assistant\",\"message\":{\"content\":\"the pages say\"}}\n";
    let (reference, path) = source(&home, "claude-session", "abcd-1234", said);
    let db = dir.path().join("forge.db");
    let started = json!({"effect_id": "eff1", "attempt_id": "att0",
        "provenance": [{"provider": "codex"}]});
    let session = json!({"step": "session-started", "session_id": "abcd-1234"});
    journal_started(&db, started, session);
    let world = World {
        dir,
        db,
        home,
        reference,
        path,
    };
    env.set("HOME", &world.home);
    let agreed = command(&world, &["--json"]);
    assert_eq!(agreed.status.code(), Some(1), "no reference is selected");
    assert_eq!(parse(&agreed)["unavailable"], "no-reference");
    let journal = rusqlite::Connection::open(&world.db).unwrap();
    let keyed =
        "UPDATE event_index SET type = 'effect/checkpointed' WHERE run_id = 'r222' AND seq = 4";
    assert_eq!(journal.execute(keyed, []).unwrap(), 1);
    let paged = command(&world, &["--json"]);
    let document = parse(&paged);
    assert_eq!(paged.status.code(), Some(0), "{document}");
    let read = (&document["legacy"], &document["path"]);
    assert_eq!(read, (&json!(true), &json!(world.path)));
    let said = &document["turns"][0]["blocks"][0]["text"];
    assert_eq!(said, "the pages say");
    same_bytes_in_the_browser(&world, &paged, "200 OK");
}

/// A real packed DSH source reaches CLI text/JSON, the TUI pane and both
/// doors as the same coalesced chunks: consecutive text and reasoning
/// members become one chunk each at the first member's stamp, so packed and
/// ordinary indices deliberately differ (command delta).
#[test]
fn packed_dsh_coalescing_reaches_every_surface() {
    let mut env = EnvGuard::lock();
    let body = "{\"type\":\"session\",\"version\":0}\n\
        {\"type\":\"text-chunks\",\"seq0\":10,\"time0\":1000,\"data\":{\"turn\":1,\"step\":1,\"index\":0,\"dt\":[1,1],\"texts\":[\"Prose-Alpha \",\"Prose-Bravo \",\"Prose-Charlie\"]}}\n\
        {\"type\":\"reasoning-chunks\",\"seq0\":20,\"time0\":2000,\"data\":{\"turn\":1,\"step\":1,\"index\":0,\"dt\":[1],\"texts\":[\"Reason-Delta \",\"Reason-Echo\"]}}\n";
    let world = make_world("dsh-session", "sessions/one", body);
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert!(read.is_readable(), "{read:?}");
    assert_eq!(read.turns.len(), 2);
    assert_eq!(
        read.turns[0].blocks[0].text,
        "Prose-Alpha Prose-Bravo Prose-Charlie"
    );
    assert_eq!(read.turns[0].ts, "1000");
    assert_eq!(read.turns[1].blocks[0].text, "Reason-Delta Reason-Echo");
    assert_eq!(read.turns[1].ts, "2000");
    compare(&world, &read, Some(0));
}

/// The shared structural charge is one more surface agreement: 10,000 tiny
/// `tool/call` rows with absent data retain exactly 7,797 one-byte turns,
/// and the CLI, its selected read, the TUI pane, both doors and the JSON
/// document all carry the same truncation notice.
#[test]
fn structural_cap_notices_reach_every_surface() {
    let mut env = EnvGuard::lock();
    let mut body = String::from("{\"type\":\"session\",\"version\":0}\n");
    for seq in 1..=10_000 {
        body.push_str(&format!(
            "{{\"type\":\"tool/call\",\"seq\":{seq},\"time\":1000,\"data\":{{}}}}\n"
        ));
    }
    let world = make_world("dsh-session", "sessions/one", &body);
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert!(read.is_readable(), "{read:?}");
    assert_eq!(read.turns.len(), 7_797);
    assert!(read.truncated);
    assert_eq!(
        read.notices,
        vec!["transcript truncated (size cap)".to_string()]
    );
    compare(&world, &read, Some(7_796));
}

/// The synthetic DSH 0.2 session and its compressed twin (change
/// `admit-dsh-session-v4`), as `local_transcript`'s tests read them.
const DSH_V4: &[u8] = include_bytes!("fixtures/dsh-v4/session.v4.jsonl");
const DSH_V4_PACKED: &[u8] = include_bytes!("fixtures/dsh-v4/session.v4.jsonl.zstd");

/// A one-participant world whose DSH session directory holds `bytes` as
/// the file `name` and nothing else.
fn dsh_world(name: &str, bytes: &[u8]) -> World {
    let world = make_world("dsh-session", "sessions/one", "");
    std::fs::remove_file(&world.path).unwrap();
    let path = Path::new(&world.path).with_file_name(name);
    std::fs::write(&path, bytes).unwrap();
    World {
        path: path.to_str().unwrap().to_string(),
        ..world
    }
}

/// A version-four session written plain and written compressed reaches
/// CLI text and JSON, `--turn`, the TUI pane, both doors and the browser
/// route as the same five turns, its tool-role result among them (#678).
#[test]
fn a_version_four_session_reaches_every_surface_plain_and_compressed() {
    let mut env = EnvGuard::lock();
    let mut turns = Vec::new();
    for (name, bytes) in [
        ("session.v4.jsonl", DSH_V4),
        ("session.v4.jsonl.zstd", DSH_V4_PACKED),
    ] {
        let world = dsh_world(name, bytes);
        env.set("HOME", &world.home);
        let read = shared_read(&world);
        assert_eq!(read.path.as_deref(), Some(world.path.as_str()), "{name}");
        assert_eq!(read.turns.len(), 5, "{name}: {read:?}");
        assert_eq!(
            read.turns[3].role,
            brokkr_view::transcript::Role::Tool,
            "{name}"
        );
        assert_eq!(
            read.turns[3].blocks[0].text, "synthetic alpha [call-1]",
            "{name}"
        );
        compare(&world, &read, Some(3));
        turns.push(read.turns);
    }
    assert_eq!(turns[0], turns[1]);
}

/// A DSH semantic refusal after a readable-looking prefix, and the
/// ambiguity between two safe roots, travel the same TUI seam as every
/// other refusal: no reading door, the retained counts/notices/hint and
/// the same command document.
#[test]
fn dsh_semantic_refusals_reach_the_tui_seam() {
    let mut env = EnvGuard::lock();
    // A DSH semantic refusal after a readable-looking prefix is the same
    // unavailability through every surface, with its counts and notices
    // intact and no refused prose anywhere.
    let world = make_world(
        "dsh-session",
        "sessions/one",
        "{\"type\":\"session\",\"version\":0}\n\
         not json\n\
         {\"type\":\"future/required\"}\n",
    );
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert_eq!(
        read.unavailable,
        Some(brokkr_view::transcript::Unavailable::UnsupportedFormat)
    );
    assert_eq!(read.skipped_lines, 1, "{read:?}");
    assert_eq!(read.unrecognized_records, 1, "{read:?}");
    compare_refusal(&world, &read, "unsupported-format");

    // A present common reference with two safe roots of different
    // versions is ambiguous, not a preference for the supported one.
    let world = make_world(
        "dsh-session",
        "sessions/one",
        "{\"type\":\"session\",\"version\":0}\n",
    );
    let other = world.home.join("sessions/one/other/seat");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        other.join("session.jsonl"),
        "{\"type\":\"session\",\"version\":1}\n",
    )
    .unwrap();
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    assert_eq!(
        read.unavailable,
        Some(brokkr_view::transcript::Unavailable::AmbiguousSource)
    );
    compare_refusal(&world, &read, "ambiguous-source");
}

/// The complete recorded tool identity and MCP/dynamic/DSH context reach
/// every surface in the one centralized block text (design D5/D11), for
/// every readable kind.
#[test]
fn recorded_tool_identity_and_context_reach_every_surface() {
    let _env = EnvGuard::lock();
    let cases: [(&str, &str, &str, Vec<&str>); 3] = [
        (
            "claude-session",
            "abcd-1234",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{\"file_path\":\"src/lib.rs\"}}]}}\n",
            vec!["Read · src/lib.rs"],
        ),
        (
            "codex-thread",
            "0199mine",
            concat!(
                "{\"timestamp\":\"2026-01-01T00:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",\"name\":\"F\",\"call_id\":\"c1\",\"arguments\":\"{}\"}}\n",
                "{\"timestamp\":\"2026-01-01T00:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",\"name\":\"F\",\"call_id\":\"c2\",\"arguments\":\"{}\"}}\n",
                "{\"timestamp\":\"2026-01-01T00:00:03Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"mcp_tool_call_begin\",\"call_id\":\"m1\",\"invocation\":{\"server\":\"srv\",\"tool\":\"search\",\"arguments\":\"{}\"}}}\n",
                "{\"timestamp\":\"2026-01-01T00:00:04Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"dynamic_tool_call_response\",\"call_id\":\"d1\",\"content_items\":[{\"type\":\"inputText\",\"text\":\"done\"}],\"error\":\"boom\"}}\n",
            ),
            vec!["[c1]", "[c2]", "srv", "search", "[m1]", "[d1]", "done", "boom"],
        ),
        (
            "dsh-session",
            "sessions/one",
            concat!(
                "{\"type\":\"session\",\"version\":0}\n",
                "{\"type\":\"tool/call\",\"data\":{\"name\":\"bash\",\"arguments\":{\"cmd\":\"ls\"},\"callId\":\"dshtool1\",\"turn\":1,\"step\":1},\"time\":1000}\n",
                "{\"type\":\"tool/result\",\"data\":{\"message\":{\"content\":[{\"type\":\"tool-result\",\"toolCallId\":\"dshtool1\",\"content\":\"tool output here\"}]},\"callId\":\"dshtool1\",\"turn\":1,\"step\":1},\"time\":2000}\n",
            ),
            vec!["bash", "dshtool1", "tool output here"],
        ),
    ];

    for (kind, locator, body, needles) in cases {
        let world = make_world(kind, locator, body);
        // The common reference needs no ambient HOME, but the in-process
        // browser route still resolves it, so this test holds the guard.
        let read = shared_read(&world);
        assert!(read.is_readable(), "{kind}: {read:?}");
        let texts: Vec<&str> = read
            .turns
            .iter()
            .flat_map(|turn| turn.blocks.iter().map(|block| block.text.as_str()))
            .collect();
        for needle in &needles {
            assert!(
                texts.iter().any(|text| text.contains(needle)),
                "{kind}: the centralized block text lost {needle}: {texts:?}"
            );
        }

        // The command's JSON document serializes that exact block text.
        let document = parse(&command(&world, &["--json"]));
        let serialized: Vec<String> = document["turns"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|turn| {
                turn["blocks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|block| block["text"].as_str().unwrap().to_string())
            })
            .collect();
        for needle in &needles {
            assert!(
                serialized.iter().any(|text| text.contains(needle)),
                "{kind}: the command document lost {needle}: {serialized:?}"
            );
        }

        // The text face renders the same context.
        let text = command(&world, &[]);
        assert!(
            text.status.success(),
            "{kind}: {}",
            String::from_utf8_lossy(&text.stderr)
        );
        let rendered = String::from_utf8_lossy(&text.stdout);
        for needle in &needles {
            assert!(
                rendered.contains(needle),
                "{kind}: the text face lost {needle}: {rendered}"
            );
        }

        // The TUI pane and whole door carry the same centralized text.
        let (_, _, whole_door) = brokkr_cli::transcript_surfaces_for_test(&read, None);
        for needle in &needles {
            assert!(
                whole_door.contains(needle),
                "{kind}: the TUI door lost {needle}: {whole_door}"
            );
        }

        // The browser presentation transports no tool prose.
        let response = brokkr_cli::handle(&world.db, "/api/presentation/r222/eff1");
        for text in &texts {
            assert!(
                !response.body.contains(*text),
                "{kind}: the browser transport leaked {text:?}"
            );
        }
    }
}

/// R25: one completed portable-display hint is byte-identical across the
/// view result, the command's text and decoded JSON, the TUI pane and whole
/// door, the presentation response and the served page's text node — with no
/// surface reconstructing a fragment.
#[test]
fn r25_portable_hint_is_identical_across_every_surface() {
    let _env = EnvGuard::lock();
    let hostile = "home $(x) `t` ;a&b|c<d>e%f!g \"q\" \\ é😀";
    for (kind, locator, body) in [
        ("codex-thread", "0199mine", "{\"type\":\"turn_context\"}\n"),
        (
            "dsh-session",
            "sessions/one",
            "{\"type\":\"session\",\"version\":0}\n",
        ),
    ] {
        let world = make_world_named(kind, locator, body, hostile);
        // The common reference needs no ambient HOME, but the in-process
        // browser route still resolves it, so this test holds the guard.
        let read = shared_read(&world);
        assert!(read.is_readable(), "{kind}: {read:?}");
        let hint = read
            .full_session
            .clone()
            .expect("a confirmed path has a hint");
        for raw in ["$(", "`", ";", "&", "|", "<", ">", "%", "!", "é", "😀"] {
            assert!(
                !hint.contains(raw),
                "{kind}: {raw:?} survived raw in {hint:?}"
            );
        }
        assert!(hint.contains("\\u0020"), "{kind}: {hint}");
        assert!(hint.contains("\\ud83d\\ude00"), "{kind}: {hint}");

        // The presentation transports the exact decoded hint with no prose.
        let response = brokkr_cli::handle(&world.db, "/api/presentation/r222/eff1");
        assert_eq!(response.status, "200 OK");
        let presentation: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(presentation["hint"], json!(read.full_session), "{kind}");
        assert!(presentation.get("turns").is_none(), "{presentation}");

        // The TUI pane and whole door carry the same completed value; the
        // command's text face does too; its decoded JSON recovers it exactly
        // while the raw document carries the doubled outer escaping.
        let (_, _, whole) = brokkr_cli::transcript_surfaces_for_test(&read, None);
        assert!(whole.contains(&hint), "{kind}: {whole}");
        let text = command(&world, &[]);
        assert!(text.status.success());
        let text = String::from_utf8_lossy(&text.stdout);
        assert!(text.contains(&hint), "{kind}: {text}");
        let json_output = command(&world, &["--json"]);
        let document = parse(&json_output);
        assert_eq!(document["full_session"], json!(read.full_session), "{kind}");
        let raw = String::from_utf8_lossy(&json_output.stdout);
        assert!(raw.contains("\\\\u0020"), "{kind}: {raw}");
        assert!(raw.contains("\\\\ud83d\\\\ude00"), "{kind}: {raw}");

        // The served page paints the transported hint through `el`'s
        // textContent; no route or page quotes a path/home fragment.
        let page = brokkr_cli::handle(&world.db, "/");
        assert!(
            page.body.contains("el('p', 'cause', view.hint)"),
            "the page paints the shared hint verbatim"
        );
    }
}

/// #380: a value the model echoed into its Codex rollout reaches
/// `brokkr runs transcript` as `[secret:NAME]`, masked against the store beside
/// the journal. A value rotated away since the run is no longer in the
/// store and stays as written, and the command says that masking covers
/// only the store's current values rather than passing it silently.
#[test]
fn the_command_masks_a_bound_value_and_states_what_a_rotation_leaves() {
    let body = "{\"timestamp\":\"2026-01-01T00:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"now ghp-bound-7f3a9c, before ghp-rotated-0c11\"}]}}\n";
    let world = make_world("codex-thread", "0199mine", body);
    brokkr_hands::secret::store_set(
        &world.dir.path().join("secrets.env"),
        "GH_TOKEN",
        "ghp-bound-7f3a9c",
    )
    .unwrap();

    let json_face = command(&world, &["--json"]);
    assert!(json_face.status.success());
    let (notice, document) = (masked_notice(&world, "GH_TOKEN"), parse(&json_face));
    assert_eq!(
        document["turns"][0]["blocks"][0]["text"],
        "now [secret:GH_TOKEN], before ghp-rotated-0c11"
    );
    assert_eq!(document["notices"], json!([notice]));

    let text_face = command(&world, &[]);
    assert!(text_face.status.success());
    let rendered = String::from_utf8_lossy(&text_face.stdout);
    assert!(
        rendered.contains("  text: now [secret:GH_TOKEN], before ghp-rotated-0c11"),
        "{rendered}"
    );
    assert!(rendered.contains(&format!("notice {notice}")), "{rendered}");
    assert!(!rendered.contains("ghp-bound-7f3a9c"), "{rendered}");
}

/// #380: a projector renders a Codex shell action and a DSH tool call's
/// arguments as serialised JSON, so a bound value holding a quote and a
/// backslash reaches the text re-escaped. `brokkr runs transcript` masks that
/// escaped form too, never printing the value in either spelling.
#[test]
fn the_command_masks_a_bound_value_a_structured_call_reserialised() {
    let value = "tok\"en\\7f3a9c";
    let escaped = "tok\\\"en\\\\7f3a9c";
    let arguments = json!({"command": ["curl", "-H", value], "type": "exec"});
    let codex = format!(
        "{}\n",
        json!({"timestamp": "2026-01-01T00:00:01Z", "type": "response_item", "payload": {
            "type": "local_shell_call", "call_id": "c1", "action": arguments}})
    );
    let dsh = format!(
        "{}\n{}\n",
        json!({"type": "session", "version": 0}),
        json!({"type": "tool/call", "seq": 5, "time": 1001, "data": {
            "callId": "c1", "name": "Bash", "arguments": arguments, "turn": 1, "step": 1}})
    );
    let masked = "{\"command\":[\"curl\",\"-H\",\"[secret:GH_TOKEN]\"],\"type\":\"exec\"}";
    for (world, text) in [
        (
            make_world("codex-thread", "0199mine", &codex),
            format!("{masked} [c1]"),
        ),
        (
            make_world("dsh-session", "sessions/one", &dsh),
            format!("Bash {masked} [c1]"),
        ),
    ] {
        assert!(std::fs::read_to_string(&world.path)
            .unwrap()
            .contains(escaped));
        brokkr_hands::secret::store_set(&world.dir.path().join("secrets.env"), "GH_TOKEN", value)
            .unwrap();
        let json_face = command(&world, &["--json"]);
        assert!(json_face.status.success());
        let document = parse(&json_face);
        assert_eq!(document["turns"][0]["blocks"][0]["text"], text.as_str());
        let text_face = command(&world, &[]);
        assert!(text_face.status.success());
        let rendered = String::from_utf8_lossy(&text_face.stdout);
        assert!(rendered.contains(&format!("  tool: {text}")), "{rendered}");
        assert!(!rendered.contains("7f3a9c"), "{rendered}");
    }
}

#[test]
fn claude_surfaces_drop_a_bound_value_from_recorded_metadata() {
    assert_metadata_stays_out_of_surfaces("claude-session", "abcd-1234", |stamp, role| {
        json!({
            "timestamp": stamp,
            "type": "assistant",
            "message": {"role": role, "content": "visible"},
        })
    });
}

#[test]
fn codex_surfaces_drop_a_bound_value_from_recorded_metadata() {
    assert_metadata_stays_out_of_surfaces("codex-thread", "0199mine", |stamp, role| {
        json!({
            "timestamp": stamp,
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": role,
                "content": [{"type": "output_text", "text": "visible"}],
            },
        })
    });
}

fn assert_metadata_stays_out_of_surfaces(
    kind: &str,
    locator: &str,
    row: impl FnOnce(&str, &str) -> Value,
) {
    const BOUND_VALUE: &str = "ghp-bound-7f3a9c";
    let mut env = EnvGuard::lock();
    let body = format!("{}\n", row(BOUND_VALUE, BOUND_VALUE));
    let world = make_world(kind, locator, &body);
    env.set("HOME", &world.home);
    let read = shared_read(&world);
    compare(&world, &read, Some(0));

    brokkr_hands::secret::store_set(
        &world.dir.path().join("secrets.env"),
        "GH_TOKEN",
        BOUND_VALUE,
    )
    .unwrap();
    let text_face = command(&world, &[]);
    let json_face = command(&world, &["--json"]);
    let browser = brokkr_cli::handle(&world.db, "/api/transcript/r222/eff1");
    assert!(text_face.status.success(), "{kind}: text");
    assert!(json_face.status.success(), "{kind}: JSON");
    assert_eq!(browser.status, "200 OK");

    let exposed: Vec<_> = [
        ("text stdout", text_face.stdout.as_slice()),
        ("text stderr", text_face.stderr.as_slice()),
        ("JSON stdout", json_face.stdout.as_slice()),
        ("JSON stderr", json_face.stderr.as_slice()),
        ("browser body", browser.body.as_bytes()),
    ]
    .into_iter()
    .filter_map(|(surface, bytes)| {
        bytes
            .windows(BOUND_VALUE.len())
            .any(|window| window == BOUND_VALUE.as_bytes())
            .then_some(surface)
    })
    .collect();
    assert_eq!(exposed, Vec::<&str>::new(), "{kind}: bound value exposure");

    let notice = "unrecognized transcript records: 1";
    assert_eq!(read.unrecognized_records, 1, "{kind}: count");
    assert_eq!(read.notices, [notice]);
    let rendered = String::from_utf8_lossy(&text_face.stdout);
    assert!(
        rendered.lines().any(|line| line == "turn 1 · unknown ·"),
        "{rendered}"
    );
    assert!(
        rendered.contains(&format!("notice {notice}\n")),
        "{rendered}"
    );
    let document = parse(&json_face);
    assert_eq!(document["turns"][0]["role"], "unknown", "{kind}: role");
    assert_eq!(document["turns"][0]["ts"], "", "{kind}: timestamp");
    assert_eq!(document["unrecognized_records"], 1, "{kind}: JSON count");
    assert_eq!(format!("{}\n", browser.body).as_bytes(), json_face.stdout);
    assert_eq!(
        document["notices"],
        json!([notice, masked_notice(&world, "GH_TOKEN")])
    );
}

/// #1227 (T8): `l2b-printed-value.transcript.ndjson` holds the sentinel value
/// in clear at rest. With the sentinel in `secrets.env` beside the journal,
/// every surface — `brokkr runs transcript` (text and JSON), the browser
/// `/api/transcript/...` route, and the TUI pane/doors — masks it through the
/// one `mask_secrets` path and never emits the sentinel.
#[test]
fn agy_printed_sentinel_is_masked_on_all_three_surfaces() {
    let _env = EnvGuard::lock();
    const PRINTED: &str = include_str!(
        "../../../docs/evidence/adapters/agy-cli-1-5/l2b-printed-value.transcript.ndjson"
    );
    const SENTINEL: &str = "l2b-sentinel-value-7f3a9c2e41d8";

    let world = agy_surface_world_body(PRINTED, &[("L2B_SENTINEL", SENTINEL)]);
    assert!(std::fs::read_to_string(&world.path)
        .unwrap()
        .contains(SENTINEL));

    let doc = check_all_surfaces(&world, 2, &[SENTINEL], &["[secret:L2B_SENTINEL]"]);
    assert_eq!(doc["turns"].as_array().map(Vec::len), Some(4));
    let text_face = command(&world, &[]);
    assert!(text_face.status.success(), "{text_face:?}");
    let rendered = String::from_utf8_lossy(&text_face.stdout);
    assert!(rendered.contains("kind  agy-conversation"), "{rendered}");
}

fn agy_surface_world_body(body: &str, secrets: &[(&str, &str)]) -> World {
    const UUID: &str = "5ca7618a-9b3f-4eb5-9863-d4bdae9eb945";
    let manifest = json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}});
    let world = make_world_with_manifest("agy-conversation", UUID, body, "home", manifest);
    for (name, value) in secrets {
        brokkr_hands::secret::store_set(&world.dir.path().join("secrets.env"), name, value)
            .unwrap();
    }
    world
}

fn agy_surface_world(rows: &[serde_json::Value], secrets: &[(&str, &str)]) -> World {
    let body: String = rows.iter().map(|row| format!("{row}\n")).collect();
    agy_surface_world_body(&body, secrets)
}

fn check_all_surfaces(
    world: &World,
    selected: usize,
    forbidden: &[&str],
    required: &[&str],
) -> serde_json::Value {
    let assert_surface = |surface: &str, text: &str| {
        for needle in forbidden {
            assert!(
                !text.contains(needle),
                "{surface} leaked {needle:?}: {text}"
            );
        }
        for needle in required {
            assert!(
                text.contains(needle),
                "{surface} missing {needle:?}: {text}"
            );
        }
    };

    // 1. CLI JSON face.
    let json_face = command(world, &["--json"]);
    assert!(json_face.status.success(), "{json_face:?}");
    let json_text = String::from_utf8_lossy(&json_face.stdout);
    assert_surface("cli-json", &json_text);
    let doc = parse(&json_face);

    // 2. CLI text face.
    let text_face = command(world, &[]);
    assert!(text_face.status.success(), "{text_face:?}");
    assert_surface("cli-text", &String::from_utf8_lossy(&text_face.stdout));

    // 3. Browser `/api/transcript/...` path (`ui.rs` -> `mask_secrets`).
    same_bytes_in_the_browser(world, &json_face, "200 OK");
    let browser = brokkr_cli::handle(&world.db, "/api/transcript/r222/eff1");
    assert_surface("browser", &browser.body);

    // 4. TUI's own acquisition (`tui_read.rs` -> `mask_secrets`) + renderer.
    let subject = world_subject(world);
    let tui_read = brokkr_cli::tui_transcript_for_test(&world.db, "r222", &subject)
        .expect("TUI acquisition returns transcript");
    let (_, selected_door, whole_door) =
        brokkr_cli::transcript_surfaces_for_test(&tui_read, Some(selected));
    assert_surface("tui-selected", &selected_door);
    assert_surface("tui-whole", &whole_door);
    doc
}

/// #1227 W1, W2 & U6: with #380's vector `tok"en\7f3a9c` bound in `secrets.env`,
/// every surface (CLI JSON, CLI text, browser `/api/transcript/...`, and TUI
/// `tui_read.rs`) masks it in `run_command` `CommandLine`, boxed `call_mcp_tool`
/// `Arguments`, `content`, `thinking`, `error`, and tool results, and omits it
/// from `created_at` with a counted timestamp notice.
#[test]
fn agy_masks_escaped_secret_vector_on_all_three_surfaces() {
    let _env = EnvGuard::lock();
    let secret = "tok\"en\\7f3a9c";
    let cmd_once = serde_json::to_string(&format!("echo {secret}")).unwrap();
    let mcp_inner = json!({"command": format!("cat {secret}")}).to_string();
    let rows = [
        json!({
            "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE",
            "created_at": secret,
            "content": format!("prompt {secret}")
        }),
        json!({
            "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
            "created_at": "2026-11-24T03:41:19Z",
            "thinking": format!("plan {secret}"),
            "content": format!("say {secret}"),
            "tool_calls": [
                {
                    "name": "run_command",
                    "args": {
                        "CommandLine": cmd_once,
                        "WaitMsBeforeAsync": "500",
                        "toolSummary": "\"run\""
                    }
                },
                {
                    "name": "call_mcp_tool",
                    "args": {
                        "Arguments": mcp_inner,
                        "ServerName": "\"brokkr\"",
                        "ToolName": "\"workspace\""
                    }
                }
            ]
        }),
        json!({
            "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
            "created_at": "2026-11-24T03:41:21Z",
            "content": format!("output {secret}")
        }),
        json!({
            "step_index": 3, "source": "MODEL", "type": "GENERIC", "status": "ERROR",
            "error": format!("err {secret}")
        }),
    ];
    let world = agy_surface_world(&rows, &[("GH_TOKEN", secret)]);
    let ts_notice = "agy timestamps omitted (not YYYY-MM-DDTHH:MM:SSZ): 1";
    let doc = check_all_surfaces(&world, 1, &["7f3a9c"], &["[secret:GH_TOKEN]"]);

    let notices: Vec<&str> = doc["notices"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(notices.contains(&ts_notice), "{notices:?}");
    assert_eq!(doc["turns"][0]["ts"], "");
    assert_eq!(doc["turns"][1]["ts"], "2026-11-24T03:41:19Z");
    assert_eq!(
        doc["turns"][0]["blocks"][0]["text"],
        "prompt [secret:GH_TOKEN]"
    );
    assert_eq!(
        doc["turns"][1]["blocks"][0]["text"],
        "plan [secret:GH_TOKEN]"
    );
    assert_eq!(
        doc["turns"][1]["blocks"][1]["text"],
        "say [secret:GH_TOKEN]"
    );
    assert_eq!(
        doc["turns"][1]["blocks"][2]["text"],
        r#"run_command CommandLine="echo [secret:GH_TOKEN]", WaitMsBeforeAsync=500, toolSummary="run""#
    );
    assert_eq!(
        doc["turns"][1]["blocks"][3]["text"],
        r#"call_mcp_tool Arguments={"command":"cat [secret:GH_TOKEN]"}, ServerName="brokkr", ToolName="workspace""#
    );
    assert_eq!(
        doc["turns"][2]["blocks"][0]["text"],
        "output [secret:GH_TOKEN]"
    );
    assert_eq!(
        doc["turns"][3]["blocks"][0]["text"],
        "err [secret:GH_TOKEN]"
    );
}

/// #1227 W1 review case: a bound secret that is itself JSON text with
/// non-alphabetical key order and spaces (`{"z": 1, "secret": "tok\"en\\7f3a9c"}`)
/// standing in a `run_command` `CommandLine` is masked across all three
/// surfaces because the agy reader never re-parses or re-serializes string args.
#[test]
fn agy_masks_json_text_secret_in_command_line_on_all_three_surfaces() {
    let _env = EnvGuard::lock();
    let json_secret = r#"{"z": 1, "secret": "tok\"en\\7f3a9c"}"#;
    let cmd_verbatim = serde_json::to_string(json_secret).unwrap();
    let cmd_echo = serde_json::to_string(&format!("echo {json_secret}")).unwrap();
    let rows = [json!({
        "step_index": 0, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE",
        "created_at": "2026-11-24T03:41:19Z",
        "tool_calls": [
            {
                "name": "run_command",
                "args": { "CommandLine": cmd_verbatim }
            },
            {
                "name": "run_command",
                "args": { "CommandLine": cmd_echo }
            }
        ]
    })];
    let world = agy_surface_world(&rows, &[("JSON_SECRET", json_secret)]);
    let doc = check_all_surfaces(
        &world,
        0,
        &["7f3a9c", "\"z\":", "\"secret\":"],
        &["[secret:JSON_SECRET]"],
    );
    assert_eq!(
        doc["turns"][0]["blocks"][0]["text"],
        r#"run_command CommandLine="[secret:JSON_SECRET]""#
    );
    assert_eq!(
        doc["turns"][0]["blocks"][1]["text"],
        r#"run_command CommandLine="echo [secret:JSON_SECRET]""#
    );
}

/// #1461: a store beside the journal that stands and cannot be read refuses
/// the transcript on every surface. The command names the store and why, the
/// terminal draws the same words, the browser answers its refused document,
/// and the value the session file holds reaches none of them.
#[test]
fn a_store_that_cannot_be_read_refuses_every_surface_and_shows_no_prose() {
    use std::os::unix::fs::PermissionsExt;
    let _env = EnvGuard::lock();
    let sentinel = fresh_value("fake-surface-sentinel");
    let sentinel = sentinel.as_str();

    let body = format!(
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":\"said \
         {sentinel}\"}}}}\n"
    );
    let world = make_world("claude-session", "abcd-1234", &body);
    let store = world.dir.path().join("secrets.env");
    // Every surface names these paths, so none may hold the value it must not
    // show. The terminal read reports the source path the world made.
    assert_no_path_holds(
        sentinel,
        &[
            world.dir.path(),
            &world.db,
            &world.home,
            &store,
            Path::new(&world.path),
        ],
    );
    brokkr_hands::secret::store_set(&store, "SURFACE_SECRET", sentinel).unwrap();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o644)).unwrap();
    let why = format!(
        "cannot be read: refusing secrets store {}: permissions 644 are broader than 0600",
        store.display()
    );

    let text_face = command(&world, &[]);
    assert!(!text_face.status.success(), "{text_face:?}");
    let stderr = String::from_utf8_lossy(&text_face.stderr);
    assert_eq!(stderr.matches(&why).count(), 1, "said once: {stderr}");
    let json_face = command(&world, &["--json"]);
    assert_eq!(parse(&json_face)["unavailable"], "unreadable");
    assert_eq!(parse(&json_face)["turns"], json!([]));
    assert_eq!(
        parse(&json_face)["notices"],
        json!([format!(
            "transcript not shown, since a secrets store it must be masked against {why}"
        )])
    );
    same_bytes_in_the_browser(&world, &json_face, "404 Not Found");

    // The terminal's refused pane paints the read's explanation.
    let read =
        brokkr_cli::tui_transcript_for_test(&world.db, "r222", &world_subject(&world)).unwrap();
    assert!(read.turns.is_empty(), "{:?}", read.turns);
    let explanation = read.explanation.as_deref().unwrap_or("");
    assert!(explanation.contains(&why), "{explanation}");

    let terminal = format!("{read:?}");
    assert!(!terminal.contains(sentinel), "{terminal}");
    for shown in [&text_face.stdout, &text_face.stderr, &json_face.stdout] {
        let shown = String::from_utf8_lossy(shown);
        assert!(!shown.contains(sentinel), "{shown}");
    }
}

/// #1227 Y1: `local_transcript::mask_secrets` visits `Turn.ts` alongside block
/// text across every kind and all three surfaces (CLI JSON, CLI text, browser,
/// TUI): binding `2026-11-24T03:41:19Z` masks `Turn.ts` on kept agy, Claude and
/// Codex fixtures alike.
#[test]
fn mask_secrets_masks_turn_timestamp_across_all_surfaces_for_agy_claude_and_codex() {
    let _env = EnvGuard::lock();
    const TS: &str = "2026-11-24T03:41:19Z";

    // 1. Agy kept transcript row with `created_at` equal to the bound secret.
    let agy_rows = [json!({
        "step_index": 0,
        "source": "USER_EXPLICIT",
        "type": "USER_INPUT",
        "status": "DONE",
        "created_at": TS,
        "content": "hello agy"
    })];
    let agy_world = agy_surface_world(&agy_rows, &[("TS_SECRET", TS)]);
    let agy_doc = check_all_surfaces(&agy_world, 0, &[TS], &["hello agy"]);
    assert_eq!(agy_doc["turns"][0]["ts"], "[secret:TS_SECRET]");

    // 2. Claude fixture with `timestamp` equal to the bound secret.
    let claude_body = format!(
        "{{\"type\":\"assistant\",\"timestamp\":\"{TS}\",\"message\":{{\"role\":\"assistant\",\"content\":\"hello claude\"}}}}\n"
    );
    let claude_world = make_world("claude-session", "abcd-1234", &claude_body);
    brokkr_hands::secret::store_set(
        &claude_world.dir.path().join("secrets.env"),
        "TS_SECRET",
        TS,
    )
    .unwrap();
    let claude_doc = check_all_surfaces(&claude_world, 0, &[TS], &["hello claude"]);
    assert_eq!(claude_doc["turns"][0]["ts"], "[secret:TS_SECRET]");

    // 3. Codex fixture with `timestamp` equal to the bound secret.
    let codex_body = format!(
        "{{\"timestamp\":\"{TS}\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"hello codex\"}}]}}}}\n"
    );
    let codex_world = make_world("codex-thread", "0199tsmask", &codex_body);
    brokkr_hands::secret::store_set(&codex_world.dir.path().join("secrets.env"), "TS_SECRET", TS)
        .unwrap();
    let codex_doc = check_all_surfaces(&codex_world, 0, &[TS], &["hello codex"]);
    assert_eq!(codex_doc["turns"][0]["ts"], "[secret:TS_SECRET]");
}

#[test]
fn pi_driver_transcript_is_read_from_its_recorded_store_only() {
    let recorded = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evidence/adapters/pi-cli-1-9/sessions/resume-session.jsonl"),
    )
    .unwrap();
    let locator = "retained_7f3c2a10-0000-4000-8000-00000000b001.jsonl";
    let manifest = json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}});
    let world = make_world_with_manifest("pi-session", locator, &recorded, "home", manifest);
    let read = || {
        let out = command(&world, &["--json"]);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(read()["turns"][1]["blocks"][1]["text"], "NOTED");
    let outside = world.dir.path().join(locator);
    std::fs::rename(&world.path, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &world.path).unwrap();
    let refused = read();
    assert_eq!(refused["unavailable"], "unsafe-path");
    assert_eq!(refused["turns"], json!([]));
    std::fs::remove_file(&world.path).unwrap();
    std::fs::rename(outside, &world.path).unwrap();
    let outside_home = world.dir.path().join("other-home");
    std::fs::rename(&world.home, &outside_home).unwrap();
    std::os::unix::fs::symlink(outside_home, &world.home).unwrap();
    assert_eq!(read()["unavailable"], "unsafe-path");
}

#[test]
fn reaped_kept_sessions_surface_typed_reaped_notice_via_cli_and_ui() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let db = dir.path().join("forge.db");
    let dsh_home = home.join(".local/state/brokkr/dsh-homes/engine-home-e2e");
    let agy_root = home.join(".local/state/brokkr/agy-conversations");
    let agy_uuid = "66666666-6666-4666-8666-666666666666";
    let agy_dir = agy_root.join(agy_uuid);
    let orphan_dsh = home.join(".local/state/brokkr/dsh-homes/engine-home-orphan");

    std::fs::create_dir_all(dsh_home.join("sessions/brokkr/seat-1/proj/sess")).unwrap();
    std::fs::write(
        dsh_home.join("sessions/brokkr/seat-1/proj/sess/session.jsonl"),
        concat!(
            "{\"type\":\"session\",\"version\":3,\"timestamp\":\"2026-12-25T20:00:00Z\"}\n",
            "{\"type\":\"message\",\"role\":\"assistant\",\"timestamp\":\"2026-12-25T20:00:01Z\",\"content\":[{\"type\":\"text\",\"text\":\"dsh hello\"}]}\n"
        ),
    )
    .unwrap();
    std::fs::create_dir_all(agy_dir.join("rejoin/brain")).unwrap();
    std::fs::write(
        agy_dir.join("transcript.jsonl"),
        "{\"type\":\"assistant\",\"timestamp\":\"2026-12-25T20:00:01Z\",\"content\":\"agy hello\"}\n",
    )
    .unwrap();
    std::fs::write(agy_dir.join("rejoin/conversation.db"), "db-bytes").unwrap();
    std::fs::create_dir_all(&orphan_dsh).unwrap();
    std::fs::write(orphan_dsh.join("leftover.txt"), "orphan").unwrap();

    let dsh_ref = brokkr_view::Transcript {
        kind: "dsh-session".to_string(),
        locator: "sessions/brokkr/seat-1".to_string(),
        home: dsh_home.to_str().unwrap().to_string(),
    };
    let agy_ref = brokkr_view::Transcript {
        kind: "agy-conversation".to_string(),
        locator: agy_uuid.to_string(),
        home: agy_root.to_str().unwrap().to_string(),
    };
    let mut store = Store::open(&db).unwrap();
    for (run_id, reference) in [("run-dsh-e2e", &dsh_ref), ("run-agy-e2e", &agy_ref)] {
        let manifest = json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}});
        store.create_run(run_id, "feat", "self", &manifest).unwrap();
        for (event_type, payload) in [
            (
                EventType::RunStarted,
                json!({"feature": "feat", "manifest": manifest}),
            ),
            (EventType::PhaseEntered, json!({"phase": "implement"})),
            (
                EventType::EffectRequested,
                json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
            ),
            (
                EventType::EffectStarted,
                json!({"effect_id": "eff1", "attempt_id": "att1"}),
            ),
            (
                EventType::EffectCheckpointed,
                json!({
                    "effect_id": "eff1",
                    "attempt_id": "att1",
                    "checkpoint": {"step": "session-finished", "transcript": reference}
                }),
            ),
            (EventType::RunCompleted, json!({"outcome": "shipped"})),
        ] {
            store
                .append_next(run_id, event_type, payload, None, None)
                .unwrap();
        }
    }
    drop(store);

    // 1. Dry-run lists both ended sessions and keeps the orphan; removes nothing.
    let dry = built::brokkr(["system", "reap-sessions", "--dry-run", "--json", "--db"])
        .arg(&db)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let dry_doc: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_doc["dry_run"], json!(true));
    assert_eq!(dry_doc["removed"].as_array().unwrap().len(), 2);
    assert_eq!(dry_doc["kept"].as_array().unwrap().len(), 1);
    assert_eq!(dry_doc["kept"][0]["reason"]["kind"], json!("orphan"));
    assert!(dsh_home.exists() && agy_dir.exists() && orphan_dsh.exists());

    // 2. Real reap removes both ended sessions and keeps the orphan.
    let real = built::brokkr(["system", "reap-sessions", "--db"])
        .arg(&db)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        real.status.success(),
        "{}",
        String::from_utf8_lossy(&real.stderr)
    );
    let real_out = String::from_utf8_lossy(&real.stdout);
    assert!(real_out.contains("reap-sessions: removed "), "{real_out}");
    assert!(real_out.contains("pass --orphans to remove"), "{real_out}");
    assert!(!dsh_home.exists() && !agy_dir.exists());
    assert!(orphan_dsh.exists());

    // 3. Explicit --orphans removes the orphan.
    let orph = built::brokkr(["system", "reap-sessions", "--orphans", "--db"])
        .arg(&db)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        orph.status.success(),
        "{}",
        String::from_utf8_lossy(&orph.stderr)
    );
    assert!(!orphan_dsh.exists());

    // 4. `brokkr runs transcript` and browser UI report typed `reaped`, not `unavailable`.
    let _guard = EnvGuard::lock();
    for run_id in ["run-dsh-e2e", "run-agy-e2e"] {
        let out = built::brokkr(["runs", "transcript", "--db"])
            .arg(&db)
            .args(["--run", run_id, "--seat", "implement", "--json"])
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.starts_with(
                "transcript reaped: the kept session files for this transcript were reaped at "
            ),
            "unexpected stderr: {stderr}"
        );
        assert!(!stderr.contains("transcript unavailable"), "{stderr}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["unavailable"], json!("reaped"));
        assert!(doc["notices"][0]
            .as_str()
            .unwrap()
            .starts_with("the kept session files for this transcript were reaped at "));

        let pres = brokkr_cli::handle(&db, &format!("/api/presentation/{run_id}/eff1"));
        assert_eq!(pres.status, "200 OK");
        let pres_doc: Value = serde_json::from_str(&pres.body).unwrap();
        assert_eq!(pres_doc["admitted"], json!(false));
        assert_eq!(pres_doc["reason"], json!("reaped"));
        assert!(pres_doc["explanation"]
            .as_str()
            .unwrap()
            .starts_with("the kept session files for this transcript were reaped at "));

        let tr = brokkr_cli::handle(&db, &format!("/api/transcript/{run_id}/eff1"));
        assert_eq!(tr.status, "404 Not Found");
        let tr_doc: Value = serde_json::from_str(&tr.body).unwrap();
        assert_eq!(tr_doc["unavailable"], json!("reaped"));
        assert!(tr_doc["notices"][0]
            .as_str()
            .unwrap()
            .starts_with("the kept session files for this transcript were reaped at "));
    }

    // 5. Direct `read_local` and TUI surface show typed `reaped` status; non-reaped stays `not-found`.
    for (run_id, reference) in [("run-dsh-e2e", dsh_ref), ("run-agy-e2e", agy_ref)] {
        let subject = brokkr_view::Subject {
            run: run_id.to_string(),
            key: "eff1".to_string(),
            reference: Some(reference),
            provenance: LegacyProvenance::Absent,
            legacy_id: None,
            tab: 0,
            realm: None,
            working: false,
        };
        let read = brokkr_cli::read_local(&subject, None);
        assert_eq!(
            read.unavailable,
            Some(brokkr_view::transcript::Unavailable::Reaped)
        );
        let tui_read = brokkr_cli::tui_transcript_for_test(&db, run_id, &subject).unwrap();
        assert_eq!(
            tui_read.unavailable,
            Some(brokkr_view::transcript::Unavailable::Reaped)
        );
        assert!(tui_read
            .explanation
            .as_deref()
            .unwrap()
            .starts_with("the kept session files for this transcript were reaped at "));
    }
    let never_subject = brokkr_view::Subject {
        run: "run-never".to_string(),
        key: "eff1".to_string(),
        reference: Some(brokkr_view::Transcript {
            kind: "dsh-session".to_string(),
            locator: "sessions/brokkr/seat-1".to_string(),
            home: home
                .join(".local/state/brokkr/dsh-homes/engine-home-never")
                .to_str()
                .unwrap()
                .to_string(),
        }),
        provenance: LegacyProvenance::Absent,
        legacy_id: None,
        tab: 0,
        realm: None,
        working: false,
    };
    assert_eq!(
        brokkr_cli::read_local(&never_subject, None).unavailable,
        Some(brokkr_view::transcript::Unavailable::NotFound)
    );
}

#[test]
fn reap_sessions_protects_live_runs_locked_agy_and_unexpected_entries() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let db = dir.path().join("forge.db");
    let dsh_live = home.join(".local/state/brokkr/dsh-homes/engine-home-live");
    let dsh_unexpected = home.join(".local/state/brokkr/dsh-homes/keep-me");
    let agy_root = home.join(".local/state/brokkr/agy-conversations");
    let agy_locked_uuid = "77777777-7777-4777-8777-777777777777";
    let agy_locked = agy_root.join(agy_locked_uuid);

    std::fs::create_dir_all(&dsh_live).unwrap();
    std::fs::create_dir_all(&dsh_unexpected).unwrap();
    std::fs::create_dir_all(&agy_locked).unwrap();
    let lock_path = agy_locked.join(".rejoin.lock");
    std::fs::write(&lock_path, "").unwrap();

    // Hold an exclusive advisory flock on agy_locked/.rejoin.lock in this process.
    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    rustix::fs::flock(
        &lock_file,
        rustix::fs::FlockOperation::NonBlockingLockExclusive,
    )
    .unwrap();

    // Live run references dsh_live.
    let manifest = json!({"engine": env!("CARGO_PKG_VERSION"), "files": {}});
    let mut store = Store::open(&db).unwrap();
    store
        .create_run("run-live-e2e", "feat", "self", &manifest)
        .unwrap();
    for (event_type, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "feat", "manifest": manifest}),
        ),
        (EventType::PhaseEntered, json!({"phase": "implement"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "eff1", "seat": "implement", "phase": "implement"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "eff1", "attempt_id": "att1"}),
        ),
        (
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "eff1",
                "attempt_id": "att1",
                "checkpoint": {
                    "step": "seat-turn",
                    "transcript": {
                        "kind": "dsh-session",
                        "locator": "sessions/brokkr/seat-1",
                        "home": dsh_live.to_str().unwrap()
                    }
                }
            }),
        ),
    ] {
        store
            .append_next("run-live-e2e", event_type, payload, None, None)
            .unwrap();
    }
    drop(store);

    // Even with --orphans, live run, locked agy, and unexpected entry all stay.
    let out = built::brokkr(["system", "reap-sessions", "--orphans", "--json", "--db"])
        .arg(&db)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["removed"].as_array().unwrap().len(), 0);
    assert_eq!(doc["kept"].as_array().unwrap().len(), 3);
    assert!(dsh_live.exists() && dsh_unexpected.exists() && agy_locked.exists());

    // Missing required --db fails closed.
    let missing = built::brokkr(["system", "reap-sessions", "--orphans", "--db"])
        .arg(dir.path().join("does-not-exist.db"))
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(!missing.status.success());

    // After unlocking agy_locked, --orphans removes it while live & unexpected still stay.
    drop(lock_file);
    let after = built::brokkr(["system", "reap-sessions", "--orphans", "--json", "--db"])
        .arg(&db)
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(
        after.status.success(),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
    let after_doc: Value = serde_json::from_slice(&after.stdout).unwrap();
    assert_eq!(after_doc["removed"].as_array().unwrap().len(), 1);
    assert_eq!(after_doc["removed"][0]["entry"], json!(agy_locked_uuid));
    assert!(!agy_locked.exists());
    assert!(dsh_live.exists() && dsh_unexpected.exists());
}
