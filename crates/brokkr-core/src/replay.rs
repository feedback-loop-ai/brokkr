//! Pure effect replay-safety types and decision rules (decision 0006's
//! 2026-10-11 addendum, accepted 2026-10-12, #434; decision 0140).
//!
//! Process termination proves only that a local process tree ended
//! (`Cleanup::Settled`); it proves nothing about external side effects.
//! This module holds the closed vocabulary for:
//! - [`ReplayMode`]: the operator's pinned declaration (`none` or `deduplicates`);
//! - [`WorktreeReach`] and [`ReachGap`]: whether a pinned run manifest proves
//!   that a site's reach is confined to its worktree (boxed hands, network off,
//!   no writable host binds, and no held capability of class `writes`);
//! - [`ReplayBasis`]: the typed evidence journaled under `replay`
//!   (`contracts/effect-replay.v1.schema.json`) for every automatic retry and
//!   replay-safety park;
//! - [`classify_terminal`]: the pure decision function mapping an attempt's
//!   observed facts onto [`ReplayDecision`].

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::realms::{Boundary, BOUNDARIES};

/// The closed template placeholder an `exec` command declared `deduplicates`
/// must name so the `exec` driver can pass the effect's stable identity
/// (decision 0006's 2026-10-11 addendum, ruling 4).
pub const IDEMPOTENCY_KEY_PLACEHOLDER: &str = "{idempotency_key}";

/// Closed replay-safety declaration on a compiled site (decision 0006's
/// 2026-10-11 addendum, rulings 3 and 4; decision 0140).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayMode {
    /// Default: uncertain ends park for the operator; no automatic replay of
    /// unknown side effects.
    #[default]
    None,
    /// Operator declares that the single-body `exec` command deduplicates on
    /// `{idempotency_key}` and reconciles to the committed outcome on retry.
    Deduplicates,
}

impl ReplayMode {
    /// Wire and manifest spelling of this replay mode.
    pub const fn as_str(self) -> &'static str {
        match self {
            ReplayMode::None => "none",
            ReplayMode::Deduplicates => "deduplicates",
        }
    }

    /// Parse a closed replay mode word, refusing any unknown value.
    pub fn parse(word: &str) -> Result<Self, ReplayModeError> {
        match word {
            "none" => Ok(ReplayMode::None),
            "deduplicates" => Ok(ReplayMode::Deduplicates),
            other => Err(ReplayModeError::Unknown(other.to_string())),
        }
    }

    /// Whether this declaration authorizes deduplicated replay on uncertain ends.
    pub const fn is_deduplicating(self) -> bool {
        matches!(self, ReplayMode::Deduplicates)
    }
}

/// Refusal when reading a `replay` declaration value.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReplayModeError {
    #[error("replay must be a string (`none` or `deduplicates`)")]
    NotAString,
    #[error("unknown replay declaration '{0}'; expected `none` or `deduplicates`")]
    Unknown(String),
}

/// Why a site's reach cannot be proven confined to its worktree (decision
/// 0006's 2026-10-11 addendum, ruling 2 partial-side-effect row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReachGap {
    #[error("seat has no boxed hands in the pinned manifest")]
    Unboxed,
    #[error("pinned boundary '{boundary}' is not a boxed boundary")]
    UnboxedBoundary { boundary: String },
    #[error("seat has network enabled in its pinned hands")]
    NetworkOn,
    #[error("seat has an egress policy in its pinned manifest")]
    EgressPolicy,
    #[error("seat mounts writable host bind '{path}' in its pinned hands")]
    WritableBind { path: String },
    #[error("seat holds capability '{capability}' of class `writes`")]
    WritesCapability { capability: String },
    #[error("seat's pinned hands record is unreadable")]
    UnreadableHands,
    #[error("seat's pinned boundary is missing or unreadable")]
    UnreadableBoundary,
    #[error("seat's pinned capabilities record is missing or unreadable")]
    UnreadableCapabilities,
    #[error("run's pinned manifest is missing or unreadable")]
    UnreadableManifest,
}

/// What the pinned run manifest proves about a site's reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeReach {
    /// Boxed hands (`namespace`, `seatbelt`, or `container`), `network: false`,
    /// no egress policy, no writable host binds (`ro`/`overlay` only), and no held capability of
    /// class `writes`.
    WorktreeOnly,
    /// Reach is not proven confined to the worktree; automatic retry of a
    /// post-acceptance failure could repeat external side effects.
    BeyondWorktree(ReachGap),
}

/// The non-admitted outcome carried inside [`ReplayBasis::DeduplicatedReplay`]
/// (`contracts/effect-replay.v1.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceivedOutcome {
    pub status: ReceivedStatus,
    pub reason: String,
}

/// Closed status tag (`"indeterminate"` or `"refused"`) on [`ReceivedOutcome`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceivedStatus {
    /// Driver ended without a receipt (timeout/deadline kill or lost result).
    Indeterminate,
    /// Driver returned a succeeded result that the engine refused.
    Refused,
}

impl ReceivedOutcome {
    /// Construct an indeterminate receipt from its reason text.
    pub fn indeterminate(reason: impl Into<String>) -> Self {
        Self {
            status: ReceivedStatus::Indeterminate,
            reason: reason.into(),
        }
    }

    /// Construct an engine-refused receipt from its refusal text.
    pub fn refused(reason: impl Into<String>) -> Self {
        Self {
            status: ReceivedStatus::Refused,
            reason: reason.into(),
        }
    }
}

/// Typed replay-safety basis journaled under `replay`
/// (`contracts/effect-replay.v1.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "basis", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplayBasis {
    /// No executor began work (spawn failure, handshake error before `start`,
    /// or classified pre-session refusal before `accepted`).
    PreSessionRefusal,
    /// Executor reported failure after `accepted`, and the pinned manifest
    /// proves every executed site's reach is confined to its worktree.
    WorktreeOnlyFailure,
    /// Uncertain end or engine-refused succeeded result converted to retryable
    /// `effect/failed` under a pinned `deduplicates` declaration with settled
    /// cleanup and exact `accepted` identity echo.
    DeduplicatedReplay {
        declaration: ReplayMode,
        idempotency_key: String,
        delivering_attempt_id: String,
        received: ReceivedOutcome,
    },
    /// Declared `deduplicates` attempt succeeded with its identity echoed in
    /// `accepted`.
    DeduplicatedSucceeded {
        declaration: ReplayMode,
        idempotency_key: String,
        delivering_attempt_id: String,
    },
    /// Uncertain end parked because no pinned `deduplicates` declaration
    /// authorizes automatic retry.
    UncertainOutcomeUndeclared,
    /// Uncertain end on a `deduplicates` site parked because `accepted` did
    /// not echo the effect's exact `idempotency_key`.
    IdentityNotDelivered {
        declaration: ReplayMode,
        expected_idempotency_key: String,
    },
    /// Uncertain end parked because a decision 0079 transport limit was
    /// exceeded (always parks, even on a `deduplicates` site).
    TransportLimitExceeded,
    /// Attempt parked because local process-tree cleanup did not settle
    /// (#403; always parks, checked before any replay declaration).
    CleanupUnresolved,
    /// Executor reported failure after beginning work on a site whose pinned
    /// reach is not proven confined to its worktree.
    PartialSideEffectBeyondWorktree { gap: ReachGap },
}

/// Refusal when reading a `replay` payload extension (`effect-replay/v1`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReplayEvidenceError {
    #[error("replay evidence is malformed: {0}")]
    Malformed(String),
    #[error("replay evidence `declaration` must be `deduplicates`")]
    WrongDeclaration,
    #[error("replay evidence field `{0}` must be non-empty")]
    EmptyField(&'static str),
}

impl ReplayBasis {
    /// Read the optional `replay` extension object from an event payload
    /// (`contracts/effect-replay.v1.schema.json`).
    pub fn read(payload: &Value) -> Result<Option<Self>, ReplayEvidenceError> {
        let Some(raw) = payload.get("replay") else {
            return Ok(None);
        };
        let basis: Self = serde_json::from_value(raw.clone())
            .map_err(|err| ReplayEvidenceError::Malformed(err.to_string()))?;
        basis.validate()?;
        Ok(Some(basis))
    }

    fn validate(&self) -> Result<(), ReplayEvidenceError> {
        match self {
            ReplayBasis::DeduplicatedReplay {
                declaration,
                idempotency_key,
                delivering_attempt_id,
                received,
            } => {
                require_deduplicates(*declaration)?;
                require_non_empty("idempotency_key", idempotency_key)?;
                require_non_empty("delivering_attempt_id", delivering_attempt_id)?;
                require_non_empty("received.reason", &received.reason)
            }
            ReplayBasis::DeduplicatedSucceeded {
                declaration,
                idempotency_key,
                delivering_attempt_id,
            } => {
                require_deduplicates(*declaration)?;
                require_non_empty("idempotency_key", idempotency_key)?;
                require_non_empty("delivering_attempt_id", delivering_attempt_id)
            }
            ReplayBasis::IdentityNotDelivered {
                declaration,
                expected_idempotency_key,
            } => {
                require_deduplicates(*declaration)?;
                require_non_empty("expected_idempotency_key", expected_idempotency_key)
            }
            ReplayBasis::PartialSideEffectBeyondWorktree { gap } => validate_gap(gap),
            ReplayBasis::PreSessionRefusal
            | ReplayBasis::WorktreeOnlyFailure
            | ReplayBasis::UncertainOutcomeUndeclared
            | ReplayBasis::TransportLimitExceeded
            | ReplayBasis::CleanupUnresolved => Ok(()),
        }
    }
}

fn require_deduplicates(mode: ReplayMode) -> Result<(), ReplayEvidenceError> {
    if mode.is_deduplicating() {
        Ok(())
    } else {
        Err(ReplayEvidenceError::WrongDeclaration)
    }
}

fn require_non_empty(field: &'static str, value: &str) -> Result<(), ReplayEvidenceError> {
    if value.is_empty() {
        Err(ReplayEvidenceError::EmptyField(field))
    } else {
        Ok(())
    }
}

fn validate_gap(gap: &ReachGap) -> Result<(), ReplayEvidenceError> {
    match gap {
        ReachGap::UnboxedBoundary { boundary } => require_non_empty("gap.boundary", boundary),
        ReachGap::WritableBind { path } => require_non_empty("gap.path", path),
        ReachGap::WritesCapability { capability } => {
            require_non_empty("gap.capability", capability)
        }
        ReachGap::Unboxed
        | ReachGap::NetworkOn
        | ReachGap::EgressPolicy
        | ReachGap::UnreadableHands
        | ReachGap::UnreadableBoundary
        | ReachGap::UnreadableCapabilities
        | ReachGap::UnreadableManifest => Ok(()),
    }
}

/// Read the pinned replay declaration for `site_label` from a run's pinned
/// manifest (`run/started.payload["manifest"]`). Missing, unreadable, or
/// unknown entries always fail closed to [`ReplayMode::None`].
pub fn read_replay_declaration(manifest: Option<&Value>, site_label: &str) -> ReplayMode {
    let Some(word) = manifest
        .and_then(|m| m.get("replay"))
        .and_then(Value::as_object)
        .and_then(|map| map.get(site_label))
        .and_then(Value::as_str)
    else {
        return ReplayMode::None;
    };
    match ReplayMode::parse(word) {
        Ok(mode) => mode,
        Err(_) => ReplayMode::None,
    }
}

/// Read whether `site_label`'s reach is proven confined to its worktree from
/// the run's pinned manifest (decision 0006's 2026-10-11 addendum, ruling 2).
///
/// Each required fact must hold; missing or malformed evidence fails closed to
/// [`WorktreeReach::BeyondWorktree`].
pub fn read_worktree_reach(manifest: Option<&Value>, site_label: &str) -> WorktreeReach {
    let Some(manifest) = manifest.and_then(Value::as_object) else {
        return WorktreeReach::BeyondWorktree(ReachGap::UnreadableManifest);
    };
    if let Err(gap) =
        check_hands(manifest, site_label).and_then(|()| check_egress(manifest, site_label))
    {
        return WorktreeReach::BeyondWorktree(gap);
    }
    if let Err(gap) = check_boundary(manifest, site_label) {
        return WorktreeReach::BeyondWorktree(gap);
    }
    if let Err(gap) = check_capabilities(manifest, site_label) {
        return WorktreeReach::BeyondWorktree(gap);
    }
    WorktreeReach::WorktreeOnly
}

fn check_egress(
    manifest: &serde_json::Map<String, Value>,
    site_label: &str,
) -> Result<(), ReachGap> {
    let Some(pins) = manifest.get(crate::egress::MANIFEST_FIELD) else {
        return Ok(());
    };
    let pins = pins.as_object().ok_or(ReachGap::UnreadableManifest)?;
    if pins.contains_key(site_label) {
        return Err(ReachGap::EgressPolicy);
    }
    Ok(())
}

fn check_hands(
    manifest: &serde_json::Map<String, Value>,
    site_label: &str,
) -> Result<(), ReachGap> {
    let Some(hands) = manifest.get("hands") else {
        return Err(ReachGap::Unboxed);
    };
    let Some(hands_map) = hands.as_object() else {
        return Err(ReachGap::UnreadableHands);
    };
    let Some(entry) = hands_map.get(site_label) else {
        return Err(ReachGap::Unboxed);
    };
    let Some(spec) = entry.as_object() else {
        return Err(ReachGap::UnreadableHands);
    };
    match spec.get("network").and_then(Value::as_bool) {
        Some(false) => check_binds(spec),
        Some(true) => Err(ReachGap::NetworkOn),
        None => Err(ReachGap::UnreadableHands),
    }
}

fn check_binds(spec: &serde_json::Map<String, Value>) -> Result<(), ReachGap> {
    let Some(binds) = spec.get("binds").and_then(Value::as_array) else {
        return Err(ReachGap::UnreadableHands);
    };
    for bind in binds {
        let Some(entry) = bind.as_object() else {
            return Err(ReachGap::UnreadableHands);
        };
        let Some(path) = entry
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        else {
            return Err(ReachGap::UnreadableHands);
        };
        match entry.get("mode").and_then(Value::as_str) {
            Some("ro" | "overlay") => {}
            Some("rw") => {
                return Err(ReachGap::WritableBind {
                    path: path.to_string(),
                });
            }
            _ => return Err(ReachGap::UnreadableHands),
        }
    }
    Ok(())
}

fn check_boundary(
    manifest: &serde_json::Map<String, Value>,
    site_label: &str,
) -> Result<(), ReachGap> {
    let Some(word) = manifest
        .get("boundary")
        .and_then(Value::as_object)
        .and_then(|map| map.get(site_label))
        .and_then(Value::as_str)
    else {
        return Err(ReachGap::UnreadableBoundary);
    };
    match BOUNDARIES.into_iter().find(|b| b.word() == word) {
        Some(Boundary::Namespace | Boundary::Seatbelt | Boundary::Container) => Ok(()),
        Some(Boundary::Open | Boundary::Harness) => Err(ReachGap::UnboxedBoundary {
            boundary: word.to_string(),
        }),
        None => Err(ReachGap::UnreadableBoundary),
    }
}

fn check_capabilities(
    manifest: &serde_json::Map<String, Value>,
    site_label: &str,
) -> Result<(), ReachGap> {
    let Some(sites) = manifest
        .get("capabilities")
        .and_then(Value::as_object)
        .and_then(|caps| caps.get("sites"))
        .and_then(Value::as_object)
    else {
        return Err(ReachGap::UnreadableCapabilities);
    };
    let Some(site_entry) = sites.get(site_label) else {
        return Ok(());
    };
    let Some(candidates) = site_entry
        .as_object()
        .and_then(|site| site.get("candidates"))
        .and_then(Value::as_array)
    else {
        return Err(ReachGap::UnreadableCapabilities);
    };
    for candidate in candidates {
        check_candidate_holdings(candidate)?;
    }
    Ok(())
}

fn check_candidate_holdings(candidate: &Value) -> Result<(), ReachGap> {
    let Some(held) = candidate
        .as_object()
        .and_then(|c| c.get("held"))
        .and_then(Value::as_object)
    else {
        return Err(ReachGap::UnreadableCapabilities);
    };
    for (name, holding) in held {
        let Some(classes) = holding
            .as_object()
            .and_then(|h| h.get("classes"))
            .and_then(Value::as_array)
        else {
            return Err(ReachGap::UnreadableCapabilities);
        };
        for class in classes {
            let Some(word) = class.as_str() else {
                return Err(ReachGap::UnreadableCapabilities);
            };
            if word == "writes" {
                return Err(ReachGap::WritesCapability {
                    capability: name.clone(),
                });
            }
        }
    }
    Ok(())
}

/// Terminal outcome kind fed into [`classify_terminal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalInput {
    /// Executor reported its own failure (nonzero exit or `result: failed`).
    Failed { error: String },
    /// Executor returned a succeeded result that the engine refused.
    Refused { reason: String },
    /// Uncertain end (timeout/deadline kill or lost result after acceptance).
    Indeterminate { reason: String },
}

/// Typed facts observed for one attempt, passed into [`classify_terminal`].
#[derive(Debug, Clone)]
pub struct AttemptReplayContext<'a> {
    pub declaration: ReplayMode,
    pub idempotency_key: Option<&'a str>,
    pub attempt_id: &'a str,
    pub cleanup_settled: bool,
    pub accepted_idempotency_key: Option<&'a str>,
    pub start_failure: bool,
    pub transport_limit_exceeded: bool,
    pub reach: WorktreeReach,
}

/// The engine's replay-safety ruling on a non-succeeded terminal attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayDecision {
    /// Journal `effect/failed` (eligible for bounded automatic retry).
    RetryableFailed { error: String, basis: ReplayBasis },
    /// Journal `effect/indeterminate` (parks for operator judgment).
    ParkIndeterminate { reason: String, basis: ReplayBasis },
}

/// Pure replay-safety classifier implementing the ruled retry matrix of
/// decision 0006's 2026-10-11 addendum (rulings 2, 4, and 5) and
/// decision 0140.
pub fn classify_terminal(ctx: &AttemptReplayContext<'_>, outcome: TerminalInput) -> ReplayDecision {
    // Ruling 5: settled cleanup is read BEFORE any declaration or outcome.
    if !ctx.cleanup_settled {
        let reason = match outcome {
            TerminalInput::Indeterminate { reason } | TerminalInput::Refused { reason } => reason,
            TerminalInput::Failed { error } => error,
        };
        return ReplayDecision::ParkIndeterminate {
            reason,
            basis: ReplayBasis::CleanupUnresolved,
        };
    }

    match outcome {
        TerminalInput::Failed { error } => classify_failed(ctx, error),
        TerminalInput::Refused { reason } => classify_refused(ctx, reason),
        TerminalInput::Indeterminate { reason } => classify_indeterminate(ctx, reason),
    }
}

fn park_beyond_worktree(reason: &str, gap: &ReachGap) -> ReplayDecision {
    ReplayDecision::ParkIndeterminate {
        reason: format!(
            "{reason}; seat reach is not proven to be its worktree ({gap}), \
             so automatic retry is refused to avoid repeating external side effects"
        ),
        basis: ReplayBasis::PartialSideEffectBeyondWorktree { gap: gap.clone() },
    }
}

fn classify_failed(ctx: &AttemptReplayContext<'_>, error: String) -> ReplayDecision {
    if ctx.start_failure {
        return ReplayDecision::RetryableFailed {
            error,
            basis: ReplayBasis::PreSessionRefusal,
        };
    }
    match &ctx.reach {
        WorktreeReach::WorktreeOnly => ReplayDecision::RetryableFailed {
            error,
            basis: ReplayBasis::WorktreeOnlyFailure,
        },
        WorktreeReach::BeyondWorktree(gap) => park_beyond_worktree(&error, gap),
    }
}

fn classify_refused(ctx: &AttemptReplayContext<'_>, reason: String) -> ReplayDecision {
    match &ctx.reach {
        WorktreeReach::WorktreeOnly => ReplayDecision::RetryableFailed {
            error: reason,
            basis: ReplayBasis::WorktreeOnlyFailure,
        },
        WorktreeReach::BeyondWorktree(gap) if ctx.declaration.is_deduplicating() => {
            classify_deduplicated(
                ctx,
                reason,
                ReceivedStatus::Refused,
                ReplayBasis::PartialSideEffectBeyondWorktree { gap: gap.clone() },
            )
        }
        WorktreeReach::BeyondWorktree(gap) => park_beyond_worktree(&reason, gap),
    }
}

fn classify_indeterminate(ctx: &AttemptReplayContext<'_>, reason: String) -> ReplayDecision {
    // Decision 0079 ruling 3 stands over deduplication.
    if ctx.transport_limit_exceeded {
        return ReplayDecision::ParkIndeterminate {
            reason,
            basis: ReplayBasis::TransportLimitExceeded,
        };
    }
    if !ctx.declaration.is_deduplicating() {
        return ReplayDecision::ParkIndeterminate {
            reason,
            basis: ReplayBasis::UncertainOutcomeUndeclared,
        };
    }
    classify_deduplicated(
        ctx,
        reason,
        ReceivedStatus::Indeterminate,
        ReplayBasis::UncertainOutcomeUndeclared,
    )
}

fn classify_deduplicated(
    ctx: &AttemptReplayContext<'_>,
    reason: String,
    status: ReceivedStatus,
    missing_key_basis: ReplayBasis,
) -> ReplayDecision {
    // Decision 0079 ruling 3 stands over deduplication.
    if ctx.transport_limit_exceeded {
        return ReplayDecision::ParkIndeterminate {
            reason,
            basis: ReplayBasis::TransportLimitExceeded,
        };
    }
    let Some(expected) = ctx.idempotency_key.filter(|key| !key.is_empty()) else {
        return ReplayDecision::ParkIndeterminate {
            reason: format!(
                "{reason}; effect carries no idempotency key, so deduplicated retry is refused"
            ),
            basis: missing_key_basis,
        };
    };
    if ctx.accepted_idempotency_key == Some(expected) {
        return ReplayDecision::RetryableFailed {
            error: reason.clone(),
            basis: ReplayBasis::DeduplicatedReplay {
                declaration: ReplayMode::Deduplicates,
                idempotency_key: expected.to_string(),
                delivering_attempt_id: ctx.attempt_id.to_string(),
                received: ReceivedOutcome { status, reason },
            },
        };
    }
    ReplayDecision::ParkIndeterminate {
        reason: format!(
            "{reason}; driver accepted did not echo effect idempotency key '{expected}', \
             so deduplicated retry is refused"
        ),
        basis: ReplayBasis::IdentityNotDelivered {
            declaration: ReplayMode::Deduplicates,
            expected_idempotency_key: expected.to_string(),
        },
    }
}

#[cfg(test)]
mod tests;
