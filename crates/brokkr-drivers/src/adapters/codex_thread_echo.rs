//! Correlated evidence from the thread announced on the Codex stream.

use super::refusal::{
    self, codex_terminal_refusal, codex_thread_refusal, find_codex_thread, thread_header_in, Now,
};
use super::{effort_in_thread, model_in_thread, names_thread_settings, Ident, Row, Value};
use crate::{secret, PreSessionRefusal};

/// How deep below `<codex home>/sessions` the thread record may sit.
/// Codex files a rollout under a dated `YYYY/MM/DD` path today; the
/// walk is bounded rather than pinned to that shape so a re-filing does
/// not silently stop reporting effort, and bounded rather than
/// unlimited so a large harness home cannot turn one turn into a full
/// filesystem scan.
pub(super) const CODEX_THREAD_DEPTH: usize = 6;

/// The codex thread record, followed for the facts codex does NOT put on
/// the stream its adapter folds: the model and effort it applied, and —
/// since decision 0103 ruling 1(a) — the refusal an early exit left in
/// its `task_complete.error` or `error` row.
///
/// Decision 0032 already retains the locator that reaches this file, so
/// decision 0035 needed no new mechanism — only for something to open
/// it. The file is found by the thread id codex itself announced, never
/// by "the newest file" under the home: a concurrent seat's thread must
/// not be able to lend this one its effort.
///
/// TRUST BOUNDARY, weaker than claude's and the same as the dsh tail's.
/// This is an ordinary file in a directory the seat's own agent can write
/// to, and the driver publishes its relative path in the shared
/// transcript locator. An agent with filesystem tools can therefore
/// append lines this reader will believe. Since decision 0103 ruling
/// 1(a) and decision 0170, that is not only telemetry:
/// - Before the first turn, a `task_complete.error` or `error` row with no
///   later work row can become this invocation's typed pre-session refusal,
///   whose class can hold the provider's route for the reset it states (a
///   forged row can make Brokkr wait; it executes nothing).
/// - After start, a forged final `task_complete` row with
///   `last_agent_message: null` and a classified `error.codex_error_info`
///   token on a non-zero exit can become a post-start refusal, ending the
///   candidate and advancing to the next link within the operator's own
///   chain (never starting a cool-down, and executing nothing).
///
/// The read is correlated to this invocation — by the announced thread id
/// (or the pre-session zero-event fallback's cwd and session start), cwd,
/// and timestamps at or after this invocation's start — and on the
/// pre-session path a successful completion, a last message, a started turn
/// or an item activity after the error makes it a notice, never a refusal.
/// That is accepted on the same reasoning as dsh: an agent with the working
/// tree is already trusted, every value taken is bounded, nothing outside
/// the operator's chain is selected, and nothing executable is derived from
/// any of it. A driver whose harness offers a real stdout stream should use
/// it rather than inherit this.
#[derive(Default)]
pub(crate) struct CodexThreadEcho<'a> {
    bindings: &'a [secret::BoundSecret],
    /// The sessions root and the thread id codex announced, held
    /// together because neither is ever known without the other.
    announced: Option<(std::path::PathBuf, Ident)>,
    path: Option<std::path::PathBuf>,
}

impl<'a> CodexThreadEcho<'a> {
    pub(crate) fn new(bindings: &'a [secret::BoundSecret]) -> Self {
        Self {
            bindings,
            ..Self::default()
        }
    }

    /// Remember the thread codex announced, and try the walk now. The
    /// id is held whether or not the file is there yet, because
    /// announcing a thread and filing its rollout are two writes and
    /// codex does not promise the order.
    pub(crate) fn locate(&mut self, home: &std::path::Path, thread_id: Ident) {
        let Some(thread_id) = Ident::for_rollout(thread_id) else {
            return;
        };
        self.announced = Some((home.join("sessions"), thread_id));
        self.resolve();
    }

    /// The walk, retried while it has not yet succeeded. Codex announces
    /// `thread.started` before it necessarily has the rollout on disk;
    /// resolving once and caching the miss would leave a codex seat
    /// saying `not reported` for its whole life — dsh's sentinel, on a
    /// harness that does echo its effort, which is exactly the
    /// distinction ruling 3 makes load-bearing.
    fn resolve(&mut self) {
        if self.path.is_some() {
            return;
        }
        let Some((sessions, thread_id)) = &self.announced else {
            return;
        };
        self.path = find_codex_thread(sessions, thread_id, CODEX_THREAD_DEPTH);
    }

    /// The model and effort the thread record LAST named, as one pair
    /// off one read. Codex writes a `turn_context` per turn, so
    /// re-reading here is what makes a thread that changed either of
    /// them mid-seat say so turn by turn.
    ///
    /// The model is here for the same reason the effort is: codex's
    /// `exec --json` stream does not carry it (0.153 puts only `usage`
    /// on `turn.completed`), and the value is sitting in the record
    /// decision 0032's locator already names. Reading it is not
    /// substituting our pin — this is codex's own echo of what served,
    /// which is exactly what decision 0031 ruling 1 asks the record to
    /// carry and what ruling 3 refuses to guess.
    pub(crate) fn echo(&mut self) -> (Option<String>, Option<String>) {
        self.resolve();
        let Some(body) = self
            .path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
        else {
            return (None, None);
        };
        // The NEWEST record that names either names both: a rollout's
        // `turn_context` and its `thread_settings_applied` each carry
        // the model beside the effort, and nothing in between carries
        // one alone. Taking the pair off ONE record is what keeps the
        // two from being spliced together out of different turns, and
        // in every rollout codex actually writes that is what happens:
        // the walk stops at the first record it reaches.
        //
        // A field that record cannot ANSWER is the one exception, and it
        // has a single cause: the clamp above refused the value. That
        // clamp is ours, not codex's shape — `_high` is the case its own
        // doc names — so halting there would record `not reported` for a
        // level the thread spells plainly one record up, and would spell
        // it the same way as a harness that echoes nothing at all, which
        // is the distinction ruling 3 makes load-bearing. So a field the
        // anchor leaves empty keeps walking for the newest record that
        // can answer it. The pair still binds every field one record
        // answers; only a refusal splits it. A binding inside a value is
        // not a refusal: that record answered, so the field settles as
        // not reported there (decision 0114 D4).
        let mut model = None;
        let mut effort = None;
        for line in body.lines().rev() {
            if model.is_some() && effort.is_some() {
                break;
            }
            if !names_thread_settings(line) {
                continue;
            }
            let Ok(raw) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let line = Row::new(&raw, self.bindings);
            if model.is_none() {
                model = model_in_thread(&line);
            }
            if effort.is_none() {
                effort = effort_in_thread(&line);
            }
        }
        (model.flatten(), effort.flatten())
    }

    /// The refusal the thread record's own error states, read on the way
    /// out of a process that ended before its first turn with no refusal
    /// on the stream. It is the same locator and the same bounded read as
    /// [`CodexThreadEcho::echo`]; a file that cannot be read, or that
    /// names no usage- or rate-limit error, answers nothing rather than
    /// guessing (decision 0053's boundary, decision 0103 ruling 1(a)).
    /// Correlation is the same on the announced path as the unannounced
    /// one: the header's own id must be the announced thread, its cwd must
    /// be this seat's, and its session start at or after this
    /// invocation's, so an announced foreign or older record is never
    /// read (decision 0035).
    pub(crate) fn refusal(
        &mut self,
        since_nanos: i128,
        workdir: &str,
        now: Option<&Now>,
    ) -> Option<PreSessionRefusal> {
        let body = self.correlated_body(since_nanos, workdir)?;
        codex_thread_refusal(&body, Some(since_nanos), now, self.bindings)
    }

    /// The final decision recorded on the announced thread, using the
    /// same correlation as the before-start reader.
    pub(crate) fn refusal_after_start(
        &mut self,
        since_nanos: i128,
        workdir: &str,
    ) -> Option<PreSessionRefusal> {
        let body = self.correlated_body(since_nanos, workdir)?;
        codex_terminal_refusal(&body, since_nanos, self.bindings)
    }

    fn correlated_body(&mut self, since_nanos: i128, workdir: &str) -> Option<String> {
        self.resolve();
        let path = self.path.as_ref()?;
        // `resolve` sets a path only from an announced thread, so there
        // is one here; a guard would be an unreachable branch.
        let (_, announced) = self
            .announced
            .as_ref()
            .expect("a resolved codex thread path has an announced thread");
        let body = std::fs::read_to_string(path).ok()?;
        thread_header_in(
            &body,
            path,
            Some(announced),
            workdir,
            since_nanos,
            self.bindings,
        )?;
        Some(body)
    }

    /// The same read where the CLI never announced its thread, so the
    /// locator is empty. A zero-event exit still leaves its rollout under
    /// `CODEX_HOME/sessions`; exactly one file written since this
    /// invocation began is this invocation's, and more than one is
    /// ambiguous (a concurrent seat's thread), so it answers nothing
    /// rather than borrowing another seat's failure. Every candidate is
    /// correlated by its cwd and its session's start before either count
    /// is taken, so a singleton gets the same check (decision 0035).
    pub(crate) fn unannounced_refusal(
        &mut self,
        home: &std::path::Path,
        since_nanos: i128,
        workdir: &str,
        now: Option<&Now>,
    ) -> Option<PreSessionRefusal> {
        if self.announced.is_some() {
            return None;
        }
        refusal::codex_thread_refusal_since(
            &home.join("sessions"),
            since_nanos,
            workdir,
            now,
            CODEX_THREAD_DEPTH,
            self.bindings,
        )
    }
}
