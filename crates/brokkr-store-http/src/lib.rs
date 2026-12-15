//! The HTTP+JSON storage backend (decision 0156, `#1463` Slice 1).
//!
//! [`HttpStore`] implements `brokkr-store`'s three storage ports,
//! [`EventLog`], [`ProjectionStore`] and [`CoordinationStore`], over the
//! versioned `/v1` contract, synchronously and with no async runtime;
//! [`Server`] serves that contract over any backend that implements all
//! three, behind scoped bearer tokens. Typed store refusals cross the wire
//! as the same [`StoreError`] variants a local store returns.
//!
//! [`EventLog`]: brokkr_store::ports::EventLog
//! [`ProjectionStore`]: brokkr_store::ports::ProjectionStore
//! [`CoordinationStore`]: brokkr_store::ports::CoordinationStore
//! [`StoreError`]: brokkr_store::StoreError

mod body;
mod client;
mod endpoint;
mod error;
mod lock_subject;
mod op;
mod server;
mod token;
mod wire;

pub use client::HttpStore;
pub use endpoint::Endpoint;
pub use error::HttpStoreError;
pub use server::{Ports, Server, ServerConfig};
pub use token::{Scope, Token, TokenDigests};

#[cfg(test)]
mod tests;
