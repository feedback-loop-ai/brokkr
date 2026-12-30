//! The run as this engine last read it (#354).
//!
//! A turn used to load the whole journal, re-hash every event and fold
//! it from `run/started`, so a long run paid for its whole history on
//! every turn. The replay keeps what it read: each turn reads only what
//! landed since — the engine's own appends and any peer's, an operator's
//! command included — verified against the head it holds
//! ([`Store::load_after`]), and carries its account over that
//! ([`Account::onto`]), whose fold is the state a whole replay reaches.
//!
//! The account it reaches is handed to the store each turn
//! ([`Store::carry`]), so the turn's appends write the run's summary
//! from the fold the engine decided on (decision 0089 ruling 3). The
//! engine decides on its own fold, never on a summary row (ruling 1).

use std::path::PathBuf;

use brokkr_core::dispatch::bundle_manifest_from_run;
use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_core::fold::{FoldError, RunState};
use brokkr_core::summary::{Account, Carried};
use brokkr_store::Store;

use crate::bundle::{charters_as_started, Bundle};

use super::{
    charter_moved, manifest_diff, operated_repo, refuse_unbuilt, shell,
    verify_dispatch_bundle_bounds, Engine, EngineError, EngineStore,
};

/// The events of one run and the account they come to, as of the last
/// turn. Empty until the first turn, and again after a turn that failed
/// to catch up: an empty replay reads its run whole.
///
/// By design (#354, ask 3) a replay trusts the prefix it already read and
/// verified: a turn reads and verifies only what lies past its head, so a
/// row planted at or below that head after the read is not seen until the
/// run is read whole again: [`Store::load`], and so every export, judges
/// every row of the run.
#[derive(Default)]
pub(super) struct Replay {
    pub(super) events: Vec<EventEnvelope>,
    account: Option<Account>,
    // A signed resume must start at the head the caller authenticated.
    pub(super) pinned: bool,
}

impl Replay {
    pub(super) fn pin(&mut self) -> Option<&[EventEnvelope]> {
        if self.events.is_empty() {
            return None;
        }
        self.pinned = true;
        Some(&self.events)
    }

    /// Bring the replay to `run_id`'s head and hand back the state there.
    /// A replay of another run is not continued: it is read whole.
    pub(super) fn caught_up(
        &mut self,
        store: &mut EngineStore,
        run_id: &str,
    ) -> Result<RunState, EngineError> {
        let (state, delta_start) = self.read(store, run_id)?;
        self.hydrate(store, run_id, delta_start)?;
        Ok(state)
    }

    /// Verify and fold the journal without projecting it into the store.
    fn read(
        &mut self,
        store: &EngineStore,
        run_id: &str,
    ) -> Result<(RunState, usize), EngineError> {
        let (account, delta_start) =
            match self.account.take().filter(|kept| kept.run_id() == run_id) {
                Some(account) => {
                    let prev_len = self.events.len();
                    let (seq, hash) = account.head();
                    let suffix = store.load_after(run_id, seq, hash)?;
                    if std::mem::take(&mut self.pinned) {
                        if let Some(head) = suffix.last() {
                            return Err(brokkr_store::StoreError::HeadMoved {
                                expected_seq: seq,
                                found_seq: head.seq,
                            }
                            .into());
                        }
                    }
                    let carried = account.onto(&suffix);
                    self.events.extend(suffix);
                    let next = match carried {
                        Carried::Account(account) => *account,
                        // A repair in the suffix named events this replay
                        // already applied: refold the whole journal it holds
                        // (decision 0108 ruling 4, L7).
                        Carried::Refold => Account::whole(run_id, &self.events),
                    };
                    (next, prev_len)
                }
                None => {
                    self.events = store.load(run_id)?;
                    (Account::whole(run_id, &self.events), 0)
                }
            };
        let account = account.carried();
        let state = account.state().map_err(FoldError::clone)?.clone();
        self.account = Some(account);
        Ok((state, delta_start))
    }

    fn hydrate(
        &mut self,
        store: &mut EngineStore,
        run_id: &str,
        delta_start: usize,
    ) -> Result<(), EngineError> {
        let account = self
            .account
            .take()
            .expect("hydrate follows a successful read");
        store.sync_run_cooldowns(run_id, &self.events[delta_start..])?;
        store.carry(account.clone());
        self.account = Some(account);
        Ok(())
    }
}

impl Engine {
    /// Resume uses the exact pinned bundle or refuses with a diagnostic.
    pub fn resume(
        store: Store,
        bundle: Bundle,
        run_id: &str,
        repo: Option<PathBuf>,
    ) -> Result<Engine, EngineError> {
        let mut engine = Self::load_locked(EngineStore::sqlite(store), bundle, run_id, repo)?;
        engine.hydrate_resume()?;
        Ok(engine)
    }

    /// Hold the run through authentication and hydration of this exact replay.
    pub(crate) fn load_locked(
        store: EngineStore,
        bundle: Bundle,
        run_id: &str,
        repo: Option<PathBuf>,
    ) -> Result<Engine, EngineError> {
        // Refused at once where another process drives the run: nothing is
        // read, and nothing is written (decision 0108 ruling 1).
        let lock = crate::run_lock::take_for_store(&store, run_id)?;
        let mut engine = Engine::load_resume(store, bundle, run_id, repo)?;
        engine.run_lock = Some(lock);
        Ok(engine)
    }

    /// Borrow the history loaded under the run lock for resume authentication.
    /// The first catch-up must still see this head before the engine acts.
    pub fn pin_resume_history(&mut self) -> Option<&[EventEnvelope]> {
        self.run_lock.as_ref()?;
        self.replay.pin()
    }

    pub(crate) fn hydrate_resume(&mut self) -> Result<(), EngineError> {
        self.replay.hydrate(&mut self.store, &self.run_id, 0)
    }

    /// [`Engine::resume`]'s checks and facts without its lock. A member
    /// retry reads and commands a run a live driver may hold and drives
    /// nothing, so it is no second driver (decision 0108 ruling 2); every
    /// driving entry goes through [`Engine::resume`].
    pub(crate) fn resumed(
        store: EngineStore,
        bundle: Bundle,
        run_id: &str,
        repo: Option<PathBuf>,
    ) -> Result<Engine, EngineError> {
        let mut engine = Self::load_resume(store, bundle, run_id, repo)?;
        engine.hydrate_resume()?;
        Ok(engine)
    }

    fn load_resume(
        store: EngineStore,
        bundle: Bundle,
        run_id: &str,
        repo: Option<PathBuf>,
    ) -> Result<Engine, EngineError> {
        refuse_unbuilt(&bundle)?;
        let pinned = store.manifest(run_id)?;
        let pinned_bundle = bundle_manifest_from_run(&pinned)?;
        if let Some(dispatch) = brokkr_core::dispatch::dispatch_from_run(&pinned)? {
            dispatch.verify(time::OffsetDateTime::now_utc(), &bundle.manifest_digest())?;
            verify_dispatch_bundle_bounds(&dispatch, &bundle)?;
        }
        // The boundary needs no second fence here: the manifest pins it
        // per hands site, so a bundle compiled under another word is a
        // manifest mismatch whose diff names `boundary` (design DD3).
        if pinned_bundle != bundle.manifest {
            let detail = manifest_diff(&pinned_bundle, &bundle.manifest);
            return Err(EngineError::ManifestMismatch {
                run_id: run_id.to_string(),
                detail,
            });
        }
        // An equal manifest is the pinned identity, not the pinned bytes:
        // each charter it names is read again through its owner, whether the
        // run pinned a world or none (rebuild unit 19), and must be the
        // binding the run STARTED over: the bundle here may be compiled
        // again, and a recompile binds an equal-byte retarget afresh without
        // moving the manifest (review return F1). A pin that does not answer
        // for itself is tampering, and refuses before any charter is read.
        let world = crate::realms::World::from_manifest(&pinned)?;
        let mut replay = Replay::default();
        let (state, _) = replay.read(&store, run_id)?;
        let feature = state.feature;
        let started = replay
            .events
            .first()
            .filter(|event| event.event_type == EventType::RunStarted)
            .and_then(|event| event.payload.get("charters"));
        charters_as_started(&bundle, started).map_err(charter_moved)?;
        let entry = replay
            .events
            .first()
            .map(|event| brokkr_core::entry::RunEntry::of_started(&event.payload))
            .transpose()?
            .flatten();
        if let Some(entry) = &entry {
            crate::bundle::entry::admit(&bundle, &entry.phase)?;
        }
        // Resume takes no map — and needs none: the world it believed in
        // is pinned in the manifest just read, content and all, so it is
        // rehydrated from evidence rather than off a disk that may have
        // moved on.
        let mut engine = shell(
            store,
            bundle,
            run_id.to_string(),
            feature.unwrap_or("unknown".to_string()),
            operated_repo(repo),
        );
        engine.entry = entry;
        engine.world = world;
        engine.replay = replay;
        Ok(engine)
    }
}

#[cfg(test)]
mod tests;
