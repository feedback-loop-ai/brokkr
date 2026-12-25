//! Git questions (#1088): a question's spawn and end read the engine's own
//! children in place of the full table, and give up none of an attempt's
//! guarantees.

use std::cell::{Cell, RefCell};
use std::os::unix::process::ExitStatusExt;

use super::*;
use crate::process::{in_its_own_engine, Launched};

thread_local! {
    /// The rows beside the engine's own that this thread's host shows;
    /// `None` when its children cannot be read whole.
    static ROWS: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
    /// How often this thread's host read its full table.
    static FULL: Cell<usize> = const { Cell::new(0) };
}

fn plant(rows: impl IntoIterator<Item = Entry>) {
    ROWS.with(|planted| *planted.borrow_mut() = Some(rows.into_iter().collect()));
}

fn children() -> Option<Vec<Entry>> {
    ROWS.with(|planted| planted.borrow().clone()).map(table)
}

fn full() -> Result<Vec<Entry>, TableError> {
    FULL.with(|reads| reads.set(reads.get() + 1));
    Ok(table(
        ROWS.with(|rows| rows.borrow().clone())
            .into_iter()
            .flatten(),
    ))
}

fn walk() -> Result<Sighting, TableError> {
    Ok(Sighting::new(children().unwrap(), false))
}

/// The full reads since this was last asked.
fn full_reads() -> usize {
    FULL.with(Cell::take)
}

const HOST: Host = Host {
    table: full,
    children,
    tick: walk,
    missing: || None,
    kill: spared,
    ..Host::REAL
};

/// A live question led by `GROUP`, born at that pid as planted rows are,
/// whose engine had `known` as children before it.
fn question(known: &[Entry]) -> Live {
    let born = u64::try_from(GROUP).unwrap();
    Live {
        runs: Runs::Question,
        open: true,
        before: Before::children(known, Some(born)),
        ..closed(GROUP, &[], &[])
    }
}

/// A question whose leader exited is over, on no full read, while each of
/// the engine's children is another's: in the engine's own group, older
/// than the leader, a child before the spawn though born in the leader's
/// own tick, the engine's own orphan, or another attempt's.
#[test]
fn a_question_that_left_nothing_is_over_without_a_full_read() {
    let other = GROUP + 100;
    let older = row(GROUP - 1, me(), GROUP - 1);
    let mut known = row(STRANGER, me(), STRANGER);
    known.id.start = GROUP.to_string();
    let unowned = row(STRANGER + 1, me(), STRANGER + 1);
    let recorded = row(STRANGER + 2, me(), STRANGER + 2);
    plant([
        zombie(row(GROUP, me(), GROUP)),
        row(STRANGER + 3, me(), me()),
        older,
        known.clone(),
        unowned.clone(),
        recorded.clone(),
        row(other, me(), other),
    ]);
    let attempt = closed(other, std::slice::from_ref(&recorded), &[]);
    let mut registry = registry([question(std::slice::from_ref(&known)), attempt]);
    registry.unowned = ids([&unowned]);
    assert!(registry.over(0, HOST));
    assert!(!registry.attempts[&0].open, "its leader is to be reaped");
    assert!(!registry.over(1, HOST), "a driver's attempt never is");
    assert_eq!(full_reads(), 0);
}

/// Anything of a question that may be left keeps it open for the full
/// reads and kills of every other attempt: a child the engine came to have
/// since the leader's birth, running or a zombie, whatever its group; a
/// descendant the tracker saw; a doubted orphan; and children that could
/// not be read whole.
#[test]
fn a_question_that_may_have_left_something_is_not_over() {
    let left = |rows: Vec<Entry>, live: Live| {
        plant(rows.into_iter().chain([zombie(row(GROUP, me(), GROUP))]));
        let mut registry = registry([live]);
        assert!(registry.attempts[&0].asks());
        let left = !registry.over(0, HOST);
        left && registry.attempts[&0].open
    };
    let orphan = row(STRANGER, me(), STRANGER);
    let mut same_tick = orphan.clone();
    same_tick.id.start = GROUP.to_string();
    for child in [
        orphan.clone(),
        zombie(orphan.clone()),
        row(RECORDED, me(), GROUP),
        same_tick,
    ] {
        assert!(left(vec![child.clone()], question(&[])), "{child:?}");
    }
    let seen = Live {
        recorded: ids([&orphan]),
        ..question(&[])
    };
    assert!(left(Vec::new(), seen), "a recorded descendant");
    let doubted = Live {
        doubted: ids([&orphan]),
        ..question(&[])
    };
    assert!(left(Vec::new(), doubted), "a doubted orphan");
    assert!(!left(Vec::new(), question(&[])), "nothing was left");
    ROWS.with(|rows| *rows.borrow_mut() = None);
    let mut unread = registry([question(&[])]);
    assert!(!unread.over(0, HOST), "children that were not read");
}

/// An orphan two questions and a driver could each have left holds all of
/// them while it runs. The read that proves it gone ends a question's doubt
/// and no driver's, and a doubt that comes after that read stands.
#[test]
fn a_question_outlives_a_doubt_it_proved_gone_and_a_driver_does_not() {
    let orphan = row(STRANGER, me(), STRANGER);
    let strays = || {
        Err(Unsettled::Strays {
            pids: vec![STRANGER],
        })
    };
    let ending = |group: i32| Live {
        group: Pid::from_raw(group).unwrap(),
        open: false,
        ..question(&[])
    };
    let driver = closed(GROUP + 100, &[], &[]);
    let mut registry = registry([ending(GROUP), ending(GROUP + 1), driver]);
    plant([orphan.clone()]);
    for key in 0..3 {
        assert_eq!(registry.survivors(key, Instant::now(), HOST), strays());
    }
    plant([zombie(orphan.clone())]);
    for key in 0..3 {
        assert_eq!(registry.survivors(key, Instant::now(), HOST), Ok(()));
    }
    let doubts = |key| registry.attempts[&key].doubts(None);
    assert_eq!([0, 1, 2].map(doubts), [Ok(()), Ok(()), strays()]);
    let late = registry.attempts.get_mut(&0).unwrap();
    late.doubted.insert(orphan.id);
    assert_eq!(late.doubts(None), strays());
}

/// A question is admitted on the engine's children, and as any other
/// attempt, on the full table, where they were not read whole or the host
/// refused the engine a means. Its leader's birth is its own row's.
#[test]
fn a_question_is_admitted_on_the_engines_children_or_the_full_table() {
    if !in_its_own_engine(
        "process::attempts::tests::questions::a_question_is_admitted_on_the_engines_children_or_the_full_table",
    ) {
        return;
    }
    // The first attempt's host is the tracker's: never the planted one.
    let mut first = Launched::question(&mut Command::new("true")).unwrap();
    first.child.wait().unwrap();
    drop(first);
    let admitted = |host: Host| {
        let (mut child, question) = Attempt::ask(&mut Command::new("true"), host).unwrap();
        let born = table::birth(Pid::from_child(&child));
        let live = live().attempts.remove(&question.key()).unwrap();
        child.wait().unwrap();
        assert!(born.is_some());
        let known = match live.before {
            Before::Children { ids, born: read } => {
                assert_eq!(read, born);
                Some(ids)
            }
            Before::Table(_) => None,
        };
        (known, full_reads())
    };
    let child = row(STRANGER, me(), STRANGER);
    plant([child.clone()]);
    assert_eq!(
        admitted(HOST),
        (Some(ids([&row(me(), 1, me()), &child])), 0)
    );
    let refused = Host {
        missing: || Some(Unsettled::Pidfd(libc::ENOSYS)),
        ..HOST
    };
    assert_eq!(admitted(refused), (None, 1));
    ROWS.with(|rows| *rows.borrow_mut() = None);
    assert_eq!(admitted(HOST), (None, 1));
}

/// A driver admitted while only questions run finds no walk to compare: the
/// one a tick kept is from before them. Beside another driver it stands.
#[test]
fn a_driver_admitted_beside_questions_alone_starts_with_no_walk() {
    plant([]);
    let driver = Live {
        open: true,
        ..closed(GROUP + 100, &[], &[])
    };
    for (live, kept) in [(question(&[]), false), (driver, true)] {
        let mut registry = registry([live]);
        registry.walk = Some(walk().unwrap().sighted());
        let (mut child, _) = registry
            .admit(HOST, &mut Command::new("true"), Runs::Driver)
            .unwrap();
        child.wait().unwrap();
        assert_eq!(registry.walk.is_some(), kept);
    }
}

/// While only questions run, no tick reads the table for a leader, or for
/// a child in the engine's own group or a zombie. A descendant under the leader is read
/// once, and recorded.
#[test]
fn a_tick_reads_the_table_for_a_questions_descendant_alone() {
    let mut registry = registry([question(&[])]);
    let mine = rustix::process::getpgrp().as_raw_pid();
    let leader = row(GROUP, me(), GROUP);
    let own = row(STRANGER, me(), mine);
    for rows in [
        vec![leader.clone()],
        vec![leader.clone(), own.clone()],
        vec![zombie(leader.clone()), own.clone()],
        vec![leader.clone(), zombie(row(RECORDED, GROUP, RECORDED))],
    ] {
        plant(rows);
        registry.track(HOST);
    }
    assert_eq!(full_reads(), 0);
    let detached = row(RECORDED, GROUP, RECORDED);
    plant([leader, detached.clone()]);
    registry.track(HOST);
    registry.track(HOST);
    assert_eq!(full_reads(), 1);
    assert_eq!(registry.attempts[&0].recorded, ids([&detached]));
}

/// A question's descendant is news to a tick though it is older than the
/// leader of another question.
#[test]
fn a_tick_reads_the_table_for_a_descendant_older_than_another_questions_leader() {
    let younger = STRANGER + 100;
    let other = Live {
        open: true,
        before: Before::children(&[], u64::try_from(younger).ok()),
        ..closed(younger, &[], &[])
    };
    let mut registry = registry([question(&[]), other]);
    let detached = row(RECORDED, GROUP, RECORDED);
    plant([
        row(GROUP, me(), GROUP),
        row(younger, me(), younger),
        detached.clone(),
    ]);
    registry.track(HOST);
    assert_eq!(full_reads(), 1);
    assert_eq!(registry.attempts[&0].recorded, ids([&detached]));
    assert_eq!(registry.attempts[&1].recorded, BTreeSet::new());
}

/// Beside a driver, a question's leader that appears, exits and goes is no
/// change of the walk, and its descendant is one.
#[test]
fn a_questions_leader_is_no_change_beside_a_driver() {
    let other = GROUP + 100;
    let driver = row(other, me(), other);
    let attempt = Live {
        open: true,
        ..closed(other, &[], &[])
    };
    let mut registry = registry([attempt, question(&[])]);
    let leader = row(GROUP, me(), GROUP);
    plant([driver.clone()]);
    registry.track(HOST);
    assert_eq!(full_reads(), 1, "the first tick had no walk to compare");
    for rows in [
        vec![driver.clone(), leader.clone()],
        vec![driver.clone(), zombie(leader.clone())],
        vec![driver.clone()],
    ] {
        plant(rows);
        registry.track(HOST);
    }
    assert_eq!(full_reads(), 0);
    plant([driver, leader, row(RECORDED, GROUP, RECORDED)]);
    registry.track(HOST);
    assert_eq!(full_reads(), 1);
}

/// The engine's stop kills a running question as it does a driver.
#[test]
fn a_stop_ends_a_running_question() {
    if !in_its_own_engine("process::attempts::tests::questions::a_stop_ends_a_running_question") {
        return;
    }
    let mut sleep = Command::new("sleep");
    let (mut child, question) = Attempt::ask(sleep.arg("60"), Host::REAL).unwrap();
    assert!(live().attempts[&question.key()].asks());
    assert_eq!(stop(&mut live(), Host::REAL), Ok(()));
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
}

/// On the host: a question that leaves nothing is over on no full read. One
/// that leaves a running descendant, in its group, in a session of its own
/// or daemonised by two forks, is ended with it, and its leader's status is
/// kept.
#[test]
fn a_descendant_a_question_leaves_is_ended_with_it() {
    if !in_its_own_engine(
        "process::attempts::tests::questions::a_descendant_a_question_leaves_is_ended_with_it",
    ) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("left");
    let ask = |script: &str| {
        let mut sh = Command::new("sh");
        sh.args(["-c", script, "question"]).arg(&file);
        let question = Launched::question(&mut sh).unwrap();
        while !question.exited() {
            std::thread::sleep(Duration::from_millis(2));
        }
        let read = table::snapshots();
        let status = question.end().unwrap();
        (status.code(), table::snapshots() - read)
    };
    assert_eq!(ask("exit 7"), (Some(7), 0));
    let sleep = "echo $$ > \"$1\"; exec sleep 60";
    for leave in [
        format!("sh -c '{sleep}' left \"$1\" &"),
        format!("setsid sh -c '{sleep}' left \"$1\" &"),
        format!("(setsid sh -c '{sleep}' left \"$1\" &) &"),
    ] {
        let script = format!("{leave} while [ ! -s \"$1\" ]; do sleep 0.01; done; exit 3");
        let (code, reads) = ask(&script);
        assert_eq!(code, Some(3), "{leave}");
        assert!(reads >= 2, "{leave}: the kill and the settlement each read");
        let left: i32 = std::fs::read_to_string(&file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let row = table::stat_of(left).unwrap();
        assert!(row.is_none_or(|row| row.zombie), "{leave}: {left} runs on");
        std::fs::remove_file(&file).unwrap();
    }
}

type Start = fn(&mut Command, Host) -> Result<(Spawned, Attempt), Unspawned>;

/// How many of a question and then `second` are between fork and exec at
/// once, each held there until both are or 200 ms passed.
fn forking(second: Start) -> usize {
    use std::io::{pipe, Read};
    use std::os::fd::AsRawFd;
    let ((mut arrived, arrive), (go, release)) = (pipe().unwrap(), pipe().unwrap());
    rustix::io::ioctl_fionbio(&arrived, true).unwrap();
    let (here, held) = (arrive.as_raw_fd(), go.as_raw_fd());
    let start = |spawn: Start| {
        let mut command = Command::new("true");
        // SAFETY: two system calls, on descriptors open in this process.
        let wait = move || unsafe {
            let mut byte = 0_u8;
            libc::write(here, (&raw const byte).cast(), 1);
            let mut end = libc::pollfd {
                fd: held,
                events: libc::POLLIN,
                revents: 0,
            };
            libc::poll(&raw mut end, 1, 10_000);
            libc::read(held, (&raw mut byte).cast(), 1);
            Ok(())
        };
        // SAFETY: `wait` makes system calls and allocates nothing.
        unsafe { std::os::unix::process::CommandExt::pre_exec(&mut command, wait) };
        let (mut child, _attempt) = spawn(&mut command, Host::REAL).unwrap();
        child.wait().unwrap();
    };
    let mut reached = 0;
    let mut count = |least: usize| {
        let until = Instant::now() + Duration::from_millis(200);
        while reached < least && Instant::now() < until {
            reached += arrived.read(&mut [0; 2]).unwrap_or(0);
            std::thread::sleep(Duration::from_millis(1));
        }
        reached
    };
    std::thread::scope(|scope| {
        scope.spawn(|| start(Attempt::ask));
        assert_eq!(count(1), 1);
        scope.spawn(|| start(second));
        let both = count(2);
        std::io::Write::write_all(&mut &release, &[0; 2]).unwrap();
        both
    })
}

/// Questions fork beside each other, so many threads' questions do not wait
/// for one another's exec. A driver's admission waits for the question to be
/// registered: its read of the table would find an unknown leader. Mutation:
/// a question holding the gate alone, or a driver not taking it. A tick that
/// comes between two questions parts them, so they get more than one try.
#[test]
fn questions_fork_beside_each_other_and_a_driver_beside_none() {
    if !in_its_own_engine(
        "process::attempts::tests::questions::questions_fork_beside_each_other_and_a_driver_beside_none",
    ) {
        return;
    }
    assert!((0..20).any(|_| forking(Attempt::ask) == 2));
    assert_eq!(forking(Attempt::spawn), 1);
}
