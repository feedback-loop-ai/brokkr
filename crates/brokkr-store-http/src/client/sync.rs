//! Chunked, lock-preflighted, bound-adaptive `sync_pending_runs` execution
//! (decision 0156 rulings 4 and 5).
//!
//! [`SyncRunner`] owns the partial-commit progress of one `sync_pending_runs`
//! call: it plans chunks against the upstream `body_max` (or discovers a
//! headerless server's chunk boundaries via `CheckLocks` preflight before any
//! write), recovers once from a stale cached bound, and reports partial
//! progress via [`HttpStoreError::PartialSync`] if a later chunk fails after
//! earlier chunks have already committed.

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

enum ReprobeTrigger {
    TooLarge {
        err: StoreError,
        advertised: Option<usize>,
    },
    Transport,
}

enum SyncStep {
    Done(u64),
    Reprobe(ReprobeTrigger),
}

/// Stateful executor for one scoped `sync_pending_runs` call.
pub(crate) struct SyncRunner<'a> {
    store: &'a HttpStore,
    progress: SyncProgress,
}

impl<'a> SyncRunner<'a> {
    pub(crate) fn new(store: &'a HttpStore) -> Self {
        Self {
            store,
            progress: SyncProgress::default(),
        }
    }

    /// Reconcile `runs` against the upstream server, chunking within its
    /// `body_max` and preflighting held locks before the first chunk commits.
    pub(crate) fn run(mut self, runs: &[String]) -> Result<u64, StoreError> {
        let Some(cached) = self.store.body_max() else {
            return self.run_fresh(runs);
        };
        match plan_sync_chunks(runs, cached) {
            Ok(chunks) => self.send_chunks_with_reprobe(chunks),
            Err(_) => {
                self.store.clear_body_max();
                self.run_probed(runs)
            }
        }
    }

    fn probe_body_max(&self) -> Result<Option<usize>, StoreError> {
        let probe = SyncPendingReq {
            scope: SyncPendingScope::Runs(Vec::new()),
        };
        match self.store.call_sized::<_, u64>(Op::SyncPending, &probe)? {
            CallOutcome::Ok(_, Some(limit)) => Ok(Some(limit)),
            CallOutcome::Ok(_, None) => {
                self.store.clear_body_max();
                Ok(None)
            }
            CallOutcome::TooLarge(err, advertised) => advertised.map(Some).ok_or(err),
        }
    }

    fn try_step(&self, scope: SyncPendingScope) -> Result<SyncStep, StoreError> {
        let req = SyncPendingReq { scope };
        match self.store.call_sized::<_, u64>(Op::SyncPending, &req) {
            Ok(CallOutcome::Ok(synced, _)) => Ok(SyncStep::Done(synced)),
            Ok(CallOutcome::TooLarge(err, advertised)) => {
                Ok(SyncStep::Reprobe(ReprobeTrigger::TooLarge {
                    err,
                    advertised,
                }))
            }
            Err(err) if is_transport_error(&err) => {
                Ok(SyncStep::Reprobe(ReprobeTrigger::Transport))
            }
            Err(err) => Err(err),
        }
    }

    fn send_writes(&mut self, chunks: Vec<Vec<String>>) -> Result<u64, StoreError> {
        for chunk in chunks {
            let req = SyncPendingReq {
                scope: SyncPendingScope::Runs(chunk),
            };
            let synced: u64 = self
                .store
                .call(Op::SyncPending, &req)
                .map_err(|err| self.progress.fail(err))?;
            self.progress.record(synced);
        }
        Ok(self.progress.committed)
    }

    fn send_chunks(&mut self, chunks: Vec<Vec<String>>) -> Result<u64, StoreError> {
        if chunks.len() > 1 && self.store.has_locks() {
            for chunk in &chunks {
                let check = SyncPendingReq {
                    scope: SyncPendingScope::CheckLocks(chunk.clone()),
                };
                let _: u64 = self
                    .store
                    .call(Op::SyncPending, &check)
                    .map_err(|err| self.progress.fail(err))?;
            }
        }
        self.send_writes(chunks)
    }

    fn send_chunks_with_reprobe(&mut self, chunks: Vec<Vec<String>>) -> Result<u64, StoreError> {
        if chunks.len() > 1 && self.store.has_locks() {
            for chunk in &chunks {
                if let SyncStep::Reprobe(trigger) =
                    self.try_step(SyncPendingScope::CheckLocks(chunk.clone()))?
                {
                    let remaining = flatten_chunks(&chunks);
                    return self.reprobe_after_fault(&remaining, chunk.len(), trigger);
                }
            }
        }
        for (idx, chunk) in chunks.iter().enumerate() {
            match self
                .try_step(SyncPendingScope::Runs(chunk.clone()))
                .map_err(|err| self.progress.fail(err))?
            {
                SyncStep::Done(synced) => self.progress.record(synced),
                SyncStep::Reprobe(trigger) => {
                    let remaining = flatten_chunks(&chunks[idx..]);
                    return self.reprobe_after_fault(&remaining, chunk.len(), trigger);
                }
            }
        }
        Ok(self.progress.committed)
    }

    fn reprobe_after_fault(
        &mut self,
        remaining: &[String],
        failed_chunk_len: usize,
        trigger: ReprobeTrigger,
    ) -> Result<u64, StoreError> {
        let (singleton_err, adaptive_cap) = match trigger {
            ReprobeTrigger::TooLarge {
                advertised: Some(limit),
                ..
            } => return self.run_bounded(remaining, limit),
            ReprobeTrigger::TooLarge {
                err,
                advertised: None,
            } => (
                Some(err),
                sync_batch_len(&remaining[..failed_chunk_len / 2], sync_runs_wrapper_len()),
            ),
            ReprobeTrigger::Transport => (None, SYNC_PROBE_THRESHOLD),
        };
        self.store.clear_body_max();
        match self.probe_body_max() {
            Ok(Some(limit)) => self.run_bounded(remaining, limit),
            Ok(None) => match singleton_err {
                Some(err) if failed_chunk_len == 1 => Err(self.progress.fail(err)),
                _ => self.run_adaptive(remaining, adaptive_cap),
            },
            Err(err) => Err(self.progress.fail(err)),
        }
    }

    /// Discover fitting chunks and verify lock liveness and session routing on
    /// every chunk via `CheckLocks` before committing the first write chunk.
    fn plan_adaptive(
        &self,
        mut runs: &[String],
        initial_cap: usize,
    ) -> Result<Vec<Vec<String>>, StoreError> {
        let mut cap = initial_cap;
        let mut chunks = Vec::new();
        while !runs.is_empty() {
            let count = sync_prefix_len(runs, cap);
            let chunk = &runs[..count];
            let check = SyncPendingReq {
                scope: SyncPendingScope::CheckLocks(chunk.to_vec()),
            };
            match self.store.call_sized::<_, u64>(Op::SyncPending, &check)? {
                CallOutcome::Ok(_, _) => {
                    chunks.push(chunk.to_vec());
                    runs = &runs[count..];
                }
                CallOutcome::TooLarge(err, _) => {
                    if count == 1 {
                        return Err(err);
                    }
                    cap = sync_batch_len(&chunk[..count / 2], sync_runs_wrapper_len());
                }
            }
        }
        Ok(chunks)
    }

    fn run_bounded(&mut self, runs: &[String], body_max: usize) -> Result<u64, StoreError> {
        let chunks = plan_sync_chunks(runs, body_max)
            .map_err(|bytes| self.progress.fail(body_too_large(bytes, body_max)))?;
        self.send_chunks(chunks)
    }

    fn run_adaptive(&mut self, runs: &[String], initial_cap: usize) -> Result<u64, StoreError> {
        let chunks = self
            .plan_adaptive(runs, initial_cap)
            .map_err(|err| self.progress.fail(err))?;
        self.send_writes(chunks)
    }

    fn run_probed(&mut self, runs: &[String]) -> Result<u64, StoreError> {
        match self.probe_body_max()? {
            Some(limit) => self.run_bounded(runs, limit),
            None => self.run_adaptive(runs, SYNC_PROBE_THRESHOLD),
        }
    }

    fn run_fresh(&mut self, runs: &[String]) -> Result<u64, StoreError> {
        let full_len = sync_batch_len(runs, sync_runs_wrapper_len());
        if full_len > SYNC_PROBE_THRESHOLD {
            return self.run_probed(runs);
        }
        let req = SyncPendingReq {
            scope: SyncPendingScope::Runs(runs.to_vec()),
        };
        match self.store.call_sized::<_, u64>(Op::SyncPending, &req)? {
            CallOutcome::Ok(synced, _) => Ok(synced),
            CallOutcome::TooLarge(_, Some(limit)) => self.run_bounded(runs, limit),
            CallOutcome::TooLarge(err, None) if runs.len() == 1 => Err(err),
            CallOutcome::TooLarge(_, None) => {
                let half = sync_batch_len(&runs[..runs.len() / 2], sync_runs_wrapper_len());
                self.run_adaptive(runs, half)
            }
        }
    }
}

fn sync_runs_wrapper_len() -> usize {
    let runs = serde_json::to_vec(&SyncPendingReq {
        scope: SyncPendingScope::Runs(Vec::new()),
    })
    .expect("an empty sync scope is plain JSON")
    .len();
    let check = serde_json::to_vec(&SyncPendingReq {
        scope: SyncPendingScope::CheckLocks(Vec::new()),
    })
    .expect("an empty sync scope is plain JSON")
    .len();
    runs.max(check)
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

fn body_too_large(bytes: usize, body_max: usize) -> StoreError {
    HttpStoreError::BodyTooLarge {
        op: Op::SyncPending.name(),
        bytes,
        body_max,
    }
    .into()
}

/// Partition non-empty `runs` into chunks that each serialize within `body_max`,
/// returning `Err(singleton_len)` up front if any run cannot fit on its own.
fn plan_sync_chunks(runs: &[String], body_max: usize) -> Result<Vec<Vec<String>>, usize> {
    let wrapper = sync_runs_wrapper_len();
    let mut chunks: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut used = wrapper;
    for run in runs {
        let item_len = sync_item_len(run);
        let singleton_len = wrapper + item_len;
        if singleton_len > body_max {
            return Err(singleton_len);
        }
        let added = item_len + usize::from(!current.is_empty());
        if !current.is_empty() && used + added > body_max {
            chunks.push(std::mem::take(&mut current));
            used = wrapper;
        }
        used += item_len + usize::from(!current.is_empty());
        current.push(run.clone());
    }
    chunks.push(current);
    Ok(chunks)
}

/// Number of leading runs from non-empty `runs` that serialize within `cap`
/// bytes, always at least one so a singleton exceeding `cap` is still tried.
fn sync_prefix_len(runs: &[String], cap: usize) -> usize {
    let mut used = sync_runs_wrapper_len() + sync_item_len(&runs[0]);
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

fn flatten_chunks(chunks: &[Vec<String>]) -> Vec<String> {
    chunks.iter().flatten().cloned().collect()
}
