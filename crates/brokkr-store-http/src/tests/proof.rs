//! Requests sent directly to the server with the same labelled lock
//! proofs as a client retaining the corresponding guards.

use crate::body::{LockProof, RequestBody};
use crate::server::{http, Reply};
use crate::Server;

pub(super) struct Request<'a> {
    pub(super) path: String,
    pub(super) token: Option<Vec<u8>>,
    pub(super) locks: Vec<&'a LockProof>,
    pub(super) body: Vec<u8>,
}

impl<B: Send> Server<B> {
    pub(super) fn answer_proved(&self, request: &Request<'_>) -> Reply {
        let body = match serde_json::from_slice::<&serde_json::value::RawValue>(&request.body) {
            Ok(raw) => serde_json::to_vec(&RequestBody {
                body: raw,
                locks: request.locks.iter().copied().cloned().collect(),
                expected_log_id: None,
            })
            .unwrap(),
            Err(_) => request.body.clone(),
        };
        self.answer(
            &http::Request {
                last_event_id: Default::default(),
                path: request.path.clone(),
                token: request.token.clone(),
                body,
            },
            uuid::Uuid::new_v4(),
        )
    }
}
