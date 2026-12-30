use super::*;

/// A staged-credential attempt's result file is sanitised on every exit
/// path, success or error, so no workspace artifact retains a credential the
/// wire redacts (#1705). Cleanup only touches a result this attempt could
/// have written: a pre-spawn refusal such as `StaleResult` leaves a
/// pre-existing file untouched. A cleanup failure is returned rather than
/// discarded so a caller can refuse success or surface it on the error path.
pub(super) fn scrub_staged_result(
    kind: AdapterKind,
    secrets: &AttemptSecrets,
    result_path: Option<&Path>,
) -> Result<(), String> {
    if !secrets.ever_staged() || !lost::was_spawned() {
        return Ok(());
    }
    let Some(path) = result_path else {
        return Ok(());
    };
    let bindings = secrets.current();
    let outcome = if kind == AdapterKind::Opencode && secrets.violation().is_some() {
        result_artifact::remove_fail_closed(path)
    } else {
        result_artifact::scrub(path, &bindings)
    };
    outcome
        .map(|_| ())
        .map_err(|error| format!("could not clean the staged-credential result file: {error}"))
}

/// Keep an error path's own failure and append any cleanup failure so it is
/// surfaced instead of silently discarded.
pub(super) fn join_cleanup(error: String, cleanup: Result<(), String>) -> String {
    match cleanup {
        Ok(()) => error,
        Err(cleanup) => format!("{error}; {cleanup}"),
    }
}

/// Report a cleanup failure on a path that sends no result of its own.
fn report_cleanup_failure(cleanup: Result<(), String>) {
    if let Err(cleanup) = cleanup {
        eprintln!("{cleanup}");
    }
}

/// Refuse an otherwise successful turn whose staged-credential result file
/// could not be cleaned up.
fn send_cleanup_failure(
    send: &mut impl FnMut(Body),
    effect_id: String,
    attempt_id: String,
    cleanup: String,
) {
    send(Body::Result {
        refusal: None,
        effect_id,
        attempt_id,
        status: ResultStatus::Failed,
        result: None,
        error: Some(cleanup),
    });
}

/// The terminal result emission inputs after parsing and masking the result
/// file, kept together so the staged-artifact fail-closed branch has one home.
pub(super) struct TerminalResult<'a> {
    pub(super) kind: AdapterKind,
    pub(super) effect_id: String,
    pub(super) attempt_id: String,
    pub(super) staged_artifact: Option<&'a result_artifact::ResultFile>,
    pub(super) served_model: String,
    pub(super) applied_effort: String,
    pub(super) result_record: Map<String, Value>,
    pub(super) seat_result: Value,
}

pub(super) fn send_terminal_result(terminal: TerminalResult<'_>, send: &mut impl FnMut(Body)) {
    let TerminalResult {
        kind,
        effect_id,
        attempt_id,
        staged_artifact,
        served_model,
        applied_effort,
        result_record,
        mut seat_result,
    } = terminal;
    // A staged credential attempt (opencode's Google AI Ultra) also replaces
    // the child-written result file with its masked copy, so the workspace
    // artifact does not retain a credential that the wire result redacted.
    // The rewrite is identity-checked and fails closed: a file it cannot
    // mask is removed, and if removal also fails the turn is not succeeded.
    if let Some(artifact) = staged_artifact {
        if let Err(error) = artifact.write_masked(seat_result.to_string().as_bytes()) {
            send(Body::Result {
                refusal: None,
                effect_id,
                attempt_id,
                status: ResultStatus::Failed,
                result: None,
                error: Some(format!(
                    "could not redact the staged-credential result file: {error}"
                )),
            });
            return;
        }
    }
    // Result contracts are objects. Enrich the driver's copy with the
    // provider report after masking/parsing so seat-authored content can
    // neither forge nor suppress the model in the final result.
    if let Some(result) = seat_result.as_object_mut() {
        result.insert("model".into(), Value::String(served_model));
        result.insert("effort".into(), Value::String(applied_effort));
        result_record::apply(kind, result, &result_record);
    }
    send(Body::Result {
        refusal: None,
        effect_id,
        attempt_id,
        status: ResultStatus::Succeeded,
        result: Some(seat_result),
        error: None,
    });
}

/// One admitted launch. Keep the driver's pins and session with the
/// start and its attempt-scoped secrets until the harness returns.
pub(super) struct SeatInvocation<'a> {
    pub(super) kind: AdapterKind,
    pub(super) pinned: Pinned<'a>,
    pub(super) prompt: &'a str,
    pub(super) start: &'a SeatStart,
    pub(super) session: Option<&'a str>,
    pub(super) secrets: AttemptSecrets,
}

impl SeatInvocation<'_> {
    pub(super) fn invoke_with_stager(
        self,
        emit: &mut impl FnMut(&Emitted),
        mut stage: impl FnMut(&str) -> Result<tempfile::NamedTempFile, PromptStageError>,
    ) -> Result<Invocation, String> {
        let Self {
            kind,
            pinned,
            prompt,
            start,
            session,
            secrets,
        } = self;
        let Pinned {
            services,
            binary: bin,
            extra,
            idempotency_key,
        } = pinned;
        // MB4: every spawn of this attempt, probe and model alike, removes its sealed names.
        let input = &start.input;
        let _removing = mcp::Removing::attempt(input);
        let seat = SeatArgv::parse_for(kind, extra);
        let model_pin = seat.model.clone();
        let ctx = LaunchContext {
            services,
            bin,
            seat: &seat,
            prompt,
            workdir: start.site.workdir.as_deref().unwrap_or_default(),
            input,
            session,
            secrets,
            idempotency_key,
        };
        let mut probe = ProbeAnswer::new(start.probe);
        let mut forward = |data: &Emitted| emit(data);
        let mut run = DriverRun::new(&mut probe, &mut forward, &mut stage);
        let invocation = Driver::of(kind)
            .invoke(&ctx, &mut run)
            .map_err(|e| e.to_string())?;
        // Decision 0103 ruling 1(a): the provider and route are filled from
        // the adapter and the launch facts the driver already resolved. A
        // bare model id on a driver with no default route is a typed
        // absence, never a guess. A route outside the one form the wire reads
        // refuses the refusal before emission, by name, rather than being
        // rewritten or sent unreadable (fix round 430s4a6 L2).
        let route = model_pin
            .as_deref()
            .and_then(|model| kind.served_route(model));
        let mut invocation = invocation;
        for field in [&mut invocation.refusal, &mut invocation.refusal_after_start] {
            if let Some(refusal) = field.take() {
                *field = Some(
                    refusal
                        .attributed(refusal::provider_name(kind), route)
                        .map_err(|error| error.to_string())?,
                );
            }
        }
        Ok(invocation)
    }
}

/// The attempt's correlation, result location and live checkpoint buffer
/// stay together from invocation through the last protocol message.
struct SeatAttempt<'a> {
    kind: AdapterKind,
    start: &'a SeatStart,
    result_path: Option<&'a Path>,
    secrets: AttemptSecrets,
    checkpoints: LiveCheckpoints<'a>,
}

/// The provider facts shared by the final checkpoint and the seat result.
struct FinishedSession {
    served_model: String,
    applied_effort: String,
    result_record: Map<String, Value>,
}

/// The closure supplies only the invocation. Synthetic children and real
/// drivers pass through the same admission and terminal rules.
pub(super) fn run_seat_with(
    kind: AdapterKind,
    gate: Result<(), OverrideError>,
    start: SeatStart,
    send: &mut impl FnMut(Body),
    invoke: impl FnOnce(
        &str,
        &SeatStart,
        &AttemptSecrets,
        &mut dyn FnMut(&Emitted),
    ) -> Result<Invocation, String>,
) {
    // Decision 0103 ruling 4(a) and #372: a malformed probe marker and a
    // missing correlation were refused where the start was read
    // (`SeatStart::read`), before anything launches.
    let probe = start.probe;
    let effect_id = &start.effect_id;
    let attempt_id = &start.attempt_id;
    let echo_key = probe::echo_idempotency_key(kind, start.idempotency_key.as_deref());
    let input = &start.input;
    // A retired override (#355) or a model seat whose charter cannot be
    // read launches nothing. The refusal is `result: failed` with NO
    // `accepted` and NO checkpoint — decision 0053's failure to start —
    // and it comes before the secret store is opened, so no other refusal
    // can put an `accepted` ahead of it.
    let prompt = match start_prompt(gate, input, kind) {
        Ok(prompt) => prompt,
        Err(refusal) => {
            probe::refused_start(
                send,
                effect_id.clone(),
                attempt_id.clone(),
                refusal.to_string(),
            );
            return;
        }
    };
    // Decision 0053: `accepted` is withheld until a checkpoint proves a
    // turn began. A provider that refuses before its first turn sends
    // `result: failed` with NO `accepted` and NO checkpoint — exactly the
    // engine's structural fail-to-start predicate, so the chain advances
    // as it does for a driver the machine cannot reach at all. Every
    // other path sends `accepted` exactly as it did before.
    // A checkpoint is withheld until one proves work began (decision 0053)
    // and held while a watched staged credential file is half-written
    // (decision 0166).
    let checkpoints = LiveCheckpoints::new(kind, probe, effect_id, attempt_id, echo_key);
    let result_path = start.site.result_path.as_deref().map(Path::new);
    if let Some(parent) = result_path.and_then(Path::parent) {
        let _ = std::fs::create_dir_all(parent);
    }

    let Some(secrets) = admit_bindings(kind, input, effect_id, attempt_id, send) else {
        return;
    };
    let mut attempt = SeatAttempt {
        kind,
        start: &start,
        result_path,
        secrets,
        checkpoints,
    };
    // Streamed telemetry: each seat-turn the claude arm folds out of
    // stream-json becomes a live protocol checkpoint on this attempt.
    lost::invoking();
    let invocation = match invoke(&prompt, &start, &attempt.secrets, &mut |data: &Emitted| {
        attempt
            .checkpoints
            .live_checkpoint(data, &attempt.secrets, send);
    }) {
        Ok(invocation) => invocation,
        Err(error) => {
            // A driver that could not be invoked at all never opened a
            // turn, but it is not a CLASSIFIED provider refusal: keep
            // `accepted` exactly as it always was, so only the refusal
            // moves the fail-to-start boundary. A probe admits no
            // `accepted`, so its failure carries none.
            let cleanup = scrub_staged_result(kind, &attempt.secrets, result_path);
            if !probe {
                attempt.checkpoints.flush_held(&attempt.secrets, send);
                attempt.checkpoints.accept_and_flush(send);
            }
            lost::invocation_failed(
                send,
                effect_id.clone(),
                attempt_id.clone(),
                join_cleanup(error, cleanup),
            );
            return;
        }
    };
    if probe {
        attempt.report_probe(invocation, send);
    } else {
        attempt.settle(invocation, send);
    }
}

fn admit_bindings(
    kind: AdapterKind,
    input: &Value,
    effect_id: &str,
    attempt_id: &str,
    send: &mut impl FnMut(Body),
) -> Option<AttemptSecrets> {
    // Sealed secret bindings (decision 0012): every DECLARED name is
    // resolved before spawn — template references are only the optional
    // argv-side spelling. A missing name (or unreadable store) refuses
    // the attempt determinately, naming the secret and the store path,
    // never an empty-string injection.
    let secrets = match route_credential::resolve_attempt_bindings(kind, input) {
        Ok(bindings) => AttemptSecrets::new(bindings),
        Err(error) => {
            // A missing secret or unreadable store is a determinate
            // configuration refusal, not a provider's. It keeps the attempt's
            // `accepted` exactly as it always was, so the fail-to-start
            // boundary moves for a provider refusal and for nothing else. The
            // driver has not spawned, so no turn can have begun.
            probe::determinate_failure(send, effect_id, attempt_id, error.to_string());
            return None;
        }
    };

    // Rebuild unit 18 (design D7): an engine launch that names a charter
    // and carries none of its verified text is refused BEFORE anything is
    // invoked, so no prompt is ever sent around an empty or reread
    // charter: `render_prompt` above reopened no path for it. A
    // determinate refusal like a missing secret's: the driver has not
    // spawned, so no turn can have begun.
    if input.get("native_controls").is_some() {
        if let Err(error) = crate::native_controls::verified_role(input) {
            probe::determinate_failure(send, effect_id, attempt_id, error.to_string());
            return None;
        }
    }
    Some(secrets)
}

impl SeatAttempt<'_> {
    // A probe reports its one answer, its typed refusal, or neither. Its
    // refusal travels exactly as an ordinary attempt's does (decision 0103
    // rulings 1(a) and 4(a)).
    fn report_probe(self, invocation: Invocation, send: &mut impl FnMut(Body)) {
        let Self {
            kind,
            start,
            result_path,
            secrets,
            checkpoints,
            ..
        } = self;
        let effect_id = start.effect_id.clone();
        let attempt_id = start.attempt_id.clone();
        let cleanup = scrub_staged_result(kind, &secrets, result_path);
        if probe::unanswered_signal(invocation.answer.is_some(), invocation.exit_code) {
            report_cleanup_failure(cleanup);
        } else if let Err(cleanup) = cleanup {
            send_cleanup_failure(send, effect_id, attempt_id, cleanup);
            return;
        }
        let bindings = secrets.current();
        let began_work = checkpoints.began_work();
        let refusal = masked_refusal(invocation.refusal, &bindings);
        let report = probe::ProbeReport {
            effect_id,
            attempt_id,
            answer: invocation.answer,
            refusal,
            began_work,
            exit_code: invocation.exit_code,
            launch: invocation.launch,
        };
        probe::report_answer(send, kind, &bindings, report);
    }

    fn settle(mut self, mut invocation: Invocation, send: &mut impl FnMut(Body)) {
        let Self {
            kind,
            result_path,
            ref secrets,
            ref mut checkpoints,
            ..
        } = self;
        checkpoints.flush_held(secrets, send);
        let bindings = secrets.current();
        // The same choke point for what the folds kept aside: the session
        // record and a provider's refusal prose both come from the child's
        // stream and both can reach the journal. stdout, stderr and state
        // were masked on raw bytes where they were captured.
        for value in invocation.session_meta.values_mut() {
            secret::mask_json(value, &bindings);
        }
        let refusal = masked_refusal(invocation.refusal.take(), &bindings);
        // A provider refusal before the first turn is a determinate failure
        // to start (decision 0053): `result: failed`, no `accepted`, no
        // checkpoint, and the reason is the result's error so the journal
        // keeps the refused attempt and why the chain descends. The buffered
        // pre-session rows are dropped with it — a checkpoint would put the
        // attempt on 0016's other side — so the reason carries the transcript
        // locator instead. That pointer is the evidence #219 was diagnosed
        // from, and a refused attempt that named nowhere to look would make
        // the next such diagnosis start from scratch.
        //
        // Two facts have to agree before an attempt is thrown away as a
        // refusal to start: no work checkpoint, and no delivery. A classifier
        // reads its harness's machine fields, not the seat's own contract, so
        // if a record it read as a refusal is overtaken by a clean exit with
        // the result file written, the delivered work is the fact and the
        // refusal was a notice. No measured CLI both refuses and delivers —
        // `began_work` catches every shape #219 saw — so this is the second
        // wall, and it is the one that keeps the single asserted shape
        // (`rate_limit_event`, which a newer CLI may yet emit as an advisory
        // rather than a rejection) from ever discarding a seat's work.
        //
        // A signal or an unsettled launch is read before any refusal is: either
        // leaves no result, whatever the stream classified (`lost`).
        if let Some(reason) = lost::refusal_to_start(
            refusal,
            checkpoints.began_work(),
            || {
                invocation
                    .result_exists
                    .unwrap_or_else(|| result_path.is_some_and(|path| path.exists()))
            },
            invocation.exit_code,
            invocation.launch,
        ) {
            let cleanup = scrub_staged_result(kind, secrets, result_path);
            let stderr_tail_start = stderr_tail_start(&invocation.stderr);
            eprint!("{}", &invocation.stderr[stderr_tail_start..]);
            let error = match transcript_locator(&invocation.session_meta) {
                Some(locator) => format!("{reason} [transcript {locator}]"),
                None => reason.to_string(),
            };
            send(Body::Result {
                refusal: Some(reason),
                effect_id: self.start.effect_id.clone(),
                attempt_id: self.start.attempt_id.clone(),
                status: ResultStatus::Failed,
                result: None,
                error: Some(join_cleanup(error, cleanup)),
            });
            return;
        }
        // Every non-refusal path reports `accepted` exactly as it always
        // did, flushing the pre-session rows buffered while the session was
        // opening.
        checkpoints.accept_and_flush(send);
        // A rejoin that never confirmed the exact offered root — or that
        // named a DIFFERENT one — has an unknown session, whatever the
        // process exited with and whatever it wrote. Design D7: a missing
        // required exact-root confirmation makes the attempt failed, never a
        // successful guessed rejoin, and the adapter spends no cold
        // replacement on it. The delivered file, if any, is left on disk for
        // diagnosis; it is not this attempt's accepted work. The harness ran,
        // so the attempt ends with no result (`lost`).
        if invocation.launch.is_unsettled() {
            report_cleanup_failure(scrub_staged_result(kind, secrets, result_path));
            lost::unsettled(invocation.launch);
            return;
        }
        self.report_outcome(invocation, &bindings, send);
    }

    fn report_outcome(
        &self,
        invocation: Invocation,
        bindings: &[secret::BoundSecret],
        send: &mut impl FnMut(Body),
    ) {
        let Self {
            kind,
            start,
            result_path,
            ref secrets,
            ..
        } = *self;
        let effect_id = start.effect_id.clone();
        let attempt_id = start.attempt_id.clone();
        let input = &start.input;
        let exit_code = invocation.exit_code;
        let session = finish_session(
            kind,
            &effect_id,
            &attempt_id,
            exit_code,
            invocation.session_meta,
            &invocation.stderr,
            send,
        );
        // A signal leaves no result, a dialect step's included (`lost`).
        if lost::by_signal(exit_code) {
            report_cleanup_failure(scrub_staged_result(kind, secrets, result_path));
            return;
        }
        if let Some(dialect) = input.get("dialect_exec") {
            let success = dialect
                .get("success_result")
                .and_then(Value::as_str)
                .unwrap_or("drafted");
            let failure = dialect
                .get("failure_result")
                .and_then(Value::as_str)
                .unwrap_or("fail");
            let mut result = json!({
                "result": if exit_code == 0 { success } else { failure },
                "inputs": {"change": dialect.get("change").cloned().unwrap_or(Value::Null)},
                "notes": invocation.notes,
                "model": session.served_model,
                "effort": session.applied_effort,
            });
            if let Some(state) = invocation.state {
                result["state"] = Value::String(state);
            }
            if let Err(cleanup) = scrub_staged_result(kind, secrets, result_path) {
                send_cleanup_failure(send, effect_id, attempt_id, cleanup);
                return;
            }
            send(Body::Result {
                refusal: None,
                effect_id,
                attempt_id,
                status: ResultStatus::Succeeded,
                result: Some(result),
                error: None,
            });
            return;
        }

        if exit_code != 0 {
            let cleanup = scrub_staged_result(kind, secrets, result_path);
            send(lost::failed_result(
                effect_id,
                attempt_id,
                exit_code,
                &invocation.failure_diagnostic,
                invocation.refusal_after_start,
                bindings,
                cleanup,
            ));
            return;
        }
        let Some((raw, staged_artifact)) = read_delivery(kind, secrets, result_path) else {
            lost::no_result_file();
            return;
        };
        let seat_result = masked_result(&raw, bindings);
        send_terminal_result(
            TerminalResult {
                kind,
                effect_id,
                attempt_id,
                staged_artifact: staged_artifact.as_ref(),
                served_model: session.served_model,
                applied_effort: session.applied_effort,
                result_record: session.result_record,
                seat_result,
            },
            send,
        );
    }
}

fn finish_session(
    kind: AdapterKind,
    effect_id: &str,
    attempt_id: &str,
    exit_code: i32,
    session_meta: Map<String, Value>,
    stderr: &str,
    send: &mut impl FnMut(Body),
) -> FinishedSession {
    let served_model = if kind == AdapterKind::Exec {
        MODEL_NOT_APPLICABLE.to_string()
    } else {
        session_meta
            .get("model")
            .and_then(Value::as_str)
            .and_then(model_token)
            .unwrap_or_else(|| MODEL_NOT_REPORTED.to_string())
    };
    // The effort the harness echoed, on the same terms and with the same
    // sentinels — the last level a fold read for this seat, or the
    // absence spelled out. Never the pin: a bundle's `--effort` says what
    // was ASKED for, and this field says what a layer of profiles,
    // plugins and provider routes actually applied (decision 0035
    // rulings 3 and 6, which keep the two apart deliberately).
    let applied_effort = if kind == AdapterKind::Exec {
        EFFORT_NOT_APPLICABLE.to_string()
    } else {
        applied_harness_effort(&session_meta)
    };
    let stderr_tail_start = stderr_tail_start(stderr);
    eprint!("{}", &stderr[stderr_tail_start..]);
    let mut checkpoint = Map::new();
    checkpoint.insert(
        "step".into(),
        Value::String(Step::SessionFinished(kind).as_str().into()),
    );
    checkpoint.insert("exit_code".into(), Value::from(exit_code));
    let result_record = session_meta.clone();
    checkpoint.extend(session_meta);
    // Inserted after driver metadata: this field is always the normalized
    // provider report, never a configured default supplied by the seat.
    checkpoint.insert("model".into(), Value::String(served_model.clone()));
    checkpoint.insert("effort".into(), Value::String(applied_effort.clone()));
    // Ledger-capture marker: a source-literal CONSTANT, never
    // data-derived, inserted AFTER the session_meta extend so
    // last-write-wins guarantees no stream-derived key can ever shadow
    // it. "Priceable in the LaneTally ledger", not "priced" —
    // total_cost_usd above stays the harness-reported list price.
    if kind == AdapterKind::Lanetally {
        checkpoint.insert("capture".into(), Value::String("lanetally".into()));
    }
    send(Body::Checkpoint {
        effect_id: effect_id.to_string(),
        attempt_id: attempt_id.to_string(),
        data: Value::Object(checkpoint),
    });

    FinishedSession {
        served_model,
        applied_effort,
        result_record,
    }
}

fn read_delivery(
    kind: AdapterKind,
    secrets: &AttemptSecrets,
    result_path: Option<&Path>,
) -> Option<(Vec<u8>, Option<result_artifact::ResultFile>)> {
    let path = result_path?;
    if !secrets.ever_staged() {
        return std::fs::read(path).ok().map(|raw| (raw, None));
    }
    match result_artifact::open_result(path).and_then(|mut artifact| {
        let raw = artifact.read()?;
        Ok((artifact, raw))
    }) {
        Ok((artifact, raw)) => Some((raw, Some(artifact))),
        Err(_) => {
            report_cleanup_failure(scrub_staged_result(kind, secrets, result_path));
            None
        }
    }
}

fn masked_result(raw: &[u8], bindings: &[secret::BoundSecret]) -> Value {
    // Masking choke point, third surface (decision 0012, layer 5): the
    // child-written result payload rides Body::Result into the
    // append-only journal via EffectSucceeded — a child that echoes
    // $TOKEN into its notes must not put plaintext there. Raw bytes
    // first, string conversion second.
    // Parsed FIRST and masked second: a bound value with a character JSON
    // escapes never appears verbatim in the escaped bytes, so a raw-bytes
    // pass would miss it and the parse would decode it back to plaintext.
    let raw = String::from_utf8_lossy(raw);
    // Typed-invalid on purpose when unparseable: the engine parks with
    // raw evidence (decision 0001); adapters repair nothing. The parse
    // error is masked too, since it is the one string here that can quote
    // the file.
    match serde_json::from_str::<Value>(&raw) {
        Ok(mut result) => {
            secret::mask_json(&mut result, bindings);
            result
        }
        Err(error) => {
            json!({"__unparseable_result_file__": secret::mask_text(error.to_string().as_bytes(), bindings)})
        }
    }
}
