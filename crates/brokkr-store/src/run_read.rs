//! The run view's read (decision 0089 ruling 7, slice 2b): after a run's
//! opening ([`Store::open_run`]), its trail through `event_index`'s partial
//! index and the events by key, its seat rows, its journal a page at a
//! time by seq and what caused the page's rows, its summary row's refusal
//! and its head's stamp, all read in one snapshot at the head the opening
//! verified. A journal whose projections are not read, or a run that moved
//! past that head, is said so ([`RunRead::Kept`]), and the reader reads the
//! run the kept way (ruling 8).
//!
//! Where each field of `brokkr_view::RunView` reads from, after the
//! opening, composed by `brokkr_view::composed_view`. "Trail" is every
//! event but a checkpoint; "facts" are the seat rows grouped by
//! participant (`brokkr_core::seat::row::facts`):
//!
//! | Field | Reads today | Its source here |
//! |---|---|---|
//! | `entry`, `worktree`, `recipe`, `notices`, `boundary` | `run/started` and every `effect/started` | the trail |
//! | `summary`, `commands` | the fold | the trail folded, its seq and hash the opened head's (a checkpoint moves only the fold's seq and hash); none where the summary row records the fold's refusal at that head, a checkpoint's included |
//! | `ruling`, `unavailable`, `clarify` | the fold, the rulings, the supersedes and the last success | the trail and the fold |
//! | `participants`: which, in order, key, label, member, phase, visit, attempts, provenance, effort pin | requests, starts and checkpoints | the facts, each under the request its first row names, and the trail's requests and starts |
//! | `participants`: model, effort, boundary, usage, costs, turns, items, transcript, status, carried | requests, starts, terminals and checkpoints | the facts; a seat's own model, which its facts join with its members', its rows' `model` |
//! | `participants`: `activity` | a working seat's last `seat-turn` tool and target; a member's first checkpoint, its finish or last checkpoint; a seat's start and terminal | the facts' `tool`, `target`, `started_at`, `finish` and `last_at`; the trail |
//! | `participants`: `terminal_line`, `session_id` | a member's last `panel-member-finished`; the session record's `session_id` | the facts' `finish` and `session_id` |
//! | `participants`: `checkpoints` | every checkpoint | none: the seat view's checkpoint pages |
//! | `live` | the open attempt's checkpoints: each member's first, its last `seat-turn`'s turn and tool | `seat::row::live` |
//! | `phases`: name, visits, current, strategy, returns | phase entries, rulings, the fold | the trail |
//! | `phases`: `columns`, `plain` | the newest effect's checkpoints: its finished sequence steps' names and its members in first order | `seat::row::inner`; each node's cells the facts' and its own model, its state the facts' and the word its rows' `pin` keeps |
//! | `journal` | every event | the journal page; each row's model and boundary from its own payload, the trail's starts and the facts |
//! | `journal`: `causation_seq` | every event's id | the causes, by `event_index`'s ids |
//! | `egress` | every egress checkpoint of a run that pins the policy | egress evidence at the opened head |
//! | `event_count` | every event, counted | the opened head's seq, a position from 1 |
//! | `dashboard`: path, decision, last seat, last review | phases, rulings, terminals | the trail, the last visit ending at the head's stamp, which the summary row keeps whole |
//! | `dashboard`: a visit's `model` | every model its checkpoints and terminals reported | `seat::row::models` |
//! | `scopes`, `view_version` | nothing of the run | nothing |

use std::collections::BTreeMap;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::fold::{fold, RunState};
use brokkr_core::seat::row::SeatRow;
use rusqlite::{params, OptionalExtension};

use crate::seat_read::Seat;
use crate::seat_summary::rows_at;
use crate::{head_of, patiently, Opened, SeatRead, SeatRows, Store, StoreError};

/// The journal rows one page holds, as many as a seat's checkpoint page
/// and the fleet's page of runs hold (ruling 7).
const JOURNAL_PAGE: u64 = 50;

/// Whether a run's summary row records the fold's refusal, and the head's
/// stamp it keeps whole, read only where it stands, folded, at the head it
/// is asked at: never the head's envelope, which a park's reason may
/// stretch, parsed by SQLite for its stamp.
const REFUSED: &str = "SELECT refusal_seq IS NOT NULL,
         COALESCE(last_recorded_at_whole, last_recorded_at) FROM run_summary
     WHERE run_id = ?1 AND folded_seq = ?2 AND folded_hash = ?3
       AND head_seq = ?2 AND head_hash = ?3";

/// What the run view reads of one run at the head its opening verified.
#[derive(Debug, Clone)]
pub enum RunRead {
    /// Read at that head: the trail's envelopes in seq order, the seat
    /// rows, and a page of the journal's envelopes, checkpoints included,
    /// in seq order. A page holds every row after the cursor it was asked
    /// past up to 50 or the head; the next page is asked past its last
    /// row's seq, and the page whose last row is the head is the last.
    /// `causes` holds the seq each of the page's causation ids names, an
    /// id no event of the run carries holding none; `state` is the fold
    /// at the head, none where it refuses there; `last_at` is the head's
    /// stamp.
    Current {
        trail: Vec<EventEnvelope>,
        /// The attempt egress checkpoints, in seq order, at the same head.
        egress: Vec<EventEnvelope>,
        seats: Vec<SeatRow>,
        page: Vec<EventEnvelope>,
        causes: BTreeMap<String, u64>,
        state: Option<Box<RunState>>,
        last_at: String,
    },
    /// Not read at that head: the journal's event index or summary is not
    /// read, the run's last event is no longer the head it was opened at,
    /// it has none, its seat rows or its summary row do not stand at its
    /// head, a row of its index names no cause, or its trail does not
    /// begin at its first event. The reader reads the run the kept way
    /// (ruling 8).
    Kept,
}

impl Store {
    /// `run_id`'s run view read at `opened`, the head its opening verified,
    /// its journal page past seq `after` (0 for the first), in one read
    /// transaction, so a peer's append between two of its reads cannot
    /// pass for that head. Each envelope is parsed and not verified: the
    /// opening verified the chain to that head, and an event the read
    /// finds there is refused as no row, never skipped.
    pub fn run_read(
        &self,
        run_id: &str,
        opened: &Opened,
        after: u64,
    ) -> Result<RunRead, StoreError> {
        self.run_read_with(run_id, opened, after, || {})
    }

    /// A page of the participant `seat`'s checkpoints in `run_id`, read at
    /// `opened`, the head its opening verified, newest first and each
    /// below `before` where a page resumes, in one read transaction, with
    /// the run view's read's checks (the seat view's read, `seat_read.rs`).
    /// `rows` is handed, once a page, the start each attempt on the page
    /// last names, one at a time in seq order, each dropped once `rows` has
    /// made of it what makes a checkpoint's row; each checkpoint's envelope
    /// is then parsed and not verified, made into its row, and dropped.
    pub fn seat_read<T, R: FnMut(&EventEnvelope) -> T>(
        &self,
        run_id: &str,
        opened: &Opened,
        seat: Seat<'_>,
        before: Option<u64>,
        mut rows: impl FnMut(&mut dyn Iterator<Item = EventEnvelope>) -> R,
    ) -> Result<SeatRead<T>, StoreError> {
        self.seat_at(run_id, opened, || {
            self.seat_page(run_id, opened, seat, before, &mut rows)
        })
    }

    /// `run_id`'s seat rows read at `opened`, the head its opening
    /// verified, in one read transaction, with the run view's read's
    /// checks (`brokkr stats costs`, decision 0089 ruling 7): [`SeatRows::Stale`]
    /// wherever that read is [`RunRead::Kept`] for its head, its seat rows
    /// or its summary row, so the reader reads the run the kept way.
    pub fn seat_rows_at(&self, run_id: &str, opened: &Opened) -> Result<SeatRows, StoreError> {
        patiently("load", self.patience, &self.path, || {
            let _snapshot = self.conn.unchecked_transaction()?;
            let Some(seats) = self.seated_at(run_id, opened, &mut || {})? else {
                return Ok(SeatRows::Stale);
            };
            Ok(match self.refused_at(run_id, opened)? {
                Some(_) => SeatRows::Current(seats),
                None => SeatRows::Stale,
            })
        })
    }

    /// [`Store::run_read`], `between` run after the run's head is read and
    /// before its seat rows, trail and page are: the instant a peer's
    /// append lands, which the tests stage.
    pub(crate) fn run_read_with(
        &self,
        run_id: &str,
        opened: &Opened,
        after: u64,
        mut between: impl FnMut(),
    ) -> Result<RunRead, StoreError> {
        patiently("load", self.patience, &self.path, || {
            let _snapshot = self.conn.unchecked_transaction()?;
            self.read_at(run_id, opened, after, &mut between)
        })
    }

    fn read_at(
        &self,
        run_id: &str,
        opened: &Opened,
        after: u64,
        between: &mut impl FnMut(),
    ) -> Result<RunRead, StoreError> {
        let Some(seats) = self.seated_at(run_id, opened, between)? else {
            return Ok(RunRead::Kept);
        };
        let Some(summary) = self.refused_at(run_id, opened)? else {
            return Ok(RunRead::Kept);
        };
        self.paged_at(run_id, opened, after, seats, summary)
    }

    /// `run_id`'s seat rows at `opened`, inside a read already begun: none
    /// where it is not read there ([`Store::headed_at`]) or its seat rows
    /// do not stand there.
    fn seated_at(
        &self,
        run_id: &str,
        opened: &Opened,
        between: &mut impl FnMut(),
    ) -> Result<Option<Vec<SeatRow>>, StoreError> {
        if !self.headed_at(run_id, opened)? {
            return Ok(None);
        }
        between();
        let head = (opened.seq, opened.hash.as_str());
        Ok(match rows_at(&self.conn, run_id, head)? {
            SeatRows::Current(seats) => Some(seats),
            SeatRows::Stale => None,
        })
    }

    /// Whether `run_id` is read at `opened`, inside a read already begun:
    /// not where the journal's event index or summary is not read, the
    /// run's last event is not that head, or it has none. The run view's
    /// read and the seat view's ([`Store::seat_read`]) each check so, and
    /// read the kept way where it is not.
    pub(crate) fn headed_at(&self, run_id: &str, opened: &Opened) -> Result<bool, StoreError> {
        if !(self.reads_index()? && self.pages()?) {
            return Ok(false);
        }
        let (seq, hash) = head_of(&self.conn, run_id)?;
        Ok((seq, hash.as_str()) == (opened.seq, opened.hash.as_str()) && seq != 0)
    }

    /// The rest of the read at `opened`, whose `seats` stand there and
    /// whose summary row says whether the fold was `refused` there and
    /// the head's stamp: the page past `after` and what caused its rows,
    /// the trail and the fold.
    fn paged_at(
        &self,
        run_id: &str,
        opened: &Opened,
        after: u64,
        seats: Vec<SeatRow>,
        (refused, last_at): (bool, String),
    ) -> Result<RunRead, StoreError> {
        // The opening verified each seq the position it holds, from 1 to
        // the head, so a page's seqs are its keys.
        let last = after.saturating_add(JOURNAL_PAGE).min(opened.seq);
        let page: Vec<u64> = (after.saturating_add(1)..=last).collect();
        let page = self.envelopes_at(run_id, &page)?;
        let Some(causes) = self.index_causes(run_id, &caused(&page))? else {
            return Ok(RunRead::Kept);
        };
        // A run's first event is its start, never a checkpoint: a trail
        // that does not begin there is no writer's, and reads the kept way.
        let trail = self.index_trail(run_id)?;
        if trail.first() != Some(&1) {
            return Ok(RunRead::Kept);
        }
        let trail = self.envelopes_at(run_id, &trail)?;
        let egress = if trail[0]
            .payload
            .get("manifest")
            .and_then(|manifest| manifest.get(brokkr_core::egress::MANIFEST_FIELD))
            .is_some()
        {
            self.egress_checkpoints(run_id)?
        } else {
            Vec::new()
        };
        Ok(RunRead::Current {
            state: (!refused)
                .then(|| folded(&trail, opened))
                .flatten()
                .map(Box::new),
            last_at,
            trail,
            egress,
            seats,
            page,
            causes,
        })
    }

    fn egress_checkpoints(&self, run_id: &str) -> Result<Vec<EventEnvelope>, StoreError> {
        use crate::event_index::{seqs, CHECKPOINTED};
        use std::sync::LazyLock;

        // The chain was verified at this head. Only egress checkpoints
        // need decoding into envelopes, independent of the requested page.
        static SQL: LazyLock<String> = LazyLock::new(|| {
            format!(
                "SELECT ix.seq FROM event_index ix JOIN events e
                 ON e.run_id = ix.run_id AND e.seq = ix.seq
             WHERE ix.run_id = ?1 AND ix.type = '{CHECKPOINTED}'
               AND EXISTS (SELECT 1 FROM json_each(e.envelope, '$.payload') WHERE key = 'egress')
             ORDER BY ix.seq"
            )
        });
        let seqs = seqs(&self.conn, &SQL, params![run_id])?;
        self.envelopes_at(run_id, &seqs)
    }

    /// Whether `run_id`'s summary row records the fold's refusal at
    /// `opened`, and the head's stamp, none where it does not stand there.
    fn refused_at(
        &self,
        run_id: &str,
        opened: &Opened,
    ) -> Result<Option<(bool, String)>, StoreError> {
        let head = params![run_id, opened.seq as i64, opened.hash];
        let refused = self
            .conn
            .query_row(REFUSED, head, |row| Ok((row.get(0)?, row.get(1)?)));
        Ok(refused.optional()?)
    }
}

/// The causation ids `page`'s rows name.
fn caused(page: &[EventEnvelope]) -> Vec<&str> {
    let ids = page
        .iter()
        .filter_map(|event| event.causation_id.as_deref());
    ids.collect()
}

/// The fold at `opened` of the run whose trail is `trail`: a checkpoint
/// only checks the effect it names is open, so the trail folds to the
/// run's state but for the seq and hash the head moves it to.
fn folded(trail: &[EventEnvelope], opened: &Opened) -> Option<RunState> {
    fold(trail).ok().map(|state| RunState {
        seq: opened.seq,
        last_hash: opened.hash.clone(),
        ..state
    })
}

#[cfg(test)]
mod tests;
