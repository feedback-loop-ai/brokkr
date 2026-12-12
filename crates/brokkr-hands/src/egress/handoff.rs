//! The exec wrapper's host-only handoff. The namespace receives a checked
//! socket descriptor and the fixed discovery path and opaque credentials.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::EgressProxyError;
use crate::hands_data::HandsSpec;

const HANDOFF: &str = "BROKKR_HANDS_EGRESS";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Handoff {
    pub(crate) socket: PathBuf,
    pub(crate) env: Vec<(String, String)>,
}

/// Why the namespace exec wrapper refused the proxy handoff.
#[derive(Debug, Error)]
pub(crate) enum HandoffError {
    #[error("hands.egress requires a host proxy handoff from the engine")]
    Missing,
    #[error("the hands.egress host proxy handoff is unreadable")]
    Invalid,
    #[error("hands.egress requires a Linux namespace socket mount")]
    #[cfg(not(target_os = "linux"))]
    Unsupported,
    #[error("the hands.egress host socket is not a private 0600 Unix socket")]
    #[cfg(target_os = "linux")]
    NotPrivateSocket,
    #[error(transparent)]
    Proxy(#[from] EgressProxyError),
    #[error("could not open the hands.egress host socket: {0}")]
    #[cfg(target_os = "linux")]
    Open(#[from] rustix::io::Errno),
}

impl From<HandoffError> for io::Error {
    fn from(error: HandoffError) -> Self {
        io::Error::other(error)
    }
}

impl Handoff {
    pub(super) fn encode(
        socket: &Path,
        env: &[(String, String)],
    ) -> Result<(&'static str, String), EgressProxyError> {
        let handoff = Handoff {
            socket: socket.to_path_buf(),
            env: env.to_vec(),
        };
        let text = serde_json::to_string(&handoff).map_err(io::Error::other)?;
        Ok((HANDOFF, text))
    }

    pub(crate) fn for_spec(spec: &HandsSpec) -> Result<Option<Self>, HandoffError> {
        if spec.egress.is_none() {
            return Ok(None);
        }
        if spec.network {
            return Err(EgressProxyError::DirectNetworkEnabled.into());
        }
        let text = std::env::var(HANDOFF).map_err(|error| match error {
            std::env::VarError::NotPresent => HandoffError::Missing,
            std::env::VarError::NotUnicode(_) => HandoffError::Invalid,
        })?;
        let handoff = serde_json::from_str(&text).map_err(|_| HandoffError::Invalid)?;
        Ok(Some(handoff))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn open(&self) -> Result<std::os::fd::OwnedFd, HandoffError> {
        use rustix::fs::{fstat, open, FileType, Mode, OFlags};

        let fd = open(
            &self.socket,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let stat = fstat(&fd)?;
        let private = FileType::from_raw_mode(stat.st_mode) == FileType::Socket
            && stat.st_mode & 0o777 == 0o600
            && stat.st_uid == rustix::process::geteuid().as_raw();
        if !private {
            return Err(HandoffError::NotPrivateSocket);
        }
        Ok(fd)
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn open(&self) -> Result<std::os::fd::OwnedFd, HandoffError> {
        Err(HandoffError::Unsupported)
    }
}
