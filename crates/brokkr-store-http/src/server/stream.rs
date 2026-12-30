//! Authenticated read-scope SSE. A stream owns a separate reader and
//! holds neither a server lock nor a database snapshot during delivery.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{http, Active, Backend, LockSubject, Server, Status, Transport};
use crate::body::BODY_MAX_HEADER;
use brokkr_store::ports::subscription::{Cursor, Delivery, EventSubscription, Subscribe};

pub(super) const PATH: &str = "/v1/event-log/subscribe";
const HEARTBEAT: Duration = Duration::from_secs(10);
const STOP_CHECK: Duration = Duration::from_millis(250);

impl<B> Backend<B> {
    /// Budget for all held connections (including a proposed lock), a
    /// writer, and the first run lock if there isn't one in the set yet.
    pub(super) fn stream_capacity(&self, max: usize, proposed: Option<&LockSubject>) -> usize {
        let held = self.locks.len() + usize::from(proposed.is_some());
        let has_run = self
            .locks
            .values()
            .map(|lock| &lock.subject)
            .chain(proposed)
            .any(|subject| matches!(subject, LockSubject::Run(_)));
        let reserved = held + 1 + usize::from(!has_run);
        (max / 2).min(max.saturating_sub(reserved))
    }
}

impl<B: Send> Server<B> {
    /// Serialize admission with lock registration. Count only admitted
    /// streams so a refused reader never displaces a lock request.
    fn stream_slot(&self) -> Option<Active<'_>> {
        let backend = self.backend();
        let slots = backend.stream_capacity(self.config.connections_max, None);
        (self.streaming.load(Ordering::SeqCst) < slots).then(|| Active::new(&self.streaming))
    }

    pub(super) fn busy(&self, stream: &mut Transport, reason: &str) -> io::Result<()> {
        let body = serde_json::to_vec(&crate::body::Refusal {
            refusal: reason.into(),
        })?;
        http::write_answer(stream, Status::Busy, &body, Some(self.config.body_max()))
    }

    pub(super) fn stream_events(
        &self,
        stream: &mut Transport,
        mut cursor: Cursor,
        open: Subscribe,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        let Some(_slot) = self.stream_slot() else {
            return self.busy(stream, "all subscription slots are occupied");
        };
        let body_max = self.config.body_max();
        let opened = open().and_then(|mut reader| {
            let page = reader.catch_up(&cursor)?;
            Ok((reader, page))
        });
        stream.deadline(Instant::now() + self.config.read_wait);
        let (mut reader, mut page) = match opened {
            Ok(pair) => pair,
            Err(error) => {
                let body = serde_json::to_vec(&crate::wire::WireError::from(error))?;
                return http::write_answer(stream, Status::Conflict, &body, Some(body_max));
            }
        };
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n{BODY_MAX_HEADER}: {body_max}\r\nConnection: close\r\n\r\n")?;
        while !stop.load(Ordering::SeqCst) {
            stream.deadline(Instant::now() + self.config.read_wait);
            let behind = page.lagged;
            send_page(stream, &mut cursor, page)?;
            if !behind && !ready(reader.as_mut(), stop)? {
                break;
            }
            page = reader.catch_up(&cursor).map_err(io::Error::other)?;
        }
        // An idle wait can outlive the last page's write deadline.
        stream.deadline(Instant::now() + self.config.read_wait);
        Ok(())
    }
}

/// Check shutdown without issuing a journal query on every timer tick.
fn ready(reader: &mut dyn EventSubscription, stop: &AtomicBool) -> io::Result<bool> {
    ready_with(reader, stop, HEARTBEAT)
}

pub(super) fn ready_with(
    reader: &mut dyn EventSubscription,
    stop: &AtomicBool,
    heartbeat: Duration,
) -> io::Result<bool> {
    let start = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        if reader.wait(STOP_CHECK).map_err(io::Error::other)? || start.elapsed() >= heartbeat {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn send_page(
    stream: &mut impl Write,
    cursor: &mut Cursor,
    page: Delivery,
) -> io::Result<()> {
    let mut sent = cursor.after;
    for event in page.events {
        let body = serde_json::to_string(&event)?;
        write!(
            stream,
            "id: {}\nevent: journal\ndata: {body}\n\n",
            event.seq
        )?;
        sent = event.seq;
    }
    if sent < page.through {
        write!(
            stream,
            "id: {}\nevent: cursor\ndata: {}\n\n",
            page.through, page.through
        )?;
    }
    if page.lagged {
        write!(stream, "event: lag\ndata: {}\n\n", page.through)?;
    } else if page.through == cursor.after {
        stream.write_all(b": waiting\n\n")?;
    }
    stream.flush()?;
    cursor.after = page.through;
    Ok(())
}
