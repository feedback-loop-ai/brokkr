//! Typed PostgreSQL client and protocol errors (decision 0071 ruling 8).

use std::io;

use brokkr_store::StoreError;
use thiserror::Error;

/// SQLSTATE for PostgreSQL unique-constraint violations (`unique_violation`).
pub(crate) const SQLSTATE_UNIQUE_VIOLATION: &str = "23505";

/// Typed error returned by the synchronous PostgreSQL v3 wire client.
#[derive(Debug, Error)]
pub enum PgError {
    #[error("invalid postgres url: {0}")]
    InvalidUrl(&'static str),
    #[error("postgres connection closed")]
    ConnectionClosed,
    #[error("postgres io: {0}")]
    Io(#[from] io::Error),
    #[error("postgres protocol: {0}")]
    Protocol(String),
    #[error("postgres authentication: {0}")]
    Auth(String),
    #[error("postgres transaction aborted and rolled back instead of committed")]
    TransactionAborted,
    #[error("incompatible postgres schema: {0}")]
    IncompatibleSchema(String),
    #[error("postgres server error ({sqlstate}): {message}")]
    Server {
        sqlstate: String,
        message: String,
        constraint: Option<String>,
    },
    #[error("postgres advisory lock session lost")]
    LockLost,
    #[error("postgres commit outcome is indeterminate (the transaction may have committed): {0}")]
    CommitIndeterminate(String),
}

impl PgError {
    /// Return the 5-character PostgreSQL SQLSTATE if this is a server error.
    pub fn sqlstate(&self) -> Option<&str> {
        match self {
            PgError::Server { sqlstate, .. } => Some(sqlstate.as_str()),
            PgError::InvalidUrl(_)
            | PgError::ConnectionClosed
            | PgError::Io(_)
            | PgError::Protocol(_)
            | PgError::Auth(_)
            | PgError::TransactionAborted
            | PgError::IncompatibleSchema(_)
            | PgError::LockLost
            | PgError::CommitIndeterminate(_) => None,
        }
    }

    /// Whether this error indicates the PostgreSQL backend session holding a
    /// session advisory lock has disconnected or been terminated.
    pub(crate) fn is_session_lost(&self) -> bool {
        match self {
            PgError::ConnectionClosed | PgError::Io(_) | PgError::LockLost => true,
            PgError::Server { sqlstate, .. } => {
                matches!(sqlstate.as_str(), "57P01" | "57P02" | "57P03")
                    || sqlstate.starts_with("08")
            }
            PgError::InvalidUrl(_)
            | PgError::Protocol(_)
            | PgError::Auth(_)
            | PgError::TransactionAborted
            | PgError::IncompatibleSchema(_)
            | PgError::CommitIndeterminate(_) => false,
        }
    }

    /// Convert a PostgreSQL client error into a [`StoreError`] at the port boundary.
    pub fn into_store_error(self) -> StoreError {
        match self {
            PgError::LockLost => StoreError::LockLost,
            PgError::CommitIndeterminate(msg) => StoreError::CommitIndeterminate(msg),
            PgError::Io(err) => StoreError::Io(err),
            other => StoreError::Io(io::Error::other(other)),
        }
    }
}
