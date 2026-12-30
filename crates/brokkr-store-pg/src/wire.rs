//! Synchronous pure-std PostgreSQL v3 wire protocol client.
//!
//! Implements startup, `AuthenticationOk` (trust),
//! `AuthenticationCleartextPassword`, and `AuthenticationSASL`
//! (`SCRAM-SHA-256`), the Extended Query protocol (`Parse` + `Bind` +
//! `Describe` + `Execute` + `Sync`) with parameterized `$1..$n` bindings,
//! transactions with automatic `ROLLBACK`, fail-closed connection poisoning on
//! incomplete frames or protocol desync, and clean `Terminate` on drop.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::config::{
    is_private_or_local_ip, validate_plaintext_host, PgConfig, ERR_RESOLVED_HOST_NOT_PRIVATE,
};
use crate::scram::ScramClient;
pub(crate) use crate::wire_codec::{checked_wire_len, push_cstr};
use crate::wire_codec::{
    parse_command_complete, parse_data_row, parse_error_response, parse_row_description, read_i32,
    write_bind, write_frame, write_parse,
};
use crate::PgError;

// PostgreSQL replies to a savepoint rollback with the same tag as a
// full rollback. The active transaction status distinguishes the two.
pub(crate) const ROLLBACK_CANDIDATE_SQL: &str = "ROLLBACK TO SAVEPOINT queue_candidate";

const PROTOCOL_VERSION_3_0: i32 = 196_608;
const MAX_FRAME_LEN: u32 = 64 * 1024 * 1024;
const AUTH_OK: i32 = 0;
const AUTH_CLEARTEXT: i32 = 3;
const AUTH_SASL: i32 = 10;
const AUTH_SASL_CONTINUE: i32 = 11;
const AUTH_SASL_FINAL: i32 = 12;

/// One row decoded from a PostgreSQL `DataRow` message (text format).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgRow {
    pub(crate) columns: Vec<Option<String>>,
}

impl PgRow {
    /// Read a required non-NULL text column at `idx`.
    pub fn get_str(&self, idx: usize) -> Result<&str, PgError> {
        self.get_opt_str(idx)?
            .ok_or_else(|| PgError::Protocol(format!("unexpected NULL at column {idx}")))
    }

    /// Read an optional nullable text column at `idx`.
    pub fn get_opt_str(&self, idx: usize) -> Result<Option<&str>, PgError> {
        self.columns
            .get(idx)
            .map(|col| col.as_deref())
            .ok_or_else(|| PgError::Protocol(format!("missing column {idx}")))
    }

    /// Read a required `BIGINT` (`i64`) column at `idx`.
    pub fn get_i64(&self, idx: usize) -> Result<i64, PgError> {
        let raw = self.get_str(idx)?;
        raw.parse::<i64>()
            .map_err(|_| PgError::Protocol(format!("column {idx} is not i64: '{raw}'")))
    }

    /// Read an optional nullable `BIGINT` (`Option<i64>`) column at `idx`.
    pub fn get_opt_i64(&self, idx: usize) -> Result<Option<i64>, PgError> {
        match self.get_opt_str(idx)? {
            None => Ok(None),
            Some(raw) => raw
                .parse::<i64>()
                .map(Some)
                .map_err(|_| PgError::Protocol(format!("column {idx} is not i64: '{raw}'"))),
        }
    }
}

/// Result of an Extended Query round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryResult {
    pub rows: Vec<PgRow>,
    pub rows_affected: u64,
}

type RawQuery = (QueryResult, Option<String>);

enum Notifications {
    Off,
    Armed,
    Pending,
}

enum AuthState {
    Initial,
    CleartextSent,
    SaslStarted(ScramClient),
    SaslContinued(ScramClient),
    SaslVerified,
    Authenticated,
}

struct TxPoisonGuard<'a> {
    client: &'a mut PgClient,
    armed: bool,
}

impl Drop for TxPoisonGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.client.close();
        }
    }
}

/// Synchronous PostgreSQL v3 connection over `std::net::TcpStream`.
pub struct PgClient {
    stream: Option<TcpStream>,
    notifications: Notifications,
    buffered: crate::subscription::NotificationBuffer,
    pub(crate) event_binding: Option<String>,
    journal: Option<Box<crate::subscription::Publisher>>,
    notify_on_commit: bool,
    tx_status: u8,
    backend_pid: Option<i32>,
    in_tx: bool,
    tx_compromised: bool,
    advisory_lock_guard: Option<String>,
    peer_advisory_guard: Option<brokkr_store::ports::LivenessProbe>,
}

impl PgClient {
    /// Connect to PostgreSQL using `config`, complete startup & authentication,
    /// and wait for `ReadyForQuery`.
    ///
    /// Plaintext `postgres://` connections are restricted to local or private
    /// addresses (decision 0137): `config.host` is checked before resolution
    /// and every resolved `SocketAddr` is verified before any TCP dial.
    pub fn connect(config: &PgConfig) -> Result<Self, PgError> {
        Self::connect_with_resolver(config, |host_port| {
            host_port.to_socket_addrs().map(Iterator::collect)
        })
    }

    pub(crate) fn connect_with_resolver<F>(config: &PgConfig, resolve: F) -> Result<Self, PgError>
    where
        F: FnOnce((&str, u16)) -> std::io::Result<Vec<SocketAddr>>,
    {
        validate_plaintext_host(&config.host)?;
        let addrs = resolve(config.host_port())?;
        let stream = connect_first_reachable(&addrs, &config.host, config.connect_timeout)?;
        stream.set_read_timeout(Some(config.io_timeout))?;
        stream.set_write_timeout(Some(config.io_timeout))?;
        stream.set_nodelay(true)?;
        let mut client = Self {
            journal: Some(Box::new(crate::subscription::Publisher::new(
                config,
                stream.peer_addr()?,
            ))),
            stream: Some(stream),
            notifications: Notifications::Off,
            buffered: Default::default(),
            event_binding: None,
            notify_on_commit: false,
            tx_status: b'I',
            backend_pid: None,
            in_tx: false,
            tx_compromised: false,
            advisory_lock_guard: None,
            peer_advisory_guard: None,
        };
        if let Err(err) = client.startup(config) {
            client.close();
            return Err(err);
        }
        Ok(client)
    }

    pub(crate) fn transaction_live(&self) -> bool {
        self.in_tx && self.tx_status == b'T' && !self.tx_compromised
    }

    pub(crate) fn closed_placeholder() -> Self {
        Self {
            journal: None,
            stream: None,
            notifications: Notifications::Off,
            buffered: Default::default(),
            event_binding: None,
            notify_on_commit: false,
            backend_pid: None,
            advisory_lock_guard: None,
            peer_advisory_guard: None,
            tx_status: b'I',
            in_tx: false,
            tx_compromised: false,
        }
    }

    /// Bind this connection to the session advisory lock `key`: every
    /// transaction checks `CHECK_ADVISORY_LOCK_SQL` inside the transaction and
    /// maps session-loss errors to [`PgError::LockLost`].
    pub(crate) fn set_advisory_lock_guard(&mut self, key: String) {
        self.advisory_lock_guard = Some(key);
    }

    /// Bind or clear a peer-lock liveness check verified inside guarded
    /// transactions immediately before `COMMIT` (decision 0156 ruling 4).
    pub(crate) fn set_peer_guard(&mut self, guard: Option<brokkr_store::ports::LivenessProbe>) {
        self.peer_advisory_guard = guard;
    }

    pub(crate) fn backend_pid(&self) -> Result<i32, PgError> {
        self.backend_pid
            .ok_or_else(|| proto("missing PostgreSQL backend key data"))
    }

    fn check_peer_guard(&mut self) -> Result<(), PgError> {
        let Some(peer) = self.peer_advisory_guard.as_ref() else {
            return Ok(());
        };
        let held = match peer.postgres_advisory_lock() {
            Some(proof) => self.peer_lock_held(proof)?,
            None => peer.is_held(),
        };
        held.then_some(()).ok_or(PgError::LockLost)
    }

    /// Verify both the lock tenure and its backend inside the caller's transaction.
    pub(crate) fn peer_lock_held(
        &mut self,
        (pid, key, epoch): (i32, i64, i64),
    ) -> Result<bool, PgError> {
        let key = key.to_string();
        let pid = pid.to_string();
        let fence = self.query(crate::locks::CHECK_PEER_FENCE_SQL, &[Some(&key)])?;
        let current_epoch = fence.rows.first().and_then(|row| row.get_i64(0).ok());
        if current_epoch != Some(epoch) {
            return Ok(false);
        }
        let result = self.query(crate::locks::CHECK_PEER_LOCK_SQL, &[Some(&key), Some(&pid)])?;
        Ok(crate::locks::pg_bool(&result))
    }

    /// Run a single-statement write inside a guarded transaction when this
    /// connection carries an advisory lock guard, or directly otherwise.
    pub(crate) fn in_guarded_write<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, brokkr_store::StoreError>,
    ) -> Result<T, brokkr_store::StoreError> {
        if self.advisory_lock_guard.is_some() {
            self.in_transaction(f, PgError::into_store_error)
        } else {
            f(self)
        }
    }

    fn map_session_err(&mut self, err: PgError) -> PgError {
        if self.advisory_lock_guard.is_some() && err.is_session_lost() {
            self.close();
            return PgError::LockLost;
        }
        err
    }

    /// Execute a parameterized SQL statement using the Extended Query protocol
    /// (`Parse` + `Bind` + `Describe` + `Execute` + `Sync`), with zero SQL
    /// string interpolation.
    pub fn query(&mut self, sql: &str, params: &[Option<&str>]) -> Result<QueryResult, PgError> {
        self.query_raw(sql, params).map(|(res, _)| res)
    }

    fn encode_extended_query(sql: &str, params: &[Option<&str>]) -> Result<Vec<u8>, PgError> {
        let param_count =
            i16::try_from(params.len()).map_err(|_| proto("too many query parameters"))?;
        let mut wire = Vec::with_capacity(sql.len() + 64);
        write_parse(&mut wire, sql)?;
        write_bind(&mut wire, param_count, params)?;
        write_frame(&mut wire, b'D', b"P\0")?;
        write_frame(&mut wire, b'E', b"\0\0\0\0\0")?;
        write_frame(&mut wire, b'S', b"")?;
        Ok(wire)
    }

    fn query_raw(&mut self, sql: &str, params: &[Option<&str>]) -> Result<RawQuery, PgError> {
        if self.stream.is_none() {
            return Err(self.map_session_err(PgError::ConnectionClosed));
        }
        let wire = Self::encode_extended_query(sql, params)?;
        match self.send_and_read_query(&wire) {
            Ok(res) => {
                if self.in_tx
                    && (self.tx_status == b'I'
                        || matches!(&res, Ok((_, tag)) if ends_transaction(sql, tag.as_deref())))
                {
                    self.tx_compromised = true;
                }
                res.map_err(|err| self.map_session_err(err))
            }
            Err(err) => {
                self.close();
                Err(self.map_session_err(err))
            }
        }
    }

    /// Run `f` inside `BEGIN` / `COMMIT`, rolling back on error and poisoning
    /// the connection on unwind. Refuses nested/open transactions, verifies
    /// `BEGIN`/`COMMIT`/`ROLLBACK` tags and `ReadyForQuery` status, and returns
    /// [`PgError::TransactionAborted`] if the transaction was compromised.
    pub fn in_transaction<T, E>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, E>,
        map_pg: impl Fn(PgError) -> E,
    ) -> Result<T, E> {
        self.in_transaction_with_begin("BEGIN", f, map_pg)
    }

    pub(crate) fn in_transaction_with_begin<T, E>(
        &mut self,
        begin_sql: &str,
        f: impl FnOnce(&mut Self) -> Result<T, E>,
        map_pg: impl Fn(PgError) -> E,
    ) -> Result<T, E> {
        self.begin_transaction(begin_sql).map_err(&map_pg)?;
        let outcome = {
            let mut guard = TxPoisonGuard {
                client: self,
                armed: true,
            };
            let res = f(guard.client);
            guard.armed = false;
            res
        };
        self.in_tx = false;
        let compromised = std::mem::replace(&mut self.tx_compromised, false);
        match outcome {
            Ok(val) => {
                self.commit_transaction(compromised).map_err(&map_pg)?;
                if self.notify_on_commit {
                    self.journal
                        .as_mut()
                        .expect("committed on a live session")
                        .wake();
                }
                Ok(val)
            }
            Err(err) => {
                self.abort_transaction(compromised).map_err(&map_pg)?;
                Err(err)
            }
        }
    }

    fn begin_transaction(&mut self, begin_sql: &str) -> Result<(), PgError> {
        if self.stream.is_none() {
            return Err(self.map_session_err(PgError::ConnectionClosed));
        }
        if self.in_tx || self.tx_status != b'I' {
            return Err(PgError::TransactionAborted);
        }
        let (_, tag) = self.query_raw(begin_sql, &[])?;
        if tag.as_deref() == Some("BEGIN") && self.tx_status == b'T' {
            self.in_tx = true;
            self.notify_on_commit = false;
            if let Some(key) = self.advisory_lock_guard.clone() {
                let res =
                    self.query(crate::locks::CHECK_ADVISORY_LOCK_SQL, &[Some(key.as_str())])?;
                if !crate::locks::pg_bool(&res) {
                    self.in_tx = false;
                    self.rollback_transaction();
                    return Err(PgError::LockLost);
                }
            }
            return Ok(());
        }
        self.close();
        Err(proto(format!(
            "unexpected BEGIN outcome (tag={tag:?}, status=0x{:02x})",
            self.tx_status
        )))
    }

    fn finish_commit_transport_err(&mut self, err: PgError) -> PgError {
        self.close();
        match err {
            PgError::Io(io_err) => PgError::CommitIndeterminate(io_err.to_string()),
            other => other,
        }
    }

    fn commit_transaction(&mut self, compromised: bool) -> Result<(), PgError> {
        if compromised || self.tx_status != b'T' {
            if self.tx_status != b'I' {
                self.rollback_transaction();
            }
            return Err(PgError::TransactionAborted);
        }
        if let Err(err) = self.check_peer_guard() {
            self.rollback_transaction();
            return Err(err);
        }
        let wire = Self::encode_extended_query("COMMIT", &[])?;
        match self.send_and_read_query(&wire) {
            Ok(Ok((_, tag))) if tag.as_deref() == Some("COMMIT") && self.tx_status == b'I' => {
                Ok(())
            }
            Ok(Ok((_, tag))) if tag.as_deref() == Some("ROLLBACK") && self.tx_status == b'I' => {
                Err(PgError::TransactionAborted)
            }
            Ok(Ok((_, tag))) => {
                self.close();
                Err(proto(format!(
                    "unexpected COMMIT outcome (tag={tag:?}, status=0x{:02x})",
                    self.tx_status
                )))
            }
            Ok(Err(err)) => {
                self.close();
                Err(self.map_session_err(err))
            }
            Err(err) => Err(self.finish_commit_transport_err(err)),
        }
    }

    fn abort_transaction(&mut self, compromised: bool) -> Result<(), PgError> {
        if self.stream.is_some() && self.tx_status != b'I' {
            self.rollback_transaction();
        }
        (!compromised)
            .then_some(())
            .ok_or(PgError::TransactionAborted)
    }

    fn rollback_transaction(&mut self) {
        if !matches!(
            self.query_raw("ROLLBACK", &[]),
            Ok((_, tag)) if tag.as_deref() == Some("ROLLBACK") && self.tx_status == b'I'
        ) {
            self.close();
        }
    }

    fn close(&mut self) {
        self.stream = None;
        self.in_tx = false;
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), PgError> {
        let stream = self.stream.as_mut().ok_or(PgError::ConnectionClosed)?;
        stream.write_all(data)?;
        Ok(())
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), PgError> {
        let stream = self.stream.as_mut().ok_or(PgError::ConnectionClosed)?;
        (&mut self.buffered.bytes).chain(stream).read_exact(buf)?;
        Ok(())
    }

    fn startup(&mut self, config: &PgConfig) -> Result<(), PgError> {
        let mut body = Vec::new();
        body.extend_from_slice(&PROTOCOL_VERSION_3_0.to_be_bytes());
        for (k, v) in [
            ("user", config.user.as_str()),
            ("database", config.database.as_str()),
            ("client_encoding", "UTF8"),
            ("application_name", "brokkr-store-pg"),
        ] {
            push_cstr(&mut body, k)?;
            push_cstr(&mut body, v)?;
        }
        if let Some(schema) = config.search_path() {
            let opt = format!("-c search_path={schema}");
            push_cstr(&mut body, "options")?;
            push_cstr(&mut body, &opt)?;
        }
        body.push(0);
        let len = checked_wire_len(body.len(), 4)?;
        let mut packet = Vec::with_capacity(body.len() + 4);
        packet.extend_from_slice(&len.to_be_bytes());
        packet.extend_from_slice(&body);
        self.write_all(&packet)?;
        self.drive_auth(config)
    }

    fn drive_auth(&mut self, config: &PgConfig) -> Result<(), PgError> {
        let mut state = AuthState::Initial;
        loop {
            let (tag, body) = self.read_frame()?;
            match tag {
                b'R' => state = self.handle_auth_frame(&body, config, state)?,
                b'K' => self.backend_pid = Some(read_i32(&body, 0)?),
                b'S' | b'N' => {}
                b'E' => return Err(parse_error_response(&body)),
                b'Z' => {
                    let status = parse_ready_for_query(&body)?;
                    if !matches!(state, AuthState::Authenticated) {
                        return Err(PgError::Auth(
                            "server sent ReadyForQuery before completing authentication".into(),
                        ));
                    }
                    if status != b'I' {
                        return Err(proto(format!(
                            "unexpected startup ReadyForQuery status 0x{status:02x}"
                        )));
                    }
                    self.tx_status = status;
                    return Ok(());
                }
                other => {
                    return Err(proto(format!(
                        "unexpected startup message tag 0x{other:02x}"
                    )));
                }
            }
        }
    }

    fn handle_auth_frame(
        &mut self,
        body: &[u8],
        config: &PgConfig,
        state: AuthState,
    ) -> Result<AuthState, PgError> {
        match (read_i32(body, 0)?, state) {
            (AUTH_OK, AuthState::Initial | AuthState::CleartextSent | AuthState::SaslVerified) => {
                Ok(AuthState::Authenticated)
            }
            (AUTH_CLEARTEXT, AuthState::Initial) => self.send_cleartext(config),
            (AUTH_SASL, AuthState::Initial) => self.start_sasl(&body[4..], config),
            (AUTH_SASL_CONTINUE, AuthState::SaslStarted(client)) => {
                self.continue_sasl(&body[4..], config, client)
            }
            (AUTH_SASL_FINAL, AuthState::SaslContinued(client)) => {
                verify_sasl_final(&body[4..], &client)?;
                Ok(AuthState::SaslVerified)
            }
            (AUTH_OK | AUTH_CLEARTEXT | AUTH_SASL | AUTH_SASL_CONTINUE | AUTH_SASL_FINAL, _) => {
                Err(PgError::Auth(
                    "unexpected PostgreSQL authentication state transition".into(),
                ))
            }
            (other, _) => Err(PgError::Auth(format!(
                "unsupported PostgreSQL authentication method {other}"
            ))),
        }
    }

    fn send_cleartext(&mut self, config: &PgConfig) -> Result<AuthState, PgError> {
        let password = require_password(config)?;
        let mut payload = Vec::with_capacity(password.len() + 1);
        push_cstr(&mut payload, password)?;
        self.send_frame(b'p', &payload)?;
        Ok(AuthState::CleartextSent)
    }

    fn continue_sasl(
        &mut self,
        payload: &[u8],
        config: &PgConfig,
        mut client: ScramClient,
    ) -> Result<AuthState, PgError> {
        let password = require_password(config)?;
        let server_first = std::str::from_utf8(payload)
            .map_err(|_| PgError::Auth("non-UTF8 SCRAM server-first".into()))?;
        let final_msg = client.process_server_first(password, server_first)?;
        self.send_frame(b'p', final_msg.as_bytes())?;
        Ok(AuthState::SaslContinued(client))
    }

    fn start_sasl(&mut self, mechanisms: &[u8], config: &PgConfig) -> Result<AuthState, PgError> {
        let _ = require_password(config)?;
        let offers_scram = mechanisms
            .split(|&b| b == 0)
            .any(|mech| mech == b"SCRAM-SHA-256");
        if !offers_scram {
            return Err(PgError::Auth(
                "server did not offer SCRAM-SHA-256 SASL mechanism".into(),
            ));
        }
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let client = ScramClient::new(nonce);
        let initial = client.client_first_message();
        let init_len = checked_wire_len(initial.len(), 0)?;
        let mut payload = Vec::with_capacity(14 + 4 + initial.len());
        push_cstr(&mut payload, "SCRAM-SHA-256")?;
        payload.extend_from_slice(&init_len.to_be_bytes());
        payload.extend_from_slice(initial.as_bytes());
        self.send_frame(b'p', &payload)?;
        Ok(AuthState::SaslStarted(client))
    }

    fn send_and_read_query(&mut self, wire: &[u8]) -> Result<Result<RawQuery, PgError>, PgError> {
        self.write_all(wire)?;
        let mut state = QueryReadState::new(self.tx_status);
        loop {
            let (tag, body) = self.read_frame()?;
            if tag == b'Z' {
                let (status, outcome) = state.finish_ready(&body)?;
                self.tx_status = status;
                return Ok(outcome);
            }
            let fresh = self.buffered.consume_frame(body.len() + 5);
            if tag == b'A' && !matches!(self.notifications, Notifications::Off) {
                // Only a new notification can postdate this SELECT's snapshot.
                if fresh {
                    self.notifications = Notifications::Pending;
                }
            } else {
                state.apply_frame(tag, &body)?;
            }
        }
    }

    pub(crate) fn notify_after_commit(&mut self) {
        self.notify_on_commit = true;
    }

    pub(crate) fn listen(&mut self) -> Result<(), PgError> {
        self.notifications = Notifications::Armed;
        self.query(crate::subscription::LISTEN, &[])?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn queued_bytes(&self) -> usize {
        brokkr_store::ports::subscription::queued_notification_bytes(self.stream.as_ref().unwrap())
            .unwrap()
    }

    /// Bound a burst independently of the connection's ordinary query
    /// timeout. A fragment belongs to the next wait or query on this wire.
    pub(crate) fn wait_notification(&mut self, timeout: Duration) -> Result<bool, PgError> {
        let socket = self.stream.as_ref().ok_or(PgError::ConnectionClosed)?;
        let prior = socket.read_timeout()?;
        let pending = matches!(self.notifications, Notifications::Pending);
        self.notifications = Notifications::Armed;
        let result = self.buffered.read_notifications(socket, pending, timeout);
        socket.set_read_timeout(prior)?;
        result.inspect_err(|_| self.close())
    }

    fn send_frame(&mut self, tag: u8, payload: &[u8]) -> Result<(), PgError> {
        let mut buf = Vec::with_capacity(payload.len() + 5);
        write_frame(&mut buf, tag, payload)?;
        self.write_all(&buf)
    }

    fn read_frame(&mut self) -> Result<(u8, Vec<u8>), PgError> {
        let mut hdr = [0u8; 5];
        self.read_exact(&mut hdr)?;
        let mut body = vec![0u8; frame_body_len(&hdr)?];
        self.read_exact(&mut body)?;
        Ok((hdr[0], body))
    }
}

pub(crate) fn frame_body_len(hdr: &[u8]) -> Result<usize, PgError> {
    let raw_len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]);
    if !(4..=MAX_FRAME_LEN).contains(&raw_len) {
        return Err(PgError::Protocol(format!("invalid frame length {raw_len}")));
    }
    Ok((raw_len - 4) as usize)
}

impl Drop for PgClient {
    fn drop(&mut self) {
        if let Some(mut stream) = self.stream.take() {
            let _ = stream.write_all(&[b'X', 0, 0, 0, 4]);
        }
    }
}

enum QueryCompletion {
    Pending,
    Empty,
    Command(String),
    Error(PgError),
    SyncError(PgError),
}

struct QueryReadState {
    initial_tx_status: u8,
    result: QueryResult,
    completion: QueryCompletion,
    expected_cols: Option<usize>,
}

impl QueryReadState {
    fn new(initial_tx_status: u8) -> Self {
        Self {
            initial_tx_status,
            result: QueryResult {
                rows: Vec::new(),
                rows_affected: 0,
            },
            completion: QueryCompletion::Pending,
            expected_cols: None,
        }
    }
    fn ensure_pending(&self) -> Result<(), PgError> {
        matches!(self.completion, QueryCompletion::Pending)
            .then_some(())
            .ok_or_else(|| proto("duplicate query completion before ReadyForQuery"))
    }

    fn apply_empty_query(&mut self, body: &[u8]) -> Result<(), PgError> {
        self.ensure_pending()?;
        if self.expected_cols.is_some() {
            return Err(proto("unexpected EmptyQueryResponse after RowDescription"));
        }
        let n = body.len();
        if n > 0 {
            return Err(proto(format!(
                "non-empty EmptyQueryResponse payload ({n} bytes)"
            )));
        }
        self.completion = QueryCompletion::Empty;
        Ok(())
    }

    fn apply_data_row(&mut self, body: &[u8]) -> Result<(), PgError> {
        if !matches!(self.completion, QueryCompletion::Pending) {
            return Err(proto("DataRow after completion"));
        }
        let row = parse_data_row(body)?;
        let got = row.columns.len();
        match self.expected_cols {
            Some(want) if got == want => {
                self.result.rows.push(row);
                Ok(())
            }
            Some(want) => Err(proto(format!(
                "DataRow column count {got} does not match RowDescription count {want}"
            ))),
            None => Err(proto("received DataRow without RowDescription")),
        }
    }

    fn apply_error(&mut self, body: &[u8]) -> Result<(), PgError> {
        use QueryCompletion as C;
        let err = parse_error_response(body);
        self.completion = match &self.completion {
            C::Pending => C::Error(err),
            C::Command(tag) if can_fail_at_sync(self.initial_tx_status, tag) => C::SyncError(err),
            _ => return Err(proto("duplicate query completion before ReadyForQuery")),
        };
        Ok(())
    }

    fn finish_ready(self, body: &[u8]) -> Result<(u8, Result<RawQuery, PgError>), PgError> {
        use QueryCompletion as C;
        let status = parse_ready_for_query(body)?;
        let tag = match self.completion {
            C::Pending => return Err(proto("premature ReadyForQuery before query completion")),
            C::Error(_) if status == b'T' => {
                return Err(proto(
                    "server reported active transaction ('T') after ErrorResponse",
                ));
            }
            C::SyncError(_) if status != b'I' => {
                return Err(proto(format!(
                    "unexpected ReadyForQuery status 0x{status:02x} after Sync ErrorResponse"
                )));
            }
            C::Error(err) | C::SyncError(err) => return Ok((status, Err(err))),
            C::Command(tag) => Some(tag),
            C::Empty => None,
        };
        Ok((status, Ok((self.result, tag))))
    }

    fn apply_frame(&mut self, tag: u8, body: &[u8]) -> Result<(), PgError> {
        match tag {
            b'1' | b'2' | b't' | b'n' | b'S' | b'N' => Ok(()),
            b'I' => self.apply_empty_query(body),
            b'T' => {
                if !matches!(self.completion, QueryCompletion::Pending)
                    || self.expected_cols.is_some()
                {
                    return Err(proto("unexpected RowDescription frame"));
                }
                self.expected_cols = Some(parse_row_description(body)?);
                Ok(())
            }
            b'D' => self.apply_data_row(body),
            b'C' => {
                self.ensure_pending()?;
                let (cmd_tag, affected) = parse_command_complete(body)?;
                self.completion = QueryCompletion::Command(cmd_tag);
                self.result.rows_affected = affected;
                Ok(())
            }
            b'E' => self.apply_error(body),
            other => Err(proto(format!("unexpected query message tag 0x{other:02x}"))),
        }
    }
}

pub(crate) fn proto(msg: impl Into<String>) -> PgError {
    PgError::Protocol(msg.into())
}

fn ends_transaction(sql: &str, tag: Option<&str>) -> bool {
    is_tx_ending_tag(tag) && (tag, sql) != (Some("ROLLBACK"), ROLLBACK_CANDIDATE_SQL)
}

fn is_tx_ending_tag(tag: Option<&str>) -> bool {
    matches!(tag, Some("ROLLBACK" | "COMMIT" | "END" | "ABORT"))
}

fn can_fail_at_sync(initial_tx_status: u8, tag: &str) -> bool {
    initial_tx_status == b'I' && tag != "BEGIN" && !is_tx_ending_tag(Some(tag))
}

fn parse_ready_for_query(body: &[u8]) -> Result<u8, PgError> {
    let n = body.len();
    match body {
        [status @ (b'I' | b'T' | b'E')] => Ok(*status),
        _ => Err(proto(format!(
            "malformed ReadyForQuery payload ({n} bytes)"
        ))),
    }
}

fn verify_sasl_final(payload: &[u8], client: &ScramClient) -> Result<(), PgError> {
    let server_final = std::str::from_utf8(payload)
        .map_err(|_| PgError::Auth("non-UTF8 SCRAM server-final".into()))?;
    client.verify_server_final(server_final)
}

fn require_password(config: &PgConfig) -> Result<&str, PgError> {
    config
        .password
        .as_deref()
        .ok_or_else(|| PgError::Auth("server requested password authentication".into()))
}

/// Verify that every resolved socket address is in an admitted local or
/// private range before any TCP dial occurs (decision 0137).
pub(crate) fn validate_resolved_addrs(addrs: &[SocketAddr]) -> Result<(), PgError> {
    for addr in addrs {
        if !is_private_or_local_ip(addr.ip()) {
            return Err(PgError::InvalidUrl(ERR_RESOLVED_HOST_NOT_PRIVATE));
        }
    }
    Ok(())
}

const MAX_DIAGNOSTIC_HOST_BYTES: usize = 128;

fn escape_diagnostic_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            out.extend(ch.escape_default());
        } else {
            out.push(ch);
        }
    }
    out
}

fn bounded_diagnostic_host(host: &str) -> String {
    if host.len() <= MAX_DIAGNOSTIC_HOST_BYTES {
        return escape_diagnostic_controls(host);
    }
    let mut end = MAX_DIAGNOSTIC_HOST_BYTES;
    while !host.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}...(truncated, {} bytes)",
        escape_diagnostic_controls(&host[..end]),
        host.len()
    )
}

pub(crate) fn connect_first_reachable(
    addrs: &[SocketAddr],
    host: &str,
    timeout: Duration,
) -> Result<TcpStream, PgError> {
    validate_resolved_addrs(addrs)?;
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.map_or_else(
        || {
            let shown = bounded_diagnostic_host(host);
            proto(format!("could not resolve host '{shown}'"))
        },
        PgError::Io,
    ))
}
