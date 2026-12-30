//! The engine records each live attempt's process group and descendants (#403) so both
//! the attempt's own end and the engine's stop reach its whole tree.
//!
//! The first attempt makes the engine a child subreaper on Linux, starts the thread that
//! records descendants and attributes adopted orphans, and installs the stop handler.
//! SIGINT, SIGTERM, SIGHUP and SIGQUIT then end every attempt before the engine exits.
//! Drivers lead their own sessions, so only the handler relays the engine group's signals.
//! SIGKILL cannot be caught or relayed.
//!
//! The registry lock serializes table reads, so "the read before" names one read.
//! Git questions may fork beside each other, and beside nothing else (`FORKING`).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, DerefMut};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock, PoisonError, RwLock, RwLockWriteGuard};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use rustix::process::getpgrp;
use rustix::process::{getpid, Pid};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use super::before::Before;
use super::spawned::{self, Spawned};
use super::table::{self, Entry, Identity, TableError};
use super::tree::{self, Bounds, GroupRefusal, Host, Unsettled};
use super::usage::Meter;
use crate::adapter_data::{AdapterKind, VIBE_STAGE_ROOT};
use crate::AttemptUsage;

mod stage;
use stage::Stage;

/// How often every live attempt's tree is walked: the engine's own subtree
/// on Linux, the full table on macOS. On Linux the walk only says whether
/// the full table needs reading; admission, every kill and that snapshot
/// read the full table (#918).
const TRACK: Duration = Duration::from_millis(100);

/// Exit status for an unproven stop. A proven stop exits with 128 plus the signal.
const UNPROVEN_STOP: i32 = 125;

/// What an attempt runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Runs {
    Driver,
    Question,
}

struct Live {
    runs: Runs,
    /// Created by this engine before start. Never accept a cleanup path
    /// from a driver, the site input or the workspace.
    stage: Option<Arc<Stage>>,
    group: Pid,
    /// Is the leader unreaped, so its pid still names this group? Cleared
    /// by `close`, before the reap, under the lock the stop handler takes.
    open: bool,
    recorded: BTreeSet<Identity>,
    /// What ran before this attempt began: none of it is its. It also says
    /// whether the attempt was admitted on the children alone (`Live::asks`).
    before: Before,
    /// Orphans the engine adopted that this attempt and another could
    /// each have left: ended with it, and it parks on them.
    doubted: BTreeSet<Identity>,
    /// The youngest birth the first read that found nothing of the
    /// attempt running showed; `None` while something of it runs. An
    /// orphan born later is not its.
    ended: Option<u64>,
    /// What the tick measured of its tree, and when it was spawned
    /// (`usage`): read by nothing but the attempt's report.
    meter: Meter,
    spawned: Instant,
}

type Table = fn() -> Result<Vec<Entry>, TableError>;

/// The engine's live attempts, and what its reads of the table found.
struct Registry {
    attempts: BTreeMap<u64, Live>,
    /// Orphans the engine adopted that no attempt could have left: the
    /// engine's own.
    unowned: BTreeSet<Identity>,
    /// The last read, reusable by every caller that asked for one before it began.
    latest: Option<Read>,
    /// The last tick's walk, compared by identity and state. It is the
    /// tick's own memory, never an attribution: nothing here reaches
    /// `observe`, `record`, `recorded`, `doubted` or a kill. Nor does what
    /// the meter reads of the same rows (`Registry::meter`): usage reaches
    /// no attribution, kill or cleanup, only the attempt's report. `None`
    /// means there is no previous walk, so the next tick must read the
    /// table.
    #[cfg(target_os = "linux")]
    walk: Option<table::Sighted>,
    /// A changed walk still owes a snapshot until a full read succeeds, even if
    /// a walk in between is quiet.
    #[cfg(target_os = "linux")]
    owed: bool,
}

struct Read {
    table: Table,
    began: Instant,
    entries: Vec<Entry>,
}

static LIVE: Mutex<Registry> = Mutex::new(Registry {
    attempts: BTreeMap::new(),
    unowned: BTreeSet::new(),
    latest: None,
    #[cfg(target_os = "linux")]
    walk: None,
    #[cfg(target_os = "linux")]
    owed: false,
});
/// Shared by Git questions, each from the read before its fork to its
/// registration, so none waits for another's fork and exec; held alone by
/// whatever else takes the registry (`live`). Every read of the table,
/// admission of a driver, end and stop so finds each leader that runs
/// registered, as when one lock held them all.
static FORKING: RwLock<()> = RwLock::new(());
static NEXT: AtomicU64 = AtomicU64::new(0);
static START: Once = Once::new();
/// The stop signals a question and a driver take (`stop_on_signals`).
static ASKING: Once = Once::new();
static DRIVING: Once = Once::new();
static MISSING: OnceLock<Option<Unsettled>> = OnceLock::new();

/// The registry, with no question between its fork and its registration.
struct Alone {
    registry: MutexGuard<'static, Registry>,
    _forking: RwLockWriteGuard<'static, ()>,
}

impl Deref for Alone {
    type Target = Registry;

    fn deref(&self) -> &Registry {
        &self.registry
    }
}

impl DerefMut for Alone {
    fn deref_mut(&mut self) -> &mut Registry {
        &mut self.registry
    }
}

fn live() -> Alone {
    let _forking = FORKING.write().unwrap_or_else(PoisonError::into_inner);
    Alone {
        registry: registry(),
        _forking,
    }
}

/// The registry while questions may be forking: only to add or remove one
/// attempt, which reads nothing of the others.
fn registry() -> MutexGuard<'static, Registry> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One live attempt. Dropping it forgets the attempt.
pub(super) struct Attempt {
    key: u64,
}

/// Why a driver was not spawned.
#[derive(Debug)]
pub(super) enum Unspawned {
    /// The read before it could not be taken: without it, nothing would
    /// tell the attempt's orphans from what ran before it.
    Table(Unsettled),
    Spawn(std::io::Error),
    /// The fork's own check, the last step before it, found its deadline
    /// passed (fix round 0106b1r9, E1).
    Late,
    /// The fork's own check found a timeout length that puts its deadline past
    /// what the host's monotonic clock can represent.
    DeadlineOverflow {
        seconds: u64,
    },
}

impl Attempt {
    /// Spawn the driver, leading a session of its own and its tree's
    /// subreaper, and register its group under one lock, so the stop
    /// handler never misses a driver that is already running. The first
    /// attempt's `host` serves the tracker and the stop handler.
    pub(super) fn spawn(
        builder: &mut Command,
        host: Host,
    ) -> Result<(Spawned, Attempt), Unspawned> {
        let (child, attempt, ()) = Attempt::spawn_at(builder, host, || Ok(()))?;
        Ok((child, attempt))
    }

    /// [`Attempt::spawn`], reading `at_fork` under that lock as the last
    /// step before the spawn: `Err` spawns nothing, and what `Ok` gives is
    /// the attempt's to keep (fix round 0106b1r9, E1).
    pub(super) fn spawn_at<T>(
        builder: &mut Command,
        host: Host,
        at_fork: impl FnOnce() -> Result<T, Unspawned>,
    ) -> Result<(Spawned, Attempt, T), Unspawned> {
        DRIVING.call_once(|| stop_on_signals(host, |held| held != libc::SIG_IGN));
        ready(builder, host);
        let (child, key, forked) = live().admit_at(host, builder, Runs::Driver, at_fork)?;
        Ok((child, Attempt { key }, forked))
    }

    /// [`Attempt::spawn`] for one Git question, whose spawn and proven end
    /// read the engine's own children in place of the full table
    /// (`question`, [`Attempt::over`]). On a host that refused the engine a
    /// means, or where the children could not be read whole, it is admitted
    /// as any other attempt. It takes only the stop signals nothing answers
    /// yet: a dispatcher that finishes its pass on one, or a server that
    /// closes what it holds, asks questions too, and still does.
    pub(super) fn ask(builder: &mut Command, host: Host) -> Result<(Spawned, Attempt), Unspawned> {
        ASKING.call_once(|| stop_on_signals(host, |held| held == libc::SIG_DFL));
        ready(builder, host);
        // SAFETY: `mark` runs between fork and exec, and makes system calls
        // and allocates nothing.
        #[cfg(target_os = "linux")]
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(builder, super::mark::mark)
        };
        let forking = FORKING.read().unwrap_or_else(PoisonError::into_inner);
        if let Some((child, live)) = question(host, builder)? {
            let key = registry().register(live);
            return Ok((child, Attempt { key }));
        }
        drop(forking);
        let (child, key) = live().admit(host, builder, Runs::Question)?;
        Ok((child, Attempt { key }))
    }

    /// Is this a Git question of which nothing is left, now that its leader
    /// has exited? Then its group is closed to signals, its leader to be
    /// reaped, and no read of the full table is owed. Anything else is
    /// ended by [`Attempt::close`] and the reads after it.
    pub(super) fn over(&self, host: Host) -> bool {
        live().over(self.key, host)
    }

    /// Bind the stage before writing start. A handled stop holds this same
    /// lock through exit, so it cannot miss a published credential.
    pub(super) fn bind_stage(
        &self,
        adapter: Option<AdapterKind>,
        input: &mut serde_json::Value,
    ) -> std::io::Result<()> {
        if adapter != Some(AdapterKind::Vibe) {
            return Ok(());
        }
        let fields = input
            .as_object_mut()
            .ok_or(std::io::ErrorKind::InvalidInput)?;
        let mut registry = live();
        let stage = Stage::create()?;
        fields.insert(VIBE_STAGE_ROOT.into(), stage.path().into());
        registry
            .attempts
            .get_mut(&self.key)
            .expect("a registered attempt")
            .stage = Some(Arc::new(stage));
        Ok(())
    }

    pub(super) fn remove_stage(&self) -> Result<(), Unsettled> {
        // Release the registry during the walk. A concurrent engine stop
        // joins the same removal before exiting.
        let stage = live().attempts[&self.key].stage.clone();
        stage.as_deref().map_or(Ok(()), Stage::remove)
    }

    /// The deadline's kill, for the watchdog: read the table, then kill
    /// the group and every identity the attempt `key` owns.
    pub(super) fn kill(key: u64, host: Host) -> Result<(), Unsettled> {
        read_and_kill(key, host, |_| {})
    }

    pub(super) fn key(&self) -> u64 {
        self.key
    }

    /// The same kill, then close the group to signals: its leader is
    /// about to be reaped.
    pub(super) fn close(&self, host: Host) -> Result<(), Unsettled> {
        read_and_kill(self.key, host, |this| this.open = false)
    }

    /// What of the attempt a fresh read shows still running, once what it
    /// shows is recorded and attributed and every identity the attempt
    /// owns that still runs is signalled again.
    pub(super) fn survivors(&self, host: Host) -> Result<(), Unsettled> {
        let since = Instant::now();
        live().survivors(self.key, since, host)
    }

    /// Once nothing of the attempt runs: what still casts doubt on it.
    pub(super) fn doubts(&self, missing: Option<Unsettled>) -> Result<(), Unsettled> {
        live().attempts[&self.key].doubts(missing)
    }

    /// What the tick measured of the attempt's tree, from its spawn to
    /// now, its settlement (decision 0112 ruling 2); `None` when no tick
    /// read it.
    pub(super) fn usage(&self) -> Option<AttemptUsage> {
        let live = live();
        let this = &live.attempts[&self.key];
        this.meter.usage(this.spawned.elapsed())
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        registry().attempts.remove(&self.key);
    }
}

/// Read the table, record and attribute what it shows, and SIGKILL what
/// the attempt `key` owns. The read at the kill is what the kill knows of
/// what left the group since the tracker last looked, and on macOS, where
/// no orphan comes back to the engine, it is the last look there is. A
/// read that fails is carried after the kill.
fn read_and_kill(key: u64, host: Host, then: fn(&mut Live)) -> Result<(), Unsettled> {
    let since = Instant::now();
    let mut live = live();
    let read = live.read_since(host.table, since);
    let this = live.attempts.get_mut(&key).expect("a registered attempt");
    let killed = this.kill(host);
    then(this);
    killed.and(read.map(drop))
}

/// Spawn a Git question. Its `before` is the engine's own children, read
/// afresh just before, and its leader's birth. `None`, and nothing spawned,
/// on a host that refused the engine a means, or where the children could
/// not be read whole.
fn question(host: Host, builder: &mut Command) -> Result<Option<(Spawned, Live)>, Unspawned> {
    let whole = (host.missing)().is_none();
    whole
        .then(host.children)
        .flatten()
        .map(|children| {
            fork(builder, Runs::Question, |leader| {
                Before::children(&children, table::birth(leader))
            })
        })
        .transpose()
}

/// Spawn `builder` through the one door (`spawned`), so a driver's reaper
/// leaves its status here, with what ran `before` its leader. The caller
/// registers it before anything reads the registry (`FORKING`).
fn fork(
    builder: &mut Command,
    runs: Runs,
    before: impl FnOnce(Pid) -> Before,
) -> Result<(Spawned, Live), Unspawned> {
    let child = spawned::spawn(builder).map_err(Unspawned::Spawn)?;
    let group = Pid::from_child(&child);
    let live = Live {
        runs,
        group,
        open: true,
        recorded: BTreeSet::new(),
        before: before(group),
        doubted: BTreeSet::new(),
        ended: None,
        meter: Meter::new(),
        spawned: Instant::now(),
        stage: None,
    };
    Ok((child, live))
}

impl Registry {
    /// Read `host.table` afresh, spawn what `builder` runs, and register
    /// its group. The read is the full table, never the tracker's tick,
    /// and never an earlier read shared: an orphan of the engine's own
    /// born after that read and before the spawn would be missing from
    /// `before`, and were the driver to exit before the next read, it
    /// would be attributed to this attempt and killed with it. What
    /// remains is one born between this read and the fork itself.
    fn admit(
        &mut self,
        host: Host,
        builder: &mut Command,
        runs: Runs,
    ) -> Result<(Spawned, u64), Unspawned> {
        let (child, key, ()) = self.admit_at(host, builder, runs, || Ok(()))?;
        Ok((child, key))
    }

    /// [`Registry::admit`], where after the read `at_fork` is the last
    /// step before the fork: a refused deadline spawns nothing
    /// (fix round 0106b1r9, E1).
    fn admit_at<T>(
        &mut self,
        host: Host,
        builder: &mut Command,
        runs: Runs,
        at_fork: impl FnOnce() -> Result<T, Unspawned>,
    ) -> Result<(Spawned, u64, T), Unspawned> {
        // The first tick after the registry was empty, or held only Git
        // questions, has no previous walk to compare, so it reads the table
        // even when every row is known.
        #[cfg(target_os = "linux")]
        if self.attempts.values().all(Live::asks) {
            self.walk = None;
        }
        let before = self.read_admitting(host.table, Some(runs));
        let before = before.map_err(Unspawned::Table)?;
        let forked = at_fork()?;
        let (child, live) = fork(builder, runs, |_| Before::table(&before))?;
        Ok((child, self.register(live), forked))
    }

    fn register(&mut self, live: Live) -> u64 {
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        self.attempts.insert(key, live);
        key
    }

    /// Is nothing left of the Git question `key`, whose leader has exited?
    /// The kernel hands the running children of a subreaper that exits to
    /// the next one before it shows the exit, so whatever is left of the
    /// tree is under a child of the engine by now, whatever its group or
    /// session. The question is over when each of those children is
    /// another's: the engine's own, another attempt's, or one that ran
    /// before. A question the tracker saw a descendant of, or doubted an
    /// orphan for, and children that could not be read whole prove nothing.
    fn over(&mut self, key: u64, host: Host) -> bool {
        let this = &self.attempts[&key];
        let unseen = this.asks() && this.recorded.is_empty() && this.doubted.is_empty();
        let children = unseen.then(host.children).flatten();
        let over = children.is_some_and(|children| {
            adopted(&children).all(|child| {
                child.id.pid == this.group.as_raw_pid()
                    || this.before.holds(&child.id)
                    || self.unowned.contains(&child.id)
                    || self
                        .attempts
                        .iter()
                        .any(|(other, live)| *other != key && live.explains(child))
            })
        });
        let this = self.attempts.get_mut(&key).expect("a registered attempt");
        this.open &= !over;
        over
    }

    /// Read the table, observe what it shows, and reap the adopted zombies.
    fn read(&mut self, table: Table) -> Result<Vec<Entry>, Unsettled> {
        self.read_admitting(table, None)
    }

    /// [`Registry::read`], for the attempt about to be spawned when there
    /// is one: it is not registered yet, and may be the only one.
    fn read_admitting(
        &mut self,
        table: Table,
        admitting: Option<Runs>,
    ) -> Result<Vec<Entry>, Unsettled> {
        let began = Instant::now();
        let read = tree::read(table);
        if let Ok(entries) = &read {
            self.observe(entries);
            self.reap(entries, admitting);
        }
        self.latest = read.as_ref().ok().map(|entries| Read {
            table,
            began,
            entries: entries.clone(),
        });
        read
    }

    /// A read of `table` that began no earlier than `since`: the last
    /// one, when it did, and otherwise a new one. Callers that queued for
    /// the lock while one read was taken share the next.
    fn read_since(&mut self, table: Table, since: Instant) -> Result<Vec<Entry>, Unsettled> {
        let fresh = self
            .latest
            .as_ref()
            .filter(|latest| latest.began >= since && std::ptr::fn_addr_eq(latest.table, table));
        match fresh {
            Some(latest) => Ok(latest.entries.clone()),
            None => self.read(table),
        }
    }

    /// [`Attempt::survivors`]. Two questions ending together each doubt an
    /// orphan born since, whoever left it, and neither may refuse a healthy
    /// answer for it. So a question's doubts end with the read that proves
    /// all of them gone: nothing it could have left runs. One that comes
    /// after that read still stands, and so does every doubt of a driver.
    fn survivors(&mut self, key: u64, since: Instant, host: Host) -> Result<(), Unsettled> {
        let entries = self.read_since(host.table, since)?;
        let this = self.attempts.get_mut(&key).expect("a registered attempt");
        this.running(&entries, host.kill)?;
        if this.asks() {
            this.doubted.clear();
        }
        Ok(())
    }

    /// One tick. On Linux the engine's own tree is walked only to ask
    /// whether it changed since the last walk, or holds an identity the
    /// registry does not know, or could not be walked whole; then one full
    /// snapshot is read and attributed by `observe`. A change is any row
    /// that appears or disappears, or whose zombie or exiting state
    /// changed: a known leader that turns zombie, or a recorded descendant
    /// that vanishes, is exactly a fact `observe` and `note` decide an
    /// attempt's end by. The walk's rows are never observed, so it can
    /// only cause an extra snapshot, never an attribution. On macOS the
    /// full table itself is the tick, as main reads it.
    ///
    /// A Git question's leader is no change: its end reads what it left
    /// (`Registry::over`).
    fn track(&mut self, host: Host) {
        if self.attempts.is_empty() {
            return;
        }
        #[cfg(target_os = "linux")]
        {
            match (host.tick)() {
                Ok(sighting) if self.attempts.values().all(Live::asks) => {
                    self.meter(sighting.entries());
                    self.track_questions(sighting.entries(), host.table);
                }
                Ok(sighting) => {
                    self.meter(sighting.entries());
                    let sighting = sighting.without(|pid| self.asked(pid));
                    let sighted = sighting.sighted();
                    // A snapshot the walk owes stays owed until a full
                    // read succeeds: a change is never remembered as
                    // answered by a read that failed.
                    let changed = self.owed
                        || self.walk.as_ref() != Some(&sighted)
                        || sighting.unseen(|id| self.knows(id));
                    self.answer(changed, sighted, host.table);
                }
                Err(_) => {
                    // A walk that could not complete is no memory of the
                    // tree: the next tick must read the table again rather
                    // than compare against an older walk. That read is
                    // also this tick's, and it answers the walk only if it
                    // succeeds.
                    self.walk = None;
                    self.owed = self.read(host.table).is_err();
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let read = self.read(host.tick);
            read.iter().for_each(|entries| self.meter(entries));
        }
    }

    /// A tick while only Git questions run. It reads the table for a
    /// process running outside the engine's own group that the registry does
    /// not know, so a descendant is still recorded under its leader, and for
    /// nothing else.
    #[cfg(target_os = "linux")]
    fn track_questions(&mut self, entries: &[Entry], table: Table) {
        let mine = getpgrp().as_raw_pid();
        let strange = |entry: &Entry| !entry.zombie && entry.pgid != mine && !self.knows(&entry.id);
        if entries.iter().any(strange) {
            drop(self.read(table));
        }
    }

    /// Is `pid` the leader of a live Git question?
    #[cfg(target_os = "linux")]
    fn asked(&self, pid: i32) -> bool {
        self.attempts
            .values()
            .any(|live| live.asks() && live.group.as_raw_pid() == pid)
    }

    /// The meter's own read of a tick's rows (decision 0112 ruling 1):
    /// each open attempt's tree under its leader, summed into its meter.
    /// It writes nothing but the meters, so no attribution, kill or
    /// cleanup reads what it found. A closed attempt's leader is about to
    /// be reaped, and its pid may be reused: it is measured no further.
    fn meter(&mut self, entries: &[Entry]) {
        let now = Instant::now();
        for live in self.attempts.values_mut().filter(|live| live.open) {
            let at = now.saturating_duration_since(live.spawned);
            live.meter.tick(at, entries, live.group.as_raw_pid());
        }
    }

    /// Answer a walk with the full snapshot it asks for. A quiet walk is
    /// just the next tick's memory; a changed one is recorded as seen only
    /// by the read that answers it, and a failed read leaves it owed.
    #[cfg(target_os = "linux")]
    fn answer(&mut self, changed: bool, sighted: table::Sighted, table: Table) {
        if !changed {
            self.walk = Some(sighted);
            return;
        }
        if self.read(table).is_ok() {
            self.walk = Some(sighted);
            self.owed = false;
        } else {
            self.owed = true;
        }
    }

    /// Does the registry already know `id`? Every attempt's `before`,
    /// `recorded` and `doubted` identities, what the engine owns, the
    /// engine itself, and each live driver. A live driver is known by its
    /// bare pid: its group id is its pid, and the kernel does not reuse it
    /// while the leader is unreaped.
    #[cfg(target_os = "linux")]
    fn knows(&self, id: &Identity) -> bool {
        id.pid == getpid().as_raw_pid()
            || self.unowned.contains(id)
            || self.attempts.values().any(|live| {
                live.before.lists(id)
                    || live.recorded.contains(id)
                    || live.doubted.contains(id)
                    || (live.open && live.group.as_raw_pid() == id.pid)
            })
    }

    /// Record what `entries` shows of every live attempt's tree, attribute
    /// each orphan the engine adopted that none explains, once, as it
    /// first appears, and note which attempts ended.
    fn observe(&mut self, entries: &[Entry]) {
        for live in self.attempts.values_mut() {
            live.record(entries);
        }
        self.unowned
            .retain(|id| entries.iter().any(|entry| entry.id == *id));
        let strays: Vec<Identity> = strays(entries, self)
            .map(|entry| entry.id.clone())
            .collect();
        for id in strays {
            self.attribute(id, entries);
        }
        let youngest = entries.iter().filter_map(|entry| entry.id.born()).max();
        for live in self.attempts.values_mut() {
            live.note(entries, youngest);
        }
    }

    /// Reap every zombie the engine adopted (`adopted`), whatever attempt
    /// explains it, or none: an orphan that exited before any read saw it
    /// run, and the engine's own once they exit, would otherwise hold
    /// their pids until the engine exits. A live attempt's leader is the
    /// engine's own child, reaped by its handle.
    ///
    /// The scope stops at the engine's own group, and the table is why:
    /// it cannot tell a same-group grandchild the subreaper adopted from
    /// a child the engine spawned and still holds a `Child` to — the two
    /// read with the same parent and the same group — and a `waitpid` on
    /// the handled child would break its `Child::wait`
    /// (`a_zombie_in_the_engines_group_is_left_to_its_handle`). Such a
    /// grandchild holds its pid until the engine exits. An adopted orphan
    /// that exits in an idle interval waits for the next attempt's read,
    /// for the tracker reads only while an attempt is live and each spawn
    /// but a Git question's reads first (`admit`); only when no attempt
    /// follows does it hold its pid until the engine exits (#470).
    ///
    /// Nor does a read for Git questions alone reap what no question left
    /// (`unasked`), the one it is `admitting` among them. The asking process
    /// may be no engine: a dispatcher's drivers lead sessions of their own,
    /// and it waits for their statuses.
    fn reap(&self, entries: &[Entry], admitting: Option<Runs>) {
        let live = self.attempts.values().map(|live| live.runs);
        let mut runs = live.chain(admitting).peekable();
        let asking = runs.peek().is_some() && runs.all(|runs| runs == Runs::Question);
        let leads = |entry: &Entry| {
            let pid = entry.id.pid;
            self.attempts
                .values()
                .any(|live| live.group.as_raw_pid() == pid)
        };
        adopted(entries)
            .filter(|entry| entry.zombie && !leads(entry))
            .filter(|entry| !asking || !unasked(entry.id.pid))
            .for_each(|entry| table::reap(entry.id.pid));
    }

    /// Attribute the orphan `id` to the attempts that could have left it
    /// (`Live::left`): to that attempt's record when it is one, to each
    /// one's doubt when there are several, and to the engine when there
    /// are none.
    fn attribute(&mut self, id: Identity, entries: &[Entry]) {
        let mut witnesses: Vec<&mut Live> = self
            .attempts
            .values_mut()
            .filter(|live| live.left(&id, entries))
            .collect();
        match witnesses.as_mut_slice() {
            [] => {
                self.unowned.insert(id);
            }
            [one] => {
                one.recorded.insert(id);
            }
            several => several.iter_mut().for_each(|live| {
                live.doubted.insert(id.clone());
            }),
        }
    }
}

impl Live {
    /// Is this a Git question, admitted on the engine's own children?
    fn asks(&self) -> bool {
        matches!(self.before, Before::Children { .. })
    }

    /// SIGKILL the group while its leader is unreaped, and every identity
    /// recorded or doubted. The first refusal, once every kill was tried.
    /// A group refusal is read against the table (`tree::group_refused`),
    /// under the lock every caller holds, and one it could not be read
    /// against yields to an identity's refusal.
    fn kill(&self, host: Host) -> Result<(), Unsettled> {
        let group = self.group.as_raw_pid();
        let refused = self
            .open
            .then(|| tree::group_refused(self.group, (host.kill_group)(self.group), host.table))
            .flatten();
        let identities = signal(self.recorded.iter().chain(&self.doubted), host.kill);
        match refused {
            None => identities,
            Some(GroupRefusal::Stands(errno)) => Err(Unsettled::Kill {
                group,
                errno: errno.raw_os_error(),
            }),
            Some(GroupRefusal::Unread(unread)) => identities.and(Err(unread)),
        }
    }

    /// Record every descendant of the leader, and of what is already
    /// recorded, that `entries` shows running, and every member of the
    /// group while its leader is unreaped: an orphan that stayed in the
    /// group is the attempt's, whoever adopted it.
    fn record(&mut self, entries: &[Entry]) {
        let mut roots: BTreeSet<i32> = entries
            .iter()
            .filter(|entry| self.recorded.contains(&entry.id))
            .map(|entry| entry.id.pid)
            .collect();
        let group = self.open.then_some(self.group.as_raw_pid());
        roots.extend(group);
        loop {
            let found: Vec<&Entry> = entries
                .iter()
                .filter(|entry| !entry.zombie && !roots.contains(&entry.id.pid))
                .filter(|entry| roots.contains(&entry.ppid) || Some(entry.pgid) == group)
                .collect();
            if found.is_empty() {
                return;
            }
            for entry in found {
                roots.insert(entry.id.pid);
                self.recorded.insert(entry.id.clone());
            }
        }
    }

    /// Does the leader still run, as its tree's subreaper? Not once the
    /// attempt is closed: its leader is killed and about to be reaped.
    fn leading(&self, entries: &[Entry]) -> bool {
        let group = self.group.as_raw_pid();
        self.open
            && entries
                .iter()
                .any(|entry| entry.id.pid == group && !entry.zombie)
    }

    /// Could this attempt have left the orphan `id`, which `entries` first
    /// shows with the engine? Not when `id` predates it. Not while its
    /// leader runs: the leader is its tree's subreaper, so its orphans go
    /// to the leader. And not when `id` was born after the attempt ended:
    /// an orphan of its tree was born while the tree ran, so it was alive,
    /// and among the births, at the read that first found the attempt
    /// ended. A birth that does not order (macOS) rules nothing out. Nor can
    /// a question have left what is not of its tree (`unasked`).
    fn left(&self, id: &Identity, entries: &[Entry]) -> bool {
        let born_before_the_end = self
            .ended
            .zip(id.born())
            .is_none_or(|(ended, born)| born <= ended);
        let foreign = self.runs == Runs::Question && unasked(id.pid);
        !foreign && !self.before.holds(id) && !self.leading(entries) && born_before_the_end
    }

    /// Note, after attribution, whether `entries` shows anything of the
    /// attempt running, and when it first shows nothing, the `youngest`
    /// birth it shows.
    fn note(&mut self, entries: &[Entry], youngest: Option<u64>) {
        let runs = entries
            .iter()
            .any(|entry| !entry.zombie && self.explains(entry));
        self.ended = if runs { None } else { self.ended.or(youngest) };
    }

    /// Is `entry` this attempt's: its leader, in its group, recorded, or
    /// doubted?
    fn explains(&self, entry: &Entry) -> bool {
        let group = self.group.as_raw_pid();
        entry.id.pid == group
            || entry.pgid == group
            || self.recorded.contains(&entry.id)
            || self.doubted.contains(&entry.id)
    }

    /// `entries` plus the own row of every recorded or doubted identity
    /// the tree walk missed. A process is briefly absent from every
    /// `children` file while the kernel reparents it, so a settlement
    /// read could otherwise take a recorded survivor for gone (#918).
    #[cfg(target_os = "linux")]
    fn rows(
        &self,
        entries: &[Entry],
        row: fn(&Identity) -> Result<Option<Entry>, TableError>,
    ) -> Result<Vec<Entry>, Unsettled> {
        let mut rows = entries.to_vec();
        for id in self.recorded.iter().chain(&self.doubted) {
            if rows.iter().any(|entry| entry.id == *id) {
                continue;
            }
            match row(id) {
                Ok(Some(entry)) => rows.push(entry),
                Ok(None) => {}
                Err(error) => {
                    return Err(Unsettled::Table {
                        error: error.to_string(),
                    })
                }
            }
        }
        Ok(rows)
    }

    /// What of the attempt `entries` shows running, in the order it is
    /// reported: its group, its recorded descendants, the orphans it
    /// doubts. Every identity still running is signalled again first,
    /// for what was attributed to it since its kill.
    fn running(
        &self,
        entries: &[Entry],
        kill: fn(&Identity) -> std::io::Result<()>,
    ) -> Result<(), Unsettled> {
        #[cfg(target_os = "linux")]
        let completed = self.rows(entries, table::row_of)?;
        #[cfg(target_os = "linux")]
        let entries = completed.as_slice();
        let running = || entries.iter().filter(|entry| !entry.zombie);
        let owned = |set: &BTreeSet<Identity>| -> Vec<&Identity> {
            running()
                .filter(|entry| set.contains(&entry.id))
                .map(|entry| &entry.id)
                .collect()
        };
        let (descendants, doubted) = (owned(&self.recorded), owned(&self.doubted));
        signal(descendants.iter().chain(&doubted).copied(), kill)?;
        let group = self.group.as_raw_pid();
        if running().any(|entry| entry.pgid == group) {
            return Err(Unsettled::Group { group });
        }
        if !descendants.is_empty() {
            return Err(Unsettled::Descendants {
                pids: pids(descendants),
            });
        }
        if !doubted.is_empty() {
            return Err(Unsettled::Strays {
                pids: pids(doubted),
            });
        }
        Ok(())
    }

    /// An attempt that doubted an orphan parks, even once it is gone: it
    /// may have been its. So does one that had descendants on a host
    /// that refused the engine a means.
    fn doubts(&self, missing: Option<Unsettled>) -> Result<(), Unsettled> {
        if !self.doubted.is_empty() {
            return Err(Unsettled::Strays {
                pids: pids(&self.doubted),
            });
        }
        self.unwatched(missing)
    }

    fn unwatched(&self, missing: Option<Unsettled>) -> Result<(), Unsettled> {
        missing
            .filter(|_| !self.recorded.is_empty())
            .map_or(Ok(()), Err)
    }
}

fn pids<'a>(ids: impl IntoIterator<Item = &'a Identity>) -> Vec<i32> {
    ids.into_iter().map(|id| id.pid).collect()
}

/// SIGKILL each identity. The first refusal, once every one was tried.
fn signal<'a>(
    ids: impl Iterator<Item = &'a Identity>,
    kill: fn(&Identity) -> std::io::Result<()>,
) -> Result<(), Unsettled> {
    ids.map(|id| {
        kill(id).map_err(|error| Unsettled::Signal {
            pid: id.pid,
            error: error.to_string(),
        })
    })
    .fold(Ok(()), Result::and)
}

/// The engine's children outside its own process group and session: the
/// orphans it adopted as a subreaper, and its attempts' leaders. A child
/// the engine spawns stays in the engine's session, whatever group it
/// leads, and nothing of an attempt can join either: its driver leads a
/// session of its own (`detach`), no process enters a session that stands,
/// and `setpgid` refuses a group in another one.
fn adopted(entries: &[Entry]) -> impl Iterator<Item = &Entry> {
    let me = getpid().as_raw_pid();
    let mine = entries
        .iter()
        .find(|entry| entry.id.pid == me)
        .map(|entry| entry.pgid);
    entries
        .iter()
        .filter(move |entry| entry.ppid == me && Some(entry.pgid) != mine)
        .filter(|entry| !shares_session(entry.id.pid))
}

/// Is the child `pid` in this process's own session? Both read 0 where that
/// session's leader is outside the pid namespace, and one an attempt leads
/// never does. A child whose session does not read is not known to be.
fn shares_session(pid: i32) -> bool {
    // SAFETY: `getsid` reads one process's session and changes nothing.
    let (mine, its) = unsafe { (libc::getsid(0), libc::getsid(pid)) };
    its >= 0 && its == mine
}

/// Is the child `pid` proved to have been left by no Git question? Off Linux
/// every child is: no process adopts an orphan there, so each is one it
/// started itself.
fn unasked(pid: i32) -> bool {
    #[cfg(target_os = "linux")]
    return Pid::from_raw(pid).is_some_and(super::mark::unmarked);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        true
    }
}

/// The running orphans the engine adopted that no live attempt explains
/// and that are not already the engine's own. A driver leads a group that
/// is a live attempt's.
fn strays<'a>(entries: &'a [Entry], registry: &'a Registry) -> impl Iterator<Item = &'a Entry> {
    adopted(entries)
        .filter(|entry| !entry.zombie)
        .filter(|entry| !registry.unowned.contains(&entry.id))
        .filter(|entry| !registry.attempts.values().any(|live| live.explains(entry)))
}

/// The means this host refused the engine, if one: read once, as the
/// first attempt starts.
pub(super) fn missing() -> Option<Unsettled> {
    MISSING.get().cloned().flatten()
}

/// Start what the engine's attempts need, once, and have `builder`'s child
/// lead a session and its own tree.
fn ready(builder: &mut Command, host: Host) {
    START.call_once(|| start(host));
    // SAFETY: `detach` runs between fork and exec, and makes system calls
    // and allocates nothing.
    unsafe { std::os::unix::process::CommandExt::pre_exec(builder, detach) };
}

/// Once per engine, before its first attempt.
fn start(host: Host) {
    MISSING.get_or_init(probe);
    std::thread::spawn(move || loop {
        std::thread::sleep(TRACK);
        live().track(host);
    });
}

/// Run in each driver between its fork and its exec: lead a session of
/// its own, so no process of its tree can join the engine's group, and on
/// Linux adopt its own tree's orphans. Async-signal-safe: system calls,
/// and an error that allocates nothing. `process::tests` plays it in a
/// child that exits normally, since what it covers is lost at the exec.
pub(crate) fn detach() -> std::io::Result<()> {
    rustix::process::setsid()?;
    #[cfg(target_os = "linux")]
    subreaper()?;
    Ok(())
}

/// Make the calling process a child subreaper: the engine, and each
/// driver (`detach`), so a running leader adopts its own tree's orphans.
/// Async-signal-safe: one `prctl`, and an error that allocates nothing.
#[cfg(target_os = "linux")]
fn subreaper() -> std::io::Result<()> {
    rustix::process::set_child_subreaper(Some(getpid()))?;
    Ok(())
}

/// Become the subreaper, and open a pidfd on the engine itself: the
/// first refusal is the means this host lacks. A kernel older than 3.4
/// refuses the subreaper, one older than 5.3 the pidfd.
#[cfg(target_os = "linux")]
fn probe() -> Option<Unsettled> {
    use rustix::io::Errno;
    use rustix::process::{pidfd_open, PidfdFlags};
    let refused = subreaper().err();
    let refused = refused.as_ref().and_then(std::io::Error::raw_os_error);
    refused.map(Unsettled::Subreaper).or_else(|| {
        let pidfd = pidfd_open(getpid(), PidfdFlags::empty()).err();
        pidfd.map(Errno::raw_os_error).map(Unsettled::Pidfd)
    })
}

/// macOS has neither means, by design: the read at the kill stands in,
/// and the ruled residual (`tree`) is its limit.
#[cfg(not(target_os = "linux"))]
fn probe() -> Option<Unsettled> {
    None
}

/// SIGINT, SIGTERM, SIGHUP and SIGQUIT end every live attempt, and the
/// engine then exits 128 plus the signal, as the signal's own default
/// would have ended it, once the table reads every one of them gone;
/// otherwise it says why and exits `UNPROVEN_STOP`. Only a signal whose
/// disposition `takes` admits is taken, and none twice. One the engine
/// inherited as ignored (`nohup`, a shell's background job) stays ignored.
fn stop_on_signals(host: Host, takes: fn(libc::sighandler_t) -> bool) {
    static TAKEN: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());
    let mut taken = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
    let signals: Vec<i32> = [SIGINT, SIGTERM, SIGHUP, SIGQUIT]
        .into_iter()
        .filter(|signal| takes(disposition(*signal)) && taken.insert(*signal))
        .collect();
    let mut signals = Signals::new(signals).expect("the engine's stop signals register");
    std::thread::spawn(move || {
        let signal = signals.forever().next().unwrap_or(SIGTERM);
        stop_and_exit(host, || 128 + signal)
    });
}

/// End every live attempt, then run `last` and exit with the status it
/// gives, or, once it ran, with `UNPROVEN_STOP`.
pub(super) fn stop_and_exit(host: Host, last: impl FnOnce() -> i32) -> ! {
    // Held to the exit, so no attempt registers after the sweep.
    let mut live = live();
    let stopped = stop(&mut live, host);
    let status = last();
    std::process::exit(stopped.map_or_else(unproven, |()| status))
}

/// Kill every live attempt, then wait up to the settle bound for the
/// table to read all of them gone.
fn stop(registry: &mut Registry, host: Host) -> Result<(), Unsettled> {
    let read = registry.read(host.table);
    let killed = registry
        .attempts
        .values()
        .map(|live| live.kill(host))
        .fold(Ok(()), Result::and);
    let gone = tree::wait(Instant::now() + Bounds::DEFAULT.settle, || {
        let entries = registry.read(host.table)?;
        registry
            .attempts
            .values()
            .try_for_each(|live| live.running(&entries, host.kill))
    });
    let missing = (host.missing)();
    let unwatched = registry
        .attempts
        .values()
        .try_for_each(|live| live.unwatched(missing.clone()));
    // process::exit skips Drop. Attempt every removal even if a sibling's
    // cleanup or the settlement proof failed.
    let removed = registry
        .attempts
        .values()
        .filter_map(|live| live.stage.as_deref())
        .map(Stage::remove)
        .fold(Ok(()), Result::and);
    killed
        .and(read.map(drop))
        .and(gone)
        .and(unwatched)
        .and(removed)
}

fn unproven(reason: Unsettled) -> i32 {
    eprintln!("brokkr: stopped with an attempt not proven over: {reason}");
    UNPROVEN_STOP
}

fn disposition(signal: i32) -> libc::sighandler_t {
    let mut current = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: a null new action only reads the current one, into memory
    // sized for it and zeroed, so it is initialised whatever the call does.
    unsafe {
        libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr());
        current.assume_init().sa_sigaction
    }
}

#[cfg(test)]
mod tests;
