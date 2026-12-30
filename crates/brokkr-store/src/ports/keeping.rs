//! The page rows a writer keeps over the ports (decision 0089 over
//! decision 0128): the run's reading carried from append to append, so a
//! store that keeps rows is handed one without the run's events being read
//! again.

use std::sync::{Mutex, PoisonError};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::page::{Kept, Row};
use brokkr_core::summary::{Account, Carried, Listing};

use serde::{Deserialize, Serialize};

use super::{append_ops::AppendState, EventLog, ProjectionStore, SqliteProjectionStore};
use crate::StoreError;

/// What [`ProjectionStore::kept_runs`] is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptAsk {
    /// Named fleet candidates, with their index heads and any wait events.
    FleetOf(Vec<String>),
    /// Recheck retained fleet rows by event key, even without a kept row.
    HeadsOf(Vec<String>),
    /// Every run, its page row alone.
    Rows,
    /// Every run, whole.
    Whole,
    /// These runs, whole.
    WholeOf(Vec<String>),
}

/// One run as [`ProjectionStore::kept_runs`] lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListedRun {
    pub run_id: String,
    /// What is kept of it, only where that stands at the run's head.
    pub kept: Option<KeptRow>,
}

/// A run's page row, or all that is kept of it, as the ask had it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptRow {
    /// Page row, indexed head and optional wait event, without whole values.
    Fleet(Box<Row>, (u64, String), Option<Box<EventEnvelope>>),
    /// Only the event key for a fleet recheck, never an admission check.
    Head(u64, String),
    Row(Box<Row>),
    Whole(Box<Kept>),
}

/// A run as its writer last read it, and what lists it.
struct Reading {
    account: Account,
    feature: String,
    created_at: String,
}

impl Reading {
    /// `run_id` as `events`, its whole stream in `log`, state it.
    fn of(
        log: &dyn EventLog,
        run_id: &str,
        events: &[EventEnvelope],
    ) -> Result<Reading, StoreError> {
        let manifest = log.manifest(run_id)?;
        let metadata = log.run_metadata(run_id)?;
        let (feature, created_at) =
            SqliteProjectionStore::resolve_listing(events, Some(&manifest), metadata.as_ref());
        Ok(Reading {
            account: Account::whole(run_id, events),
            feature: feature.to_string(),
            created_at: created_at.to_string(),
        })
    }

    /// `run_id` read whole from `log`, and the event at its head.
    fn whole(
        log: &dyn EventLog,
        run_id: &str,
    ) -> Result<(Reading, Option<EventEnvelope>), StoreError> {
        let mut events = log.read_stream(run_id, 1)?;
        super::verify_chain_checked(run_id, (0, brokkr_core::canonical::ZERO_HASH), &events)?;
        let reading = Reading::of(log, run_id, &events)?;
        Ok((reading, events.pop()))
    }

    /// This reading carried over `appended`, or `None` where they do not
    /// follow on it or a repair among them reaches below it.
    fn onto(self, run_id: &str, appended: &[EventEnvelope]) -> Option<Reading> {
        let first = appended.first()?;
        let follows = self.account.run_id() == run_id
            && self.account.head() == (first.seq - 1, first.previous_hash.as_str());
        if !follows {
            return None;
        }
        match self.account.onto(appended) {
            Carried::Account(account) => Some(Reading {
                account: *account,
                ..self
            }),
            Carried::Refold => None,
        }
    }

    fn kept(&self, head: Option<&EventEnvelope>) -> Kept {
        let listing = Listing {
            feature: &self.feature,
            created_at: &self.created_at,
        };
        Kept::of_account(self.account.run_id(), &self.account, listing, head)
    }
}

/// The one run a journal's writer last appended to: a driver writes one.
#[derive(Default)]
pub(super) struct Keeping(Mutex<Option<Box<Reading>>>);

impl Keeping {
    /// Carry `run_id`'s reading over `appended`, which the log now holds,
    /// and keep its row.
    ///
    /// A batch of nothing but checkpoints is carried and not kept: they are
    /// nearly every event of a run, and a listing reads a run that is
    /// amid them from its events. Nor is a row kept inside a fence whose
    /// commit is still to come. The events are the record, so a row that
    /// could not be kept fails no append: it stands behind its run's head
    /// until the next is kept, and no reader is handed it.
    pub(super) fn follow(
        &self,
        log: &dyn EventLog,
        projections: &dyn ProjectionStore,
        run_id: &str,
        appended: &[EventEnvelope],
    ) {
        if !projections.keeps_runs() {
            return;
        }
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let carried = slot.take().and_then(|held| held.onto(run_id, appended));
        // A run's first batch is its whole stream, so nothing is read.
        let begins = appended.first().is_some_and(|event| event.seq == 1);
        let carried = match carried {
            None if begins => Reading::of(log, run_id, appended).ok(),
            carried => carried,
        };
        let rests = appended
            .iter()
            .all(|event| event.event_type == EventType::EffectCheckpointed)
            || matches!(AppendState::of(log, run_id), AppendState::Shared(_));
        if rests {
            *slot = carried.map(Box::new);
            return;
        }
        let (reading, head) = match carried {
            Some(reading) => (reading, appended.last().cloned()),
            None => match Reading::whole(log, run_id) {
                Ok(read) => read,
                Err(_) => return,
            },
        };
        let _ = projections.keep_run(&reading.kept(head.as_ref()));
        *slot = Some(Box::new(reading));
    }
}

/// `run_id` folded from its whole stream in `log`, as a store keeps it.
pub fn folded_run(log: &dyn EventLog, run_id: &str) -> Result<Kept, StoreError> {
    let (reading, head) = Reading::whole(log, run_id)?;
    Ok(reading.kept(head.as_ref()))
}

/// Fold and keep every run whose kept row stands behind its head, and say
/// how many were. A run that does not read keeps nothing: its reader says
/// why. `stop` is asked before each run, for one is the longest wait.
pub fn catch_up_runs(
    log: &dyn EventLog,
    projections: &dyn ProjectionStore,
    stop: &dyn Fn() -> bool,
) -> Result<usize, StoreError> {
    let listed = projections.kept_runs(&KeptAsk::Rows)?.unwrap_or_default();
    let mut caught = 0;
    for run in listed.iter().filter(|run| run.kept.is_none()) {
        if stop() {
            break;
        }
        if let Ok(kept) = folded_run(log, &run.run_id) {
            projections.keep_run(&kept)?;
            caught += 1;
        }
    }
    Ok(caught)
}
