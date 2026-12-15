//! One child's stderr, captured without blocking the driver: the drain
//! thread, the bounded settle a stopped harness gets, and the complete
//! finish an ended one gets (#430 H1; decision 0098 ruling 4).
//!
//! Only EOF is a complete capture. An interrupted read or `poll` is retried,
//! any other read or `poll` error ends the capture UNREADABLE with the error
//! it met, and a reader still blocked when the bounded settle elapses ends it
//! INCOMPLETE. No one may mistake either for the end of the child's report
//! (fix rounds 430s4a4 and 430s4a6 H1; decision 0071 rulings 3 and 9).

use std::io::{ErrorKind, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use brokkr_protocol::process::MonoInstant;

/// How long a stopped harness's stderr reader is given to reach EOF before
/// the caller cancels it and takes what arrived. A descendant that inherited
/// the pipe can hold it open indefinitely; the stop removed that hang, and
/// cancelling via the non-blocking poll pipe lets the reader join cleanly
/// without detaching a live thread (fix round 430s4a3 H1; decision 0133
/// ruling 4).
const STDERR_SETTLE: std::time::Duration = std::time::Duration::from_millis(100);

/// Maximum single condvar wait slice while waiting for stderr EOF toward an
/// absolute `CLOCK_MONOTONIC` deadline. Mirrors `process::deadline::SLICE` so
/// a scheduling stall before or during the wait re-checks the shared monotonic
/// clock promptly rather than sleeping a full relative duration past the cutoff.
const STDERR_WAIT_SLICE: std::time::Duration = std::time::Duration::from_millis(10);

/// Poll timeout slice used by [`wait_ready`] so `EINTR` or idle waits re-check
/// cleanly while a cancel-pipe event wakes `poll` immediately.
const POLL_SLICE_MS: i32 = 50;

/// Put a piped stdio descriptor into non-blocking mode so `read`/`write`
/// never stall past [`wait_ready`].
pub(super) fn set_nonblocking(fd: BorrowedFd<'_>) {
    let flags = rustix::fs::fcntl_getfl(fd).expect("piped stdio fcntl_getfl");
    rustix::fs::fcntl_setfl(fd, flags | rustix::fs::OFlags::NONBLOCK)
        .expect("piped stdio fcntl_setfl");
}

/// Outcome of polling a piped stdio descriptor beside its cancel pipe:
/// distinguishes readiness, operator-requested cancellation, and non-`EINTR`
/// OS poll errors so callers never collapse poll failure into cancellation.
pub(crate) enum WaitReady {
    /// The stdio descriptor is ready (or hung up/errored) and cancellation has not fired.
    Ready,
    /// The cancel pipe closed (or became readable), requesting cooperative shutdown.
    Cancelled,
    /// `poll(2)` failed with a non-`EINTR` OS error.
    Error(std::io::Error),
}

fn poll_fds(fds: &mut [libc::pollfd; 2]) -> (i32, std::io::Error) {
    // SAFETY: `fds` is a valid 2-element array for the duration of `poll`.
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, POLL_SLICE_MS) };
    (rc, std::io::Error::last_os_error())
}

/// Wait until `fd` is ready for `events` (or hung up/errored), the cancel
/// pipe has an event, or `poll(2)` fails with a non-`EINTR` error.
pub(super) fn wait_ready(fd: i32, events: i16, cancel_fd: i32) -> WaitReady {
    wait_ready_with(fd, events, cancel_fd, &mut poll_fds)
}

fn wait_ready_with(
    fd: i32,
    events: i16,
    cancel_fd: i32,
    poll_once: &mut dyn FnMut(&mut [libc::pollfd; 2]) -> (i32, std::io::Error),
) -> WaitReady {
    let mut fds = [
        libc::pollfd {
            fd,
            events,
            revents: 0,
        },
        libc::pollfd {
            fd: cancel_fd,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        match poll_once(&mut fds) {
            (rc, _) if rc > 0 => {
                return if fds[1].revents == 0 {
                    WaitReady::Ready
                } else {
                    WaitReady::Cancelled
                };
            }
            (0, _) => continue,
            (_, err) if err.kind() == ErrorKind::Interrupted => continue,
            (_, err) => return WaitReady::Error(err),
        }
    }
}

#[cfg(test)]
pub(crate) fn wait_ready_for_test(
    fd: i32,
    events: i16,
    cancel_fd: i32,
    mut poll_once: impl FnMut(&mut [libc::pollfd; 2]) -> (i32, std::io::Error),
) -> WaitReady {
    wait_ready_with(fd, events, cancel_fd, &mut poll_once)
}

/// Create a cancel pipe and spawn a worker thread owning the read end.
/// Fallible on both pipe and thread creation so callers can kill/reap the
/// child rather than panicking with an orphaned process.
pub(super) fn start_cancelable_worker(
    spawn_thread: impl FnOnce(
        Box<dyn FnOnce() + Send + 'static>,
    ) -> std::io::Result<std::thread::JoinHandle<()>>,
    make_job: impl FnOnce(PipeReader) -> Box<dyn FnOnce() + Send + 'static>,
) -> std::io::Result<(PipeWriter, std::thread::JoinHandle<()>)> {
    std::io::pipe().and_then(|(cancel_r, cancel_w)| {
        let handle = spawn_thread(make_job(cancel_r))?;
        Ok((cancel_w, handle))
    })
}

/// A read or `poll` failure that ended a capture. It keeps the kind and the
/// text the operating system gave, so the refusal that names it carries the
/// error rather than a fresh string made at the call site (#430 H1; decision
/// 0071 ruling 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unreadable {
    kind: std::io::ErrorKind,
    detail: String,
}

impl Unreadable {
    fn of(error: std::io::Error) -> Self {
        Self {
            kind: error.kind(),
            detail: error.to_string(),
        }
    }
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.detail)
    }
}

/// How one capture ended. Only EOF is complete; a read or `poll` failure is
/// named so a startup classification never reads it as a clean end (#430 H1).
#[derive(Debug)]
pub(crate) enum StderrEnd {
    /// The pipe reached EOF: everything the child wrote was captured.
    Eof,
    /// The reader failed. The bytes before the failure are kept, but the
    /// capture is not complete.
    Unreadable(Unreadable),
    /// The reader had not ended when the bounded settle elapsed, or it
    /// ended without reporting. The bytes are what arrived; a descendant
    /// holding the inherited pipe is the measured cause (430s4a3 H1).
    Incomplete,
}

/// One capture's bytes and how its reader ended.
#[derive(Debug)]
pub(crate) struct CapturedStderr {
    bytes: Vec<u8>,
    end: StderrEnd,
}

impl CapturedStderr {
    #[cfg(test)]
    pub(crate) fn for_test(end: StderrEnd) -> Self {
        Self {
            bytes: Vec::new(),
            end,
        }
    }

    /// The raw bytes the reader kept, before masking or redaction.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// How the capture ended, matched by every consumer so a new way of
    /// ending needs an explicit disposition (#430 H1; decision 0071 ruling
    /// 2).
    pub(crate) fn end(&self) -> &StderrEnd {
        &self.end
    }

    /// The stderr evidence one invocation records: the captured bytes as
    /// the caller masks them, then, when the reader did not reach EOF, a
    /// line naming how it ended. A failed or bounded capture never reads as
    /// a clean end of the child's report (#430 H1; decision 0071 rulings 3
    /// and 9).
    pub(crate) fn evidence(&self, mask: impl FnOnce(&[u8]) -> String) -> String {
        let mut text = mask(&self.bytes);
        match &self.end {
            StderrEnd::Unreadable(error) => {
                join_note(
                    &mut text,
                    &format!("stderr capture ended unreadable: {error}"),
                );
            }
            StderrEnd::Incomplete => {
                join_note(
                    &mut text,
                    "stderr capture ended incomplete: the reader had not reached EOF when the \
                     settle bound elapsed",
                );
            }
            // A complete capture needs no note.
            StderrEnd::Eof => {}
        }
        text
    }
}

/// Append one evidence note as its own line: exactly one newline is added,
/// and only where the kept text does not already end a line.
pub(super) fn join_note(text: &mut String, note: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(note);
    text.push('\n');
}

struct StderrState {
    bytes: Vec<u8>,
    finished: bool,
    failure: Option<std::io::Error>,
}

impl StderrState {
    /// The named way this capture ended. `finished` alone is EOF: a reader
    /// that errored records its failure first (#430 H1).
    fn end(&mut self) -> StderrEnd {
        match self.failure.take() {
            Some(error) => StderrEnd::Unreadable(Unreadable::of(error)),
            None if self.finished => StderrEnd::Eof,
            None => StderrEnd::Incomplete,
        }
    }
}

struct StderrBuffer {
    state: Mutex<StderrState>,
    finished: Condvar,
}

/// One child's stderr, drained on its own thread into a buffer the caller
/// can read while the child still runs. A harness stopped at a probe's
/// answer must keep what it wrote — dsh's startup report is classified from
/// these RAW bytes before the gate (decision 0098 ruling 4) — but waiting
/// for EOF would reintroduce the hang the stop removes when a descendant
/// holds the inherited pipe (fix round 430s4a3 H1).
pub(crate) struct StderrCapture {
    buffer: Arc<StderrBuffer>,
    cancel: Option<PipeWriter>,
    reader: std::thread::JoinHandle<()>,
}

fn new_stderr_buffer() -> Arc<StderrBuffer> {
    Arc::new(StderrBuffer {
        state: Mutex::new(StderrState {
            bytes: Vec::new(),
            finished: false,
            failure: None,
        }),
        finished: Condvar::new(),
    })
}

pub(super) fn spawn_stderr_thread(
    job: Box<dyn FnOnce() + Send + 'static>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("brokkr-stderr".into())
        .spawn(job)
}

/// Drain a child's stderr on its own named thread using non-blocking `poll`
/// and a cancel pipe, so a chatty session cannot deadlock stdout folding and
/// `settle()` cancels and joins cleanly when a descendant holds stderr open.
/// The bytes come back raw: known-plaintext masking (decision 0012, layer 5)
/// runs on them before any string conversion, in [`secret::mask_text`].
pub(super) fn try_drain_stderr_with(
    child: &mut std::process::Child,
    spawn_thread: impl FnOnce(
        Box<dyn FnOnce() + Send + 'static>,
    ) -> std::io::Result<std::thread::JoinHandle<()>>,
) -> std::io::Result<StderrCapture> {
    capture_fd_with(child.stderr.take().expect("piped"), spawn_thread)
}

/// Non-blocking, cancellable stderr capture over any pipe descriptor.
pub(crate) fn capture_fd_with<F: Read + AsFd + AsRawFd + Send + 'static>(
    pipe: F,
    spawn_thread: impl FnOnce(
        Box<dyn FnOnce() + Send + 'static>,
    ) -> std::io::Result<std::thread::JoinHandle<()>>,
) -> std::io::Result<StderrCapture> {
    set_nonblocking(pipe.as_fd());
    let fd = pipe.as_raw_fd();
    let buffer = new_stderr_buffer();
    let reader_buffer = Arc::clone(&buffer);
    let (cancel, reader) = start_cancelable_worker(spawn_thread, |cancel_r| {
        Box::new(move || {
            let cancel_fd = cancel_r.as_raw_fd();
            drain_reader_ready(
                pipe,
                || wait_ready(fd, libc::POLLIN, cancel_fd),
                &reader_buffer,
            );
        })
    })?;
    Ok(StderrCapture {
        buffer,
        cancel: Some(cancel),
        reader,
    })
}

/// A [`Read`] seam around the capture loop, test-only, so read failures and
/// blocking mocks can be driven without a real pipe (#430 H1).
#[cfg(test)]
pub(crate) fn capture_reader(reader: impl Read + Send + 'static) -> StderrCapture {
    capture_reader_ready(reader, || WaitReady::Ready)
}

/// A [`Read`] + [`WaitReady`] seam around the capture loop, test-only, so
/// simulated `poll(2)` errors can be driven deterministically.
#[cfg(test)]
pub(crate) fn capture_reader_ready(
    reader: impl Read + Send + 'static,
    ready: impl FnMut() -> WaitReady + Send + 'static,
) -> StderrCapture {
    let buffer = new_stderr_buffer();
    let reader_buffer = Arc::clone(&buffer);
    let reader = std::thread::spawn(move || drain_reader_ready(reader, ready, &reader_buffer));
    StderrCapture {
        buffer,
        cancel: None,
        reader,
    }
}

/// Read until EOF, cancellation ([`WaitReady::Cancelled`]), or a poll/read
/// error, retrying interrupted and would-block reads and ending the capture
/// UNREADABLE on any poll or read error. Only EOF or an explicit poll/read
/// error sets `finished`; cancellation leaves `finished = false` so
/// `state.end()` reports [`StderrEnd::Incomplete`] (#430 H1).
fn drain_reader_ready(
    mut pipe: impl Read,
    mut ready: impl FnMut() -> WaitReady,
    buffer: &StderrBuffer,
) {
    let mut chunk = [0u8; 8192];
    let outcome = loop {
        match ready() {
            WaitReady::Ready => {}
            WaitReady::Cancelled => break None,
            WaitReady::Error(error) => break Some(Some(error)),
        }
        match pipe.read(&mut chunk) {
            Ok(0) => break Some(None),
            Ok(read) => buffer
                .state
                .lock()
                .expect("stderr buffer")
                .bytes
                .extend_from_slice(&chunk[..read]),
            Err(error)
                if error.kind() == ErrorKind::Interrupted
                    || error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => break Some(Some(error)),
        }
    };
    if let Some(failure) = outcome {
        let mut state = buffer.state.lock().expect("stderr buffer");
        state.finished = true;
        state.failure = failure;
        drop(state);
        buffer.finished.notify_all();
    }
}

fn wait_finished_until<'a>(
    buffer: &'a StderrBuffer,
    deadline: MonoInstant,
    now: impl Fn() -> MonoInstant,
    mut wait_slice: impl FnMut(
        &'a StderrBuffer,
        std::sync::MutexGuard<'a, StderrState>,
        std::time::Duration,
    ) -> std::sync::MutexGuard<'a, StderrState>,
) -> (bool, Vec<u8>, StderrEnd) {
    let mut state = buffer.state.lock().expect("stderr buffer");
    while !state.finished {
        let remaining = deadline.saturating_duration_since(now());
        if remaining.is_zero() {
            break;
        }
        state = wait_slice(buffer, state, remaining.min(STDERR_WAIT_SLICE));
    }
    let finished = state.finished;
    let bytes = state.bytes.clone();
    let end = state.end();
    (finished, bytes, end)
}

impl StderrCapture {
    /// Take the stderr one invocation keeps: bounded when the probe stopped
    /// its harness, complete when the harness ended on its own. The one
    /// home of the stopped/ended disposition (#430 L3; decision 0071
    /// ruling 5).
    pub(crate) fn take(self, stopped: bool) -> CapturedStderr {
        if stopped {
            self.settle()
        } else {
            self.finish()
        }
    }

    /// Wait a bounded moment for the reader to reach EOF, then take what it
    /// has. Signal the cancel pipe before joining a reader still waiting for
    /// EOF. The signal wakes `poll` even if a concurrent fork inherited
    /// the write end. Non-fd test seams without a cancel pipe detach.
    /// A reader that has not reached EOF is named
    /// [`StderrEnd::Incomplete`], never complete.
    fn settle(self) -> CapturedStderr {
        self.take_until(MonoInstant::now().saturating_add(STDERR_SETTLE))
    }

    /// Wait until `deadline` on `CLOCK_MONOTONIC` for the reader to reach EOF,
    /// then take what arrived. Re-checks `CLOCK_MONOTONIC` in bounded slices
    /// (`STDERR_WAIT_SLICE`) so a scheduling stall before or during the wait
    /// cannot outlive the absolute cutoff (retaining reserved checkpoint and
    /// retraction headroom ahead of the watchdog). Signals the cancel pipe
    /// before joining if EOF has not been reached so a descendant holding
    /// stderr open never hangs past the caller's deadline.
    pub(crate) fn take_until(self, deadline: MonoInstant) -> CapturedStderr {
        let (finished, bytes, end) = wait_finished_until(
            &self.buffer,
            deadline,
            MonoInstant::now,
            |buf, state, slice| {
                buf.finished
                    .wait_timeout(state, slice)
                    .expect("stderr buffer")
                    .0
            },
        );
        self.finish_after_wait(finished, bytes, end)
    }

    fn finish_after_wait(self, finished: bool, bytes: Vec<u8>, end: StderrEnd) -> CapturedStderr {
        if finished {
            let _ = self.reader.join();
        } else if let Some(mut cancel) = self.cancel {
            let _ = cancel.write_all(&[1]);
            let _ = self.reader.join();
        } else {
            drop(self.reader);
        }
        CapturedStderr { bytes, end }
    }

    #[cfg(test)]
    pub(crate) fn take_until_on_clock(
        self,
        deadline: MonoInstant,
        now: impl Fn() -> MonoInstant,
        mut on_wait: impl FnMut(std::time::Duration),
    ) -> CapturedStderr {
        let (finished, bytes, end) =
            wait_finished_until(&self.buffer, deadline, now, |_buf, state, slice| {
                on_wait(slice);
                state
            });
        self.finish_after_wait(finished, bytes, end)
    }

    /// Wait for the reader to reach EOF and take everything it read. Used on
    /// the ended path (`take(false)`) where the harness exited on its own: it
    /// intentionally joins to EOF without cancelling so complete startup
    /// reports (`StderrEnd::Eof`, decision 0098 ruling 4; `#430 H1`) are never
    /// truncated into `StderrEnd::Incomplete`. Bounded cancel+join is reserved
    /// for [`Self::settle`] (`take(true)`) on stopped, aborted, and error paths.
    fn finish(self) -> CapturedStderr {
        let _ = self.reader.join();
        let mut state = self.buffer.state.lock().expect("stderr buffer");
        let bytes = state.bytes.clone();
        let end = state.end();
        CapturedStderr { bytes, end }
    }
}

/// Test-only observation handle for [`capture_settled_probe`]: proves that a
/// held stderr capture was cancelled and joined by `StderrCapture::take(true)`
/// rather than dropped or left on an unbounded `take(false)`, with zero
/// wall-clock sleep or OS data-pipe races.
#[cfg(test)]
pub(crate) struct StderrSettleProbe {
    joined: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    buffer_alive_at_exit: Arc<AtomicBool>,
}

#[cfg(test)]
impl StderrSettleProbe {
    pub(crate) fn assert_settled(self) {
        assert!(
            self.joined.load(Ordering::SeqCst),
            "stderr reader thread must be joined before returning"
        );
        assert!(
            self.cancelled.load(Ordering::SeqCst),
            "stderr reader must be cancelled by settle"
        );
        assert!(
            self.buffer_alive_at_exit.load(Ordering::SeqCst),
            "stderr must be settled via take(true), not dropped"
        );
    }
}

/// Test-only cancellable [`StderrCapture`] that waits solely on its cancel pipe
/// (`wait_ready(-1, 0, cancel_fd)`) until `settle()` cancels and joins it.
/// Because `settle()` keeps `self.buffer` alive until after `reader.join()`
/// returns (`strong_count == 2`) whereas `drop(StderrCapture)` drops `buffer`
/// before `cancel` (`strong_count == 1`), `assert_settled` distinguishes
/// `take(true)` from both `drop` and `take(false)` deterministically at any
/// scheduling delay.
#[cfg(test)]
pub(crate) fn capture_settled_probe() -> (StderrCapture, StderrSettleProbe) {
    let buffer = new_stderr_buffer();
    let reader_buffer = Arc::clone(&buffer);
    let joined = Arc::new(AtomicBool::new(false));
    let cancelled = Arc::new(AtomicBool::new(false));
    let buffer_alive_at_exit = Arc::new(AtomicBool::new(false));
    let joined_flag = Arc::clone(&joined);
    let cancelled_flag = Arc::clone(&cancelled);
    let alive_flag = Arc::clone(&buffer_alive_at_exit);
    let (cancel, reader) = start_cancelable_worker(
        |job| std::thread::Builder::new().spawn(job),
        move |cancel_r| {
            Box::new(move || {
                let cancel_fd = cancel_r.as_raw_fd();
                drain_reader_ready(
                    std::io::empty(),
                    || {
                        let ready = wait_ready(-1, 0, cancel_fd);
                        if matches!(ready, WaitReady::Cancelled) {
                            cancelled_flag.store(true, Ordering::SeqCst);
                        }
                        ready
                    },
                    &reader_buffer,
                );
                alive_flag.store(Arc::strong_count(&reader_buffer) == 2, Ordering::SeqCst);
                joined_flag.store(true, Ordering::SeqCst);
            })
        },
    )
    .expect("create tracked stderr cancel pipe");
    (
        StderrCapture {
            buffer,
            cancel: Some(cancel),
            reader,
        },
        StderrSettleProbe {
            joined,
            cancelled,
            buffer_alive_at_exit,
        },
    )
}

#[cfg(test)]
impl StderrCapture {
    /// Wait until the background reader has recorded EOF or a read/poll error,
    /// so tests calling `take(true)` on a finished capture never race the
    /// reader thread's first schedule against `STDERR_SETTLE`.
    pub(crate) fn wait_finished_for_test(&self) {
        let state = self.buffer.state.lock().expect("stderr buffer");
        let _state = self
            .buffer
            .finished
            .wait_while(state, |state| !state.finished)
            .expect("stderr buffer");
    }
}

#[cfg(test)]
mod tests {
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
}
