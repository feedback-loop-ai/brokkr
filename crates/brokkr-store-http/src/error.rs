//! The HTTP backend's own refusals (decision 0071 ruling 8).
//!
//! None of these texts carries a bearer token: a [`Token`](crate::Token)
//! has no `Display`, and its `Debug` is redacted, so no format here can
//! print one (decision 0012).

use std::io;

use brokkr_store::StoreError;
use thiserror::Error;

/// Why the HTTP store or its server refused, before or beside the store.
#[derive(Debug, Error)]
pub enum HttpStoreError {
    /// The store URL is not an absolute URL with a host.
    #[error("the store URL is not an absolute http(s) URL with a host")]
    NotAUrl,
    /// The store URL names neither `https` nor `http`.
    #[error("the store URL's scheme '{0}' is neither https nor http")]
    Scheme(String),
    /// A cleartext `http://` URL to a host that is not loopback.
    #[error(
        "the store URL reaches '{0}' over cleartext http, which is refused: only a loopback host \
         (127.0.0.1, [::1], localhost) is reached without TLS"
    )]
    Cleartext(String),
    /// A store URL that carries credentials, a query or a fragment.
    #[error(
        "the store URL carries credentials, a query or a fragment, which it never may; the token \
         travels as BROKKR_STORE_TOKEN"
    )]
    UrlExtras,
    /// A token that is empty, too long, or not visible ASCII.
    #[error("a store token is 1 to {max} visible ASCII characters", max = crate::token::TOKEN_MAX)]
    TokenShape,
    /// A token file line without exactly one scope and one digest.
    #[error(
        "token file line {0}: expected a read, worker or admin scope and a SHA-256 hex digest"
    )]
    TokenLine(usize),
    /// A server configured without any token.
    #[error("the store server holds no token, so it would admit no request")]
    NoTokens,
    /// A server configured with a zero request-body bound.
    #[error("the store server's body_max must be at least 1 byte")]
    ZeroBodyMax,
    /// The request did not reach the store, or its answer did not arrive.
    #[error("the store at {op} could not be reached: {source}")]
    Transport {
        op: &'static str,
        #[source]
        source: ureq::Error,
    },
    /// The store refused the bearer token.
    #[error("the store refused this client's token for {0}")]
    Unauthorized(&'static str),
    /// The token's scope does not cover the operation.
    #[error("this client's token is not scoped for {0}")]
    Forbidden(&'static str),
    /// The store answered with a status the contract does not give a
    /// store refusal.
    #[error("the store answered {op} with HTTP {status}: {refusal}")]
    Status {
        op: &'static str,
        status: u16,
        refusal: String,
    },
    /// A single request payload exceeded the store's request-body bound
    /// (`body_max` is `None` when the refusing peer did not advertise its limit).
    #[error("{}", body_too_large_display(op, *bytes, *body_max))]
    BodyTooLarge {
        op: &'static str,
        bytes: usize,
        body_max: Option<usize>,
    },
    /// A chunked cool-down sync failed after earlier chunks had already committed.
    #[error(
        "the chunked sync-pending committed {committed} event(s) across {chunks} chunk(s) before \
         failing: {source}"
    )]
    PartialSync {
        committed: u64,
        chunks: usize,
        #[source]
        source: Box<StoreError>,
    },
    /// The store's answer is not the JSON the contract promises.
    #[error("the store's answer to {op} is not the JSON the contract promises: {source}")]
    Decode {
        op: &'static str,
        #[source]
        source: serde_json::Error,
    },
    /// A store refusal with no typed wire form, by the server's own text.
    #[error("the store refused {op}: {message}")]
    Remote { op: &'static str, message: String },
    /// A fenced append that carries no envelope to append.
    #[error("a fenced append carries at least one envelope; nothing was appended")]
    EmptyFence,
    /// A write to the log a projection is rebuilt from, which is read-only.
    #[error("the log shipped for a projection rebuild is read-only; nothing was written")]
    ShippedLogWrite,
    /// A fenced append whose closure did not append through this store.
    #[error(
        "the fenced append to '{0}' did not append through this HTTP store, so no route fence \
         held it"
    )]
    FenceUnused(String),
    /// An acquired response that carries no valid connection proof.
    #[error("the store returned an acquired lock without a valid connection proof")]
    LockProof,
    /// A connection that held one of this client's locks was lost.
    #[error("the store refused {0} because this client lost a held lock connection")]
    LockLost(&'static str),
    /// A probe hold, which no HTTP store takes or ends.
    #[error("probe holds are not served over HTTP; no probe hold is taken, ended or renewed")]
    ProbeHoldUnserved,
    /// The served backend ports form an unsupported mixed PostgreSQL topology
    /// (decision 0156, 2026-12-15 ruling).
    #[error(transparent)]
    UnsupportedTopology(#[from] brokkr_store::TopologyRefusal),
}

impl From<HttpStoreError> for StoreError {
    /// An HTTP refusal carried as [`StoreError::Io`], its source the typed
    /// [`HttpStoreError`] a caller may downcast to.
    fn from(err: HttpStoreError) -> Self {
        StoreError::Io(io::Error::other(err))
    }
}

fn body_too_large_display(op: &'static str, bytes: usize, body_max: Option<usize>) -> String {
    match body_max {
        Some(limit) => format!(
            "the store refused {op} because the request body ({bytes} bytes) exceeds its body_max \
             bound ({limit} bytes)"
        ),
        None => format!(
            "the store refused {op} because the request body ({bytes} bytes) exceeds its \
             unadvertised body_max bound"
        ),
    }
}
