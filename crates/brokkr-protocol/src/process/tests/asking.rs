//! What a Git question asked by a process that is no engine leaves of that
//! process (#1088): its own answer to a stop signal, and its own children.

use super::*;
use signal_hook::consts::{SIGINT, SIGTERM};

fn ask() {
    let mut settled = Command::new("true");
    Launched::question(&mut settled).unwrap().end().unwrap();
}

/// A process that asks one question and is then signalled. `own` answers
/// SIGTERM itself, as a dispatcher does, and must run on through one; only
/// its first driver hands the signal to the engine's stop.
pub(super) fn asking(dir: &str, own: bool) {
    for signal in [SIGINT, SIGTERM] {
        // SAFETY: setting a default disposition, before any handler exists.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
    let asked = Arc::new(AtomicBool::new(false));
    if own {
        signal_hook::flag::register(SIGTERM, Arc::clone(&asked)).unwrap();
    }
    ask();
    signal_hook::low_level::raise(SIGTERM).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let seats = Seats::at(dir);
    let ran_on = format!("{own} {}", asked.load(Ordering::SeqCst));
    std::fs::write(seats.file("seat", "ran-on"), ran_on).unwrap();
    let _driver = spawned(
        &seats.driver("seat", &accepting(), "read -r never"),
        &seats.dir,
        None,
    );
    signal_hook::low_level::raise(SIGTERM).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

/// A dispatcher finishes its pass on the first signal and a server closes
/// what it holds, and one Git question must not take that from them. A
/// process that answers nothing itself is still stopped with the question's
/// tree, and a driver's process always is. Mutation: a question taking every
/// signal that is not ignored, or a driver taking only the unanswered ones.
#[test]
fn a_question_leaves_a_stop_signal_to_the_process_that_answers_it() {
    for (role, ran_on) in [("answering", Some("true true")), ("asking", None)] {
        let seats = Seats::new();
        let (mut process, _registered) =
            Attempt::spawn(&mut engine(&seats, role), Host::REAL).unwrap();
        assert_eq!(exit_code(&mut process), Some(128 + SIGTERM), "{role}");
        let written = std::fs::read_to_string(seats.file("seat", "ran-on")).ok();
        assert_eq!(written.as_deref(), ran_on, "{role}");
    }
}

/// `sh`, held on its stdin until the handle drops it, then exiting 7.
#[cfg(target_os = "linux")]
fn held(leading: fn() -> std::io::Result<()>) -> Child {
    use std::os::unix::process::CommandExt;
    let mut held = Command::new("sh");
    held.args(["-c", "read -r go; exit 7"])
        .stdin(Stdio::piped());
    // SAFETY: `leading` makes one system call and allocates nothing.
    unsafe { held.pre_exec(leading) };
    held.spawn().unwrap()
}

/// `question` once its leader has exited.
#[cfg(target_os = "linux")]
fn answered(command: &mut Command) -> Launched {
    let question = Launched::question(command).unwrap();
    exits(|| question.exited());
    question
}

#[cfg(target_os = "linux")]
fn exits(exited: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !exited() {
        assert!(Instant::now() < until, "a child never exited");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A dispatcher waits for the drivers it started, each leading a session of
/// its own. A question's read of the table shows one that exited as it shows
/// an adopted orphan, and must leave its status to its handle. Mutation: the
/// reap taking what ran before the question.
#[cfg(target_os = "linux")]
#[test]
fn a_question_leaves_the_status_of_a_driver_that_ran_before_it() {
    if !in_its_own_engine(
        "process::tests::asking::a_question_leaves_the_status_of_a_driver_that_ran_before_it",
    ) {
        return;
    }
    let mut driver = held(|| rustix::process::setsid().map(drop).map_err(Into::into));
    let mut leaving = Command::new("sh");
    let question = answered(leaving.args(["-c", "sleep 60 & exit 0"]));
    drop(driver.stdin.take());
    let pid = Pid::from_child(&driver);
    exits(|| tree::exited(pid));
    question.end().unwrap();
    assert_eq!(driver.wait().unwrap().code(), Some(7));
}

/// Another thread starts a detached driver while a question runs, or adopts
/// one its launcher left. Neither can be the question's, which lowered a limit
/// nothing it leaves can raise: the driver is not ended with it, and keeps its
/// status. Mutation: the limit not read as an orphan is attributed, or as a
/// zombie is reaped.
#[cfg(target_os = "linux")]
#[test]
fn a_question_leaves_a_driver_that_started_beside_it() {
    if !in_its_own_engine(
        "process::tests::asking::a_question_leaves_a_driver_that_started_beside_it",
    ) {
        return;
    }
    let lead = || rustix::process::setsid().map(drop).map_err(Into::into);
    let start = |line: &str| {
        let mut asking = Command::new("sh");
        Launched::question(asking.args(["-c", line])).unwrap()
    };
    let ended = |question: Launched| {
        exits(|| question.exited());
        question.end().unwrap();
    };
    // Nothing left: only the driver sends the question's end to the table.
    let question = start("exit 0");
    let mut driver = held(lead);
    ended(question);
    // A descendant left too: it is ended, and the driver is not.
    let question = start("sleep 60 & exit 0");
    let mut beside = held(lead);
    ended(question);
    // And one that exits before that read is a zombie it shows.
    let question = start("sleep 60 & exit 0");
    let mut exited = held(lead);
    drop(exited.stdin.take());
    let pid = Pid::from_child(&exited);
    exits(|| tree::exited(pid));
    ended(question);
    for driver in [&mut driver, &mut beside, &mut exited] {
        drop(driver.stdin.take());
        assert_eq!(driver.wait().unwrap().code(), Some(7));
    }
}

/// Where the engine's children cannot be read whole, a question is admitted on
/// the full table, before anything is registered. That read, and those of its
/// end, leave a driver to its handle as well: one that exited before the
/// question, one that started and exited beside it, and one that still runs.
/// Mutation: the reap not told what is being admitted, or a question known by
/// its admission as a zombie is reaped or an orphan is attributed.
#[cfg(target_os = "linux")]
#[test]
fn a_question_admitted_on_the_table_leaves_a_drivers_status() {
    if !in_its_own_engine(
        "process::tests::asking::a_question_admitted_on_the_table_leaves_a_drivers_status",
    ) {
        return;
    }
    let unread = Host {
        children: || None,
        ..Host::REAL
    };
    let start = || held(|| rustix::process::setsid().map(drop).map_err(Into::into));
    let gone = || {
        let mut driver = start();
        drop(driver.stdin.take());
        let pid = Pid::from_child(&driver);
        exits(|| tree::exited(pid));
        driver
    };
    let mut before = gone();
    let (mut leader, question) = Attempt::ask(&mut Command::new("true"), unread).unwrap();
    let mut beside = gone();
    let mut running = start();
    let grace = Instant::now() + Duration::from_secs(10);
    let ended = tree::end(&mut leader, &question, grace, &Bounds::DEFAULT, unread);
    assert_eq!(ended.unwrap().code(), Some(0));
    drop(running.stdin.take());
    for driver in [&mut before, &mut beside, &mut running] {
        assert_eq!(driver.wait().unwrap().code(), Some(7));
    }
}

/// A doctor's probe leads a group in the session of the process that spawns
/// it, which nothing of an attempt can enter. One started beside a driver is
/// neither ended with it nor a reason to park it. Mutation: the session not
/// read.
#[cfg(target_os = "linux")]
#[test]
fn an_attempt_leaves_a_child_in_the_asking_processs_own_session() {
    if !in_its_own_engine(
        "process::tests::asking::an_attempt_leaves_a_child_in_the_asking_processs_own_session",
    ) {
        return;
    }
    let driver = Launched::spawn(&mut Command::new("true")).unwrap();
    let mut probe = held(|| rustix::process::setpgid(None, None).map_err(Into::into));
    exits(|| driver.exited());
    driver.end().unwrap();
    drop(probe.stdin.take());
    assert_eq!(probe.wait().unwrap().code(), Some(7));
}
