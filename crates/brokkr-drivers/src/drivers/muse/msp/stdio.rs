//! Keep the registered child, both pipes and the inherited login lock
//! together through shutdown. EOF on stdin lets serve commit session.end.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::process::{ChildStdin, ChildStdout};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::{Error, Prepared};
use crate::adapters::{
    spawn::{spawn_interactive_clean, CleanCommand, Spawned},
    stderr::{set_nonblocking, StderrEnd},
    stop_harness,
};
use crate::secret::BoundSecret;

pub(in super::super) struct Pipes {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    deadline: Option<Instant>,
}

fn check(deadline: Option<Instant>) -> Result<(), Error> {
    deadline
        .is_none_or(|end| Instant::now() < end)
        .then_some(())
        .ok_or(Error::Deadline)
}

fn retry<T>(
    deadline: Option<Instant>,
    mut operation: impl FnMut() -> io::Result<T>,
) -> Result<T, Error> {
    loop {
        check(deadline)?;
        match operation() {
            Ok(value) => return Ok(value),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(_) => return Err(Error::Msp),
        }
    }
}

impl Pipes {
    pub(super) fn write(&mut self, request: impl Serialize) -> Result<(), Error> {
        let mut bytes = serde_json::to_vec(&request).map_err(|_| Error::Msp)?;
        bytes.push(b'\n');
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            let count = retry(self.deadline, || self.input.write(rest))?;
            rest = &rest[count..];
        }
        Ok(())
    }

    pub(super) fn line(&mut self) -> Result<Vec<u8>, Error> {
        // read_until retains a partial line across WouldBlock.
        let mut bytes = Vec::new();
        const LIMIT: u64 = 16 * 1024 * 1024;
        let mut limited = (&mut self.output).take(LIMIT);
        retry(self.deadline, || limited.read_until(b'\n', &mut bytes))?;
        bytes.ends_with(b"\n").then_some(bytes).ok_or(Error::Msp)
    }
}

pub(in super::super) enum Shutdown {
    Serve,
    Export,
}

impl Shutdown {
    fn deadline(&self, attempt: Option<Instant>) -> Option<Instant> {
        match self {
            Self::Serve => {
                let grace = Instant::now() + Duration::from_secs(5);
                Some(attempt.map_or(grace, |end| end.min(grace)))
            }
            Self::Export => attempt,
        }
    }
}

pub(in super::super) fn run<T>(
    prepared: &Prepared<'_>,
    command: &[String],
    bindings: &[BoundSecret],
    login: BorrowedFd<'_>,
    shutdown: Shutdown,
    dialogue: impl FnOnce(&mut Pipes) -> Result<T, Error>,
) -> Result<T, Error> {
    let plan = prepared.plan;
    let deadline = plan.deadline;
    check(deadline)?;
    let target = CleanCommand {
        command,
        workdir: &plan.workdir,
        env: &prepared.env,
        bindings,
    };
    let (mut child, stderr) = spawn_interactive_clean(target, login)?;
    let input = child.stdin.take().expect("piped");
    let output = child.stdout.take().expect("piped");
    set_nonblocking(input.as_fd());
    set_nonblocking(output.as_fd());
    let mut pipes = Pipes {
        input,
        output: BufReader::new(output),
        deadline,
    };
    let outcome = dialogue(&mut pipes);
    drop(pipes.input);
    let result = outcome.and_then(|value| {
        settle(
            &mut child,
            pipes.output,
            shutdown.deadline(deadline),
            shutdown,
        )?;
        Ok(value)
    });
    if result.is_err() {
        let _ = stop_harness(&mut child);
    }
    let capture = stderr.take(true);
    let value = result?;
    super::require(matches!(capture.end(), StderrEnd::Eof), Error::Stderr)?;
    Ok(value)
}

fn settle(
    child: &mut Spawned,
    mut output: BufReader<ChildStdout>,
    deadline: Option<Instant>,
    shutdown: Shutdown,
) -> Result<(), Error> {
    let mut buffer = [0; 8192];
    while retry(deadline, || output.read(&mut buffer))? != 0 {
        // No shutdown frames follow turn/completed in the measured protocol.
        // Reject even a partial extra frame. Only export writes progress text.
        super::require(matches!(shutdown, Shutdown::Export), Error::Msp)?;
    }
    loop {
        check(deadline)?;
        if let Some(status) = child.try_wait().map_err(|_| Error::Msp)? {
            return super::require(status.success(), Error::Msp);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::muse::{
        msp::{self, Server},
        tests::{pinned_seat, stage_test_plan, temp_home},
    };
    use crate::{adapters::tests::executable, drivers::tests::helpers::launch_ctx};

    #[test]
    fn export_keeps_the_attempt_budget() {
        let end = Some(Instant::now() + Duration::from_secs(30));
        assert_eq!(Shutdown::Export.deadline(end), end);
        assert_eq!(Shutdown::Export.deadline(None), None);
        assert!(Shutdown::Serve.deadline(end) < end);
    }

    #[test]
    fn stalled_msp_is_reaped_at_the_deadline_and_broken_io_refuses() {
        let (dir, input) = temp_home();
        let root = dir.path();
        let bin = executable(root, "stall", "#!/bin/sh\nread -r request\nexec sleep 3\n");
        let seat = pinned_seat();
        let ctx = launch_ctx(bin.to_str().unwrap(), &seat, root.to_str().unwrap(), &input);
        let mut plan = stage_test_plan(&ctx, root, vec![]);
        let login = plan.lock().unwrap();
        plan.deadline = Some(Instant::now() + Duration::from_millis(250));
        let server = Server::new("engine".into(), vec![], "prompt");
        let prepared = Prepared::plain(&plan);
        let result = msp::exchange(&prepared, &server, &[], login.as_fd());
        assert!(matches!(result, Err(Error::Deadline)));
        plan.deadline = Some(Instant::now() + Duration::from_secs(3));
        let clean = run(
            &Prepared::plain(&plan),
            &["/bin/sh".into(), "-c".into(), "exec 1>&-; sleep 0.1".into()],
            &[],
            login.as_fd(),
            Shutdown::Serve,
            |_| Ok(()),
        );
        assert!(matches!(clean, Ok(())));
        let broken = retry::<()>(None, || Err(io::ErrorKind::BrokenPipe.into()));
        assert!(matches!(broken, Err(Error::Msp)));
    }
}
