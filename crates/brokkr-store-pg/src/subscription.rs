//! Dedicated LISTEN readers and best-effort, post-commit wake-ups.

use std::sync::{mpsc, Arc, Mutex};

use crate::{
    connect_store_client, event_log, fence, schema::SchemaKind, ConnectMode, PgClient, PgConfig,
    PgError, PgSessionContext,
};
use brokkr_store::ports::subscription::{Cursor, Delivery, EventSubscription, Subscribe};
use brokkr_store::{StoreError, TopologyRefusal};
use std::time::Duration;

const PAGE_SQL: &str = "SELECT seq, event_hash, envelope_json FROM brokkr_events
    WHERE run_id = $1 AND seq BETWEEN $2::bigint AND $3::bigint ORDER BY seq ASC";

struct Reader(PgClient);

pub(crate) fn subscribe(
    config: PgConfig,
    expected: PgSessionContext,
    owner: Arc<Mutex<PgClient>>,
) -> Subscribe {
    Box::new(move || {
        let (mut client, session) =
            connect_store_client(&config, SchemaKind::EventLog, ConnectMode::ReadOnly)
                .map_err(PgError::into_store_error)?;
        if session != expected {
            return Err(TopologyRefusal::EventLogMismatch.into());
        }
        fence::check_unfenced(&owner)?;
        fence::verify_subscriber(&mut client, &session, &owner)
            .map_err(PgError::into_store_error)?;
        client.listen().map_err(PgError::into_store_error)?;
        Ok(Box::new(Reader(client)))
    })
}

impl EventSubscription for Reader {
    fn catch_up(&mut self, cursor: &Cursor) -> Result<Delivery, StoreError> {
        let (first, last) = cursor.bounds()?;
        let result = self
            .0
            .query(
                PAGE_SQL,
                &[
                    Some(&cursor.run_id),
                    Some(&first.to_string()),
                    Some(&last.to_string()),
                ],
            )
            .map_err(PgError::into_store_error)?;
        cursor.delivery(event_log::decode_rows(&cursor.run_id, &result.rows)?)
    }

    fn wait(&mut self, timeout: Duration) -> Result<bool, StoreError> {
        self.0
            .wait_notification(timeout)
            .map_err(PgError::into_store_error)
    }
}

macro_rules! journal_channel {
    ($channel:literal) => {
        pub(crate) const LISTEN: &str = concat!("LISTEN ", $channel);
        pub(crate) const NOTIFY: &str =
            concat!("SELECT pg_catalog.pg_notify('", $channel, "', '')");
    };
}
journal_channel!("brokkr_journal");

/// One lazy, capacity-one mailbox per writing session. A pending hint
/// covers every preceding commit. Neither a full PostgreSQL queue nor a
/// blocked delivery socket can hold up the journal or poison its session.
pub(crate) struct Publisher {
    config: PgConfig,
    peer: std::net::SocketAddr,
    sender: Option<mpsc::SyncSender<()>>,
}

impl Publisher {
    pub(crate) fn new(config: &PgConfig, peer: std::net::SocketAddr) -> Self {
        Self {
            config: config.clone(),
            peer,
            sender: None,
        }
    }

    pub(crate) fn wake(&mut self) {
        let sender = self.sender.get_or_insert_with(|| {
            let (sender, inbox) = mpsc::sync_channel(1);
            let config = self.config.clone();
            let peer = self.peer;
            let _ = std::thread::Builder::new().spawn(move || deliver(inbox, config, peer));
            sender
        });
        let _ = sender.try_send(());
    }
}

fn deliver(inbox: mpsc::Receiver<()>, config: PgConfig, peer: std::net::SocketAddr) {
    // Stay on the writer's resolved address. A lost hint is reconciled
    // by the reader's ordinary timer. Reconnect after a delivery error.
    let mut session = None;
    for () in inbox {
        session = session
            .or_else(|| PgClient::connect_with_resolver(&config, |_| Ok(vec![peer])).ok())
            .and_then(|mut client| client.query(NOTIFY, &[]).ok().map(|_| client));
    }
}

/// A partial frame can pass from wait to the ordinary query decoder.
/// Both paths account for the prefix already covered by a previous wake.
#[derive(Default)]
pub(crate) struct NotificationBuffer {
    pub(crate) bytes: std::collections::VecDeque<u8>,
    coalesced: usize,
}

impl NotificationBuffer {
    /// A frame completed by a later arrival is fresh, even if its header
    /// was already queued when the previous wait returned.
    pub(crate) fn consume_frame(&mut self, size: usize) -> bool {
        let fresh = size > self.coalesced;
        self.coalesced = self.coalesced.saturating_sub(size);
        fresh
    }

    pub(crate) fn read_notifications(
        &mut self,
        mut socket: &std::net::TcpStream,
        pending: bool,
        timeout: Duration,
    ) -> Result<bool, PgError> {
        use std::io::Read;
        self.read_notifications_with(
            pending,
            timeout,
            move |chunk, budget| {
                read_with_timeout(budget, |left| {
                    socket.set_read_timeout(Some(left))?;
                    socket.read(chunk)
                })
            },
            || brokkr_store::ports::subscription::queued_notification_bytes(socket),
        )
    }

    pub(crate) fn read_notifications_with(
        &mut self,
        pending: bool,
        timeout: Duration,
        mut read: impl FnMut(&mut [u8], Duration) -> Result<usize, PgError>,
        queued_bytes: impl FnOnce() -> std::io::Result<usize>,
    ) -> Result<bool, PgError> {
        let start = std::time::Instant::now();
        let mut chunk = [0; 8192];
        if !pending && !self.wait_first_notification(start, timeout, &mut chunk, &mut read)? {
            return Ok(false);
        }

        // Snapshot once. A busy channel cannot extend the drain, and
        // bytes left at the deadline cannot generate another wake.
        let queued = queued_bytes()?;
        self.coalesce_queued(start, timeout, &mut chunk, queued, &mut read)?;
        Ok(true)
    }

    fn wait_first_notification(
        &mut self,
        start: std::time::Instant,
        timeout: Duration,
        chunk: &mut [u8],
        read: &mut impl FnMut(&mut [u8], Duration) -> Result<usize, PgError>,
    ) -> Result<bool, PgError> {
        loop {
            let left = timeout.saturating_sub(start.elapsed());
            let count = match read(chunk, left) {
                Ok(0) => return Ok(false),
                Err(PgError::ConnectionClosed) if !self.bytes.is_empty() => {
                    return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
                }
                result => result?,
            };
            self.bytes.extend(&chunk[..count]);
            if self.drain_notifications()? {
                return Ok(true);
            }
            if start.elapsed() >= timeout {
                return Ok(false);
            }
        }
    }

    fn coalesce_queued(
        &mut self,
        start: std::time::Instant,
        timeout: Duration,
        chunk: &mut [u8],
        mut queued: usize,
        read: &mut impl FnMut(&mut [u8], Duration) -> Result<usize, PgError>,
    ) -> Result<(), PgError> {
        self.coalesced = self.bytes.len() + queued;
        while queued > 0 && start.elapsed() < timeout {
            let count = queued.min(chunk.len());
            let received = read(&mut chunk[..count], Duration::ZERO)?;
            if received == 0 {
                break;
            }
            self.bytes.extend(&chunk[..received]);
            self.drain_notifications()?;
            queued -= received;
        }
        Ok(())
    }

    fn drain_notifications(&mut self) -> Result<bool, PgError> {
        let mut woke = false;
        while self.bytes.len() >= 5 {
            let size = 5 + crate::wire::frame_body_len(self.bytes.make_contiguous())?;
            if self.bytes.len() < size {
                break;
            }
            let fresh = self.consume_frame(size);
            match self.bytes[0] {
                b'A' => woke |= fresh,
                b'N' | b'S' => {}
                tag => {
                    return Err(PgError::Protocol(format!(
                        "unexpected listener message tag 0x{tag:02x}"
                    )))
                }
            }
            self.bytes.drain(..size);
        }
        Ok(woke)
    }
}

/// Retry a signal with only the unused part of the caller's budget.
pub(crate) fn read_with_timeout(
    timeout: Duration,
    mut read: impl FnMut(Duration) -> std::io::Result<usize>,
) -> Result<usize, PgError> {
    use std::io::ErrorKind;
    let start = std::time::Instant::now();
    loop {
        let left = timeout.saturating_sub(start.elapsed());
        match read(left.max(Duration::from_micros(1))) {
            Ok(0) => return Err(PgError::ConnectionClosed),
            Ok(n) => return Ok(n),
            Err(err) if err.kind() == ErrorKind::Interrupted => {
                if start.elapsed() >= timeout {
                    return Ok(0);
                }
            }
            Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                return Ok(0);
            }
            Err(err) => return Err(err.into()),
        }
    }
}
