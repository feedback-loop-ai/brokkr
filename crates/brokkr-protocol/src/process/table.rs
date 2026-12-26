//! The host's process tree, as the attempt's tree is read from it (#403,
//! #918). Linux has two reads: the tracker's 100 ms tick walks the
//! engine's own subtree through `/proc`'s `children` files only to ask
//! whether the registry already knows everything in it and whether any row
//! changed since the last walk, and a new identity, a changed row, a doubt
//! or no previous walk makes the tick read the whole table, which alone
//! attributes; admission and every kill read the whole table too, so
//! `before` names every process that already ran. A Git question reads the
//! engine's own children instead, which can prove that nothing of it is
//! left but attributes nothing (`own_children`, #1088). Everything settlement can
//! attribute is a descendant of the engine, and a tick that walked the
//! whole host would pay for every process on it. macOS reads the whole
//! table with `ps`, where there is no subreaper. A process is named by its
//! pid AND its start stamp, so a pid the kernel has since handed to another
//! process never reads as the one recorded. A table that cannot be read
//! whole is no table: a row the engine cannot read could be the attempt's,
//! so it fails the read rather than reading as gone.
//!
//! On Linux, a kill the kernel refuses with `ENOENT` or `ESRCH` is read
//! against the identity's own row (#970): a row that is gone, reused by
//! another process, or a zombie means the descendant ended, and only the
//! same identity still running, or a row that cannot be read, keeps the
//! refusal.

#[cfg(target_os = "linux")]
use std::collections::{BTreeMap, BTreeSet};

#[cfg(target_os = "linux")]
use rustix::fd::OwnedFd;
#[cfg(target_os = "linux")]
use rustix::io::Errno;
#[cfg(target_os = "linux")]
use rustix::process::PidfdFlags;
use rustix::process::{Pid, Signal};
use thiserror::Error;

use super::usage::{self, Sample};

/// One process, by pid and the kernel's start stamp for it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Identity {
    pub(super) pid: i32,
    pub(super) start: String,
}

impl Identity {
    /// When the process was born, in clock ticks since boot: on Linux
    /// the start stamp, so stamps order births. macOS's stamp is a date,
    /// and orders nothing.
    pub(super) fn born(&self) -> Option<u64> {
        self.start.parse().ok()
    }
}

/// One row of a table read. A zombie has exited: it holds a pid until its
/// parent reaps it, and it runs nothing, so it counts as gone. An exiting
/// process is one BSD `ps` flags `E`, trying to exit but not yet a
/// zombie: Darwin's group signal skips it (`tree::group_refused`). Linux
/// lists no such state, and reads none exiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) id: Identity,
    pub(super) ppid: i32,
    pub(super) pgid: i32,
    pub(super) zombie: bool,
    pub(super) exiting: bool,
    /// What the row says the process uses, for the meter alone
    /// (`usage`); `None` when its numbers did not read.
    pub(super) usage: Option<Sample>,
}

/// Why a table read failed.
#[derive(Debug, Error)]
pub(super) enum TableError {
    #[cfg(target_os = "linux")]
    #[error("/proc could not be listed: {0}")]
    List(std::io::Error),
    #[cfg(target_os = "linux")]
    #[error("the row of process {pid} could not be read: {error}")]
    Row { pid: i32, error: std::io::Error },
    #[cfg(not(target_os = "linux"))]
    #[error("ps could not be run: {0}")]
    Ps(std::io::Error),
    #[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
    #[error("ps exited {0}")]
    Status(std::process::ExitStatus),
    #[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
    #[error("the ps row {row:?} could not be read")]
    Unparsed { row: String },
    #[error("the table has no row for the engine itself (pid {pid})")]
    NoSelf { pid: i32 },
}

#[cfg(target_os = "linux")]
const PROC: &str = "/proc";

/// The two row states that decide whether anything of a live attempt still
/// runs: a zombie holds a pid but runs nothing, and an exiting process is on
/// its way to one. Linux lists no exiting process, so there it is always
/// false; both are compared so a state a Linux table never lists could not
/// change unreported.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct State {
    zombie: bool,
    exiting: bool,
}

/// One tick's walk as the tracker remembers it: each identity the walk saw
/// and its state. `attempts::Registry` only compares it with the next
/// walk; it is never passed to `Live::record`, `observe`, `recorded`,
/// `doubted` or a kill.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Sighted {
    rows: BTreeMap<Identity, State>,
}

/// What one tick's walk of the engine's own tree saw: the rows it read, and
/// whether anything kept it from reading the tree whole. It is a sighting,
/// not a table read: the tracker asks whether it shows an identity the
/// registry does not know or a row that changed since the last walk, and
/// the full snapshot alone attributes. Nothing here reaches `Live::record`,
/// `observe`, `recorded`, `doubted` or a kill.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct Sighting {
    entries: Vec<Entry>,
    /// The walk named a process or thread that vanished or was replaced
    /// under it, or could not read part of the tree: it may have missed
    /// something, so the tick reads the full table rather than trust it.
    doubt: bool,
}

#[cfg(target_os = "linux")]
impl Sighting {
    /// Does this sighting show an identity `known` does not? A doubt counts
    /// as one: a partial walk proves nothing either way.
    pub(super) fn unseen(&self, known: impl Fn(&Identity) -> bool) -> bool {
        self.doubt || self.entries.iter().any(|entry| !known(&entry.id))
    }

    /// The sighting as the next tick compares it: each identity and its
    /// states. An identity that appears or disappears, or a row that turns
    /// zombie or exiting, is a change the tick must take a snapshot for.
    pub(super) fn sighted(&self) -> Sighted {
        Sighted {
            rows: self
                .entries
                .iter()
                .map(|entry| {
                    (
                        entry.id.clone(),
                        State {
                            zombie: entry.zombie,
                            exiting: entry.exiting,
                        },
                    )
                })
                .collect(),
        }
    }

    /// The sighting less the rows of the pids `asked` names: the leaders of
    /// Git questions, which come and go without a snapshot.
    pub(super) fn without(mut self, asked: impl Fn(i32) -> bool) -> Sighting {
        self.entries.retain(|entry| !asked(entry.id.pid));
        self
    }

    /// The rows the walk read. The meter reads them, and so does the tick
    /// while only Git questions run (`attempts::Registry::track`); no
    /// attribution does.
    pub(super) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// A sighting of `entries`, for the tests that plant a walk.
    #[cfg(test)]
    pub(super) fn new(entries: Vec<Entry>, doubt: bool) -> Sighting {
        Sighting { entries, doubt }
    }

    /// The pids it saw, for the tests that hold the real host's walk to the
    /// engine's own tree.
    #[cfg(test)]
    pub(super) fn pids(&self) -> BTreeSet<i32> {
        self.entries.iter().map(|entry| entry.id.pid).collect()
    }
}

/// The engine's own tree: itself and every descendant, read through
/// `/proc/<pid>/task/<tid>/children`. The engine is a child subreaper on
/// Linux (`attempts`), so a descendant that leaves its attempt's group,
/// or whose parent exits, is reparented to the engine and stays in this
/// subtree; every process settlement must attribute is therefore here.
///
/// The walk reads the subtree, never the host: unrelated host processes
/// are not visited, and one read costs the engine's own process count,
/// not the host's. It answers two questions for the tick: is there an
/// identity here the registry does not already know or a row that changed
/// since the last walk, and could the walk not tell?
#[cfg(target_os = "linux")]
pub(super) fn own_tree() -> Result<Sighting, TableError> {
    sighting_in(
        std::path::Path::new(PROC),
        rustix::process::getpid().as_raw_pid(),
    )
}

/// [`own_tree`] in `proc`, for the planted trees the tests read.
#[cfg(target_os = "linux")]
fn sighting_in(proc: &std::path::Path, root: i32) -> Result<Sighting, TableError> {
    let walk = walk_in(proc, root)?;
    Ok(Sighting {
        entries: walk.entries,
        doubt: walk.doubt,
    })
}

/// The raw walk: its rows, and whether a named process or thread vanished
/// or was replaced while it ran. The walk skips what exited so that it can
/// finish, and `doubt` is how the tick knows its sighting was partial.
#[cfg(target_os = "linux")]
struct Walk {
    entries: Vec<Entry>,
    doubt: bool,
}

/// The tree rooted at `root` in `proc`, root included, found by the
/// `children` files of every thread of every process in it. A child that
/// exits mid-walk is skipped, so the walk still finishes; `doubt` says it
/// did, and a tick then reads the full table instead of trusting a partial
/// walk. A child that exits before its own `children` are read leaves its
/// children to be reparented to the engine, where a later read sees them.
///
/// An entry keeps the parent and start stamp its own `stat` reports. A
/// pid its parent's `children` file named may have been reused by another
/// process after the child exited; that process's row names a different
/// parent, and it is dropped from this walk rather than given the old
/// edge, as a doubt. Its subtree goes with it. A process that truly moved
/// is found under its real parent on the next read, as an orphan is today.
/// The walk never assigns a parent from the listing.
#[cfg(target_os = "linux")]
fn walk_in(proc: &std::path::Path, root: i32) -> Result<Walk, TableError> {
    let entry = read(proc, root)
        .map_err(|error| TableError::Row { pid: root, error })?
        .ok_or(TableError::NoSelf { pid: root })?;
    let mut seen = BTreeSet::from([root]);
    let mut frontier = vec![root];
    let mut entries = vec![entry];
    let mut doubt = false;
    while let Some(pid) = frontier.pop() {
        let (children, vanished) =
            children(proc, pid).map_err(|error| TableError::Row { pid, error })?;
        doubt |= vanished;
        for child in children {
            if !seen.insert(child) {
                continue;
            }
            match read(proc, child).map_err(|error| TableError::Row { pid: child, error })? {
                // The pid was reused by a process with another parent, or
                // the child exited before its row: the walk cannot follow
                // this edge, and a snapshot must decide what it was.
                Some(entry) if entry.ppid == pid => {
                    entries.push(entry);
                    frontier.push(child);
                }
                Some(_) | None => doubt = true,
            }
        }
    }
    Ok(Walk { entries, doubt })
}

/// Whether `pid` has a clean `/proc` walk with no descendants (only `pid` itself).
#[cfg(target_os = "linux")]
pub(super) fn own_tree_settled(pid: i32) -> bool {
    own_tree_settled_in(std::path::Path::new(PROC), pid)
}

#[cfg(target_os = "linux")]
fn own_tree_settled_in(proc: &std::path::Path, pid: i32) -> bool {
    match walk_in(proc, pid) {
        Ok(walk) => !walk.doubt && walk.entries.len() == 1,
        Err(_) => false,
    }
}

/// The walk's rows, with the doubt a tick uses dropped: the table tests
/// hold the walk itself to what it reads.
#[cfg(all(target_os = "linux", test))]
fn own_tree_in(proc: &std::path::Path, root: i32) -> Result<Vec<Entry>, TableError> {
    walk_in(proc, root).map(|walk| walk.entries)
}

/// The children of every thread of `pid`, from the `children` file each
/// thread's `/proc/<pid>/task/<tid>` holds, and whether any of them exited
/// while it was read. A process or thread that exits while it is read is
/// gone, and lists no children here.
#[cfg(target_os = "linux")]
fn children(proc: &std::path::Path, pid: i32) -> std::io::Result<(Vec<i32>, bool)> {
    let tasks = match std::fs::read_dir(proc.join(pid.to_string()).join("task")) {
        Err(error) if gone(&error) => return Ok((Vec::new(), true)),
        tasks => tasks?,
    };
    let mut children = Vec::new();
    let mut doubt = false;
    for task in tasks {
        let task = task?;
        let text = match std::fs::read_to_string(task.path().join("children")) {
            // A task that exited between the listing and its read took
            // its children with it: what it forked was reparented, and
            // the next read finds it with the engine.
            Err(error) if gone(&error) => {
                doubt = true;
                continue;
            }
            text => text?,
        };
        for child in text.split_whitespace() {
            children.push(child.parse().map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("unparsed child pid {child:?}"),
                )
            })?);
        }
    }
    Ok((children, doubt))
}

/// How often [`own_children`] reads again when a child or a thread went
/// while it read. A question's end races the engine's own reaps and the exit
/// of the two threads that drained the question's pipes.
#[cfg(target_os = "linux")]
const WHOLE_READS: usize = 8;

/// The engine's own row and its children's, read whole, or `None` when no
/// try was.
#[cfg(target_os = "linux")]
pub(super) fn own_children() -> Option<Vec<Entry>> {
    let me = rustix::process::getpid().as_raw_pid();
    (0..WHOLE_READS).find_map(|_| own_children_in(std::path::Path::new(PROC), me))
}

/// One try at [`own_children`] in `proc`. A `children` file skips a child
/// only when one it already listed goes while it is read, so a listing whose
/// every child is still there after it is whole. A thread that exits hands
/// its children to the process's first, so the first is read last. Any
/// thread, child or row that went, or could not be read, fails the try.
#[cfg(target_os = "linux")]
fn own_children_in(proc: &std::path::Path, me: i32) -> Option<Vec<Entry>> {
    let tasks = proc.join(me.to_string()).join("task");
    let first = std::ffi::OsString::from(me.to_string());
    let mut threads = std::fs::read_dir(&tasks)
        .ok()?
        .map(|task| task.map(|task| task.file_name()))
        .collect::<std::io::Result<Vec<_>>>()
        .ok()?;
    threads.retain(|thread| *thread != first);
    threads.push(first);
    let mut rows = vec![read(proc, me).ok()??];
    for thread in threads {
        let listed = std::fs::read_to_string(tasks.join(thread).join("children")).ok()?;
        for child in listed.split_whitespace() {
            let row = read(proc, child.parse().ok()?).ok()??;
            rows.push((row.ppid == me).then_some(row)?);
        }
    }
    Some(rows)
}

/// When `pid`, the engine's unreaped child, was born.
#[cfg(target_os = "linux")]
pub(super) fn birth(pid: Pid) -> Option<u64> {
    stat_of(pid.as_raw_pid()).ok().flatten()?.id.born()
}

/// The rows of `pid`'s own children, for the driver's reaper (#1133). A
/// row whose stat names another parent is a pid reused since its listing,
/// and is left out, as is a row that cannot be read: the reaper reaps only
/// a zombie it read, so one unreadable child stops no other's reap. `None`
/// when the listing cannot be read: the reaper skips that interval.
#[cfg(target_os = "linux")]
pub(super) fn children_of(pid: i32) -> Option<Vec<Entry>> {
    children_in(std::path::Path::new(PROC), pid)
}

/// [`children_of`], each row as its pid and whether it stands a zombie:
/// what the drivers' reaper suite reads (`crate::test_support`).
#[cfg(all(target_os = "linux", feature = "test-support"))]
pub(crate) fn child_states(pid: i32) -> Option<Vec<(i32, bool)>> {
    children_of(pid).map(|rows| rows.iter().map(|row| (row.id.pid, row.zombie)).collect())
}

/// The row of `pid`, or `None` once it is gone: how the driver's reaper
/// reads the start of a child it holds, and sees its handle reaped it.
#[cfg(target_os = "linux")]
pub(super) fn stat_of(pid: i32) -> std::io::Result<Option<Entry>> {
    read(std::path::Path::new(PROC), pid)
}

/// [`children_of`] in `proc`, for the planted trees the tests read.
#[cfg(target_os = "linux")]
fn children_in(proc: &std::path::Path, pid: i32) -> Option<Vec<Entry>> {
    let (children, _) = children(proc, pid).ok()?;
    let mut rows = Vec::new();
    for child in children {
        rows.extend(read(proc, child).ok().flatten());
    }
    rows.retain(|entry| entry.ppid == pid);
    Some(rows)
}

/// Is `error` a process or thread that exited while it was read?
#[cfg(target_os = "linux")]
fn gone(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH))
}

/// Every process the host lists, for admission's `before`, the read at a
/// kill, and the tests that plant a `/proc` tree.
#[cfg(target_os = "linux")]
pub(super) fn snapshot() -> Result<Vec<Entry>, TableError> {
    #[cfg(any(test, feature = "test-support"))]
    SNAPSHOTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    snapshot_in(std::path::Path::new(PROC))
}

/// How many times this process has read the full table.
#[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
static SNAPSHOTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// [`SNAPSHOTS`], for the suites that bound the reads of a batch of Git
/// questions (`crate::test_support`).
#[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
pub(crate) fn snapshots() -> usize {
    SNAPSHOTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Every process `proc` lists. A process that exits between the listing
/// and its read is gone, and is left out as gone; a row that cannot be
/// read for any other reason, or read whole, fails the snapshot.
#[cfg(target_os = "linux")]
fn snapshot_in(proc: &std::path::Path) -> Result<Vec<Entry>, TableError> {
    let mut entries = Vec::new();
    for dir in std::fs::read_dir(proc).map_err(TableError::List)? {
        let name = dir.map_err(TableError::List)?.file_name();
        if let Some(pid) = name.to_str().and_then(|name| name.parse::<i32>().ok()) {
            entries.extend(read(proc, pid).map_err(|error| TableError::Row { pid, error })?);
        }
    }
    Ok(entries)
}

#[cfg(all(target_os = "linux", test))]
thread_local! {
    /// How many stat rows this thread has read: a planted `/proc` counts
    /// the files one tracker read opens.
    static STAT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(target_os = "linux", test))]
fn count_stat() {
    STAT_READS.with(|reads| reads.set(reads.get() + 1));
}

/// How many stat rows this thread has read since [`clear_stat_reads`].
#[cfg(all(target_os = "linux", test))]
fn stat_reads() -> usize {
    STAT_READS.with(std::cell::Cell::get)
}

#[cfg(all(target_os = "linux", test))]
fn clear_stat_reads() {
    STAT_READS.with(|reads| reads.set(0));
}

/// The row of `pid`, or `None` when the process is gone: its directory
/// went with it (`ENOENT`), or it exited while its `stat` was read
/// (`ESRCH`). The row is read as bytes: its command name is the
/// process's own to set, and one that is not UTF-8 is no unreadable row.
#[cfg(target_os = "linux")]
fn read(proc: &std::path::Path, pid: i32) -> std::io::Result<Option<Entry>> {
    #[cfg(test)]
    count_stat();
    let stat = match std::fs::read(proc.join(pid.to_string()).join("stat")) {
        Err(error) if gone(&error) => return Ok(None),
        stat => stat?,
    };
    let stat = String::from_utf8_lossy(&stat);
    parse_stat(pid, &stat).map(Some).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unparsed stat {stat:?}"),
        )
    })
}

/// The row of `id`, or `None` when it is gone or its pid now names
/// another process. The tree walk can miss a recorded process while it
/// is reparented, so settlement reads that identity's own row too
/// (`attempts::Live::rows`).
#[cfg(target_os = "linux")]
pub(super) fn row_of(id: &Identity) -> Result<Option<Entry>, TableError> {
    row_in(std::path::Path::new(PROC), id)
}

/// [`row_of`] in `proc`, for the planted trees the tests read.
#[cfg(target_os = "linux")]
fn row_in(proc: &std::path::Path, id: &Identity) -> Result<Option<Entry>, TableError> {
    let entry: Option<Entry> =
        read(proc, id.pid).map_err(|error| TableError::Row { pid: id.pid, error })?;
    Ok(entry.filter(|entry| entry.id == *id))
}

/// `/proc/<pid>/stat`: the command name is parenthesised and may hold any
/// byte, so fields are counted from its closing parenthesis — state,
/// ppid, pgrp, and the start time twenty fields on — and the meter's
/// numbers among them (`usage::from_stat`).
#[cfg(target_os = "linux")]
pub(super) fn parse_stat(pid: i32, stat: &str) -> Option<Entry> {
    let (_, rest) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some(Entry {
        usage: usage::from_stat(&fields, usage::Units::host()),
        id: Identity {
            pid,
            start: fields.get(19)?.to_string(),
        },
        ppid: fields.get(1)?.parse().ok()?,
        pgid: fields.get(2)?.parse().ok()?,
        zombie: ["Z", "X"].contains(fields.first()?),
        exiting: false,
    })
}

/// SIGKILL `id`, and nothing else. A pidfd pins the process it was opened
/// on, so when the start stamp read after opening it still matches, the
/// signal cannot reach a process that reused the pid. A process already
/// gone is not signalled; whether the signal ended it is read afterwards,
/// from the table, which is the proof `tree::end` settles on. A refusal of
/// `ENOENT` or `ESRCH` is read against the identity's row (#970); any other
/// refusal, or a row that cannot be read to confirm the stamp, is returned.
#[cfg(target_os = "linux")]
pub(super) fn kill(id: &Identity) -> std::io::Result<()> {
    Pid::from_raw(id.pid).map_or(Ok(()), |pid| signal(pid, id))
}

#[cfg(target_os = "linux")]
fn signal(pid: Pid, id: &Identity) -> std::io::Result<()> {
    signal_with(
        pid,
        id,
        std::path::Path::new(PROC),
        rustix::process::pidfd_open,
        rustix::process::pidfd_send_signal,
    )
}

/// [`signal`] over `proc`'s table, with the pidfd open and send passed in:
/// the tests plant the errno and the row it is judged against, which the
/// kernel will not do on demand (#970).
#[cfg(target_os = "linux")]
pub(super) fn signal_with(
    pid: Pid,
    id: &Identity,
    proc: &std::path::Path,
    open: impl FnOnce(Pid, PidfdFlags) -> rustix::io::Result<OwnedFd>,
    send: impl FnOnce(OwnedFd, Signal) -> rustix::io::Result<()>,
) -> std::io::Result<()> {
    let pidfd = match open(pid, PidfdFlags::empty()) {
        Ok(pidfd) => pidfd,
        Err(errno) => return gone_or_refused(proc, id, errno),
    };
    let row = read(proc, id.pid)?;
    if row.is_some_and(|entry| entry.id == *id) {
        match send(pidfd, Signal::KILL) {
            Ok(()) => Ok(()),
            Err(errno) => gone_or_refused(proc, id, errno),
        }
    } else {
        Ok(())
    }
}

/// A signal's refusal from inside [`signal_with`]: `ENOENT` and `ESRCH`
/// are none when the table no longer shows `id` running. A row that is
/// gone or names another process has ended, and so has a zombie, which
/// runs nothing; only the same identity still running, or a row that
/// cannot be read, keeps the refusal. Every other errno stands as the
/// kernel gave it.
#[cfg(target_os = "linux")]
fn gone_or_refused(proc: &std::path::Path, id: &Identity, errno: Errno) -> std::io::Result<()> {
    match errno {
        Errno::NOENT | Errno::SRCH => match row_in(proc, id) {
            Ok(Some(entry)) if !entry.zombie => Err(std::io::Error::from(errno)),
            Ok(_) => Ok(()),
            Err(_) => Err(std::io::Error::from(errno)),
        },
        other => refusal(Err(other)),
    }
}

/// A signal's refusal; `ESRCH` is none, because the process is gone.
fn refusal(signalled: rustix::io::Result<()>) -> std::io::Result<()> {
    super::tree::refused(signalled)
        .map(std::io::Error::from)
        .map_or(Ok(()), Err)
}

/// Reap `pid`, a zombie the engine adopted as a subreaper (`attempts`),
/// so the pid is released, and by each driver's reaper (`reaper`) for its
/// own. Never called on a child the engine or a driver spawned: those are
/// reaped by their own handle.
#[cfg(target_os = "linux")]
pub(super) fn reap(pid: i32) {
    use rustix::process::{waitpid, WaitOptions};
    let _ = Pid::from_raw(pid).map(|pid| waitpid(Some(pid), WaitOptions::NOHANG));
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub(super) fn snapshot() -> Result<Vec<Entry>, TableError> {
    macos::snapshot()
}

#[cfg(all(not(target_os = "linux"), not(target_os = "macos")))]
pub(super) fn snapshot() -> Result<Vec<Entry>, TableError> {
    listed(ps(&["-S", "-axo", COLUMNS])?)
}

/// launchd adopts every orphan on macOS, so the engine's children say
/// nothing of what an attempt left: a Git question reads the full table
/// there, as every attempt does.
#[cfg(not(target_os = "linux"))]
pub(super) fn own_children() -> Option<Vec<Entry>> {
    None
}

/// A `ps` stamp is a date, and orders no birth.
#[cfg(not(target_os = "linux"))]
pub(super) fn birth(_pid: Pid) -> Option<u64> {
    None
}

/// The row `parse_ps` reads, the meter's `rss` and `time` after the
/// stamp; `-S` sums exited children's time into their parent's `time`.
#[cfg(all(not(target_os = "linux"), not(target_os = "macos")))]
const COLUMNS: &str = "pid=,ppid=,pgid=,stat=,lstart=,rss=,time=";

#[cfg(all(not(target_os = "linux"), not(target_os = "macos")))]
fn ps(args: &[&str]) -> Result<std::process::Output, TableError> {
    std::process::Command::new("ps")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(TableError::Ps)
}

/// The rows `ps` printed. A nonzero status is a table that was not read,
/// whatever it printed, and every row must parse. Compiled for Linux's
/// tests too, which stand it in as the table macOS reads.
#[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
pub(super) fn listed(output: std::process::Output) -> Result<Vec<Entry>, TableError> {
    if !output.status.success() {
        return Err(TableError::Status(output.status));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| {
            parse_ps(line).ok_or_else(|| TableError::Unparsed {
                row: line.to_string(),
            })
        })
        .collect()
}

/// One `ps` row: pid, ppid, pgid, state, then the start time, which is
/// five words long and is kept whole as the stamp, then the meter's `rss`
/// and `time` (`usage::from_ps`), which a row may lack. The state is a
/// letter, `Z` for a zombie, then flags, `E` among them for a process
/// trying to exit. A row without a
/// start time, or with one that is not `lstart`'s date (BSD `ps` prints
/// `-` for a process it cannot inspect), is not read whole: its stamp
/// names no process, so a recorded one would read as gone (#403).
#[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
pub(super) fn parse_ps(line: &str) -> Option<Entry> {
    let mut fields = line.split_whitespace();
    let pid = fields.next()?.parse().ok()?;
    let ppid = fields.next()?.parse().ok()?;
    let pgid = fields.next()?.parse().ok()?;
    let state = fields.next()?;
    let words: Vec<&str> = fields.collect();
    let (start, usage) = stamped(&words);
    lstart(start).then(|| Entry {
        usage,
        id: Identity {
            pid,
            start: start.join(" "),
        },
        ppid,
        pgid,
        zombie: state.starts_with('Z'),
        exiting: state.chars().skip(1).any(|flag| flag == 'E'),
    })
}

/// A `ps` row's words after its state: the stamp, `lstart`'s five words,
/// and the meter's usage from the `rss` and `time` after them. A row with
/// any other count of words after the stamp is handed whole to `lstart`,
/// which refuses it.
#[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
fn stamped<'a>(words: &'a [&'a str]) -> (&'a [&'a str], Option<Sample>) {
    match words.split_at_checked(5) {
        Some((start, [])) => (start, None),
        Some((start, [rss, time])) => (start, usage::from_ps(rss, time)),
        _ => (words, None),
    }
}

/// Is `words` a start time as `ps` prints `lstart` under `LC_ALL=C`, by
/// `%c`: weekday, month, day, `hh:mm:ss`, year?
#[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
fn lstart(words: &[&str]) -> bool {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let [weekday, month, day, time, year] = words else {
        return false;
    };
    let clock = time
        .split(':')
        .map(str::parse)
        .collect::<Result<Vec<u8>, _>>();
    WEEKDAYS.contains(weekday)
        && MONTHS.contains(month)
        && day.parse().is_ok_and(|day: u8| (1..=31).contains(&day))
        && clock.is_ok_and(|clock| {
            matches!(clock[..], [hour, minute, second] if hour < 24 && minute < 60 && second <= 60)
        })
        && year.len() == 4
        && year.bytes().all(|digit| digit.is_ascii_digit())
}

/// SIGKILL `id` once its start stamp has been confirmed. macOS has no
/// pidfd, so a pid reused between the read and the signal could be
/// signalled: a limit of the kill's precision there, not of settlement.
#[cfg(target_os = "macos")]
pub(super) fn kill(id: &Identity) -> std::io::Result<()> {
    let rows = macos::read_pid(id.pid, (1, 1)).into_iter().collect();
    kill_listed(id, Ok(rows))
}

#[cfg(all(not(target_os = "linux"), not(target_os = "macos")))]
pub(super) fn kill(id: &Identity) -> std::io::Result<()> {
    let pid = id.pid.to_string();
    kill_listed(
        id,
        ps(&["-o", COLUMNS, "-p", pid.as_str()]).and_then(listed),
    )
}

/// SIGKILL `id` when `rows`, `ps`'s listing of its pid, shows it running.
/// A listing that cannot be read, a row without its stamp among them, is
/// returned: it cannot confirm that the pid is not `id`'s.
#[cfg(any(test, not(target_os = "linux")))]
pub(super) fn kill_listed(
    id: &Identity,
    rows: Result<Vec<Entry>, TableError>,
) -> std::io::Result<()> {
    let rows = match rows {
        Ok(rows) => rows,
        // `ps -p` lists nothing, and exits 1, when the pid is gone.
        #[cfg(any(test, all(not(target_os = "linux"), not(target_os = "macos"))))]
        Err(TableError::Status(status)) if status.code() == Some(1) => Vec::new(),
        Err(error) => return Err(std::io::Error::other(error)),
    };
    if rows.iter().any(|entry| entry.id == *id && !entry.zombie) {
        let pid = Pid::from_raw(id.pid).expect("a listed pid is positive");
        refusal(rustix::process::kill_process(pid, Signal::KILL))
    } else {
        Ok(())
    }
}

/// launchd adopts every orphan on macOS; the engine never does.
#[cfg(not(target_os = "linux"))]
pub(super) fn reap(_pid: i32) {}

#[cfg(test)]
mod tests;
