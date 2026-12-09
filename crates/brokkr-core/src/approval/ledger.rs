//! Pure fold and fail-closed verification for digest-bound, single-use
//! operator approvals (proposed decision 0147, #1608).
//!
//! Zero I/O and zero wall-clock reads: callers pass `now` explicitly.

use std::collections::{BTreeMap, BTreeSet};

use crate::envelope::EventEnvelope;

use super::record::{
    read_event, ApprovalConsumption, ApprovalGrant, ApprovalRecord, ApprovalRejection,
    ApprovalRevocation,
};
use super::types::parse_rfc3339_nanos;
use super::{ApprovalId, ApprovalRefusal, ApprovalScope, ScopeField};

/// Validated expiry pair stored on an [`ApprovalEntry`], preventing duplicate
/// timestamp parsing and keeping every branch reachable.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedExpiry {
    text: String,
    nanos: i128,
}

/// Lifecycle state stored inside [`ApprovalEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLifecycle {
    Granted,
    Revoked { revoker_id: String, reason: String },
    Consumed { consumed_at: String, phase: String },
    Rejected { reason: String },
}

/// One folded grant or rejection entry in [`ApprovalLedger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalEntry {
    pub approval_id: ApprovalId,
    pub scope: ApprovalScope,
    pub approver: super::ApproverIdentity,
    expiry: Option<ParsedExpiry>,
    pub recorded_seq: u64,
    pub lifecycle: EntryLifecycle,
}

impl ApprovalEntry {
    /// The RFC 3339 expiry timestamp of this grant, if any.
    pub fn expires_at(&self) -> Option<&str> {
        self.expiry.as_ref().map(|expiry| expiry.text.as_str())
    }

    /// Evaluate this entry's status against an optional current scope and
    /// optional pre-parsed UTC nanosecond timestamp.
    pub fn evaluate_status(
        &self,
        expected: Option<&ApprovalScope>,
        now_nanos: Option<i128>,
    ) -> ApprovalStatus {
        evaluate_entry_status(self, expected, now_nanos)
    }
}

/// Evaluated status of a recorded approval against an optional current scope
/// and explicit clock instant `now`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalStatus {
    Active,
    Consumed {
        consumed_at: String,
        phase: String,
    },
    Revoked {
        revoker_id: String,
        reason: String,
    },
    Rejected {
        reason: String,
    },
    Expired {
        expires_at: String,
    },
    Invalidated {
        field: ScopeField,
        expected: String,
        found: String,
    },
}

/// Satisfied distinct-approver quorum ready for single-use consumption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuorumMet {
    pub selected_approval_ids: Vec<ApprovalId>,
}

/// Pure, append-only approval ledger folded from [`ApprovalRecord`] entries or
/// journal [`EventEnvelope`] slices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalLedger {
    entries: Vec<ApprovalEntry>,
    index: BTreeMap<ApprovalId, usize>,
}

impl ApprovalLedger {
    /// Create an empty [`ApprovalLedger`].
    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Fold an iterator of [`ApprovalRecord`] values in order.
    #[cfg(test)]
    pub(super) fn fold_records(
        records: impl IntoIterator<Item = ApprovalRecord>,
    ) -> Result<Self, ApprovalRefusal> {
        let mut ledger = Self::default();
        for record in records {
            ledger.apply(record, 0)?;
        }
        Ok(ledger)
    }

    /// Fold every `command: "approval"` record carried in a journal slice,
    /// preserving the valid prefix and returning the first `(seq, error)` if a
    /// record is malformed or violates ledger invariants.
    pub fn fold_events_with_prefix(
        events: &[EventEnvelope],
    ) -> (Self, Option<(u64, ApprovalRefusal)>) {
        let mut ledger = Self::default();
        for event in events {
            if let Some(parsed) = read_event(event) {
                let applied = parsed.and_then(|record| ledger.apply(record, event.seq));
                if let Err(err) = applied {
                    return (ledger, Some((event.seq, err)));
                }
            }
        }
        (ledger, None)
    }

    /// Fold every `command: "approval"` record carried in a journal slice.
    pub fn fold_events(events: &[EventEnvelope]) -> Result<Self, ApprovalRefusal> {
        let (ledger, error) = Self::fold_events_with_prefix(events);
        match error {
            Some((_, err)) => Err(err),
            None => Ok(ledger),
        }
    }

    /// Apply one [`ApprovalRecord`] to this ledger.
    fn apply(&mut self, record: ApprovalRecord, seq: u64) -> Result<(), ApprovalRefusal> {
        match record {
            ApprovalRecord::Grant(grant) => self.record_grant(grant, seq),
            ApprovalRecord::Reject(rejection) => self.record_reject(rejection, seq),
            ApprovalRecord::Revoke(revocation) => self.record_revoke(revocation, seq),
            ApprovalRecord::Consume(consumption) => self.record_consume(consumption, seq),
        }
    }

    /// Record a new approval grant. Refuses duplicate `approval_id`s.
    pub fn record_grant(&mut self, grant: ApprovalGrant, seq: u64) -> Result<(), ApprovalRefusal> {
        let expiry = grant
            .validate_and_parse_expiry()?
            .zip(grant.expires_at)
            .map(|(nanos, text)| ParsedExpiry { text, nanos });
        self.ensure_unused_id(&grant.approval_id)?;
        let position = self.entries.len();
        self.index.insert(grant.approval_id.clone(), position);
        self.entries.push(ApprovalEntry {
            approval_id: grant.approval_id,
            scope: grant.scope,
            approver: grant.approver,
            expiry,
            recorded_seq: seq,
            lifecycle: EntryLifecycle::Granted,
        });
        Ok(())
    }

    /// Record an explicit rejection against an [`ApprovalScope`].
    pub fn record_reject(
        &mut self,
        rejection: ApprovalRejection,
        seq: u64,
    ) -> Result<(), ApprovalRefusal> {
        rejection.validate()?;
        self.ensure_unused_id(&rejection.approval_id)?;
        let position = self.entries.len();
        self.index.insert(rejection.approval_id.clone(), position);
        self.entries.push(ApprovalEntry {
            approval_id: rejection.approval_id,
            scope: rejection.scope,
            approver: rejection.approver,
            expiry: None,
            recorded_seq: seq,
            lifecycle: EntryLifecycle::Rejected {
                reason: rejection.reason,
            },
        });
        Ok(())
    }

    /// Revoke an existing unconsumed grant.
    pub fn record_revoke(
        &mut self,
        revocation: ApprovalRevocation,
        _seq: u64,
    ) -> Result<(), ApprovalRefusal> {
        revocation.validate()?;
        let idx = self.entry_index(&revocation.approval_id)?;
        let entry = &mut self.entries[idx];
        match &entry.lifecycle {
            EntryLifecycle::Granted => {
                entry.lifecycle = EntryLifecycle::Revoked {
                    revoker_id: revocation.approver.approver_id,
                    reason: revocation.reason,
                };
                Ok(())
            }
            EntryLifecycle::Revoked { .. } => Err(ApprovalRefusal::AlreadyRevoked {
                approval_id: revocation.approval_id,
            }),
            EntryLifecycle::Consumed { .. } => Err(ApprovalRefusal::AlreadyConsumed {
                approval_id: revocation.approval_id,
            }),
            EntryLifecycle::Rejected { .. } => Err(ApprovalRefusal::Rejected {
                approval_id: revocation.approval_id,
            }),
        }
    }

    /// Consume a single granted approval against its exact expected scope at
    /// `consumption.consumed_at`. Enforces single-use, revocation, scope
    /// equality, explicit scope rejection, and strict `now >= expires_at` expiry.
    pub fn record_consume(
        &mut self,
        consumption: ApprovalConsumption,
        _seq: u64,
    ) -> Result<(), ApprovalRefusal> {
        let now_nanos = consumption.validate_and_parse_consumed_at()?;
        let idx = self.entry_index(&consumption.approval_id)?;
        let entry = &self.entries[idx];
        check_consumable_lifecycle(&consumption.approval_id, &entry.lifecycle)?;
        if let Some((field, expected, found)) = entry.scope.mismatch(&consumption.scope) {
            return Err(ApprovalRefusal::ScopeMismatch {
                approval_id: consumption.approval_id,
                field,
                expected,
                found,
            });
        }
        if let Some(expiry) = &entry.expiry {
            if now_nanos >= expiry.nanos {
                return Err(ApprovalRefusal::Expired {
                    approval_id: consumption.approval_id,
                    expires_at: expiry.text.clone(),
                    now: consumption.consumed_at,
                });
            }
        }
        if let Some(rejected) = self.find_scope_rejection(&consumption.scope) {
            return Err(rejected);
        }
        self.entries[idx].lifecycle = EntryLifecycle::Consumed {
            consumed_at: consumption.consumed_at,
            phase: consumption.phase,
        };
        Ok(())
    }

    /// All recorded grant and rejection entries in journal order.
    pub fn entries(&self) -> &[ApprovalEntry] {
        &self.entries
    }

    /// Look up one entry by [`ApprovalId`].
    pub fn get(&self, approval_id: &ApprovalId) -> Option<&ApprovalEntry> {
        self.index.get(approval_id).map(|&idx| &self.entries[idx])
    }

    /// Evaluate the current status of a recorded entry against an optional
    /// current scope and optional clock instant `now`.
    #[cfg(test)]
    pub(super) fn status_of(
        &self,
        approval_id: &ApprovalId,
        expected: Option<&ApprovalScope>,
        now: Option<&str>,
    ) -> Result<ApprovalStatus, ApprovalRefusal> {
        let entry = self
            .get(approval_id)
            .ok_or_else(|| ApprovalRefusal::UnknownApprovalId {
                approval_id: approval_id.clone(),
            })?;
        let now_nanos = now
            .map(|stamp| parse_rfc3339_nanos("now", stamp))
            .transpose()?;
        Ok(evaluate_entry_status(entry, expected, now_nanos))
    }

    /// Verify that at least `required` distinct approvers hold active,
    /// unexpired approvals matching `expected` on every field, and that no
    /// operator has explicitly rejected `expected`.
    pub fn evaluate_quorum(
        &self,
        expected: &ApprovalScope,
        required: u32,
        now: &str,
    ) -> Result<QuorumMet, ApprovalRefusal> {
        expected.validate()?;
        if required == 0 {
            return Err(ApprovalRefusal::InvalidQuorum { required: 0 });
        }
        let now_nanos = parse_rfc3339_nanos("now", now)?;
        if let Some(rejected) = self.find_scope_rejection(expected) {
            return Err(rejected);
        }
        let mut seen_approvers: BTreeSet<String> = BTreeSet::new();
        let mut selected_approval_ids = Vec::new();
        let mut valid_distinct = 0u32;
        for entry in &self.entries {
            if !is_active_for_scope(entry, expected, now_nanos) {
                continue;
            }
            if seen_approvers.insert(entry.approver.canonical_id()) {
                valid_distinct += 1;
                if valid_distinct <= required {
                    selected_approval_ids.push(entry.approval_id.clone());
                }
            }
        }
        if valid_distinct < required {
            return Err(ApprovalRefusal::QuorumNotMet {
                required,
                valid_distinct,
                expected: Box::new(expected.clone()),
            });
        }
        Ok(QuorumMet {
            selected_approval_ids,
        })
    }

    /// Evaluate quorum and consume the selected approval IDs atomically on
    /// this ledger, returning the [`ApprovalConsumption`] records to journal.
    pub fn consume_quorum(
        &mut self,
        expected: &ApprovalScope,
        required: u32,
        now: &str,
        phase: &str,
        note: Option<String>,
    ) -> Result<Vec<ApprovalConsumption>, ApprovalRefusal> {
        let quorum = self.evaluate_quorum(expected, required, now)?;
        let mut consumptions = Vec::with_capacity(quorum.selected_approval_ids.len());
        for approval_id in quorum.selected_approval_ids {
            let consumption = ApprovalConsumption {
                approval_id,
                scope: expected.clone(),
                consumed_at: now.to_string(),
                phase: phase.to_string(),
                note: note.clone(),
            };
            self.record_consume(consumption.clone(), 0)?;
            consumptions.push(consumption);
        }
        Ok(consumptions)
    }

    fn ensure_unused_id(&self, approval_id: &ApprovalId) -> Result<(), ApprovalRefusal> {
        if self.index.contains_key(approval_id) {
            return Err(ApprovalRefusal::DuplicateApprovalId {
                approval_id: approval_id.clone(),
            });
        }
        Ok(())
    }

    fn entry_index(&self, approval_id: &ApprovalId) -> Result<usize, ApprovalRefusal> {
        self.index
            .get(approval_id)
            .copied()
            .ok_or_else(|| ApprovalRefusal::UnknownApprovalId {
                approval_id: approval_id.clone(),
            })
    }

    fn find_scope_rejection(&self, expected: &ApprovalScope) -> Option<ApprovalRefusal> {
        for entry in &self.entries {
            if let EntryLifecycle::Rejected { reason } = &entry.lifecycle {
                if entry.scope.mismatch(expected).is_none() {
                    return Some(ApprovalRefusal::ScopeRejected {
                        approval_id: entry.approval_id.clone(),
                        approver_id: entry.approver.approver_id.clone(),
                        reason: reason.clone(),
                    });
                }
            }
        }
        None
    }
}

fn check_consumable_lifecycle(
    approval_id: &ApprovalId,
    lifecycle: &EntryLifecycle,
) -> Result<(), ApprovalRefusal> {
    match lifecycle {
        EntryLifecycle::Granted => Ok(()),
        EntryLifecycle::Consumed { .. } => Err(ApprovalRefusal::AlreadyConsumed {
            approval_id: approval_id.clone(),
        }),
        EntryLifecycle::Revoked { .. } => Err(ApprovalRefusal::Revoked {
            approval_id: approval_id.clone(),
        }),
        EntryLifecycle::Rejected { .. } => Err(ApprovalRefusal::Rejected {
            approval_id: approval_id.clone(),
        }),
    }
}

fn evaluate_entry_status(
    entry: &ApprovalEntry,
    expected: Option<&ApprovalScope>,
    now_nanos: Option<i128>,
) -> ApprovalStatus {
    match &entry.lifecycle {
        EntryLifecycle::Consumed {
            consumed_at, phase, ..
        } => ApprovalStatus::Consumed {
            consumed_at: consumed_at.clone(),
            phase: phase.clone(),
        },
        EntryLifecycle::Revoked {
            revoker_id, reason, ..
        } => ApprovalStatus::Revoked {
            revoker_id: revoker_id.clone(),
            reason: reason.clone(),
        },
        EntryLifecycle::Rejected { reason } => ApprovalStatus::Rejected {
            reason: reason.clone(),
        },
        EntryLifecycle::Granted => granted_status(entry, expected, now_nanos),
    }
}

fn granted_status(
    entry: &ApprovalEntry,
    expected: Option<&ApprovalScope>,
    now_nanos: Option<i128>,
) -> ApprovalStatus {
    if let Some(expected_scope) = expected {
        if let Some((field, exp, found)) = entry.scope.mismatch(expected_scope) {
            return ApprovalStatus::Invalidated {
                field,
                expected: exp,
                found,
            };
        }
    }
    if let (Some(now), Some(expiry)) = (now_nanos, &entry.expiry) {
        if now >= expiry.nanos {
            return ApprovalStatus::Expired {
                expires_at: expiry.text.clone(),
            };
        }
    }
    ApprovalStatus::Active
}

fn is_active_for_scope(entry: &ApprovalEntry, expected: &ApprovalScope, now_nanos: i128) -> bool {
    if !matches!(entry.lifecycle, EntryLifecycle::Granted) {
        return false;
    }
    if entry.scope.mismatch(expected).is_some() {
        return false;
    }
    if let Some(expiry) = &entry.expiry {
        if now_nanos >= expiry.nanos {
            return false;
        }
    }
    true
}
