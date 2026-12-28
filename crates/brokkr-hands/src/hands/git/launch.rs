//! Test-only recording of Git launch attempts (design DD15, task 5.4).
//!
//! The recorder lives in the test process, outside every checkout and
//! inaccessible to a boxed body. It records each attempt at the launch
//! call before spawning; the supplied program's wrapper records the
//! starts it sees separately.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;

/// One attempted Git launch at the launch call, before spawn result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaunchAttempt {
    pub program: OsString,
    pub cwd: Option<PathBuf>,
    pub argv: Vec<OsString>,
}

impl LaunchAttempt {
    fn of(program: &std::ffi::OsStr, cwd: Option<&std::path::Path>, argv: &[OsString]) -> Self {
        Self {
            program: program.to_os_string(),
            cwd: cwd.map(std::path::Path::to_path_buf),
            argv: argv.to_vec(),
        }
    }
}

thread_local! {
    static ATTEMPTS: RefCell<Vec<Option<Vec<LaunchAttempt>>>> = const { RefCell::new(Vec::new()) };
}

struct AttemptGuard;

impl Drop for AttemptGuard {
    fn drop(&mut self) {
        ATTEMPTS.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

pub(super) fn record_attempt(command: &std::process::Command) {
    ATTEMPTS.with(|stack| {
        if let Some(Some(attempts)) = stack.borrow_mut().last_mut() {
            let argv: Vec<OsString> = command.get_args().map(|arg| arg.to_os_string()).collect();
            attempts.push(LaunchAttempt::of(
                command.get_program(),
                command.get_current_dir(),
                &argv,
            ));
        }
    });
}

/// Run `body` with this thread's launch-attempt recorder active, returning
/// its result and every attempt made while it ran. A panic restores the
/// recorder on unwind.
pub fn with_launch_attempts<T>(body: impl FnOnce() -> T) -> (T, Vec<LaunchAttempt>) {
    ATTEMPTS.with(|stack| stack.borrow_mut().push(Some(Vec::new())));
    let _guard = AttemptGuard;
    let result = body();
    let attempts = ATTEMPTS.with(|stack| {
        stack
            .borrow_mut()
            .pop()
            .and_then(|slot| slot)
            .unwrap_or_default()
    });
    std::mem::forget(_guard);
    (result, attempts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_launch_attempts_restores_stack_on_unwind() {
        let panicked = std::panic::catch_unwind(|| {
            let _ = with_launch_attempts(|| panic!("unwind attempt guard"));
        });
        assert!(panicked.is_err());
        let (value, attempts) = with_launch_attempts(|| 42);
        assert_eq!(value, 42);
        assert!(attempts.is_empty());
    }
}
