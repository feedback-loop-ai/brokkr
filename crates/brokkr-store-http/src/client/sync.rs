//! Chunked, lock-preflighted, bound-adaptive `sync_pending_runs` execution
//! (decision 0156 rulings 4 and 5).
//!
//! [`SyncRunner`] owns the partial-commit progress of one `sync_pending_runs`
//! (or upstream preflight) call: it plans chunks against the upstream
//! `body_max` (or discovers a headerless server's or smaller proxy's chunk
//! boundaries via `CheckLocks` preflight before any write), recovers once from
//! a stale cached bound without trusting a contradicting origin bound over an
//! observed refusal or resending a possibly-committed chunk, and reports
//! partial progress via [`HttpStoreError::PartialSync`] if a later chunk fails
//! after earlier chunks have already committed.

use brokkr_store::StoreError;

use super::{CallOutcome, HttpStore};
use crate::body::{SyncPendingReq, SyncPendingScope};
use crate::op::Op;
use crate::HttpStoreError;

/// Payloads above this threshold probe the upstream `body_max` before
/// uploading so a huge checked run set never hits a transport reset while the
/// server drains at most 64 KiB on a pre-body 413 refusal (decision 0156
/// ruling 5).
const SYNC_PROBE_THRESHOLD: usize = 32 * 1024;

/// How much of a chunked sync has already committed on the server.
#[derive(Default, Clone, Copy)]
struct SyncProgress {
    committed: u64,
    chunks: usize,
}

impl SyncProgress {
    fn record(&mut self, synced: u64) {
        self.committed += synced;
        self.chunks += 1;
    }

    fn fail(&self, err: StoreError) -> StoreError {
        if self.chunks == 0 {
            err
        } else {
            HttpStoreError::PartialSync {
                committed: self.committed,
                chunks: self.chunks,
                source: Box::new(err),
            }
            .into()
        }
    }
}

#[derive(Clone, Copy)]
enum SyncMode {
    Sync,
    Preflight,
}

enum ReprobeTrigger {
    TooLarge { advertised: Option<usize> },
    Transport(StoreError),
}

enum SyncStep {
    Done(u64),
    Reprobe(ReprobeTrigger),
}

/// Stateful executor for one scoped `sync_pending_runs` or upstream
/// `CheckLocks` preflight call.
pub(crate) struct SyncRunner<'a> {
    store: &'a HttpStore,
    progress: SyncProgress,
    mode: SyncMode,
    reprobed: bool,
}

impl<'a> SyncRunner<'a> {
    pub(crate) fn new(store: &'a HttpStore) -> Self {
        Self {
            store,
            progress: SyncProgress::default(),
            reprobed: false,
            mode: SyncMode::Sync,
        }
    }

    pub(crate) fn for_preflight(store: &'a HttpStore) -> Self {
        Self {
            store,
            progress: SyncProgress::default(),
            reprobed: false,
            mode: SyncMode::Preflight,
        }
    }

    /// Check every chunk before writing. A relay may hold upstream sessions
    /// that this client cannot see. Only a read-only check can safely be
    /// retried when a transport error leaves the outcome unknown.
    pub(crate) fn sync_pending_runs(mut self, runs: &[String]) -> Result<u64, StoreError> {
        let wrapper = self.wrapper_len();
        let cap = self.initial_cap(runs, wrapper)?;
        let result = self.send_writes(runs, cap, wrapper);
        result.map_err(|err| self.progress.fail(err))
    }

    /// The two scopes use equally long tags ("lock" and "runs"). Include
    /// the actual proofs and log identity, even when forwarding a request.
    fn wrapper_len(&self) -> usize {
        let size = |scope| {
            self.store
                .payload(Op::SyncPending, &SyncPendingReq { scope })
                .len()
        };
        size(SyncPendingScope::Runs(Vec::new())).max(size(SyncPendingScope::CheckLocks(Vec::new())))
    }

    fn initial_cap(&self, runs: &[String], wrapper: usize) -> Result<usize, StoreError> {
        let oversized = |limit| {
            runs.iter()
                .map(|run| wrapper + sync_item_len(run))
                .find(|n| *n > limit)
        };
        match self.store.body_max() {
            Some(limit) if oversized(limit).is_none() => return Ok(limit),
            None if sync_batch_len(runs, wrapper) <= SYNC_PROBE_THRESHOLD => {
                return Ok(SYNC_PROBE_THRESHOLD)
            }
            _ => {}
        }
        let Some(limit) = self.probe_body_max(runs, wrapper)? else {
            return Ok(SYNC_PROBE_THRESHOLD);
        };
        if let Some(bytes) = oversized(limit) {
            return Err(body_too_large(bytes, Some(limit)));
        }
        Ok(limit)
    }

    fn probe_body_max(&self, runs: &[String], wrapper: usize) -> Result<Option<usize>, StoreError> {
        self.store.clear_body_max();
        let probe = SyncPendingReq {
            scope: SyncPendingScope::CheckLocks(Vec::new()),
        };
        match self.store.call_sized::<_, u64>(Op::SyncPending, &probe)? {
            CallOutcome::Ok(_, limit) => Ok(limit),
            CallOutcome::TooLarge(_, advertised) => {
                self.store.clear_body_max();
                // Even an empty check was refused. Report the first run that
                // cannot travel, not the size or status of the empty probe.
                Err(body_too_large(
                    sync_batch_len(&runs[..1], wrapper),
                    advertised.filter(|n| *n < wrapper),
                ))
            }
        }
    }

    fn try_step(&self, scope: SyncPendingScope) -> Result<SyncStep, StoreError> {
        let req = SyncPendingReq { scope };
        match self.store.call_sized::<_, u64>(Op::SyncPending, &req) {
            Ok(CallOutcome::Ok(synced, _)) => Ok(SyncStep::Done(synced)),
            Ok(CallOutcome::TooLarge(_, advertised)) => {
                Ok(SyncStep::Reprobe(ReprobeTrigger::TooLarge { advertised }))
            }
            Err(err) if is_transport_error(&err) => {
                self.store.clear_body_max();
                Ok(SyncStep::Reprobe(ReprobeTrigger::Transport(err)))
            }
            Err(err) => Err(err),
        }
    }

    fn send_writes(
        &mut self,
        mut runs: &[String],
        cap: usize,
        wrapper: usize,
    ) -> Result<u64, StoreError> {
        let mut plan = self.plan_adaptive(runs, cap, wrapper)?.into_iter();
        if matches!(self.mode, SyncMode::Preflight) {
            return Ok(0);
        }
        while let Some(chunk) = plan.next() {
            match self.try_step(SyncPendingScope::Runs(chunk.to_vec()))? {
                SyncStep::Done(synced) => {
                    self.progress.record(synced);
                    runs = &runs[chunk.len()..];
                }
                // A failed read of the reply can follow a successful commit.
                // Neither a later size probe nor another reset can disprove it.
                SyncStep::Reprobe(ReprobeTrigger::Transport(err)) => return Err(err),
                SyncStep::Reprobe(refused) => {
                    // A 413 explicitly refused this write. Check the entire
                    // remaining suffix at a strictly smaller size.
                    let cap = self.reprobe_after_fault(chunk, wrapper, refused)?;
                    plan = self.plan_adaptive(runs, cap, wrapper)?.into_iter();
                }
            }
        }
        Ok(self.progress.committed)
    }

    /// Re-probe once per sync, and treat a limit as evidence of a size
    /// refusal only when it is below the request that was actually refused.
    /// A proxy may echo a larger origin limit on its own 413 responses.
    fn reprobe_after_fault(
        &mut self,
        failed: &[String],
        wrapper: usize,
        trigger: ReprobeTrigger,
    ) -> Result<usize, StoreError> {
        let bytes = sync_batch_len(failed, wrapper);
        self.store.clear_body_max();
        let fresh = if self.reprobed {
            None
        } else {
            self.reprobed = true;
            match self.probe_body_max(failed, wrapper) {
                // A failed refresh cannot undo a definitive size refusal
                // for a single run. There is no smaller chunk to try.
                Err(err)
                    if is_transport_error(&err)
                        && failed.len() == 1
                        && matches!(trigger, ReprobeTrigger::TooLarge { .. }) =>
                {
                    None
                }
                refresh => refresh?,
            }
        };
        let advertised = match trigger {
            ReprobeTrigger::TooLarge { advertised } => advertised,
            ReprobeTrigger::Transport(err) if failed.len() == 1 => return Err(err),
            ReprobeTrigger::Transport(_) => None,
        };
        let smaller = advertised
            .into_iter()
            .chain(fresh)
            .filter(|n| *n < bytes)
            .min();
        if failed.len() == 1 {
            return Err(body_too_large(bytes, smaller));
        }
        Ok(smaller.unwrap_or_else(|| {
            sync_batch_len(&failed[..failed.len() / 2], wrapper).min(SYNC_PROBE_THRESHOLD)
        }))
    }

    /// The same read-only check discovers the effective bound and verifies
    /// lock liveness and session routing. No write can escape a failed plan.
    fn plan_adaptive<'r>(
        &mut self,
        mut runs: &'r [String],
        mut cap: usize,
        wrapper: usize,
    ) -> Result<Vec<&'r [String]>, StoreError> {
        let mut chunks = Vec::new();
        while !runs.is_empty() {
            let count = sync_prefix_len(runs, cap, wrapper);
            let chunk = &runs[..count];
            match self.try_step(SyncPendingScope::CheckLocks(chunk.to_vec()))? {
                SyncStep::Done(_) => {
                    chunks.push(chunk);
                    runs = &runs[count..];
                }
                SyncStep::Reprobe(trigger) => {
                    cap = self.reprobe_after_fault(chunk, wrapper, trigger)?;
                }
            }
        }
        Ok(chunks)
    }
}

fn sync_item_len(run: &str) -> usize {
    serde_json::to_string(run)
        .expect("a run id is plain JSON")
        .len()
}

fn sync_batch_len(runs: &[String], wrapper_len: usize) -> usize {
    let items: usize = runs.iter().map(|run| sync_item_len(run)).sum();
    wrapper_len + items + runs.len().saturating_sub(1)
}

fn body_too_large(bytes: usize, body_max: Option<usize>) -> StoreError {
    HttpStoreError::BodyTooLarge {
        op: Op::SyncPending.name(),
        bytes,
        body_max,
    }
    .into()
}

/// Number of leading runs from non-empty `runs` that serialize within `cap`
/// bytes, always at least one so a singleton exceeding `cap` is still tried.
fn sync_prefix_len(runs: &[String], cap: usize, wrapper: usize) -> usize {
    let mut used = wrapper + sync_item_len(&runs[0]);
    let mut count = 1;
    for run in &runs[1..] {
        let added = 1 + sync_item_len(run);
        if used + added > cap {
            break;
        }
        used += added;
        count += 1;
    }
    count
}

fn is_transport_error(err: &StoreError) -> bool {
    match err {
        StoreError::Io(io) => io
            .get_ref()
            .and_then(|source| source.downcast_ref::<HttpStoreError>())
            .is_some_and(|http| matches!(http, HttpStoreError::Transport { .. })),
        _ => false,
    }
}
