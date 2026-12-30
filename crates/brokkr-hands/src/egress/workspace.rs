//! The only workspace proxy startup path. The engine owns the lifetime,
//! while the store and plaintext bindings stay inside brokkr-hands.
use std::os::unix::fs::MetadataExt;

use super::{EgressPolicy, EgressProxy, EgressProxyError, ProxyConfig, ProxyListen};
use crate::hands_data::{EgressMount, Sealed, Source};
use crate::secret;

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceProxyError {
    #[error("hands.egress requires a sealed secrets store")]
    Unsealed,
    #[error(transparent)]
    Store(#[from] secret::StoreError),
    #[error(transparent)]
    Proxy(#[from] EgressProxyError),
    #[error("cannot seal egress socket: {0}")]
    Socket(#[from] std::io::Error),
}

impl EgressProxy {
    /// Resolve only the requested names at the canonical place sealed by
    /// admission. Carry the socket identity and tokens over the same checked
    /// transport for exec and MCP, even when a harness clears its environment.
    pub fn start_workspace(
        policy: &EgressPolicy,
        sealed: &Sealed,
    ) -> Result<(Self, Sealed), WorkspaceProxyError> {
        Self::start_workspace_with(policy, sealed, super::UpstreamConnector::direct())
    }

    pub(super) fn start_workspace_with(
        policy: &EgressPolicy,
        sealed: &Sealed,
        connector: super::UpstreamConnector,
    ) -> Result<(Self, Sealed), WorkspaceProxyError> {
        let store = sealed.store().ok_or(WorkspaceProxyError::Unsealed)?;
        let names = policy
            .credential_names()
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>();
        let bindings = secret::resolve_bindings_typed(store.place(), &names)?;
        let proxy = Self::start_with_connector(
            policy.clone(),
            bindings,
            ProxyListen::Unix,
            ProxyConfig::default(),
            connector,
        )?;
        let path = proxy.endpoint().unix_path()?.canonicalize()?;
        let meta = path.metadata()?;
        let mount = EgressMount {
            socket: Source::new(path, Some((meta.dev(), meta.ino()))),
            placeholders: proxy.placeholders.clone(),
        };
        Ok((proxy, sealed.clone().with_egress(mount)))
    }
}
