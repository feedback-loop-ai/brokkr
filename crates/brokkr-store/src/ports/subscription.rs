//! Read-only journal subscriptions (decision 0188). A wake is a hint.
//! Only a bounded, ordered read of committed rows advances a cursor.

use super::{checked_seq, sqlite_probes, validate_run_id, verify_chain_checked};
use crate::{Store, StoreError};
use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::envelope::{EventEnvelope, EventType};
use serde::Deserialize;
use std::time::{Duration, Instant};

mod wal;
pub use wal::WalWake;

const PAGE: usize = 8;

/// Opening can involve network I/O. Only acquiring this factory borrows
/// the journal, so subscribers never wait or write to a socket under it.
pub type Subscribe = Box<dyn FnOnce() -> Result<Box<dyn EventSubscription>, StoreError> + Send>;

/// The subscription boundary across a journal service. Arm the listener
/// before the first read, catch up until current, then wait. Retry from
/// the last consumed sequence after a timeout, lost wake or disconnection.
pub trait EventSubscription: Send {
    fn catch_up(&mut self, cursor: &Cursor) -> Result<Delivery, StoreError>;
    /// False on timeout. No read transaction lives through this call.
    fn wait(&mut self, timeout: Duration) -> Result<bool, StoreError>;
}

/// Snapshot the unread prefix of a subscription socket. A reader can
/// coalesce these bytes without chasing arrivals on a busy channel.
pub fn queued_notification_bytes(socket: &std::net::TcpStream) -> std::io::Result<usize> {
    Ok(rustix::io::retry_on_intr(|| rustix::io::ioctl_fionread(socket))? as usize)
}

/// Exclusive position in one run. Sequence zero starts at the beginning.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub run_id: String,
    #[serde(default)]
    pub after: u64,
    pub event_type: Option<EventType>,
}

/// Resume at through once consumed, including when filtering skipped
/// the whole page. Lag means another row was observed.
#[derive(Debug)]
pub struct Delivery {
    pub events: Vec<EventEnvelope>,
    pub through: u64,
    pub lagged: bool,
}

impl Cursor {
    /// Inclusive SQL key range. Include the anchor to check the first
    /// link on reconnect and one extra row to detect lag without a count.
    pub fn bounds(&self) -> Result<(u64, u64), StoreError> {
        validate_run_id(&self.run_id)?;
        checked_seq(self.after)?;
        Ok((
            self.after.max(1),
            (self.after + PAGE as u64 + 1).min(i64::MAX as u64),
        ))
    }

    /// Backend rows are in key order. Refuse gaps before filtering.
    pub fn delivery(&self, mut rows: Vec<EventEnvelope>) -> Result<Delivery, StoreError> {
        let anchor = match (self.after, rows.first()) {
            (0, _) => (0, ZERO_HASH),
            (1, Some(row)) if row.seq == 1 => (0, ZERO_HASH),
            (seq, Some(row)) if row.seq == seq => (seq - 1, row.previous_hash.as_str()),
            (seq, _) => return Err(StoreError::UnknownHead { seq }),
        };
        verify_chain_checked(&self.run_id, anchor, &rows)?;
        if self.after != 0 {
            rows.remove(0);
        }
        let lagged = rows.len() > PAGE;
        rows.truncate(PAGE);
        let through = rows.last().map_or(self.after, |event| event.seq);
        if let Some(kind) = self.event_type {
            rows.retain(|event| event.event_type == kind);
        }
        Ok(Delivery {
            events: rows,
            through,
            lagged,
        })
    }
}

struct SqliteReader {
    store: Store,
    wake: WalWake,
    publication: Option<(Instant, i64)>,
}

pub(super) fn sqlite(store: &Store) -> Subscribe {
    let identity = store.main_identity();
    let path = store.path().to_owned();
    Box::new(move || {
        let reader = Store::open_read_only(&path)?;
        if reader.main_identity()? != identity? {
            return Err(StoreError::JournalIdentityChanged(path));
        }
        let wake = WalWake::arm(&path);
        Ok(Box::new(SqliteReader {
            store: reader,
            wake,
            publication: None,
        }))
    })
}

impl EventSubscription for SqliteReader {
    fn catch_up(&mut self, cursor: &Cursor) -> Result<Delivery, StoreError> {
        let (first, last) = cursor.bounds()?;
        cursor.delivery(sqlite_probes::read_verified_range(
            &self.store.conn,
            &cursor.run_id,
            first,
            last,
            &StoreError::Chain,
        )?)
    }

    fn wait(&mut self, timeout: Duration) -> Result<bool, StoreError> {
        // The WAL write can precede publication in shared memory. Probe
        // SQLite's own generation briefly after each observed burst, even
        // across the HTTP server's short shutdown checks. An unchanged
        // generation is never itself a wake.
        let start = Instant::now();
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            let limit = match self.publication {
                Some((since, version)) => {
                    if self.version()? != version {
                        self.publication = None;
                        return Ok(true);
                    }
                    if since.elapsed() >= Duration::from_secs(2) {
                        self.publication = None;
                    }
                    remaining.min(Duration::from_millis(50))
                }
                None => remaining,
            };
            if self.wake.wait(limit) {
                self.publication = Some((Instant::now(), self.version()?));
                return Ok(true);
            }
            if start.elapsed() >= timeout {
                return Ok(false);
            }
        }
    }
}

impl SqliteReader {
    fn version(&self) -> Result<i64, StoreError> {
        Ok(self
            .store
            .conn
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }
}
