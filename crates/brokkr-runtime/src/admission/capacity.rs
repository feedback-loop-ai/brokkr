//! The capacity half of decision 0068 ruling 3 (#430's third slice): an
//! entry nothing else stops starts only when the machine has room for it,
//! as its host configuration ([`super::host`]) declares that room.
//!
//! One manifest reader measures both the entry, compiled as it would be at start, and
//! each running run, as pinned in the journal. Each candidate, including a fallback, names
//! its provider and the route pinned for each concrete model id (`run-manifest/v14`).
//! That route is the id's prefix before the first `/` (decision 0036 ruling 2) or the
//! driver's default, as dsh serves a bare id on `deepseek-official`. The admitting
//! workspace uses those pins directly. Missing or unreadable pins refuse measurement.
//! A run counts once against each provider and route it seats. A `shared-local` seat
//! counts only against its route (ruling 5). A run builds in a box when any hands site
//! has a boxed boundary.
//!
//! The checks run in a fixed order, and the first unmet one is the reason
//! recorded: the host configuration is declared and readable; the entry's
//! seats can be measured, and every running run says what it seats; every
//! provider and route the entry seats is declared, and so is the journal's
//! run ceiling ([`runs`], decision 0110 ruling 7); every provider and route
//! is out of a cool-down; the journal's running runs are below its run
//! ceiling; each provider and cloud route is below its ceiling; each shared-local
//! route is below its own; each free-space floor, in the file's order,
//! finds the free bytes of the filesystem it names at or above it, each
//! judged by its own number though another on the same filesystem holds;
//! and, for an entry that builds in a box, the boxed builds running are
//! below their ceiling. A measured pass needs no run ceiling and judges the
//! entry's demand last (decision 0125, [`super::demand`]). Nothing
//! latches: each pass measures afresh.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io::{self, ErrorKind};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::fold::{fold, Status};
use brokkr_core::realms::Boundary;
use brokkr_store::{
    Claim, Claiming, Cooldown, CooldownAggregate, EntryState, Generation, QueueEntry, Store, Turns,
    Wait,
};
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use super::demand::{Judge, Machine};
use super::host::{self, At, HostConfig, Hosting, Place, Provider, Route, RouteClass};
use super::{awaiting, came_to, AdmissionError, Judged, Reason};
use crate::capabilities::manifest::ModelPins;
use crate::launch::{LaunchError, QueuedLaunch};
use census::{census, Census};
use journal::Journal;

mod bound;
mod census;
use bound::bind;
mod journal;
mod runs;
mod words;

use super::cooling;
type Stamp = time::OffsetDateTime;
/// The machine an admission pass measures, its effects injected: where
/// its host configuration is, the temp directory a `temp` floor measures,
/// how the free bytes under a path are measured, and, where the pass sizes
/// entries by demand (decision 0125), the journals and measures it reads.
pub struct Host<'a> {
    pub file: &'a Path,
    pub temp: &'a Path,
    pub free: &'a dyn Fn(&Path) -> io::Result<u64>,
    pub machine: Option<&'a Machine<'a>>,
}

/// Why the machine has no room for an entry now: the limit, and what was
/// measured against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capacity {
    /// Nothing at the host configuration's path declares capacity.
    Undeclared(PathBuf),
    /// The host configuration's path holds something that cannot be read.
    Unreadable {
        path: PathBuf,
        kind: ErrorKind,
    },
    /// What the entry seats cannot be measured.
    Unmeasured(Unmeasurable),
    /// A running run whose manifest does not say what it seats.
    RunUnmeasured {
        run: String,
        why: Unmeasurable,
    },
    ProviderUndeclared(String),
    RouteUndeclared {
        provider: String,
        route: String,
    },
    /// The host configuration at the path declares no run ceiling: a v1,
    /// v2 or v3 file (decision 0110 ruling 7).
    RunsUndeclared(PathBuf),
    /// The journal's running runs are at its run ceiling.
    RunsFull {
        running: usize,
        ceiling: u32,
    },
    ProviderFull {
        provider: String,
        running: usize,
        ceiling: u32,
    },
    RouteFull {
        provider: String,
        route: String,
        class: RouteClass,
        running: usize,
        ceiling: u32,
    },
    /// The filesystem a free-space floor names cannot be measured.
    FloorUnmeasured {
        at: Measured,
        kind: ErrorKind,
    },
    FloorLow {
        at: Measured,
        free: u64,
        floor: u64,
    },
    BoxedFull {
        running: usize,
        ceiling: u32,
    },
    CoolingDown {
        provider: String,
        route: String,
        /// What the route stands at, each end with the row it came from: a
        /// probe's hold, which no time ends (the return of fix round
        /// 0106b1r12), with its own deadline and words, and the latest
        /// ordinary row with its own (fix round 0106b1r15, L1). Boxed, so
        /// every other refusal stays small.
        standing: Box<CooldownAggregate>,
    },
}

/// Why what a run seats cannot be measured.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Unmeasurable {
    /// The entry's bundle does not compile as its start would compile it.
    #[error("{0}")]
    Compile(Shared<LaunchError>),
    /// A manifest's capability records do not pin what it seats.
    #[error("{0}")]
    Manifest(Shared<serde_json::Error>),
    /// A site's model pin could not be read as one concrete id, on the
    /// flags named; an agent candidate's names none.
    #[error(
        "site '{site}' pins a model that cannot be read as one concrete id{}",
        on_flags(.flags)
    )]
    Pin { site: String, flags: Vec<String> },
}

/// The flags a pin could not be read on, where it names any.
fn on_flags(flags: &[String]) -> String {
    match flags.is_empty() {
        true => String::new(),
        false => format!(" on {}", flags.join(", ")),
    }
}

/// An error a reason carries whole, shared by its clones: equal only to
/// itself, because an error has no equality of its own and its text is
/// not one (decision 0071 ruling 8).
#[derive(Debug)]
pub struct Shared<E>(Arc<E>);

impl<E> Shared<E> {
    pub(crate) fn new(error: E) -> Shared<E> {
        Shared(Arc::new(error))
    }
}

impl<E> Clone for Shared<E> {
    fn clone(&self) -> Shared<E> {
        Shared(Arc::clone(&self.0))
    }
}

impl<E> PartialEq for Shared<E> {
    fn eq(&self, other: &Shared<E>) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<E> Eq for Shared<E> {}

impl<E: fmt::Display> fmt::Display for Shared<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Judge the machine's room for each entry in `queue` that nothing else
/// stops, recording the first unmet check as its reason. The host
/// configuration and the running runs are read once, and only when some
/// entry is judged; the unstarted runs are named on every pass.
pub(super) fn sized(
    store: &Store,
    host: &Host<'_>,
    now: Stamp,
    queue: Vec<Judged>,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    sized_queue(store, host, now, queue, false)
}

/// Size the queue and return its admitted entries in turn order.
pub(super) fn sized_for_dispatch(
    store: &Store,
    host: &Host<'_>,
    now: Stamp,
    queue: Vec<Judged>,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    sized_queue(store, host, now, queue, true)
}

fn unstopped(judged: &Judged) -> bool {
    judged
        .verdict
        .as_ref()
        .is_some_and(|verdict| verdict.reasons.is_empty())
}

fn sized_queue(
    store: &Store,
    host: &Host<'_>,
    now: Stamp,
    mut queue: Vec<Judged>,
    dispatch: bool,
) -> Result<(Vec<Judged>, Vec<Reason>), AdmissionError> {
    if !queue.iter().any(unstopped) {
        return Ok((queue, census(store, false)?.unstarted));
    }
    let measure = Measure::take(store, host, now)?;
    let mut demand = Judge::take(store, host, &measure.hosting)?;
    let ranks = size_turns(&mut queue, &measure, &mut demand);
    if dispatch {
        let mut ordered: Vec<_> = ranks.into_iter().zip(queue).collect();
        ordered.sort_by_key(|(rank, _)| *rank);
        queue = ordered.into_iter().map(|(_, entry)| entry).collect();
    }
    let unread = demand.unreadable().into_iter().map(Reason::Demand);
    let named = measure.unstarted.into_iter().chain(unread);
    Ok((queue, named.collect()))
}

/// Each realm gets its first turn where it first appears in the listing.
/// On its turn an entry without room leaves the turn to its own realm.
fn size_turns(queue: &mut [Judged], measure: &Measure<'_>, demand: &mut Judge) -> Vec<usize> {
    let mut by_realm = BTreeMap::<_, VecDeque<_>>::new();
    let mut order = Vec::new();
    for (index, judged) in queue.iter().enumerate() {
        let realm = &judged.entry.realm;
        let entries = by_realm.entry(realm.clone()).or_insert_with(|| {
            order.push(realm.clone());
            VecDeque::new()
        });
        if unstopped(judged) {
            entries.push_back(index);
        }
    }

    let mut ranks = vec![usize::MAX; queue.len()];
    let mut turns = Turns::for_claim(order);
    let mut rank = 0;
    let mut next = |realm: Option<&str>, _| {
        let realm = realm.map(str::to_string);
        Ok::<_, std::convert::Infallible>(by_realm.get_mut(&realm).unwrap().pop_front())
    };
    while let Ok(Some(index)) =
        turns.next(&mut next, |&i| (queue[i].entry.priority, queue[i].entry.id))
    {
        let judged = &mut queue[index];
        size_entry(judged, measure, demand);
        if judged.room.is_some() {
            ranks[index] = rank;
            rank += 1;
            turns.finish_turn();
        }
    }
    ranks
}

fn size_entry(judged: &mut Judged, measure: &Measure<'_>, demand: &mut Judge) {
    let room = measure.room(&judged.entry, &judged.launch, demand.measured());
    let room = room.map_err(Reason::Capacity).and_then(|room| {
        let (sized, fits) = demand.admit(judged.entry.id, &room.recipe);
        judged.demand = sized;
        fits.map(|()| room).map_err(Reason::Demand)
    });
    let verdict = judged
        .verdict
        .as_mut()
        .expect("sizing requires an admission verdict");
    match room {
        Ok(room) => judged.room = Some(room),
        Err(unmet) => verdict.reasons.push(unmet),
    }
}

/// What one pass measured of the machine.
struct Measure<'h> {
    host: &'h Host<'h>,
    hosting: Hosting,
    /// The journal measured, read before what it holds.
    journal: Option<Journal>,
    journal_path: PathBuf,
    /// The events high-water, read before the census.
    high_water: i64,
    cooling: cooling::Cooling,
    live: Arc<Vec<Live>>,
    unstarted: Vec<Reason>,
}

impl<'h> Measure<'h> {
    /// Read the host, the cool-downs and the journal's runs.
    fn take(store: &Store, host: &'h Host<'h>, now: Stamp) -> Result<Measure<'h>, AdmissionError> {
        let hosting = host::read(host.file)?;
        let cooling = cooling::Cooling::of(&store.cooldowns_in_force(now)?);
        let journal = Journal::of(store)?;
        let high_water = store.high_water()?;
        let counted = matches!(hosting, Hosting::Declared(_));
        let Census { live, unstarted } = census(store, counted)?;
        Ok(Measure {
            host,
            hosting,
            journal,
            journal_path: store.path().to_path_buf(),
            high_water,
            cooling,
            live: Arc::new(live),
            unstarted,
        })
    }

    /// Each check in its order; the first unmet one, or the room found for
    /// `read`, as the pass read it. A `measured` pass needs no run ceiling
    /// declared (decision 0125 ruling 7).
    fn room(
        &self,
        read: &QueueEntry,
        launch: &QueuedLaunch,
        measured: bool,
    ) -> Result<Room, Capacity> {
        let config = self.declared()?;
        let entry = Entry::measure(launch, Some(&self.journal_path), Some(&self.journal_path))
            .map_err(Capacity::Unmeasured)?;
        let cooling = cooling::Leg::Held(&self.cooling);
        let runs = match runs::ceiling(config, self.host.file) {
            Err(Capacity::RunsUndeclared(_)) if measured => Ok(None),
            ceiling => ceiling.map(Some),
        };
        let (running, runs) = ceilings(config, self.live.iter(), &entry.lanes, runs, cooling)?;
        floors(config, self.host, entry.scratch.as_deref())?;
        boxed(config, &running, entry.boxed)?;
        Ok(Room {
            journal: self.journal,
            entry: read.clone(),
            high_water: self.high_water,
            digest: entry.digest,
            lanes: entry.lanes,
            boxed: entry.boxed,
            runs,
            config: config.clone(),
            census: Arc::clone(&self.live),
            recipe: entry.recipe,
        })
    }

    /// The host configuration, or why it does not declare capacity.
    fn declared(&self) -> Result<&HostConfig, Capacity> {
        let path = self.host.file.to_path_buf();
        match &self.hosting {
            Hosting::Absent => Err(Capacity::Undeclared(path)),
            Hosting::Unreadable(kind) => Err(Capacity::Unreadable { path, kind: *kind }),
            Hosting::Declared(config) => Ok(config),
        }
    }
}

/// The entry's lanes bound, out of cool-down and below their ceilings,
/// with the runs of `live` counted first. `runs` is the journal's run
/// ceiling, or why the host declares none, judged with the declarations;
/// the ceiling is judged first of the ceilings, and answered beside the
/// count.
fn ceilings<'a>(
    config: &HostConfig,
    live: impl IntoIterator<Item = &'a Live>,
    lanes: &BTreeSet<Lane>,
    runs: Result<Option<NonZeroU32>, Capacity>,
    cooling: cooling::Leg<'_>,
) -> Result<(Running, Option<NonZeroU32>), Capacity> {
    let running = Running::count(live, config)?;
    let bound = bind(config, lanes)?;
    let runs = runs?;
    cooling.room(lanes)?;
    runs.map_or(Ok(()), |runs| runs::below(running.runs, runs))?;
    bound
        .iter()
        .filter(|bound| bound.class() == RouteClass::Cloud)
        .try_for_each(|bound| bound.below(&running, true))?;
    bound
        .iter()
        .filter(|bound| bound.class() == RouteClass::SharedLocal)
        .try_for_each(|bound| bound.below(&running, false))?;
    Ok((running, runs))
}

/// For an entry that builds in a box, the boxed builds running below
/// their ceiling, where the host file declares one.
fn boxed(config: &HostConfig, running: &Running, boxed: bool) -> Result<(), Capacity> {
    match (
        boxed,
        config.boxed_builds.map(|ceiling| ceiling.ceiling.get()),
    ) {
        (true, Some(ceiling)) if running.boxed >= ceiling as usize => Err(Capacity::BoxedFull {
            running: running.boxed,
            ceiling,
        }),
        _ => Ok(()),
    }
}

/// The room a pass found for the one entry it measured it for, as that
/// entry's claim re-checks it (decision 0095 ruling 7): the journal the
/// pass measured; the entry as the pass read it, its id and the pin and
/// latch it was seen under; the events high-water the pass read before
/// its census, the census, the manifest digest of the bundle it compiled
/// and what that bundle seats, under the host configuration it read and
/// the run ceiling that configuration declares, none where a measured pass
/// needs none; and the recipe it sized the entry by (decision 0125).
#[derive(Debug)]
pub struct Room {
    journal: Option<Journal>,
    entry: QueueEntry,
    high_water: i64,
    digest: String,
    lanes: BTreeSet<Lane>,
    boxed: bool,
    runs: Option<NonZeroU32>,
    config: HostConfig,
    census: Arc<Vec<Live>>,
    recipe: String,
}

/// Why a claim's re-check refused it.
enum Recheck {
    /// A wait no longer holds, or the entry has no room now.
    Refused(Reason),
    /// The caller's `claims` answered no inside the transaction.
    Stopped,
    /// A run read again does not fold.
    Failed(Box<AdmissionError>),
}

/// Why a claim took nothing, though nothing failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unclaimed {
    /// A wait no longer holds, or the entry has no room now.
    Refused(Reason),
    /// `claims` answered no once the claim held the journal's write lock:
    /// a dispatcher's stop (decision 0110 ruling 5).
    Stopped,
}

/// An awaited entry, as the claim's transaction reads it.
type Awaiting = (Wait, EntryState, Vec<EventEnvelope>);

impl Room {
    /// Claim the entry this room was measured for, as the pass read it,
    /// for the dispatcher of `generation`, journaling `reason`, and record
    /// this room's digest on the claim, in the journal the pass measured.
    /// Inside the transaction the entry must still be queued under the pin
    /// and latch the pass read, each wait must hold, no lane may be cooling
    /// now, and each run with an event past the pass's high-water is folded
    /// again and counted in place of the census; the journal's runs, the
    /// entry's lanes and the boxed builds are judged again by their
    /// ceilings. An unmet wait or one
    /// at a ceiling now is the inner refusal, and nothing is claimed.
    /// `claims` is asked last inside the transaction, once it holds the
    /// write lock and the re-check passed, immediately before the claim is
    /// written, so a stop asked while the claim waited on another writer
    /// or was re-checked is honoured: a no claims nothing.
    pub(crate) fn claim(
        &self,
        store: &mut Store,
        generation: Generation,
        reason: &str,
        claims: &mut dyn FnMut() -> bool,
    ) -> Result<Result<Claim, Unclaimed>, AdmissionError> {
        self.claim_at(store, generation, reason, claims, Stamp::now_utc())
    }

    /// [`Room::claim`] at `now`, as [`super::pass_within_at`] holds the
    /// pass's: the tests judge a cool-down's end on both gates at one
    /// instant (fix round 0106b1r5, M1).
    pub(crate) fn claim_at(
        &self,
        store: &mut Store,
        generation: Generation,
        reason: &str,
        claims: &mut dyn FnMut() -> bool,
        now: Stamp,
    ) -> Result<Result<Claim, Unclaimed>, AdmissionError> {
        let over = Claiming {
            entry: &self.entry,
            high_water: self.high_water,
            digest: &self.digest,
            generation,
            now,
        };
        let claimed = store.queue_claim_with(&over, reason, self.judge(store.path(), claims));
        match claimed? {
            Ok(claim) => Ok(Ok(claim)),
            Err(Recheck::Refused(reason)) => Ok(Err(Unclaimed::Refused(reason))),
            Err(Recheck::Stopped) => Ok(Err(Unclaimed::Stopped)),
            Err(Recheck::Failed(error)) => Err(*error),
        }
    }

    /// The entry's waits judged again, then the census corrected by the
    /// runs that `moved`, and the entry's room judged again against it.
    fn recheck(
        &self,
        waits: &[Awaiting],
        moved: &[(String, Vec<EventEnvelope>, String)],
        cooling: &[Cooldown],
    ) -> Result<(), Recheck> {
        let failed = |error| Recheck::Failed(Box::new(error));
        for (wait, state, events) in waits {
            let awaited = came_to(state.clone(), events).map_err(failed)?;
            if let Some(unmet) = awaiting(*wait, awaited) {
                return Err(Recheck::Refused(unmet));
            }
        }
        let full = |capacity| Recheck::Refused(Reason::Capacity(capacity));
        let mut now = Vec::new();
        for (run, events, manifest) in moved {
            let state = fold(events).map_err(|source| {
                let run = run.clone();
                failed(AdmissionError::Fold { run, source })
            })?;
            if state.run.status() == Status::Running {
                let seats = Seats::read(manifest);
                now.push(Live {
                    run: run.clone(),
                    seats,
                });
            }
        }
        let stood =
            (self.census.iter()).filter(|live| moved.iter().all(|(run, ..)| *run != live.run));
        let cooling = cooling::Leg::Rows(cooling);
        let live = stood.chain(&now);
        let (running, _) =
            ceilings(&self.config, live, &self.lanes, Ok(self.runs), cooling).map_err(full)?;
        boxed(&self.config, &running, self.boxed).map_err(full)
    }
}

/// Where to measure a free-space floor: a named place with its resolved
/// filesystem path when available, or an explicit path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Measured {
    Place { place: Place, path: Option<PathBuf> },
    Path(PathBuf),
}

impl Measured {
    /// Where `at` is measured for an entry whose seat scratch is
    /// `scratch`, on a host whose temp directory is `temp`.
    fn of(at: &At, scratch: Option<&Path>, temp: &Path) -> Measured {
        let place = |place: Place, path: Option<&Path>| Measured::Place {
            place,
            path: path.map(Path::to_path_buf),
        };
        match at {
            At::Place(Place::SeatScratch) => place(Place::SeatScratch, scratch),
            At::Place(Place::Temp) => place(Place::Temp, Some(temp)),
            At::Path(path) => Measured::Path(path.0.clone()),
        }
    }

    /// Probe only places that resolved to a path.
    fn free(&self, probe: &dyn Fn(&Path) -> io::Result<u64>) -> io::Result<u64> {
        match self {
            Measured::Place { path: None, .. } => Err(io::Error::from(ErrorKind::NotFound)),
            Measured::Place {
                path: Some(path), ..
            }
            | Measured::Path(path) => probe(path),
        }
    }
}

impl fmt::Display for Measured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Measured::Place { place, path } => measured_place(f, *place, path.as_deref()),
            Measured::Path(path) => write!(f, "the filesystem at {}", path.display()),
        }
    }
}

/// The filesystem of a named place. Seat scratch cannot resolve to a
/// filesystem if the engine has no HOME.
fn measured_place(f: &mut fmt::Formatter<'_>, place: Place, path: Option<&Path>) -> fmt::Result {
    match path {
        Some(path) => write!(f, "the {place} filesystem at {}", path.display()),
        None => write!(f, "the {place} filesystem without an engine HOME"),
    }
}

/// Each free-space floor, in the file's order, held: the free bytes on
/// the filesystem it names at or above it. Every floor is measured and
/// judged by its own number, whichever other floor shares its filesystem.
fn floors(config: &HostConfig, host: &Host<'_>, scratch: Option<&Path>) -> Result<(), Capacity> {
    config.floors.0.iter().try_for_each(|declared| {
        let at = Measured::of(&declared.at, scratch, host.temp);
        let floor = declared.floor_bytes.get();
        match at.free(host.free) {
            Err(error) => Err(Capacity::FloorUnmeasured {
                at,
                kind: error.kind(),
            }),
            Ok(free) if free < floor => Err(Capacity::FloorLow { at, free, floor }),
            Ok(_) => Ok(()),
        }
    })
}

/// What a run's manifest says it seats: the capability record of every
/// site, and the boundary each hands site stands behind. A projection of
/// a closed contract, so it reads only the keys it needs.
#[derive(Deserialize)]
struct Pinned {
    capabilities: Sites,
    #[serde(default)]
    boundary: BTreeMap<String, Boundary>,
}

#[derive(Deserialize)]
struct Sites {
    sites: BTreeMap<String, Site>,
}

#[derive(Deserialize)]
struct Site {
    candidates: Vec<Seated>,
}

/// One candidate a site may seat: its provider, and the model ids its
/// compile pinned for it.
#[derive(Deserialize)]
struct Seated {
    provider: String,
    model_pins: ModelPins,
}

/// Each lane one run seats, once, and whether it builds in a box.
#[derive(Debug)]
struct Seats {
    lanes: BTreeSet<Lane>,
    boxed: bool,
}

impl Seats {
    /// What `manifest` pins: a lane for each concrete id of each candidate,
    /// and one with no route for a candidate that takes no model.
    fn of(manifest: Value) -> Result<Seats, Unmeasurable> {
        Seats::pinned(serde_json::from_value(manifest))
    }

    /// [`Seats::of`] a manifest as the journal holds it.
    fn read(manifest: &str) -> Result<Seats, Unmeasurable> {
        Seats::pinned(serde_json::from_str(manifest))
    }

    fn pinned(pinned: Result<Pinned, serde_json::Error>) -> Result<Seats, Unmeasurable> {
        let pinned = pinned.map_err(|error| Unmeasurable::Manifest(Shared(Arc::new(error))))?;
        let mut lanes = BTreeSet::new();
        for (site, Site { candidates }) in pinned.capabilities.sites {
            for Seated {
                provider,
                model_pins,
            } in candidates
            {
                let served = match model_pins {
                    ModelPins::Read(served) => served,
                    ModelPins::Unreadable(flags) => return Err(Unmeasurable::Pin { site, flags }),
                };
                let routes: Vec<Option<String>> = match served.is_empty() {
                    true => vec![None],
                    false => served.into_iter().map(|served| served.route).collect(),
                };
                lanes.extend(routes.into_iter().map(|route| Lane {
                    provider: provider.clone(),
                    route,
                }));
            }
        }
        Ok(Seats {
            lanes,
            boxed: pinned.boundary.values().any(|boundary| boundary.is_boxed()),
        })
    }
}

/// A provider, and the route of it, if any, a seat takes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Lane {
    pub(super) provider: String,
    pub(super) route: Option<String>,
}

/// A running run, with what it seats or why its manifest does not say.
#[derive(Debug)]
pub(crate) struct Live {
    run: String,
    seats: Result<Seats, Unmeasurable>,
}

/// The entry as admission measures it: the lanes its compiled bundle
/// seats, whether it builds in a box, where its seats make scratch, and
/// the digest of the manifest measured.
struct Entry {
    lanes: BTreeSet<Lane>,
    boxed: bool,
    scratch: Option<PathBuf>,
    digest: String,
    recipe: String,
}

impl Entry {
    fn measure(
        launch: &QueuedLaunch,
        journal: Option<&Path>,
        sqlite_journal: Option<&Path>,
    ) -> Result<Entry, Unmeasurable> {
        let unmeasured = |error| Unmeasurable::Compile(Shared(Arc::new(error)));
        let bundle = launch.compiled(sqlite_journal).map_err(unmeasured)?;
        let scratch = launch.scratch_for(journal).map_err(unmeasured)?;
        let digest = bundle.manifest_digest();
        let Seats { lanes, boxed } = Seats::of(bundle.manifest)?;
        Ok(Entry {
            lanes,
            boxed,
            scratch,
            digest,
            recipe: bundle.name,
        })
    }
}

/// What runs now: the runs counted against each provider and each route,
/// and the boxed builds.
#[derive(Debug, Default)]
struct Running {
    providers: BTreeMap<String, usize>,
    routes: BTreeMap<(String, String), usize>,
    boxed: usize,
    /// Every run counted, against the journal's run ceiling.
    runs: usize,
}

impl Running {
    /// Count `live` against `config`, or name the first running run that
    /// does not say what it seats.
    fn count<'a>(
        live: impl IntoIterator<Item = &'a Live>,
        config: &HostConfig,
    ) -> Result<Running, Capacity> {
        let mut running = Running::default();
        for Live { run, seats } in live {
            let seats = seats.as_ref().map_err(|why| Capacity::RunUnmeasured {
                run: run.clone(),
                why: why.clone(),
            })?;
            let providers: BTreeSet<&String> = (seats.lanes.iter())
                .filter(|lane| class(config, lane) == RouteClass::Cloud)
                .map(|lane| &lane.provider)
                .collect();
            for provider in providers {
                *running.providers.entry(provider.clone()).or_default() += 1;
            }
            for lane in &seats.lanes {
                if let Some(route) = &lane.route {
                    let key = (lane.provider.clone(), route.clone());
                    *running.routes.entry(key).or_default() += 1;
                }
            }
            running.boxed += usize::from(seats.boxed);
            running.runs += 1;
        }
        Ok(running)
    }
}

/// The class a lane's route is declared with: a lane with no route, or
/// one the configuration does not declare, is counted as cloud is.
fn class(config: &HostConfig, lane: &Lane) -> RouteClass {
    (lane.route.as_ref())
        .and_then(|route| config.providers.get(&lane.provider)?.routes.get(route))
        .map_or(RouteClass::Cloud, |route| route.class)
}

/// Judge a queued launch candidate against `cooling` and (when `host` is
/// supplied) the host's declared run/provider/route/boxed ceilings and
/// free-space floors using the pass's precomputed `live` census (decision 0131
/// R2; decision 0071 R5).
pub(crate) fn admit_port_entry(
    live: &[Live],
    launch: &QueuedLaunch,
    cooling_rows: &[brokkr_store::Cooldown],
    host: Option<&Host<'_>>,
    journal: Option<&Path>,
) -> Result<(), Capacity> {
    let entry = Entry::measure(launch, journal, None).map_err(Capacity::Unmeasured)?;
    let leg = cooling::Leg::Rows(cooling_rows);
    let Some(host) = host else {
        return leg.room(&entry.lanes);
    };
    let path = host.file.to_path_buf();
    let config = match super::read_host(host.file) {
        Ok(Hosting::Declared(config)) => config,
        Ok(Hosting::Absent) => return Err(Capacity::Undeclared(path)),
        Ok(Hosting::Unreadable(kind)) => return Err(Capacity::Unreadable { path, kind }),
        Err(_) => {
            return Err(Capacity::Unreadable {
                path,
                kind: ErrorKind::Other,
            })
        }
    };
    let runs = runs::ceiling(&config, host.file).map(Some);
    let (running, _) = ceilings(&config, live.iter(), &entry.lanes, runs, leg)?;
    floors(&config, host, entry.scratch.as_deref())?;
    boxed(&config, &running, entry.boxed)?;
    Ok(())
}

/// Measure one running port run's manifest into a [`Live`] census row.
pub(crate) fn live_run_of(
    journal: &brokkr_store::ports::DynJournal,
    run: String,
) -> Result<Live, brokkr_store::StoreError> {
    let seats = Seats::of(journal.manifest(&run)?);
    Ok(Live { run, seats })
}

/// Read every run of `journal` once and return the ones currently `Running`,
/// propagating listing, verification, fold, and manifest errors fail-closed
/// (matching SQLite's `census::census`; decision 0095 ruling 6).
pub(crate) fn port_live_runs(
    journal: &brokkr_store::ports::DynJournal,
) -> Result<Vec<Live>, crate::engine::EngineError> {
    let mut live = Vec::new();
    for run in journal.event_log().list_run_ids()? {
        let events = journal.load_verified(&run)?;
        if super::awaited::never_started(&events) {
            continue;
        }
        let state = brokkr_core::fold::fold(&events)?;
        if state.run.status() != brokkr_core::fold::Status::Running {
            continue;
        }
        live.push(live_run_of(journal, run)?);
    }
    Ok(live)
}

#[cfg(test)]
pub(crate) mod tests;
