use super::*;
use io::ErrorKind;

/// More than any pipe holds, so a child that reads none of it leaves the
/// rest unwritten.
fn batch() -> Vec<u8> {
    vec![b'x'; 4 * 1024 * 1024]
}

/// An answer to part of a batch is refused, and a child that refuses the
/// batch keeps its own complaint. Mutation: `run` handing on a success
/// without `taken`.
#[test]
fn an_answer_to_a_batch_not_read_whole_is_no_answer() {
    let ask = |script: &str, input: &[u8]| {
        bounded_output_with_input(Command::new("sh").args(["-c", script]), input)
    };
    assert_eq!(
        ask("echo answered", &batch()),
        Err(Unanswered::InputRefused(ErrorKind::BrokenPipe))
    );
    let refused = ask("echo bad >&2; exit 3", &batch()).unwrap();
    assert_eq!(
        (refused.status.code(), refused.stderr),
        (Some(3), b"bad\n".to_vec())
    );
    let whole = ask("cat", &batch()).unwrap();
    assert_eq!(whole.stdout, batch());
}

/// A host that refuses the writing thread refuses the batch, with its cause
/// and the pipe closed. Mutation: `feed` dropping the refusal, which reads as
/// a write that never ended.
#[test]
fn a_batch_no_thread_can_write_is_refused() {
    struct Pipe(mpsc::Sender<()>);
    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.send(()).unwrap();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    // No address space holds this stack.
    let unspawnable = || std::thread::Builder::new().stack_size(1 << 60);
    let refused = unspawnable().spawn(|| ()).unwrap_err().kind();
    let (wrote, written) = mpsc::channel();
    let fed = feed(unspawnable(), Pipe(wrote), batch());
    let until = Instant::now() + DRAIN;
    assert_eq!(taken(&fed, until), Err(Unanswered::InputRefused(refused)));
    assert_ne!(refused, ErrorKind::TimedOut);
    assert_eq!(written.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}

/// Mutation: `taken` reading a write that never ended as whole.
#[test]
fn a_batch_still_unwritten_at_the_drain_is_refused() {
    let (_writing, fed) = mpsc::channel();
    assert_eq!(
        taken(&fed, Instant::now()),
        Err(Unanswered::InputRefused(ErrorKind::TimedOut))
    );
}

/// A seam that speaks `io::Result` keeps the kind and the cause. Mutation:
/// the conversion losing either.
#[test]
fn an_unanswered_cause_survives_as_an_io_error() {
    for (cause, kind) in [
        (
            Unanswered::NotStarted(ErrorKind::NotFound),
            ErrorKind::NotFound,
        ),
        (Unanswered::Deadline, ErrorKind::TimedOut),
        (Unanswered::OverBound, ErrorKind::InvalidData),
        (Unanswered::Unsettled(Unsettled::Stdout), ErrorKind::Other),
    ] {
        let error = io::Error::from(cause.clone());
        let kept = error.get_ref().unwrap().downcast_ref::<Unanswered>();
        assert_eq!((error.kind(), kept), (kind, Some(&cause)));
    }
}

#[test]
fn diagnostic_drain_and_signal_failure_paths() {
    struct FailingRead;
    impl Read for FailingRead {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(ErrorKind::BrokenPipe, "pipe broke"))
        }
    }
    assert_eq!(
        diagnostic(FailingRead),
        Err(Unanswered::ReadFailed(ErrorKind::BrokenPipe))
    );

    let unspawnable = || std::thread::Builder::new().stack_size(1 << 60);
    let refused = unspawnable().spawn(|| ()).unwrap_err().kind();
    let (stop, stopped) = mpsc::channel();
    let drain: Drain<Vec<u8>> =
        Drain::start_with(unspawnable(), Unsettled::Stdout, stop, || Ok(Vec::new()));
    assert!(stopped.try_recv().is_ok());
    assert_eq!(
        drain.finish(Instant::now() + DRAIN),
        Ok(Err(Unanswered::ReadFailed(refused)))
    );

    let (_keep_tx, keep_rx) = mpsc::channel::<()>();
    let (stop2, _) = mpsc::channel();
    let stuck: Drain<Vec<u8>> = Drain::start(Unsettled::Stderr, stop2, move || {
        let _ = keep_rx.recv();
        Ok(Vec::new())
    });
    assert_eq!(
        stuck.finish(Instant::now()),
        Err(Unanswered::Unsettled(Unsettled::Stderr))
    );

    let killed = bounded_output(Command::new("sh").args(["-c", "kill -9 $$"]));
    assert_eq!(
        killed,
        Err(Unanswered::Failed(ExitStatusKind::Signal(libc::SIGKILL)))
    );
}
