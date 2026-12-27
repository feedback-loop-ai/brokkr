use super::*;
use crate::adapters::dsh_launch::DshFoldState;
use crate::RefusalClass;

pub(super) struct Stream {
    dir: tempfile::TempDir,
    pub(super) shim: PathBuf,
    start: Value,
}

fn start_payload(state: &Path, workdir: &Path, secrets: &[(&str, &str)]) -> (PathBuf, Value) {
    let store = state.join("secrets.env");
    for (name, value) in secrets {
        secret::store_set(&store, name, value).unwrap();
    }
    let start = json!({
        "effect_id": "effect",
        "attempt_id": "attempt",
        "input": {
            "secrets": secrets.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            "secrets_file": store,
            "workdir": workdir,
            "result_path": state.join("result.json"),
            "allowed_results": ["complete"],
            "feature": "f",
            "phase": "work",
            "role_path": "/dev/null",
        },
    });
    (store, start)
}

impl Stream {
    fn script(script: &str, secrets: &[(&str, &str)]) -> Self {
        let dir = crate::adapters::agy::tests::workspace_tempdir();
        let shim = executable(dir.path(), "harness", script);
        let (_, start) = start_payload(dir.path(), dir.path(), secrets);
        Self { dir, shim, start }
    }

    pub(super) fn rows(rows: &[Value], secrets: &[(&str, &str)]) -> Self {
        Self::rows_with_stderr(rows, secrets, "")
    }

    pub(super) fn rows_with_stderr(rows: &[Value], secrets: &[(&str, &str)], stderr: &str) -> Self {
        let rows = rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        Self::script(
            &format!("#!/bin/sh\ncat >/dev/null\ncat <<'ROWS'\n{rows}\nROWS\ncat >&2 <<'STDERR'\n{stderr}\nSTDERR\n"),
            secrets,
        )
    }

    fn run(&self, kind: AdapterKind, extra: &[String]) -> (Vec<Step>, Vec<Body>) {
        let driven = self.drive(kind, extra);
        (
            driven.emitted.iter().map(|(step, _)| *step).collect(),
            driven.bodies,
        )
    }

    pub(super) fn drive(&self, kind: AdapterKind, extra: &[String]) -> Driven {
        self.drive_with(kind, |prompt, input, bindings, mut emit| {
            let pinned = Pinned {
                binary: self.shim.to_str().unwrap(),
                extra,
                idempotency_key: None,
            };
            invoke_with_stager(
                kind,
                pinned,
                prompt,
                &SeatStart::for_invocation(input, false),
                None,
                bindings.clone(),
                &mut emit,
                stage_prompt,
            )
        })
    }

    pub(super) fn drive_with(
        &self,
        kind: AdapterKind,
        invoke: impl FnOnce(
            &str,
            &Value,
            &crate::drivers::secret_mask::AttemptSecrets,
            &mut dyn FnMut(&Emitted),
        ) -> Result<Invocation, String>,
    ) -> Driven {
        let mut driven = Driven::default();
        let start = crate::adapters::start::SeatStart::read(&self.start).unwrap();
        crate::adapters::run_seat_with(
            kind,
            Ok(()),
            start,
            &mut |body| driven.bodies.push(body),
            |prompt, input, bindings, emit| {
                let invocation = invoke(prompt, &input.input, bindings, &mut |item: &Emitted| {
                    driven.emitted.push((item.step, item.row.clone()));
                    emit(item);
                });
                if let Ok(invocation) = &invocation {
                    driven.meta = Some(invocation.session_meta.clone());
                    driven.answer = invocation.answer.clone();
                }
                invocation
            },
        );
        driven
    }
}

#[derive(Default)]
pub(crate) struct Driven {
    pub(crate) emitted: Vec<(Step, Value)>,
    pub(crate) bodies: Vec<Body>,
    pub(crate) meta: Option<Map<String, Value>>,
    pub(crate) answer: Option<Value>,
    pub(crate) error: Option<String>,
}

impl Driven {
    pub(crate) fn steps(&self) -> Vec<Step> {
        self.emitted.iter().map(|(step, _)| *step).collect()
    }
}

pub(crate) fn drive_seat(
    kind: AdapterKind,
    workdir: &Path,
    secrets: &[(&str, &str)],
    invoke: impl FnOnce(
        &str,
        &crate::drivers::secret_mask::AttemptSecrets,
        &mut dyn FnMut(&Emitted),
    ) -> Result<Invocation, String>,
) -> (Driven, Vec<secret::BoundSecret>) {
    let state = tempfile::tempdir().unwrap();
    let (store, start) = start_payload(state.path(), workdir, secrets);
    let names: Vec<String> = secrets.iter().map(|(name, _)| (*name).to_owned()).collect();
    let bound = secret::resolve_bindings(&store, &names).unwrap();
    let start = crate::adapters::start::SeatStart::read(&start).unwrap();
    let mut driven = Driven::default();
    crate::adapters::run_seat_with(
        kind,
        Ok(()),
        start,
        &mut |body| driven.bodies.push(body),
        |prompt, _, secrets, emit| {
            let invocation = invoke(prompt, secrets, &mut |item: &Emitted| {
                driven.emitted.push((item.step, item.row.clone()));
                emit(item);
            });
            match &invocation {
                Ok(invocation) => {
                    driven.meta = Some(invocation.session_meta.clone());
                    driven.answer = invocation.answer.clone();
                }
                Err(error) => driven.error = Some(error.clone()),
            }
            invocation
        },
    );
    (driven, bound)
}

pub(crate) fn wire_rows(bodies: &[Body]) -> impl Iterator<Item = &Value> {
    bodies.iter().filter_map(|body| match body {
        Body::Checkpoint { data, .. } => Some(data),
        _ => None,
    })
}

pub(super) fn assert_refused(bodies: &[Body], words: &str) {
    assert_refused_as(bodies, RefusalClass::RateLimit, words);
}

pub(super) fn assert_refused_as(bodies: &[Body], class: RefusalClass, words: &str) {
    let [Body::Result {
        status: ResultStatus::Failed,
        refusal: Some(refusal),
        result: None,
        ..
    }] = bodies
    else {
        panic!("expected one classified result: {bodies:?}");
    };
    assert_eq!(
        (
            refusal.class(),
            refusal.words(),
            refusal.retry_after_seconds()
        ),
        (class, words, None),
    );
}

#[test]
fn bound_codex_result_fields_keep_their_structure() {
    let mut env = EnvGuard::lock();
    let home = tempfile::tempdir().unwrap();
    env.set("CODEX_HOME", home.path());
    let rows = [json!({
        "type":"result", "num_turns":7, "total_cost_usd":0.25,
        "session_id":"thread-1234", "model":"private-v2", "effort":"private-high"
    })];
    let case = Stream::rows(&rows, &[("S", "result"), ("MODEL", "private")]);
    let driven = case.drive(AdapterKind::Codex, &[]);
    let meta = driven.meta.unwrap();
    assert_eq!(meta.get("num_turns"), Some(&json!(7)));
    assert_eq!(meta.get("total_cost_usd"), Some(&json!(0.25)));
    assert_eq!(meta["transcript"]["locator"], "thread-1234");
    assert_eq!((meta.get("model"), meta.get("effort")), (None, None));
}

#[test]
fn bound_driver_step_keeps_the_refusal() {
    let mut env = EnvGuard::lock();
    let codex_home = tempfile::tempdir().unwrap();
    env.set("CODEX_HOME", codex_home.path());
    let codex = json!({"type":"turn.failed","error":{"codex_error_info":"usage_limit_exceeded","message":"quota exhausted"}});
    let claude =
        json!({"type":"rate_limit_event","apiErrorStatus":429,"message":"quota exhausted"});
    // Qoder level 1 folds the Claude family's rows behind its pin, and
    // writes its transcript step alone before a refusal to start (#1178,
    // carried onto #1242): a bound step word keeps that refusal typed too.
    let pin = ["-m".to_string(), "Fast-v2".to_string()];
    let qoder = [
        json!({"type":"system","subtype":"init","session_id":"session-1234","model":"Fast-v2"}),
        claude.clone(),
    ];
    let words = "rate_limit: Qoder's provider refused the turn at its rate limit";
    let (plain_steps, plain) = Stream::rows(&qoder, &[]).run(AdapterKind::Qoder, &pin);
    assert_eq!(plain_steps, [Step::Transcript]);
    assert_refused(&plain, words);
    for value in ["scri", "seat"] {
        let bound = Stream::rows(&qoder, &[("S", value)]).run(AdapterKind::Qoder, &pin);
        assert_eq!(bound.0, plain_steps, "{value}");
        assert_refused(&bound.1, words);
    }
    let cases = [
        (
            AdapterKind::Codex,
            vec![codex.clone()],
            "star",
            "rate_limit: quota exhausted",
        ),
        (
            AdapterKind::Claude,
            vec![claude.clone()],
            "star",
            "rate_limit (HTTP 429): quota exhausted",
        ),
        (
            AdapterKind::Codex,
            vec![
                json!({"type":"thread.started","thread_id":"thread-1234"}),
                codex,
            ],
            "scri",
            "rate_limit: quota exhausted",
        ),
    ];
    for (kind, rows, value, words) in cases {
        let (plain_steps, plain) = Stream::rows(&rows, &[]).run(kind, &[]);
        let (bound_steps, bound) = Stream::rows(&rows, &[("S", value)]).run(kind, &[]);
        assert_eq!(plain_steps, [Step::Transcript, Step::HarnessStarted]);
        assert_eq!(bound_steps, plain_steps);
        assert_refused(&plain, words);
        assert_refused(&bound, words);
    }

    let work = [
        json!({"type":"system","subtype":"init","session_id":"session-1234"}),
        json!({"type":"assistant","message":{"id":"m","content":[]}}),
    ];
    let (plain, _) = Stream::rows(&work, &[]).run(AdapterKind::Claude, &[]);
    assert_eq!(
        plain,
        [Step::Transcript, Step::HarnessStarted, Step::SeatTurn]
    );
    for (value, transcript, launch) in [
        ("star", "transcript", "harness-[secret:S]ted"),
        ("scri", "tran[secret:S]pt", "harness-started"),
    ] {
        let (bound, bodies) = Stream::rows(&work, &[("S", value)]).run(AdapterKind::Claude, &[]);
        assert_eq!(bound, plain);
        assert!(matches!(bodies.first(), Some(Body::Accepted { .. })));
        let mut rows = wire_rows(&bodies);
        assert_eq!(rows.next().unwrap()["step"], transcript);
        assert_eq!(rows.next().unwrap()["step"], launch);
        assert_eq!(rows.next().unwrap()["step"], "seat-turn");
    }
}

fn hold(stream: &Stream, kind: &'static str, offer: Option<&str>) -> LaunchHold {
    LaunchHold::new(
        kind,
        LaunchPlan {
            command: vec![stream.shim.to_string_lossy().into_owned()],
            rejoining: offer.map(str::to_string),
            refusal: None,
            sandbox: None,
            kind,
            harness_version: Some("1.2.3".into()),
            wrapper_digest: None,
            persistent: true,
            confirms_from_locator: true,
            effort: None,
            unmeasured: None,
        },
    )
}

pub(super) fn bindings(stream: &Stream) -> Vec<secret::BoundSecret> {
    let names: Vec<String> =
        serde_json::from_value(stream.start["input"]["secrets"].clone()).unwrap();
    secret::resolve_bindings(&stream.dir.path().join("secrets.env"), &names).unwrap()
}

fn claude_id(event: Value) {
    for bound in [false, true] {
        let values = [("S", "1234")];
        let stream = Stream::rows(
            std::slice::from_ref(&event),
            if bound { &values } else { &[] },
        );
        let (launch, wire) = claude_launch(&stream, Some("session-1234"));
        assert_eq!(launch, LaunchTerminal::Resumed);
        assert_eq!(
            wire[0]["transcript"]["locator"],
            if bound {
                "session-[secret:S]"
            } else {
                "session-1234"
            }
        );
        assert_eq!(wire[1]["launch"], "resumed");
        assert_eq!(
            wire[1].pointer("/root_session/id"),
            (!bound).then(|| &event["session_id"])
        );
    }
}

pub(super) fn claude_launch(stream: &Stream, offer: Option<&str>) -> (LaunchTerminal, Vec<Value>) {
    let mut hold = hold(stream, "claude-session", offer);
    let secrets = crate::drivers::secret_mask::AttemptSecrets::new(bindings(stream));
    let mut wire = Vec::new();
    crate::drivers::claude::run_claude_on_hold(
        "prompt",
        stream.dir.path().to_str().unwrap(),
        secrets.clone(),
        &mut hold,
        &mut ProbeAnswer::new(false),
        &mut |item| wire.push(seat_row(AdapterKind::Claude, &secrets.current(), &item.row)),
    )
    .unwrap();
    (hold.terminal(), wire)
}

struct DshHarness {
    watch: DshRootWatch,
    hold: LaunchHold,
    bindings: Vec<secret::BoundSecret>,
    wire: Vec<Value>,
    meta: Map<String, Value>,
}

impl DshHarness {
    fn new(launch: &DshLaunch, word: Option<&str>) -> Self {
        let pairs: Vec<(&str, &str)> = word.into_iter().map(|w| ("S", w)).collect();
        let stream = Stream::rows(&[], &pairs);
        Self {
            watch: DshRootWatch::new(launch, Transcript::dsh(&launch.home)),
            hold: LaunchHold::new("deepseek", launch.plan()),
            bindings: bindings(&stream),
            wire: Vec::new(),
            meta: Map::new(),
        }
    }

    fn fold(&mut self, event: &Value, mode: crate::adapter_data::DshStreamMode) {
        let bindings = &self.bindings;
        let wire = &mut self.wire;
        let mut emit = |item: &Emitted| wire.push(seat_row(AdapterKind::Dsh, bindings, &item.row));
        assert_eq!(
            fold_dsh_line(
                event.to_string(),
                mode,
                &mut self.watch,
                &mut self.hold,
                &mut self.meta,
                bindings,
                &mut emit
            ),
            DshStreamLine::Event
        );
    }

    fn settle(&mut self) {
        let bindings = &self.bindings;
        let wire = &mut self.wire;
        let mut emit = |item: &Emitted| wire.push(seat_row(AdapterKind::Dsh, bindings, &item.row));
        self.watch.settle(
            DshStreamLine::End,
            &mut self.hold,
            &mut self.meta,
            &mut emit,
            &mut |_| {},
        );
    }

    fn drain(&mut self, launch: &DshLaunch) -> u64 {
        drain_dsh_turn(
            launch,
            &self.watch,
            &self.bindings,
            &mut self.meta,
            &mut self.wire,
        )
    }
}

fn dsh_id(bound: bool) {
    let dir = tempfile::tempdir().unwrap();
    let locator = "seat-1234";
    let root = dir.path().join(locator);
    let id = "session-1234";
    plant_dsh_session(dir.path(), locator, "--w--", id, 27);
    let launch = DshLaunch {
        locator: locator.into(),
        ..dsh_stream_launch(Path::new("/dev/null"), &root, Some(id), Some(27))
    };
    let mut h = DshHarness::new(&launch, bound.then_some("1234"));
    let init = json!({"type":"system","subtype":"init","session_id":id});
    h.fold(&init, crate::adapter_data::DshStreamMode::LegacyPlugin);
    plant_dsh_session(dir.path(), locator, "--w--", id, 28);
    h.settle();
    assert_eq!(h.hold.terminal(), LaunchTerminal::Resumed);
    assert_eq!(
        h.meta["session_id"],
        if bound { "session-[secret:S]" } else { id }
    );
    assert_eq!(
        h.wire[0]["transcript"]["locator"],
        if bound { "seat-[secret:S]" } else { locator }
    );
    assert_eq!(h.wire[1]["launch"], "resumed");
    assert_eq!(
        h.wire[1]
            .pointer("/root_session/id")
            .and_then(Value::as_str),
        (!bound).then_some(id)
    );
    let transcript = root.join("--w--").join(id).join(DSH_TRANSCRIPT);
    let turn = json!({
        "type": "assistant/message",
        "seq": 29,
        "data": {
            "message": {"source": {"model": "deepseek-flash"}},
            "usage": {"inputTokens": 10, "outputTokens": 4}
        }
    });
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    std::io::Write::write_all(&mut file, format!("{turn}\n").as_bytes()).unwrap();
    assert_eq!(h.drain(&launch), 1);
    assert_eq!(h.meta["input_tokens"], 10);
    assert_eq!(h.meta["output_tokens"], 4);
}

fn drain_dsh_turn(
    launch: &DshLaunch,
    watch: &DshRootWatch,
    bindings: &[secret::BoundSecret],
    meta: &mut Map<String, Value>,
    wire: &mut Vec<Value>,
) -> u64 {
    let (mut tail, mut turns, mut probe) = (DshTail::default(), 0u64, ProbeAnswer::new(false));
    let mut emit = |item: &Emitted| wire.push(seat_row(AdapterKind::Dsh, bindings, &item.row));
    assert!(DshFoldState {
        tail: &mut tail,
        turns: &mut turns,
        session_meta: meta,
        probe: &mut probe,
    }
    .drain(launch, Some(watch), bindings, &mut emit)
    .is_none());
    turns
}

fn write_dsh_v4_transcript(root: &Path, id: &str, rows: &[Value]) -> PathBuf {
    let session_dir = root.join("--w--").join(id);
    std::fs::create_dir_all(&session_dir).unwrap();
    let file = session_dir.join(DSH_TRANSCRIPT_V4);
    let mut text = format!(
        "{}\n",
        json!({"type": "session", "version": 4, "id": id, "delegationDepth": 0})
    );
    for row in rows {
        text.push_str(&format!("{row}\n"));
    }
    std::fs::write(&file, text).unwrap();
    file
}

fn dsh_v4_turn(seq: u64) -> Value {
    json!({
        "type": "assistant/message",
        "seq": seq,
        "data": {
            "turn": 1,
            "step": 1,
            "message": {"source": {"model": "deepseek-flash"}},
            "usage": {"inputTokens": 10, "outputTokens": 4, "cacheReadTokens": 0}
        }
    })
}

fn dsh_native_id(warm: bool, word: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let locator = "seat-1234";
    let root = dir.path().join(locator);
    let id = "session-1234";
    let mode = crate::adapter_data::DshStreamMode::NativeJson(
        crate::adapter_data::DshRejoinStanding::HeadlessWork,
    );
    let transcript = write_dsh_v4_transcript(&root, id, &[dsh_v4_turn(if warm { 27 } else { 1 })]);
    let launch = DshLaunch {
        locator: locator.into(),
        observed: Some("0.2.2-rc.5".into()),
        wrapper_digest: None,
        stream_mode: Some(mode),
        engine_file: warm.then(|| dsh_native::file_identity(&transcript).unwrap()),
        ..dsh_stream_launch(
            Path::new("/dev/null"),
            &root,
            warm.then_some(id),
            warm.then_some(27),
        )
    };
    let mut h = DshHarness::new(&launch, word);
    let event = json!({"type": "session", "sessionId": id});
    for _ in 0..if warm { 1 } else { 2 } {
        h.fold(&event, mode);
    }
    if warm {
        write_dsh_v4_transcript(&root, id, &[dsh_v4_turn(27), dsh_v4_turn(28)]);
    } else {
        assert!(!h.watch.mismatched, "{word:?}");
    }
    h.settle();
    if !warm {
        assert!(!h.watch.mismatched, "{word:?}");
        assert!(h.watch.cold_file.is_some(), "{word:?}");
    }
    let expected_terminal = if warm {
        LaunchTerminal::Resumed
    } else {
        LaunchTerminal::Cold
    };
    assert_eq!(h.hold.terminal(), expected_terminal, "{word:?}");
    let expected_id = word.map_or_else(|| id.to_owned(), |w| id.replace(w, "[secret:S]"));
    assert_eq!(h.meta["session_id"], expected_id, "{word:?}");
    let root_row = if warm { &h.wire[1] } else { &h.wire[0] };
    assert_eq!(
        root_row.pointer("/root_session/id").and_then(Value::as_str),
        word.is_none().then_some(id),
        "{word:?}"
    );
    assert_eq!(h.drain(&launch), 1, "{word:?}");
    assert_eq!(h.meta["input_tokens"], 10, "{word:?}");

    if !warm {
        // A conflicting raw session id still latches mismatch even when masked.
        let conflict = json!({"type": "session", "sessionId": "session-9999"});
        fold_dsh_line(
            conflict.to_string(),
            mode,
            &mut h.watch,
            &mut h.hold,
            &mut h.meta,
            &h.bindings,
            &mut |_| {},
        );
        assert!(h.watch.mismatched, "{word:?}");
    }
}

#[test]
fn bound_dsh_native_session_id_confirms_and_folds_by_raw_ident() {
    for word in [None, Some("sess"), Some("1234")] {
        dsh_native_id(true, word);
        dsh_native_id(false, word);
    }
}

fn codex_id(home: &Path, bound: bool) {
    let sessions = home.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    for (file, model) in [
        ("rollout-first-thread-12345.jsonl", "wrong-thread"),
        ("rollout-second-thread-1234.jsonl", "from-rollout"),
    ] {
        let line = json!({"type":"turn_context","payload":{"model":model}});
        std::fs::write(sessions.join(file), format!("{line}\n")).unwrap();
    }
    let id = "thread-1234";
    let values = [("S", "1234"), ("WORD", "started")];
    let stream = Stream::rows(
        &[json!({"type":"thread.started","thread_id":id})],
        if bound { &values } else { &[] },
    );
    let secrets = crate::drivers::secret_mask::AttemptSecrets::new(bindings(&stream));
    let mut hold = hold(&stream, "codex-thread", None);
    let mut rows = Vec::new();
    let done = run_codex_on_hold(
        None,
        "prompt",
        stream.dir.path().to_str().unwrap(),
        secrets.clone(),
        &mut hold,
        &mut ProbeAnswer::new(false),
        &mut |item| rows.push(seat_row(AdapterKind::Codex, &secrets.current(), &item.row)),
    )
    .unwrap();
    assert_eq!(done.session_meta["model"], "from-rollout");
    assert_eq!(
        rows[0]["transcript"]["locator"],
        if bound { "thread-[secret:S]" } else { id }
    );
    assert_eq!(rows[1]["launch"], "cold");
    assert_eq!(
        rows[1].pointer("/root_session/id").and_then(Value::as_str),
        (!bound).then_some(id)
    );
}

#[test]
fn bound_id_part_confirms_by_raw_ident() {
    let mut env = EnvGuard::lock();
    let home = tempfile::tempdir().unwrap();
    env.set("HOME", home.path());
    env.set("DSH_HOME", home.path());
    env.set("CODEX_HOME", home.path());
    claude_id(json!({"type":"system","subtype":"init","session_id":"session-1234"}));
    claude_id(json!({"type":"result","session_id":"session-1234"}));
    for bound in [false, true] {
        dsh_id(bound);
        codex_id(home.path(), bound);
    }
}

#[test]
fn bound_exec_stdout_leaves_only_masked_notes() {
    let mut stream = Stream::script(
        "#!/bin/sh\nprintf 'before %s after\\n' \"$S\"\n",
        &[("S", "private-value")],
    );
    stream.start["input"]["dialect_exec"] = json!({"success_result":"complete"});
    let (steps, bodies) = stream.run(
        AdapterKind::Exec,
        &[stream.shim.to_str().unwrap().to_owned()],
    );
    let Some(Body::Result {
        status: ResultStatus::Succeeded,
        result: Some(result),
        ..
    }) = bodies.last()
    else {
        panic!("expected delivered exec notes: {bodies:?}");
    };
    assert_eq!(steps, [Step::Transcript, Step::ExecStarted]);
    assert_eq!(result["notes"], "before [secret:S] after");
}
