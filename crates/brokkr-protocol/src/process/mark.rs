//! What tells a Git question's tree from a child some other thread of the
//! asking process started, or adopted, while the question ran (#1088).
//!
//! A question's leader lowers one hard limit between its fork and its exec.
//! Every process inherits its limits over a fork and an exec, and none may
//! raise a hard one without `CAP_SYS_RESOURCE`. So a child still above the
//! mark was never in a question's tree, whatever its parent, group, session
//! or environment say. The limit bounds real-time scheduling, which no Git
//! asks for, and the mark is far above any time a process could run. It tells
//! children apart, and contains nothing: a program with that privilege in a
//! question's tree runs with the engine's own, outside every box.

use rustix::process::Pid;

/// The hard `RLIMIT_RTTIME` of a question's tree, in microseconds.
const MARK: libc::rlim_t = 1 << 62;

/// Run in a question's leader between its fork and its exec. A limit already
/// at or under the mark stays: then nothing the asking process starts is
/// above it, and `unmarked` clears nothing. Async-signal-safe: two system
/// calls, and an error that allocates nothing.
pub(super) fn mark() -> std::io::Result<()> {
    let mut limit = read(0).ok_or_else(std::io::Error::last_os_error)?;
    if limit.rlim_max <= MARK {
        return Ok(());
    }
    limit.rlim_max = MARK;
    limit.rlim_cur = limit.rlim_cur.min(MARK);
    // SAFETY: `limit` is an initialised limit, read and not kept.
    match unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &limit) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Is `pid` proved to be of no question's tree? A limit that does not read
/// proves nothing.
pub(super) fn unmarked(pid: Pid) -> bool {
    read(pid.as_raw_pid()).is_some_and(|limit| limit.rlim_max > MARK)
}

/// The limit of `pid`, or of the calling process for 0.
fn read(pid: i32) -> Option<libc::rlimit> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: a null new limit only reads the current one, into `limit`.
    let read = unsafe { libc::prlimit(pid, libc::RLIMIT_RTTIME, std::ptr::null(), &mut limit) };
    (read == 0).then_some(limit)
}
