//! Scan the upstream response across read boundaries before releasing bytes.

use std::io::{self, Write};

use zeroize::Zeroizing;

use crate::hands_data::egress::EgressDenyReason;
use crate::secret::{secret_scan_tail, BoundSecret};

use super::{check_response_bytes, BodyCopyOutcome, COPY_BUF_BYTES};

pub(super) struct BodyWriter<'a, W> {
    client: &'a mut W,
    secrets: &'a [BoundSecret],
    tail: usize,
    retained: usize,
    window: Zeroizing<Vec<u8>>,
    rejection: Option<EgressDenyReason>,
}

impl<'a, W: Write> BodyWriter<'a, W> {
    pub(super) fn new(client: &'a mut W, secrets: &'a [BoundSecret]) -> Self {
        let tail = secret_scan_tail(secrets);
        let window = if secrets.is_empty() {
            Vec::new()
        } else {
            vec![0; tail + COPY_BUF_BYTES]
        };
        Self {
            client,
            secrets,
            tail,
            retained: 0,
            window: Zeroizing::new(window),
            rejection: None,
        }
    }

    pub(super) fn finish(
        self,
        copied: Result<BodyCopyOutcome, EgressDenyReason>,
    ) -> Result<BodyCopyOutcome, EgressDenyReason> {
        if let Some(reason) = self.rejection {
            return Err(reason);
        }
        let outcome = copied?;
        if matches!(outcome, BodyCopyOutcome::Complete)
            && self
                .client
                .write_all(&self.window[..self.retained])
                .is_err()
        {
            return Ok(BodyCopyOutcome::ClientWriteFailed);
        }
        Ok(outcome)
    }
}

impl<W: Write> Write for BodyWriter<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.secrets.is_empty() {
            return self.client.write(data);
        }
        let take = data.len().min(COPY_BUF_BYTES);
        let used = self.retained + take;
        self.window[self.retained..used].copy_from_slice(&data[..take]);
        if let Err(reason) = check_response_bytes(&self.window[..used], self.secrets) {
            self.rejection = Some(reason);
            return Err(io::Error::other("bound credential in upstream response"));
        }
        let ready = used.saturating_sub(self.tail);
        self.client.write_all(&self.window[..ready])?;
        self.window.copy_within(ready..used, 0);
        self.retained = used - ready;
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.client.flush()
    }
}

#[cfg(test)]
mod tests;
