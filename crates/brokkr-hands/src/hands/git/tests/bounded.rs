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
