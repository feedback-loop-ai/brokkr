//! One read-only store selection (decision 0188). A port reader owns its connection
//! across selectors and polls, and verifies streams against their requested id.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::fold::{fold, RunState};
use brokkr_core::EventEnvelope;
use brokkr_store::ports::{KeptAsk, KeptRow, ListedRun};
use brokkr_store::StoreError;
use brokkr_view::{section_of, summary_row, Cooling, RunRow, RunView, Section, WaitFact, Waits};

use super::{
    build_run_row, listed_from_log, page_rows, split_quarantinable, ListedPortRun, PortBackend,
    PortReadError, PortTarget, StoreTarget,
};
use crate::selector::{self, RunRef};

/// Only the operations used by run readers, with no writable journal.
pub(crate) struct PortReader(pub(super) PortBackend);

pub(crate) enum Source {
    Sqlite(crate::JournalArgs),
    Port(std::sync::Arc<PortReader>),
}

impl crate::TargetArgs {
    pub(crate) fn read(self, workspace: &Path) -> Result<Source> {
        let crate::JournalArgs { realms, db } = self.journal;
        source(
            workspace,
            realms.as_deref(),
            self.store.as_deref(),
            db,
            self.secrets_file.as_deref(),
        )
    }
}

/// Leave SQLite discovery to the caller, since the console and transcript
/// resolve across hearths. Never discover a local journal for a port.
pub(super) fn source(
    workspace: &Path,
    realms: Option<&Path>,
    store: Option<&str>,
    db: Option<PathBuf>,
    secrets_file: Option<&Path>,
) -> Result<Source> {
    let sqlite = |db| {
        Source::Sqlite(crate::JournalArgs {
            realms: realms.map(Path::to_path_buf),
            db,
        })
    };
    let target =
        StoreTarget::explicit_from_env(store, db.as_deref(), realms.is_some()).transpose()?;
    let port = match &target {
        Some(StoreTarget::Sqlite(path)) => return Ok(sqlite(Some(path.clone()))),
        Some(StoreTarget::Fs(dir)) => PortTarget::Fs(dir),
        Some(StoreTarget::Postgres(cfg)) => PortTarget::Postgres(cfg),
        Some(StoreTarget::Http(endpoint)) => PortTarget::Http(endpoint, workspace, secrets_file),
        None => return Ok(sqlite(db)),
    };
    crate::validate_realms(workspace, realms)?;
    Ok(Source::Port(std::sync::Arc::new(PortReader(
        PortBackend::open_read_only(port)?,
    ))))
}

fn latest_stamp(run: ListedPortRun) -> Result<String, PortReadError> {
    if let Some(source) = run.load_error.filter(|_| run.created_at.is_empty()) {
        return Err(PortReadError::UnreadableLatestCandidate {
            run_id: run.run_id,
            source,
        });
    }
    Ok(run.created_at)
}

// Match listed_from_log: damage leaves this candidate without a
// list order. If it wins, opening it still reports the damage.
fn tied_order(
    metadata: Result<Option<brokkr_store::ports::RunMetadata>, StoreError>,
) -> Result<Option<u64>, StoreError> {
    Ok(split_quarantinable(metadata)?
        .ok()
        .flatten()
        .and_then(|meta| meta.list_order))
}

fn resolve_latest_run(
    backend: &PortBackend,
    kept: Option<Vec<ListedRun>>,
) -> Result<ListedPortRun> {
    // The selector chooses the last equal stamp. A journal can have
    // a list order different from byte order (0128 R4).
    let mut stamps = BTreeMap::new();
    if let Some(rows) = kept {
        for row in rows {
            // A UTF-8 cut at STAMP_BYTES can drop up to three more
            // bytes. Read the original if the stamp could be truncated.
            let stamp = match row.kept {
                Some(KeptRow::Row(brief))
                    if brief.run_id == row.run_id
                        && brief.created_at.cut.len() + 3 < brokkr_core::summary::STAMP_BYTES =>
                {
                    brief.created_at.cut
                }
                Some(
                    KeptRow::Row(_) | KeptRow::Whole(_) | KeptRow::Fleet(..) | KeptRow::Head(..),
                )
                | None => latest_stamp(backend.listed(row.run_id.clone(), None)?)?,
            };
            stamps.insert((true, None, row.run_id), stamp);
        }
        // Kept rows omit list order. Only a tie for newest needs it.
        let store = backend.event_log();
        let newest = stamps.values().max();
        let tied: Vec<_> = stamps
            .iter()
            .filter(|(_, stamp)| Some(*stamp) == newest)
            .map(|(key, _)| key.clone())
            .collect();
        if tied.len() > 1 {
            for key in tied {
                let order = tied_order(store.run_metadata(&key.2))?;
                let stamp = stamps.remove(&key).expect("listed key");
                stamps.insert((order.is_none(), order, key.2), stamp);
            }
        }
    } else {
        backend.visit_runs(|run| {
            let order = run.list_order;
            let key = (order.is_none(), order, run.run_id.clone());
            stamps.insert(key, latest_stamp(run)?);
            Ok(())
        })?;
    }
    let refs: Vec<_> = stamps
        .iter()
        .map(|((_, _, id), stamp)| RunRef {
            run_id: id,
            created_at: stamp,
        })
        .collect();
    let id = selector::resolve(&refs, selector::LATEST)?;
    Ok(backend.listed(id, None)?)
}

fn resolve_run(backend: &PortBackend, requested_run: &str) -> Result<ListedPortRun> {
    if requested_run.is_empty() {
        return Err(selector::resolve(&[], requested_run)
            .expect_err("empty selector always refuses as Blank"));
    }
    if requested_run == selector::LATEST {
        return resolve_latest_run(backend, backend.kept(&KeptAsk::Rows)?);
    }
    if let Some(exact) = backend.load_exact_run(requested_run)? {
        return Ok(exact);
    }
    let ids = backend.list_run_ids()?;
    let refs: Vec<RunRef<'_>> = ids
        .iter()
        .map(|run_id| RunRef {
            run_id,
            created_at: "",
        })
        .collect();
    let run_id = selector::resolve(&refs, requested_run)?;
    // A listed directory the store refuses to name (`UnsafeRunId`), or one
    // that vanished since the listing (`RunNotFound`), is refused as that
    // typed error, never a panic
    // (`read_tests::inspect_by_prefix_refuses_an_unsafe_listed_run_dir`).
    Ok(backend.listed(run_id, None)?)
}

/// Load and fold a single run from an `fs:<dir>` or `postgres://` backend
/// for `brokkr runs inspect`.
#[cfg(test)]
pub(crate) fn inspect_load(
    target: PortTarget<'_>,
    requested_run: &str,
    now: &str,
) -> Result<(RunView, String, RunState, Vec<EventEnvelope>)> {
    let backend = PortBackend::open_read_only(target)?;
    PortReader(backend).inspect(requested_run, now)
}

fn verified_stream(id: &str, events: Vec<EventEnvelope>) -> Result<Vec<EventEnvelope>, StoreError> {
    brokkr_core::envelope::verify_chain_after(id, 0, ZERO_HASH, &events)?;
    Ok(events)
}

impl PortReader {
    pub(crate) fn label(&self) -> String {
        self.0.label()
    }

    pub(crate) fn head(&self, id: &str) -> Result<(u64, String), StoreError> {
        self.0.event_log().head(id)
    }

    pub(crate) fn manifest(&self, id: &str) -> Result<serde_json::Value, StoreError> {
        self.0.event_log().manifest(id)
    }

    pub(crate) fn selected(&self, requested: &str) -> Result<(String, Vec<EventEnvelope>)> {
        let matched = resolve_run(&self.0, requested)?;
        self.verified(matched)
    }

    fn verified(&self, matched: ListedPortRun) -> Result<(String, Vec<EventEnvelope>)> {
        if let Some(err) = matched.load_error {
            return Err(self.0.wrap_store_err(err).into());
        }
        let id = matched.run_id;
        let events = verified_stream(&id, matched.events)?;
        Ok((id, events))
    }

    pub(crate) fn inspect(
        &self,
        requested: &str,
        now: &str,
    ) -> Result<(RunView, String, RunState, Vec<EventEnvelope>)> {
        let (run_id, events) = self.selected(requested)?;
        let state = fold(&events)?;
        let view = Self::view(&events, Some(&state), now, &self.0.cooling(now)?);
        Ok((view, run_id, state, events))
    }

    fn view(
        events: &[EventEnvelope],
        state: Option<&RunState>,
        now: &str,
        cooling: &[Cooling],
    ) -> RunView {
        let waits = Waits::of(&WaitFact::applied(events, state), cooling);
        RunView::from_events(events, state, waits).with_approvals_at(events, state, now)
    }

    /// Poll an already resolved identity. Never interpret a vanished id as a prefix.
    pub(crate) fn events(&self, id: &str) -> Result<Vec<EventEnvelope>> {
        Ok(verified_stream(id, self.0.event_log().read_stream(id, 1)?)?)
    }

    pub(crate) fn frame(&self, id: &str, now: &str) -> Result<(RunView, Option<RunState>)> {
        let events = self.events(id)?;
        let state = fold(&events).ok();
        Ok((
            Self::view(&events, state.as_ref(), now, &self.0.cooling(now)?),
            state,
        ))
    }

    /// Damage belongs to the selected run. Transport or store failures
    /// still reach the console's transient-error counter.
    pub(crate) fn browse_head(&self, id: &str) -> Result<Result<(u64, String), StoreError>> {
        match self.head(id) {
            Err(missing @ StoreError::RunNotFound(_)) => Ok(Err(missing)),
            head => Ok(split_quarantinable(head)?),
        }
    }

    pub(crate) fn opened(&self, id: &str, now: &str) -> Result<Option<(RunRow, Option<RunView>)>> {
        let mut run = match listed_from_log(self.0.event_log(), id.to_owned(), None) {
            Err(StoreError::RunNotFound(_)) => return Ok(None),
            result => result.map_err(|err| self.0.wrap_store_err(err))?,
        };
        let cooling = self.0.cooling(now)?;
        if run.load_error.is_none() {
            run.load_error =
                brokkr_core::envelope::verify_chain_after(id, 0, ZERO_HASH, &run.events)
                    .map_err(StoreError::from)
                    .err();
        }
        let row = build_run_row(&run, &cooling);
        if run.load_error.is_some() {
            return Ok(Some((row, None)));
        }
        let state = fold(&run.events).ok();
        Ok(Some((
            row,
            Some(Self::view(&run.events, state.as_ref(), now, &cooling)),
        )))
    }

    /// A remote reference cannot authorize reading an operator's local
    /// session or supply the journal-adjacent masking store.
    pub(crate) fn transcript_refusal(&self) -> brokkr_view::transcript::TranscriptRead {
        use brokkr_view::transcript::{TranscriptRead, Unavailable};
        TranscriptRead::refused(None, false, Unavailable::Unreadable,
            format!("transcript unavailable on {}: local sessions require a local SQLite journal and its masking store", self.label()),
            None, false, 0, 0, None)
    }
}

pub(crate) fn refused(id: &str, error: StoreError) -> RunRow {
    build_run_row(
        &ListedPortRun {
            run_id: id.into(),
            feature: String::new(),
            created_at: String::new(),
            list_order: None,
            events: Vec::new(),
            load_error: Some(error),
        },
        &[],
    )
}

/// A keyset scan keeps only the best window and one lookahead.
/// The scan key is independent of the operator's section/place cursor.
#[derive(Default)]
pub(crate) struct PortWindow {
    window: crate::tui::Window,
    scan: Scan,
    held: BTreeMap<String, Held>,
    // Retry a moved head before other winners on the next poll.
    deferred: BTreeSet<String>,
}

struct Held {
    facts: Result<Facts, Box<RunRow>>,
    older: bool,
}

#[derive(Default, Clone)]
struct Scan {
    after: String,
    older: usize,
    completed: Option<usize>,
}

impl Scan {
    // A held row can change section or vanish after we have passed it.
    fn replace(&mut self, id: &str, was: bool, now: bool) {
        let adjust = |count: usize| count.saturating_sub(usize::from(was)) + usize::from(now);
        if id <= self.after.as_str() {
            self.older = adjust(self.older);
        }
        self.completed = self.completed.map(adjust);
    }

    fn finish(&mut self, remaining: u64) -> usize {
        // Deferred winners retry independently. A full pass must return
        // to the first key even when damage consumes every fold budget.
        if remaining == 0 {
            self.completed = Some(std::mem::take(&mut self.older));
            self.after.clear();
        }
        self.completed.unwrap_or(self.older)
    }
}

/// Retain neither whole values nor checkpoint bodies between frames.
#[derive(Clone)]
struct Facts {
    row: brokkr_core::page::Row,
    waits: WaitFact,
}

impl Facts {
    fn of(mut row: brokkr_core::page::Row, head: Option<&EventEnvelope>) -> Self {
        row.compact();
        let waits =
            WaitFact::of(head.filter(|_| row.status == Some(brokkr_core::fold::Status::Running)));
        Self { row, waits }
    }
}

const LOOKAHEAD: usize = crate::fleet::AHEAD_ROWS + 1;

impl PortWindow {
    fn retained(&self, id: &str) -> bool {
        self.held.contains_key(id) || self.deferred.contains(id)
    }

    pub(crate) fn read(
        &mut self,
        port: &PortReader,
        window: &crate::tui::Window,
        now: &str,
    ) -> Result<crate::tui_read::Listed> {
        if self.window != *window {
            *self = Self {
                window: window.clone(),
                ..Self::default()
            };
        }
        let cooling = port.0.cooling(now)?;
        let limit =
            std::num::NonZeroU32::new(LOOKAHEAD as u32).expect("a window includes lookahead");
        let (ids, remaining) = port.0.event_log().run_ids_after(&self.scan.after, limit)?;
        let kept = port
            .0
            .kept(&KeptAsk::FleetOf(ids.clone()))?
            .unwrap_or_default();
        let mut batch = Batch::new(kept);
        batch.recheck(port, &self.held)?;
        let mut scan = self.scan.clone();
        let mut deferred = BTreeSet::new();
        // Reserve progress for the first new key. Check *every* retained
        // head, even when no more folds fit. Only a moved or unreadable
        // head needs another turn, never an unchanged peer.
        let prior = self.deferred.iter().chain(self.held.keys());
        let mut rows = Vec::new();
        let mut current = BTreeMap::new();
        let mut remaining = remaining + ids.len() as u64;
        let mut fresh = ids.iter();
        let leading = fresh.next();
        let winners = prior.filter(|id| Some(*id) != leading);
        let rest = fresh.filter(|id| !self.retained(id));
        for id in leading.into_iter().chain(winners).chain(rest) {
            let held = self.held.get(id);
            let candidate = batch.checked(port, id, held)?;
            let entry = candidate.paint(id, held, &cooling, now, &mut rows, &mut deferred);
            if self.retained(id) {
                scan.replace(
                    id,
                    held.is_some_and(|entry| entry.older),
                    entry.as_ref().is_some_and(|entry| entry.older),
                );
            }
            if let Some(entry) = entry {
                current.insert(id.clone(), entry);
            }
        }
        // Only a contiguous prefix advances the scan. Count each deferred
        // winner once, including when its id also falls in this batch.
        for id in ids.iter().take_while(|id| !deferred.contains(*id)) {
            scan.after.clone_from(id);
            scan.older += usize::from(current.get(id).is_some_and(|entry| entry.older));
            remaining -= 1;
        }
        // A retained refusal competes by place like any other row. Its
        // next fold needs no extra slot and its key still stops the scan.
        deferred.retain(|id| self.retained(id) && !current.contains_key(id));
        let older = scan.finish(remaining);
        rows.retain(|row| crate::tui::keeps(&window.filter, row));
        rows.sort_by(|a, b| b.place().cmp(&a.place()));
        let after = window.after.as_ref();
        // Each pending winner came from the previous window. Reserve all
        // their slots so every subtraction in scan.replace gets its retry.
        // Displaced ready rows still count in the scanned prefix.
        let capacity = LOOKAHEAD - deferred.len();
        let (best, _) = page_rows(&rows, after, capacity, now);
        self.held = best
            .rows
            .into_iter()
            .filter_map(|(_, row)| current.remove_entry(&row.run_id))
            .collect();
        self.scan = scan;
        self.deferred = deferred;
        let (page, ahead) = page_rows(&rows, after, crate::fleet::AHEAD_ROWS, now);
        // The port reader retries these folds itself on the next poll.
        Ok(crate::tui_read::listed(page, ahead, older, 0))
    }
}

enum Candidate {
    Ready(Box<Facts>),
    Damaged(StoreError),
    Gone,
    Later,
}

struct Batch {
    summaries: BTreeMap<String, Facts>,
    heads: Option<BTreeMap<String, (u64, String)>>,
    budget: usize,
}

impl Batch {
    fn new(kept: Vec<ListedRun>) -> Self {
        // Treat a foreign summary just like a missing one. The fold
        // verifies the stream against the requested key.
        let summaries = kept
            .into_iter()
            .filter_map(|run| match run.kept {
                Some(KeptRow::Fleet(row, indexed, head))
                    if row.run_id == run.run_id
                        && row.folded == indexed
                        && head.as_ref().is_none_or(|event| {
                            event.run_id == run.run_id
                                && event.seq == indexed.0
                                && event.event_hash == indexed.1
                        }) =>
                {
                    Some((run.run_id, Facts::of(*row, head.as_deref())))
                }
                Some(
                    KeptRow::Fleet(..) | KeptRow::Whole(_) | KeptRow::Row(_) | KeptRow::Head(..),
                )
                | None => None,
            })
            .collect();
        Self {
            summaries,
            heads: None,
            budget: crate::fleet::AHEAD_ROWS,
        }
    }

    // A verified head read can fetch the last two full envelopes. For
    // retained fleet rows only the event keys determine which folds moved.
    fn recheck(&mut self, port: &PortReader, held: &BTreeMap<String, Held>) -> Result<()> {
        let ids: Vec<_> = held
            .keys()
            .filter(|id| !self.summaries.contains_key(*id))
            .cloned()
            .collect();
        if !ids.is_empty() {
            self.heads = port
                .0
                .kept(&KeptAsk::HeadsOf(ids))?
                .and_then(Self::head_keys);
        }
        Ok(())
    }

    // Only a reply of event keys can establish that an omitted id vanished.
    // On an incompatible reply use the ordinary verified head checks.
    fn head_keys(runs: Vec<ListedRun>) -> Option<BTreeMap<String, (u64, String)>> {
        runs.into_iter()
            .map(|run| match run.kept {
                Some(KeptRow::Head(seq, hash)) => Some((run.run_id, (seq, hash))),
                Some(KeptRow::Fleet(..) | KeptRow::Whole(_) | KeptRow::Row(_)) | None => None,
            })
            .collect()
    }

    fn checked(&mut self, port: &PortReader, id: &str, held: Option<&Held>) -> Result<Candidate> {
        if let Some(facts) = self.summaries.remove(id) {
            return Ok(Candidate::Ready(Box::new(facts)));
        }
        if let Some(entry) = held {
            let head = match &mut self.heads {
                Some(heads) => heads
                    .remove(id)
                    .ok_or_else(|| StoreError::RunNotFound(id.into())),
                None => port.browse_head(id)?,
            };
            match (&entry.facts, head) {
                (_, Err(StoreError::RunNotFound(_))) => return Ok(Candidate::Gone),
                (Ok(facts), Ok(head)) if head == facts.row.folded => {
                    return Ok(Candidate::Ready(Box::new(facts.clone())))
                }
                (Ok(_), Err(err)) => return Ok(Candidate::Damaged(err)),
                (Ok(_), Ok(_)) | (Err(_), _) => {}
            }
        }
        self.fold_candidate(port, id)
    }

    fn fold_candidate(&mut self, port: &PortReader, id: &str) -> Result<Candidate> {
        if self.budget == 0 {
            return Ok(Candidate::Later);
        }
        self.budget -= 1;
        let read = brokkr_store::ports::folded_run(port.0.event_log(), id);
        match read {
            Err(StoreError::RunNotFound(_)) => Ok(Candidate::Gone),
            read => Ok(match split_quarantinable(read)? {
                Ok(kept) => Candidate::Ready(Box::new(Facts::of(kept.row, kept.head.as_ref()))),
                Err(err) => Candidate::Damaged(err),
            }),
        }
    }
}

impl Candidate {
    fn paint(
        self,
        id: &str,
        held: Option<&Held>,
        cooling: &[Cooling],
        now: &str,
        rows: &mut Vec<RunRow>,
        deferred: &mut BTreeSet<String>,
    ) -> Option<Held> {
        let (row, facts) = match self {
            Self::Ready(facts) => (
                summary_row(&facts.row, None, &facts.waits, cooling),
                Ok(*facts),
            ),
            Self::Damaged(error) => {
                let row = refused(id, error);
                (row.clone(), Err(Box::new(row)))
            }
            Self::Gone => return None,
            Self::Later => {
                deferred.insert(id.to_owned());
                // Never reuse a moved healthy summary. An existing refusal
                // stays quarantined until its retry can verify the stream.
                let damage = held?.facts.as_ref().err()?;
                ((**damage).clone(), Err(damage.clone()))
            }
        };
        let older = section_of(&row, now) == Section::Older;
        rows.push(row);
        Some(Held { facts, older })
    }
}

#[cfg(test)]
mod tests;
