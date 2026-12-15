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
}

impl<'a> SyncRunner<'a> {
    pub(crate) fn new(store: &'a HttpStore) -> Self {
        Self {
            store,
            progress: SyncProgress::default(),
            mode: SyncMode::Sync,
        }
    }

    pub(crate) fn for_preflight(store: &'a HttpStore) -> Self {
        Self {
            store,
            progress: SyncProgress::default(),
            mode: SyncMode::Preflight,
        }
    }

    /// Reconcile (or preflight) `runs` against the upstream server, chunking
    /// within its `body_max` and preflighting held locks before the first chunk
    /// commits.
    pub(crate) fn sync_pending_runs(mut self, runs: &[String]) -> Result<u64, StoreError> {
        let Some(cached) = self.store.body_max() else {
            return self.sync_pending_runs_fresh(runs);
        };
        match plan_sync_chunks(runs, cached, self.wrapper_len()) {
            Ok(chunks) => self.send_chunks_with_reprobe(chunks),
            Err(_) => {
                self.store.clear_body_max();
                self.sync_pending_runs_probed(runs)
            }
        }
    }

    /// Both preflight and write chunks must fit with the proofs and
    /// expected log identity that will travel in the request envelope.
    fn wrapper_len(&self) -> usize {
        let size = |scope| {
            self.store
                .payload(Op::SyncPending, &SyncPendingReq { scope })
                .len()
        };
        size(SyncPendingScope::Runs(Vec::new())).max(size(SyncPendingScope::CheckLocks(Vec::new())))
    }

    fn step_scope(&self, runs: &[String]) -> SyncPendingScope {
        match self.mode {
            SyncMode::Sync => SyncPendingScope::Runs(runs.to_vec()),
            SyncMode::Preflight => SyncPendingScope::CheckLocks(runs.to_vec()),
        }
    }

    fn needs_preflight(&self, chunks_len: usize) -> bool {
        matches!(self.mode, SyncMode::Preflight) || (chunks_len > 1 && self.store.has_locks())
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
            Ok(CallOutcome::TooLarge(_, advertised)) => {
                Ok(SyncStep::Reprobe(ReprobeTrigger::TooLarge { advertised }))
            }
            Err(err) if is_transport_error(&err) => {
                Ok(SyncStep::Reprobe(ReprobeTrigger::Transport(err)))
            }
            Err(err) => Err(err),
        }
    }

    fn send_writes(&mut self, chunks: Vec<Vec<String>>) -> Result<u64, StoreError> {
        if matches!(self.mode, SyncMode::Preflight) {
            return Ok(0);
        }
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

    fn send_sync_chunks(&mut self, chunks: Vec<Vec<String>>) -> Result<u64, StoreError> {
        if self.needs_preflight(chunks.len()) {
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
        if self.needs_preflight(chunks.len()) {
            for chunk in &chunks {
                if let SyncStep::Reprobe(trigger) =
                    self.try_step(SyncPendingScope::CheckLocks(chunk.clone()))?
                {
                    let remaining = flatten_chunks(&chunks);
                    return self.reprobe_after_fault(&remaining, chunk, trigger);
                }
            }
        }
        if matches!(self.mode, SyncMode::Preflight) {
            return Ok(0);
        }
        for (idx, chunk) in chunks.iter().enumerate() {
            match self
                .try_step(SyncPendingScope::Runs(chunk.clone()))
                .map_err(|err| self.progress.fail(err))?
            {
                SyncStep::Done(synced) => self.progress.record(synced),
                SyncStep::Reprobe(trigger) => {
                    let remaining = flatten_chunks(&chunks[idx..]);
                    return self.reprobe_after_fault(&remaining, chunk, trigger);
                }
            }
        }
        Ok(self.progress.committed)
    }

    fn reprobe_after_fault(
        &mut self,
        remaining: &[String],
        failed_chunk: &[String],
        trigger: ReprobeTrigger,
    ) -> Result<u64, StoreError> {
        let failed_bytes = sync_batch_len(failed_chunk, self.wrapper_len());
        if let ReprobeTrigger::TooLarge {
            advertised: Some(limit),
        } = trigger
        {
            return self.sync_pending_runs_bounded(remaining, limit);
        }
        self.store.clear_body_max();
        match self.probe_body_max() {
            Ok(Some(limit)) if limit < failed_bytes => {
                self.sync_pending_runs_bounded(remaining, limit)
            }
            Ok(_) => self.recover_unbounded_fault(remaining, failed_chunk, failed_bytes, trigger),
            Err(err) => Err(self.progress.fail(err)),
        }
    }

    fn recover_unbounded_fault(
        &mut self,
        remaining: &[String],
        failed_chunk: &[String],
        failed_bytes: usize,
        trigger: ReprobeTrigger,
    ) -> Result<u64, StoreError> {
        let half_cap = sync_batch_len(&failed_chunk[..failed_chunk.len() / 2], self.wrapper_len())
            .min(SYNC_PROBE_THRESHOLD);
        match trigger {
            ReprobeTrigger::TooLarge { .. } => self.recover_headerless_too_large(
                remaining,
                failed_chunk.len(),
                failed_bytes,
                half_cap,
            ),
            ReprobeTrigger::Transport(orig_err) => self.recover_transport_fault(
                remaining,
                failed_chunk,
                failed_bytes,
                half_cap,
                orig_err,
            ),
        }
    }

    fn recover_headerless_too_large(
        &mut self,
        remaining: &[String],
        failed_chunk_len: usize,
        failed_bytes: usize,
        half_cap: usize,
    ) -> Result<u64, StoreError> {
        self.store.clear_body_max();
        if failed_chunk_len == 1 {
            Err(self.progress.fail(body_too_large(failed_bytes, None)))
        } else {
            self.sync_pending_runs_adaptive(remaining, half_cap)
        }
    }

    /// Disambiguate a transport failure after a probe that did not shrink below
    /// `failed_bytes`: test read-only `CheckLocks` at the same payload size.
    /// Only if the path rejects `CheckLocks` for size (413 or repeat transport
    /// reset) can we know the write did not commit and safely adapt; otherwise
    /// surface the transport failure honestly without resending and
    /// under-counting a committed chunk.
    fn recover_transport_fault(
        &mut self,
        remaining: &[String],
        failed_chunk: &[String],
        failed_bytes: usize,
        half_cap: usize,
        orig_err: StoreError,
    ) -> Result<u64, StoreError> {
        let probe = SyncPendingScope::CheckLocks(failed_chunk.to_vec());
        match self.try_step(probe) {
            Ok(SyncStep::Reprobe(ReprobeTrigger::TooLarge { .. })) => self
                .recover_headerless_too_large(
                    remaining,
                    failed_chunk.len(),
                    failed_bytes,
                    half_cap,
                ),
            Ok(SyncStep::Reprobe(ReprobeTrigger::Transport(_))) => {
                self.store.clear_body_max();
                if failed_chunk.len() == 1 {
                    Err(self.progress.fail(orig_err))
                } else {
                    self.sync_pending_runs_adaptive(remaining, half_cap)
                }
            }
            Ok(SyncStep::Done(_)) | Err(_) => Err(self.progress.fail(orig_err)),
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
            let count = sync_prefix_len(runs, cap, self.wrapper_len());
            let chunk = &runs[..count];
            match self.try_step(SyncPendingScope::CheckLocks(chunk.to_vec()))? {
                SyncStep::Done(_) => {
                    chunks.push(chunk.to_vec());
                    runs = &runs[count..];
                }
                SyncStep::Reprobe(ReprobeTrigger::TooLarge { .. }) if count == 1 => {
                    return Err(body_too_large(
                        sync_batch_len(chunk, self.wrapper_len()),
                        None,
                    ));
                }
                SyncStep::Reprobe(ReprobeTrigger::Transport(err)) if count == 1 => {
                    return Err(err);
                }
                SyncStep::Reprobe(_) => {
                    cap = sync_batch_len(&chunk[..count / 2], self.wrapper_len());
                }
            }
        }
        Ok(chunks)
    }

    fn sync_pending_runs_bounded(
        &mut self,
        runs: &[String],
        body_max: usize,
    ) -> Result<u64, StoreError> {
        let chunks = plan_sync_chunks(runs, body_max, self.wrapper_len())
            .map_err(|bytes| self.progress.fail(body_too_large(bytes, Some(body_max))))?;
        self.send_sync_chunks(chunks)
    }

    fn sync_pending_runs_adaptive(
        &mut self,
        runs: &[String],
        initial_cap: usize,
    ) -> Result<u64, StoreError> {
        let chunks = self
            .plan_adaptive(runs, initial_cap)
            .map_err(|err| self.progress.fail(err))?;
        let outcome = self.send_writes(chunks);
        self.store.clear_body_max();
        outcome
    }

    fn sync_pending_runs_probed(&mut self, runs: &[String]) -> Result<u64, StoreError> {
        match self.probe_body_max()? {
            Some(limit) => {
                let chunks = plan_sync_chunks(runs, limit, self.wrapper_len())
                    .map_err(|bytes| self.progress.fail(body_too_large(bytes, Some(limit))))?;
                self.send_chunks_with_reprobe(chunks)
            }
            None => self.sync_pending_runs_adaptive(runs, SYNC_PROBE_THRESHOLD),
        }
    }

    fn sync_pending_runs_fresh(&mut self, runs: &[String]) -> Result<u64, StoreError> {
        let full_len = sync_batch_len(runs, self.wrapper_len());
        if full_len > SYNC_PROBE_THRESHOLD {
            return self.sync_pending_runs_probed(runs);
        }
        match self.try_step(self.step_scope(runs))? {
            SyncStep::Done(synced) => Ok(synced),
            SyncStep::Reprobe(ReprobeTrigger::TooLarge {
                advertised: Some(limit),
            }) => self.sync_pending_runs_bounded(runs, limit),
            SyncStep::Reprobe(ReprobeTrigger::TooLarge { advertised: None }) if runs.len() == 1 => {
                Err(body_too_large(full_len, None))
            }
            SyncStep::Reprobe(ReprobeTrigger::TooLarge { advertised: None }) => {
                let half = sync_batch_len(&runs[..runs.len() / 2], self.wrapper_len());
                self.sync_pending_runs_adaptive(runs, half)
            }
            SyncStep::Reprobe(trigger @ ReprobeTrigger::Transport(_)) => {
                self.reprobe_after_fault(runs, runs, trigger)
            }
        }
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

/// Partition non-empty `runs` into chunks that each serialize within `body_max`,
/// returning `Err(singleton_len)` up front if any run cannot fit on its own.
fn plan_sync_chunks(
    runs: &[String],
    body_max: usize,
    wrapper: usize,
) -> Result<Vec<Vec<String>>, usize> {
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

fn flatten_chunks(chunks: &[Vec<String>]) -> Vec<String> {
    chunks.iter().flatten().cloned().collect()
}
