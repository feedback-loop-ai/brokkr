//! Read-only journal polling and frame output for `brokkr watch`.

use super::{render, run_view, store_target, Exit};
use anyhow::Result;
use std::process::ExitCode;

/// One `watch` frame: clear-and-home on a tty, an appended timestamped
/// frame otherwise so pipes and CI logs read as a timeline. The redraw
/// is unconditional — the alternative needs `LINES`, which is usually
/// unset, so a height gate would mean never redrawing at all. A frame
/// taller than the terminal shows its tail.
pub(super) fn write_frame(
    out: &mut dyn std::io::Write,
    frame: &str,
    is_tty: bool,
    clock: &mut dyn FnMut() -> String,
) -> Result<()> {
    // Every frame ends in a newline and `Stdout` is line-buffered, so
    // there is nothing here for an explicit flush to do.
    if is_tty {
        write!(out, "\x1b[2J\x1b[H{frame}")?;
    } else {
        write!(out, "── {} ──\n{frame}", clock())?;
    }
    Ok(())
}

/// A transient store error (SQLITE_BUSY while a `brokkr run` holds the
/// write lock) is a frame that says so, not an exit. A persistent one
/// exits nonzero.
pub(crate) const WATCH_TRANSIENT_FRAMES: usize = 5;

pub(super) fn definitive_watch_error(error: &anyhow::Error) -> bool {
    error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<brokkr_store::StoreError>())
        .any(|cause| {
            matches!(cause, brokkr_store::StoreError::RunNotFound(_))
                || store_target::read::is_quarantinable_run_error(cause)
        })
}

/// One watch's output and the last head it drew.
pub(super) struct WatchFrames<'a> {
    is_tty: bool,
    style: &'a render::Style,
    out: &'a mut dyn std::io::Write,
    clock: &'a mut dyn FnMut() -> String,
    last: Option<(u64, String)>,
    failures: usize,
}

impl<'a> WatchFrames<'a> {
    pub(super) fn new(
        is_tty: bool,
        style: &'a render::Style,
        out: &'a mut dyn std::io::Write,
        clock: &'a mut dyn FnMut() -> String,
    ) -> Self {
        Self {
            is_tty,
            style,
            out,
            clock,
            last: None,
            failures: 0,
        }
    }

    fn write(&mut self, frame: &str) -> Result<()> {
        write_frame(self.out, frame, self.is_tty, self.clock)
    }

    fn redraw(
        &mut self,
        run: &str,
        head: (u64, String),
        reader: run_view::Reader<'_>,
    ) -> Result<Option<ExitCode>> {
        self.failures = 0;
        if self.last.as_ref() == Some(&head) {
            return Ok(None);
        }
        let now = crate::now_rfc3339();
        let (view, state) = reader.frame(run, &now)?;
        self.last = Some(head);
        let frame = render::inspect(&view, None, false, &now, self.style);
        self.write(&frame)?;
        // A park admits no further events until a human acts,
        // so "keep watching" is an unbounded CI hang. The park
        // reason printed first is the frame's own header.
        Ok(Exit::of_settled(state.map(|state| state.run.status()).as_ref()).map(Into::into))
    }

    fn unreadable(&mut self, source: &run_view::Watching, error: anyhow::Error) -> Result<()> {
        // Damage (#1000) and a missing pinned run are definitive.
        if definitive_watch_error(&error) {
            return Err(error);
        }
        self.failures += 1;
        let failures = self.failures;
        self.write(&format!("the journal is not readable right now: {error}\n"))?;
        anyhow::ensure!(
            failures < WATCH_TRANSIENT_FRAMES,
            "giving up on {} after {failures} unreadable polls: {error}",
            source.label()
        );
        Ok(())
    }
}

/// After a wake or timeout, redraw a moved head, comparing **both**
/// seq and hash: a rewritten journal at equal seq is the tamper case
/// `anchor` exists for, and `watch` should redraw rather than sit blind.
pub(super) fn watch_loop(
    source: &run_view::Watching,
    run: &str,
    interval_ms: u64,
    mut frames: WatchFrames<'_>,
    sleep: &mut dyn FnMut(u64),
    max_iterations: usize,
) -> Result<ExitCode> {
    for iteration in 0..max_iterations {
        if iteration > 0 {
            sleep(interval_ms.max(100));
        }
        // Every poll is a look at a journal a live `brokkr run` may be
        // writing: it never takes the write path (#375).
        let poll = source.poll(run).map(|(head, reader)| {
            if frames.last.as_ref() == Some(&head) {
                return None;
            }
            Some((head, reader))
        });
        match poll {
            Ok(Some((head, reader))) => match frames.redraw(run, head, reader) {
                Ok(Some(exit)) => return Ok(exit),
                Ok(None) => {}
                Err(error) => frames.unreadable(source, error)?,
            },
            Ok(None) => {
                frames.failures = 0;
            }
            Err(error) => frames.unreadable(source, error)?,
        }
    }
    Ok(Exit::Running.into())
}

#[cfg(test)]
mod tests;
