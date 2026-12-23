//! Server admission and resource bounds (decision 0156 ruling 5).

use std::num::NonZeroUsize;
use std::time::Duration;

use crate::{HttpStoreError, Scope, Token};

/// The default request-body bound (64 MiB).
const DEFAULT_BODY_MAX: NonZeroUsize = NonZeroUsize::new(64 << 20).unwrap();

/// How a [`Server`](crate::Server) is admitted to and bounded.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// The tokens it admits, each with its scope.
    pub tokens: Vec<(Scope, Token)>,
    body_max: NonZeroUsize,
    /// The most connections it serves at once; one more is answered busy.
    pub connections_max: usize,
    /// How long it waits for a request's bytes before it drops the
    /// connection.
    pub read_wait: Duration,
}

impl ServerConfig {
    /// A configuration admitting `tokens`, bounded as the server's
    /// defaults bound it: 64 MiB bodies, 64 connections and 30 seconds
    /// of waiting for a request.
    pub fn new(tokens: Vec<(Scope, Token)>) -> ServerConfig {
        ServerConfig {
            tokens,
            body_max: DEFAULT_BODY_MAX,
            connections_max: 64,
            read_wait: Duration::from_secs(30),
        }
    }

    /// The largest request body the server reads, in bytes.
    pub(crate) fn body_max(&self) -> usize {
        self.body_max.get()
    }

    /// Set the largest request body the server reads, refusing zero.
    pub fn with_body_max(mut self, body_max: usize) -> Result<Self, HttpStoreError> {
        self.body_max = NonZeroUsize::new(body_max).ok_or(HttpStoreError::ZeroBodyMax)?;
        Ok(self)
    }
}
