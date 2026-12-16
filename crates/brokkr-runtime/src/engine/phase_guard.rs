//! Phase-entry guards, required-artifact verification, docs-only commit
//! classification, and gate-evidence helpers extracted from `engine.rs`
//! (`#288`, decision 0135).

use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventType;
use brokkr_core::fold::RunState;
use brokkr_core::EventEnvelope;
use serde_json::{json, Map, Value};

use super::{decide, payloads};
use crate::bundle::{Bundle, ExecutableBody, Seat};
use crate::phase_name;

/// Copy the seat-level secret-binding facts (decision 0012: declared
/// names + store path, never values) into a derived member/step driver
/// input, when the seat binds any.
pub(super) fn copy_secret_binding_facts(input: &mut Value, seat_input: &Value) {
    if let Some(secrets) = seat_input.get("secrets") {
        input["secrets"] = secrets.clone();
        input["secrets_file"] = seat_input["secrets_file"].clone();
    }
}

/// Tag a checkpoint payload with the member/step it came from — the
/// `member` field the seats console groups by.
pub(super) fn tag_member(checkpoint: Value, member: &str) -> Value {
    match checkpoint {
        Value::Object(mut object) => {
            object.insert("member".into(), Value::String(member.to_string()));
            Value::Object(object)
        }
        other => json!({"member": member, "value": other}),
    }
}

/// The first abstract definition or tool dialect a compiled `capabilities`
/// section pins that `root` no longer reproduces: its relative source, and
/// whether it is missing or changed. The digest is over the file's raw
/// bytes, exactly as the compile took it. `None` where every pin holds —
/// which a section that consulted nothing trivially does.
pub(super) fn moved_capability_input(compiled: &Value, root: &Path) -> Option<(String, String)> {
    ["definitions", "dialects"]
        .into_iter()
        .filter_map(|records| compiled.get(records)?.as_object())
        .flat_map(Map::values)
        .find_map(|record| {
            let source = record["source"].as_str().unwrap_or_default();
            let problem = match std::fs::read(root.join(source)) {
                Ok(bytes)
                    if record["sha256"] == json!(brokkr_core::canonical::sha256_bytes(&bytes)) =>
                {
                    None
                }
                Ok(_) => Some("has changed since"),
                Err(_) => Some("is missing"),
            };
            Some((source.to_string(), problem?.to_string()))
        })
}

/// The `requires_artifacts` gate's verdict: every failing entry with its
/// class, in table order — the complete list, not first-fail, so one park
/// carries all the evidence. Empty means the gate passes. Entries are
/// strictly static workdir-relative paths, verified verbatim: no
/// substitution, no tokens (`{ } $ < >` are reserved, not assigned), and
/// nothing that could resolve outside the workdir. Every probe error
/// fails closed. This is the only place the gate touches the filesystem.
pub(super) fn artifact_failures(
    workdir: &Path,
    required: &[String],
) -> Vec<(String, &'static str)> {
    let mut failures = Vec::new();
    for entry in required {
        let lexically_valid = !entry.is_empty()
            && !entry.starts_with('/')
            && !entry.contains(['\\', '\0', '{', '}', '$', '<', '>'])
            && !entry
                .split('/')
                .any(|component| component == "." || component == "..");
        let class = if !lexically_valid {
            Some("invalid")
        } else {
            // metadata, not symlink_metadata: the gate asserts presence
            // of content, not provenance — a dangling symlink is missing.
            match std::fs::metadata(workdir.join(entry)) {
                Err(_) => Some("missing"),
                Ok(meta) if !meta.is_file() => Some("not-a-file"),
                Ok(meta) if meta.len() == 0 => Some("empty"),
                Ok(_) => None,
            }
        };
        if let Some(class) = class {
            failures.push((entry.clone(), class));
        }
    }
    failures
}

/// The single producer of the gate's journal-borne evidence string —
/// machine-stable contract, pinned character-exact by spec and proof.
pub(super) fn artifact_problem(rule_id: &str, failures: &[(String, &'static str)]) -> String {
    let list = failures
        .iter()
        .map(|(entry, class)| format!("{class}: {entry}"))
        .collect::<Vec<_>>()
        .join("; ");
    format!("requires_artifacts unmet for rule {rule_id}: {list}")
}

/// Cohesive phase-entry and gate-evidence evaluator (`#288`, decision 0135):
/// builds `phase/entered` payloads with git head tracking and answers
/// decision 0039's docs-only fix check against the run's verified journal.
pub(super) struct PhaseGuard<'a> {
    pub(super) bundle: &'a Bundle,
    pub(super) heads: &'a super::heads::HeadReads,
    pub(super) repo: &'a Path,
}

impl PhaseGuard<'_> {
    /// The payload of `phase/entered`: the phase, and for the protected
    /// phase the repository head it was entered at (decision 0039), so
    /// the phase's own commits can later be told from the ones it judged.
    /// Optional and absent when the operated repository's head cannot be
    /// read, and published as `contracts/phase-entered-head.v1.schema.json`;
    /// `fold` never reads it.
    pub(super) fn phase_entered_payload(&self, phase: &str, state: &RunState) -> Value {
        let case = self
            .bundle
            .seats
            .get(phase)
            .and_then(|seat| seat.body.selected(state.strategy_for(phase)))
            .and_then(|(_, case)| case);
        let local = self.bundle.chain_state.index.local_phase(phase);
        let returning_implement =
            local == phase_name::IMPLEMENT && state.visits.get(phase).copied().unwrap_or(0) > 0;
        let head = (self.bundle.is_protected_phase(phase) || returning_implement)
            .then(|| self.heads.read(self.repo))
            .flatten();
        payloads::into_value(&payloads::PhaseEnteredPayload { phase, case, head })
    }

    /// Decision 0039: whether every commit the protected phase added
    /// between the head it was entered at and `head`, the repository's
    /// head now, lies in the docs class the repository declared AT THAT
    /// ENTRY HEAD. `None` whenever the question has no honest answer —
    /// the phase's latest entry recorded no head or one that is not a
    /// commit id, the same head, nothing committed, a diff git cannot
    /// take, or no class declared at the entry head — and an absent
    /// input never satisfies a rule (decision 0004). A repository whose
    /// head cannot be read never reaches here: the caller records no
    /// head and asks nothing.
    ///
    /// The entry head is the LATEST entry's, taken as recorded: an older
    /// visit's head is never borrowed, because the phase's own commits
    /// are exactly the ones since it was last entered. The head is
    /// checked against the contract's shape before git sees it — the
    /// chain is unkeyed, and a journal row is not an argument list.
    pub(super) fn fixes_docs_only(
        events: &[EventEnvelope],
        repo: &Path,
        phase: &str,
        head: &str,
        boundary: brokkr_hands::hands::HandsBoundary,
    ) -> Option<bool> {
        let entered = events
            .iter()
            .rev()
            .find(|event| {
                event.event_type == EventType::PhaseEntered && event.payload["phase"] == phase
            })?
            .payload["head"]
            .as_str()
            .filter(|entered| is_commit_id(entered))?;
        if entered == head {
            return None;
        }
        decide::docs_only_between(repo, entered, head, boundary)
    }
}

/// The shape `contracts/phase-entered-head.v1.schema.json` promises:
/// forty lowercase hex digits, and nothing that could read as an option.
pub(super) fn is_commit_id(candidate: &str) -> bool {
    candidate.len() == 40
        && candidate
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Where the repository declares its own delivery classes (decision 0038
/// ruling 3) — the same file the contribution gate reads.
const DELIVERY_CLASSES: &str = ".github/delivery-classes.json";

/// The seat scratch root's name in a run state's protected root (#1091 ar14),
/// and in the run-local directory, where admission's floor measures (#430).
pub(crate) const SEAT_SCRATCH: &str = "scratch";

/// Where, in the run-local directory, each seat's result file is written.
pub(crate) const RESULTS: &str = "results";

/// The docs class the repository declared at `head`: `classes.docs.paths`
/// of `.github/delivery-classes.json` as committed there, regular
/// expressions over the repository-relative path. Read from the commit
/// and never from the working tree, for the reason the gate reads the
/// base branch's copy: the tree at ruling is the judged phase's own, and
/// a phase that could widen the class its fixes are judged by has been
/// handed the gate. A change to the class file is then a path like any
/// other, classified by the class it was entered under. Absent at that
/// head, or malformed, means no class — and therefore no answer, never a
/// guess. The patterns are compiled here by the `regex` crate and joined
/// by the gate into jq's; a pattern only one dialect accepts is refused
/// here, and refusal reads as no class.
pub(super) fn docs_class(
    repo: &Path,
    head: &str,
    boundary: brokkr_hands::hands::HandsBoundary,
) -> Option<Vec<regex::Regex>> {
    let trust = match boundary {
        brokkr_hands::hands::HandsBoundary::Namespace => {
            brokkr_hands::hands::GitPinTrust::Namespace
        }
        brokkr_hands::hands::HandsBoundary::Container => {
            brokkr_hands::hands::GitPinTrust::Container
        }
    };
    let pins = brokkr_hands::hands::GitPins::resolve(repo, trust).ok()?;
    let out = brokkr_hands::hands::git_command_for(&pins, trust)
        .args(["cat-file", "blob", &format!("{head}:{DELIVERY_CLASSES}")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let value: Value = serde_json::from_slice(&out.stdout).ok()?;
    value["classes"]["docs"]["paths"]
        .as_array()?
        .iter()
        .map(|pattern| pattern.as_str().and_then(|s| regex::Regex::new(s).ok()))
        .collect()
}

/// The operated repository (#368): the one `--repo` named, else the
/// directory the engine is constructed in. Resolved once, so `workdir()`
/// and every git fact — the ship guards above all — read the same tree
/// instead of the guards switching off when the flag is omitted.
pub(super) fn operated_repo(repo: Option<PathBuf>) -> PathBuf {
    repo.unwrap_or_else(|| std::env::current_dir().expect("cwd"))
}

/// Whether the EFFECT's own span carries the gate-head observation
/// (decision 0041 ruling 4). A gate single seat or an all-gate panel has
/// no inner spans, so the effect is the gate and the effect is watched.
/// A sequence never is: its Gate steps arm and compare at their own
/// ends, and `has_gate` — true of an all-gate sequence too — would
/// otherwise put a second, outer observation into the same one field,
/// an observation nothing compares at the right end and nothing accounts
/// for. One observation per gate step, and nothing outer.
pub(super) fn arms_effect_gate_head(
    body: &ExecutableBody<'_>,
    seat: &Seat,
    strategy: Option<&str>,
) -> bool {
    !matches!(body, ExecutableBody::Sequence { .. })
        && seat.body.selected_is_gate(strategy, seat.has_gate())
}

/// Recover the raw observations carried by the most recent gate defect. The
/// indeterminate reason is an existing string field; the structured copy is
/// attached to `run/parked`, the contract's evidence envelope. Any JSON the
/// marker carries is passed through as it reads, as before the codec; typing
/// it as `MovedHead` would narrow what a journal may hold and awaits a ruling.
pub(super) fn gate_evidence(
    events: &[EventEnvelope],
    decode: fn(&str) -> Option<Result<Value, serde_json::Error>>,
) -> Value {
    events
        .iter()
        .rev()
        .filter(|event| event.event_type == EventType::EffectIndeterminate)
        .find_map(|event| decode(event.payload["reason"].as_str()?).and_then(Result::ok))
        .unwrap_or(json!({}))
}

/// Build the terminal event `(EventType, Value)` when `phase` is a terminal
/// phase of `bundle.machine`, or `None` when the phase dispatches an effect.
pub(super) fn terminal_event_for_phase(
    bundle: &Bundle,
    phase: &str,
    state: &RunState,
) -> Option<(EventType, Value)> {
    if !bundle.machine.terminal.iter().any(|t| t == phase) {
        return None;
    }
    if crate::bundle::sequence::stops_run(&bundle.machine, phase) {
        let reason = state
            .last_decision
            .as_ref()
            .and_then(|d| d.rule_id.present())
            .map(|r| format!("hard stop ruled by {r}"))
            .unwrap_or_else(|| "stopped".to_string());
        Some((EventType::RunStopped, payloads::run_stopped(&reason)))
    } else {
        Some((EventType::RunCompleted, payloads::run_completed()))
    }
}

/// Build the typed `effect/requested` payload with the replay-selected key.
pub(super) fn effect_request_payload(
    effect_id: &str,
    phase: &str,
    idempotency_key: String,
    input: &Value,
    gate_read: Option<brokkr_core::gate_read::GateReadRecord>,
) -> Value {
    let digest = brokkr_core::canonical::sha256_hex(input);
    payloads::into_value(&payloads::EffectRequestedPayload {
        effect_id,
        phase,
        seat: phase,
        idempotency_key,
        input_digest: digest,
        gate_read,
    })
}
