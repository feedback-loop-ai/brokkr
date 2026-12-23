use super::*;
use std::{sync::mpsc, time::Duration};

#[test]
fn settle_cancels_stderr_with_an_inherited_pipe_writer() {
    let (capture, probe) = capture_settled_probe();
    let inherited = capture.cancel.as_ref().unwrap().try_clone().unwrap();
    let (settled, wait) = mpsc::channel();
    let watchdog = std::thread::spawn(move || {
        let result = wait.recv_timeout(Duration::from_secs(3));
        drop(inherited);
        result
    });

    let stderr = capture.take(true);
    let _ = settled.send(());
    assert_eq!(watchdog.join().unwrap(), Ok(()));
    probe.assert_settled();
    assert!(matches!(stderr.end(), StderrEnd::Incomplete));
}

#[test]
fn take_until_rechecks_monotonic_deadline_across_scheduling_stalls() {
    use std::cell::Cell;

    let base = MonoInstant::from_millis(50_000);
    let deadline = base.saturating_add(Duration::from_secs(5));

    let (capture, probe) = capture_settled_probe();
    let mut waits = Vec::new();
    let stderr = capture.take_until_on_clock(
        deadline,
        || deadline.saturating_add(Duration::from_millis(25)),
        |slice| waits.push(slice),
    );
    assert!(
        waits.is_empty(),
        "must not wait when deadline elapsed: {waits:?}"
    );
    probe.assert_settled();
    assert!(matches!(stderr.end(), StderrEnd::Incomplete));

    let (capture, probe) = capture_settled_probe();
    let clock = Cell::new(base.saturating_add(Duration::from_secs(1)));
    let mut waits = Vec::new();
    let stderr = capture.take_until_on_clock(
        deadline,
        || clock.get(),
        |slice| {
            waits.push(slice);
            clock.set(deadline.saturating_add(Duration::from_millis(50)));
        },
    );
    assert_eq!(waits, vec![STDERR_WAIT_SLICE]);
    probe.assert_settled();
    assert!(matches!(stderr.end(), StderrEnd::Incomplete));

    let (pipe_r, pipe_w) = std::io::pipe().unwrap();
    let capture = capture_fd_with(pipe_r, spawn_stderr_thread).unwrap();
    let clock = Cell::new(deadline.saturating_sub(Duration::from_millis(15)));
    let mut waits = Vec::new();
    let mut writer = Some(pipe_w);
    let (finished, bytes, end) = wait_finished_until(
        &capture.buffer,
        deadline,
        || clock.get(),
        |buffer, mut state, slice| {
            waits.push(slice);
            clock.set(clock.get().saturating_add(slice));
            if waits.len() == 2 {
                if let Some(mut w) = writer.take() {
                    w.write_all(b"late stderr line\n").unwrap();
                    drop(w);
                }
                state = buffer
                    .finished
                    .wait_while(state, |s| !s.finished)
                    .expect("stderr buffer");
            }
            state
        },
    );
    let stderr = capture.finish_after_wait(finished, bytes, end);
    assert_eq!(waits, vec![STDERR_WAIT_SLICE, Duration::from_millis(5)]);
    assert!(matches!(stderr.end(), StderrEnd::Eof));
    assert_eq!(stderr.bytes(), b"late stderr line\n");
}
