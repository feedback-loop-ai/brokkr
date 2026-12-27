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
    // SAFETY: `limit` is an initialised limit, read and not kept.
    lower_limit(
        || read(0),
        |limit| unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, limit) },
    )
}

fn lower_limit(
    read_limit: impl FnOnce() -> Option<libc::rlimit>,
    set_limit: impl FnOnce(&libc::rlimit) -> libc::c_int,
) -> std::io::Result<()> {
    let mut limit = read_limit().ok_or_else(std::io::Error::last_os_error)?;
    if limit.rlim_max <= MARK {
        return Ok(());
    }
    limit.rlim_max = MARK;
    limit.rlim_cur = limit.rlim_cur.min(MARK);
    match set_limit(&limit) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_limit_handles_read_failure_already_marked_and_set_failure() {
        assert!(lower_limit(|| None, |_| 0).is_err());

        let marked = libc::rlimit {
            rlim_cur: MARK,
            rlim_max: MARK,
        };
        assert!(lower_limit(|| Some(marked), |_| -1).is_ok());

        let high = libc::rlimit {
            rlim_cur: libc::RLIM_INFINITY,
            rlim_max: libc::RLIM_INFINITY,
        };
        assert!(lower_limit(|| Some(high), |_| -1).is_err());
    }

    #[test]
    fn mark_lowers_rttime_limit_in_its_own_engine() {
        if !crate::process::in_its_own_engine(
            "process::mark::tests::mark_lowers_rttime_limit_in_its_own_engine",
        ) {
            return;
        }
        mark().unwrap();
        mark().unwrap();
        assert!(!unmarked(rustix::process::getpid()));
    }
}
