use super::*;

/// The dsh usage keys, as `@deepseek-ai/dsh-llm`'s `TokenUsage` spells
/// them, paired with the journal's own names.
///
/// dsh's own counts are DISJOINT: a cache read is NOT part of
/// `inputTokens`. Verified by arithmetic against 0.1.0-rc.6 — a step
/// whose provider reported `prompt_tokens: 101` with `cached_tokens: 7`
/// was written to the transcript as `inputTokens: 94, cacheReadTokens:
/// 7`, and the next step's 103/21 as 82/21.
///
/// The journal's `input_tokens` is INCLUSIVE, because that is what the
/// key already meant everywhere else: codex reports `input_tokens:
/// 14830` beside `cached_input_tokens: 11264` (codex-cli 0.148.0, one
/// real `codex exec --json` turn), and `brokkr-view::session_tokens`
/// sums `input_tokens` and `output_tokens` *only*, documenting that a
/// cache read arrives inside the input count and adding it again would
/// double-count. So `DSH_INPUT_CACHE_READ` is folded back into the
/// input count below rather than leaving one journal key meaning one
/// thing for codex and another for dsh.
///
/// dsh 0.1.2-rc.1 (re-measured 2026-09-04, one real headless session)
/// adds `totalTokens`, `reasoningTokens` and a zero `cacheReadTokens` to
/// the same object. The total is a sum the journal never stores twice;
/// the reasoning count is decision 0035's `reasoning_output_tokens`, a
/// reported subset of `output_tokens`. Reported zeros stay out of the
/// record as the contract requires.
const DSH_USAGE: [(&str, &str); 4] = [
    (DSH_INPUT, "input_tokens"),
    ("/outputTokens", "output_tokens"),
    (DSH_INPUT_CACHE_READ, "cache_read_tokens"),
    ("/reasoningTokens", "reasoning_output_tokens"),
];

/// The dsh count that is a subset of the journal's `input_tokens` but a
/// sibling of dsh's own `inputTokens`.
const DSH_INPUT_CACHE_READ: &str = "/cacheReadTokens";
const DSH_INPUT: &str = "/inputTokens";
/// Whether a dsh row is this invocation's own work: a resumed session's
/// file holds its restored history beside the new work, and only events
/// past the owned pre-followup sequence are this invocation's (design D8;
/// task 9.6). The boundary exists only when a root was rejoined; a cold
/// launch carries none, so its file is read from its first event. The
/// fold and the refusal classifier ask here, so neither can read the
/// other's rows.
fn dsh_row_is_current(event: &Row<'_>, first_seq: Option<u64>) -> bool {
    first_seq.is_none_or(|first_seq| {
        dsh_row_seq(event)
            .ok()
            .flatten()
            .is_some_and(|seq| seq > first_seq)
    })
}

#[derive(Debug, thiserror::Error)]
#[error("dsh transcript row has invalid sequence evidence")]
pub(super) struct InvalidDshSequence;

/// A complete object with no sequence contributes no warm history or work.
/// A present sequence must be an unsigned integer.
pub(super) fn dsh_row_seq(event: &Row<'_>) -> Result<Option<u64>, InvalidDshSequence> {
    if !event.is_object("") {
        return Err(InvalidDshSequence);
    }
    event
        .has("/seq")
        .then(|| event.unsigned_count("/seq").ok_or(InvalidDshSequence))
        .transpose()
}

#[derive(Clone, Copy)]
enum DshEvent {
    Session,
    Header,
    Message,
    Tool,
}

/// One dsh session-log line folded into bounded live telemetry.
///
/// dsh 0.1.0-rc.6's headless profile offers no machine-readable stdout
/// stream (unchanged in 0.1.2-rc.1, re-measured 2026-09-04: the same
/// launcher flags, and headless gained only "stream reasoning to
/// stderr", which `redact_dsh_reasoning` keeps out of the journal) —
/// verified against the installed binary: `dsh --help` lists
/// `-V/--profile/--patch/--dump-config/--dump-default-config` and the
/// `web`/`plugin` commands, none of them an output format, and `dsh
/// --profile headless --help` lists `-h` alone under "Answer one task,
/// print the final assistant message, and exit". The live signal is
/// therefore the JSONL transcript
/// `@deepseek-ai/dsh-session-persistence-jsonl` appends as the session
/// runs (observed growing 14 → 45 → 71 → 89 lines while the child was
/// still alive).
///
/// The log's first line is the immutable session header, which names the
/// session; every later line is one `SessionEvent`. One real session,
/// driven end to end through 0.1.0-rc.6 with a tool call in it, wrote:
///
/// ```text
/// session · permission/preset · sandbox/mode · approval/policy
/// agent/inbox/spliced · turn/start · step/start · user/message
/// request/header · request/context · assistant/chunk × 9
/// assistant/message · tool/call · tool/result · step/end
/// step/start · assistant/chunk × 5 · assistant/message · step/end
/// turn/end
/// ```
///
/// So an `assistant/message` is one assembled assistant *step*, not one
/// dsh turn: dsh authors its own coarser `data.turn`, and the two
/// messages above both carry `turn: 1` with `step: 1` and `step: 2`. A
/// headless seat answers one task, so dsh's own turn index never leaves
/// 1 and would report no progress at all. The step is the unit that
/// advances, and it is the same unit the claude fold counts — one
/// assembled assistant message per model response. It carries that
/// step's `usage` when the adapter reported accounting; a `tool/call`
/// names the tool the step asked for.
///
/// Privacy invariant, same as `fold_stream_event`: a turn index, a
/// ≤80-char tool name and token counts only — never message text,
/// reasoning, or tool arguments. dsh's `arguments` is the model's own
/// unparsed JSON string, so no target is derived from it at all.
pub(super) fn fold_dsh_event(
    event: &Row<'_>,
    effort: &mut dsh_effort::Echo,
    first_seq: Option<u64>,
    turns: &mut u64,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) {
    if !dsh_row_is_current(event, first_seq) {
        return;
    }
    match event.kind(
        "/type",
        &[
            ("session", DshEvent::Session),
            ("request/header", DshEvent::Header),
            ("assistant/message", DshEvent::Message),
            ("tool/call", DshEvent::Tool),
        ],
    ) {
        // The retained directory is this driver's only locator.
        Some(DshEvent::Session) | None => {}
        Some(DshEvent::Header) => effort.header(event, session_meta),
        Some(DshEvent::Message) => {
            *turns += 1;
            session_meta.insert("num_turns".into(), Value::from(*turns));
            // The served model, from the harness's own record of the
            // response (`data.message.source.model`), never from the pin
            // (decision 0031): the last reported one becomes the seat's
            // served model, and a step that names none says so.
            let model = model_in_json(event);
            if let Some(model) = &model {
                session_meta.insert("model".into(), Value::String(model.clone()));
            }
            let mut checkpoint = Map::new();
            checkpoint.insert("turn".into(), Value::from(*turns));
            checkpoint.insert(
                "harness".into(),
                Value::String(AdapterKind::Dsh.checkpoint_harness().into()),
            );
            checkpoint.insert(
                "model".into(),
                Value::String(model.unwrap_or_else(|| MODEL_NOT_REPORTED.to_string())),
            );
            // The last level the header echoed, on this step as on
            // every other row (decision 0035 ruling 3).
            checkpoint.insert("effort".into(), Value::String(effort.shown(session_meta)));
            let usage = event.at("/data/usage");
            let count = |source: &str| usage.as_ref()?.unsigned_count(source);
            let cache_read = count(DSH_INPUT_CACHE_READ).unwrap_or(0);
            for (source, target) in DSH_USAGE {
                if let Some(mut value) = count(source).filter(|value| *value > 0) {
                    // The one place dsh's disjoint accounting is
                    // reconciled with the journal's inclusive
                    // `input_tokens` — see DSH_USAGE.
                    if source == DSH_INPUT {
                        value = value.saturating_add(cache_read);
                    }
                    checkpoint.insert(target.into(), Value::from(value));
                    add_usage(session_meta, target, value);
                }
            }
            emit(&Emitted::new(Step::SeatTurn, Value::Object(checkpoint)));
        }
        Some(DshEvent::Tool) => {
            let observation = read_dsh(event);
            if shown_tool(&observation).is_none() || *turns == 0 {
                return;
            }
            let model = session_meta
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(MODEL_NOT_REPORTED);
            let row = onto_row(
                observation,
                json!({
                    "turn": *turns,
                    "harness":AdapterKind::Dsh.checkpoint_harness(),
                    "model": model,
                    "effort": effort.shown(session_meta),
                }),
            );
            emit(&Emitted::new(Step::SeatTurn, row));
        }
    }
}

/// The fixed transcript filename the selected JSONL backend writes inside
/// each session-owned directory
/// (`<root>/--<cwd>--/<id>/session.v3.jsonl`).
///
/// The selected `0.1.5-rc.1` core sets `SESSION_FORMAT_VERSION = 3`, so
/// `sessionFormatLogFilename(3)` is `session.v3.jsonl`; the seat overlay
/// disables compression (`compression: none`), which changes only the
/// suffix, so the plaintext artifact keeps that generation name (design
/// D6; task 8.8(d)).
pub(super) const DSH_TRANSCRIPT: &str = "session.v3.jsonl";

/// The generation name the previously shipped, plugin-free core wrote.
///
/// Admitting version three does NOT retire it. A shipped cold launch —
/// one the qualification gate disabled, or one whose composite did not
/// match the declared identity — still runs whatever core the host has
/// installed, and that core may be the one that writes this name. AS1
/// requires the shipped cold route to keep the telemetry it already had,
/// so discovery reads both generations while the strict warm admission
/// below keeps naming `DSH_TRANSCRIPT` alone.
const DSH_TRANSCRIPT_SHIPPED: &str = "session.jsonl";

/// The generation name a 0.2.0-rc.2 core writes under the overlay's
/// `compression: none` (`sessionFormatLogFilename(4)`). A cold launch on
/// a host whose installed core is that one tails it, so the seat's first
/// turn is journaled while it works rather than only with its finishing
/// row (#678; decision 0086 ruling 5). The strict warm admission
/// keeps naming `DSH_TRANSCRIPT` alone: no pin moves.
pub(super) const DSH_TRANSCRIPT_V4: &str = "session.v4.jsonl";

/// Every generation, newest first: a session directory holds one of them
/// (or, after a migrating open, an older one beside the newest), so the
/// newest is asked first. A fixed name list, never a directory scan.
const DSH_TRANSCRIPT_NAMES: [&str; 3] = [DSH_TRANSCRIPT_V4, DSH_TRANSCRIPT, DSH_TRANSCRIPT_SHIPPED];

/// The existing transcript locator bound (Rust `chars`, not UTF-8 bytes),
/// repeated here so the DSH planner can validate an OFFERED locator and the
/// locator it plans before the shared `Transcript::record` clamp can turn
/// one address into another (design D6; task 8.8(d)).
pub(super) const DSH_LOCATOR_LIMIT: usize = 80;

/// Bounded pre-spawn admission IO: one session header line, one stored
/// session file and one retained-root enumeration each have a finite
/// DSH-local budget, so a malformed store cannot force an unbounded
/// allocation before the provider starts (design D6; task 8.8(d)). A
/// truncated or over-budget boundary refuses the offer rather than
/// degrading to a zero or a partial maximum.
pub(super) const DSH_HEADER_LIMIT: u64 = 4096;
pub(super) const DSH_SESSION_FILE_LIMIT: u64 = 64 * 1024 * 1024;
pub(super) const DSH_DIRECTORY_ENTRIES: usize = 4096;

/// The seat's own transcript under a per-seat root. NEVER "the newest
/// file": the root is fresh and belongs to this invocation alone, so no
/// directory scan can lose a race against a concurrent seat.
///
/// One root is not the same claim as one session, though. dsh's session
/// header carries a `delegationDepth`, so a session this seat delegates
/// writes a SECOND transcript under the same root, and `read_dir` yields
/// entries in whatever order the filesystem likes. The seat's own
/// session is therefore chosen by what its header says — depth 0 — and
/// not by which entry happened to come back first.
pub(super) fn find_dsh_transcript(
    root: &std::path::Path,
    expected_session: Option<&Ident>,
) -> Option<std::path::PathBuf> {
    for project in std::fs::read_dir(root).ok()?.flatten() {
        for session in std::fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            for name in DSH_TRANSCRIPT_NAMES {
                let candidate = session.path().join(name);
                if names_the_seats_own_session(&candidate, expected_session) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Whether a transcript's first line is the header of the session this
/// seat booted, rather than one it delegated — and, when rejoining a
/// named session, that its header `id` matches `expected_session`.
fn names_the_seats_own_session(
    candidate: &std::path::Path,
    expected_session: Option<&Ident>,
) -> bool {
    let Ok(file) = std::fs::File::open(candidate) else {
        return false;
    };
    let mut header = String::new();
    if std::io::BufReader::new(file)
        .read_line(&mut header)
        .is_err()
    {
        return false;
    }
    let Ok(event) = serde_json::from_str::<Value>(&header) else {
        return false;
    };
    let row = Row::new(&event, &[]);
    row.is("/type", "session")
        && row.unsigned_count("/delegationDepth").unwrap_or(0) == 0
        && expected_session.is_none_or(|id| row.ident("/id").as_ref() == Some(id))
}

/// What the driver has read of the growing transcript so far: the open
/// handle and the bytes after its last complete line.
#[derive(Default)]
pub(super) struct DshTail {
    pub(super) file: Option<std::fs::File>,
    pub(super) pending: Vec<u8>,
    effort: dsh_effort::Echo,
}

/// The dsh transcript fold's per-invocation state as one parameter
/// object: where the transcript is read from, how far it has been read,
/// the turn count and session metadata it fills, the secrets it masks,
/// and the invocation's probe bound (decision 0103 ruling 4(a)).
pub(super) struct DshFold<'a> {
    tail: &'a mut DshTail,
    root: &'a std::path::Path,
    first_seq: Option<u64>,
    expected_session: Option<&'a Ident>,
    confirmed_file: Option<&'a std::path::Path>,
    turns: &'a mut u64,
    session_meta: &'a mut Map<String, Value>,
    bindings: &'a [secret::BoundSecret],
    probe: &'a mut ProbeAnswer,
}

impl<'a> DshFold<'a> {
    pub(super) fn new(
        tail: &'a mut DshTail,
        root: &'a std::path::Path,
        first_seq: Option<u64>,
        turns: &'a mut u64,
        session_meta: &'a mut Map<String, Value>,
        bindings: &'a [secret::BoundSecret],
        probe: &'a mut ProbeAnswer,
    ) -> Self {
        Self {
            tail,
            root,
            first_seq,
            expected_session: None,
            confirmed_file: None,
            turns,
            session_meta,
            bindings,
            probe,
        }
    }

    pub(super) fn targeting(
        mut self,
        expected_session: Option<&'a Ident>,
        confirmed_file: Option<&'a std::path::Path>,
    ) -> Self {
        self.expected_session = expected_session;
        self.confirmed_file = confirmed_file;
        self
    }
}

impl DshFold<'_> {
    /// Fold whatever the child has appended since the last pass. Called
    /// while the process still runs, so a partly-written last line stays in
    /// `pending` until its newline arrives; a line that is not JSON is
    /// noise, dropped, never repaired (decision 0001).
    ///
    /// TRUST BOUNDARY, and it is weaker than claude's. Claude's stream-json
    /// arrives on a pipe only the child holds; this is an ordinary file in a
    /// directory the seat's own agent can write to, and the driver publishes
    /// its relative path in the shared transcript locator. An agent with
    /// filesystem tools can therefore append lines this fold will believe —
    /// a forged session header can make it follow the wrong file below that
    /// seat-owned root, and forged `assistant/message` lines can inflate the
    /// turn and token counts. That is accepted, not overlooked: such an
    /// agent is already trusted with the working tree, the fold clamps every
    /// value it takes (≤80-char tool names and u64 counts) and derives
    /// nothing executable from any of them. One thing here is NOT only
    /// telemetry: since decision 0103 ruling 1(a), a `turn/end` error
    /// before the first turn is this invocation's typed pre-session
    /// refusal, and its class can hold the provider's route for the reset
    /// it states, bounded by the declared maximum. A forged row can
    /// therefore make Brokkr wait; it cannot execute anything, and it
    /// still binds to this invocation's sequence and first turn. That is
    /// accepted on the same reasoning — an agent with the working tree is
    /// already trusted — but it is control data, not telemetry. A driver
    /// whose harness offers a real stdout stream should use it rather
    /// than inherit this.
    ///
    /// The probe bound (decision 0103 ruling 4(a)): an `assistant/message`
    /// is dsh's model-output answer, and the first one is admitted while a
    /// later one is not.
    ///
    /// A `turn/end` naming an error before the first `assistant/message`
    /// is dsh's pre-session refusal (decision 0053), typed from the row's
    /// machine fields by `dsh_refusal` and returned to the caller to latch.
    pub(super) fn drain(&mut self, emit: &mut impl FnMut(&Emitted)) -> Option<PreSessionRefusal> {
        if self.tail.file.is_none() {
            let chosen = match self.confirmed_file {
                Some(path) => names_the_seats_own_session(path, self.expected_session)
                    .then(|| path.to_path_buf()),
                None => find_dsh_transcript(self.root, self.expected_session),
            };
            self.tail.file = chosen.and_then(|path| std::fs::File::open(path).ok());
        }
        let file = self.tail.file.as_mut()?;
        let mut chunk = Vec::new();
        let _ = file.read_to_end(&mut chunk);
        self.tail.pending.extend_from_slice(&chunk);
        let mut refusal = None;
        while let Some(index) = self.tail.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.tail.pending.drain(..=index).collect();
            let Ok(event) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let row = Row::new(&event, self.bindings);
            let answer_event = self.probe.answers(AdapterKind::Dsh, &row);
            let row_refusal = if *self.turns == 0 && dsh_row_is_current(&row, self.first_seq) {
                Driver::of(AdapterKind::Dsh).classify_refusal(&row)
            } else {
                None
            };
            let mut emitted: Vec<Value> = Vec::new();
            let mut capture = |data: &Emitted| {
                if answer_event {
                    emitted.push(data.row.clone());
                }
                emit(data);
            };
            let input = FoldInput {
                row: &row,
                refusal: row_refusal,
                identity: None,
            };
            let ended = input.fold(|row, _| {
                fold_dsh_event(
                    row,
                    &mut self.tail.effort,
                    self.first_seq,
                    self.turns,
                    self.session_meta,
                    &mut capture,
                );
                None
            });
            refusal = refusal.or(ended);
            self.probe.admit(answer_event, &emitted);
        }
        refusal
    }
}
