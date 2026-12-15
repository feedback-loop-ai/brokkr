//! Compose the HTTP client from a validated endpoint and the operator's
//! sealed storage credential.

use std::io;
use std::path::{Path, PathBuf};

use brokkr_hands::secret::{self, STORE_TOKEN_NAME};
use brokkr_runtime::places::{resolve_secrets_store_here, SecretsStore, SecretsStoreError};
use brokkr_store::ports::DynJournal;
use brokkr_store_http::{Endpoint, HttpStore, HttpStoreError, Token};
use rustls_pki_types::{pem::PemObject, CertificateDer};
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum ClientError {
    #[error(transparent)]
    Folder(#[from] crate::folder::FolderError),
    #[error(transparent)]
    Placement(#[from] SecretsStoreError),
    #[error(transparent)]
    Secret(#[from] secret::StoreError),
    #[error("{STORE_TOKEN_NAME} does not resolve in '{}'", .0.display())]
    MissingToken(PathBuf),
    #[error("{STORE_TOKEN_NAME}: {0}")]
    Token(#[from] HttpStoreError),
    #[error("could not read store CA certificates from '{}': {source}", path.display())]
    Ca {
        path: PathBuf,
        #[source]
        source: rustls_pki_types::pem::Error,
    },
    #[error("no store CA certificates in '{}'", .0.display())]
    EmptyCa(PathBuf),
    #[error("could not resolve this workspace: {0}")]
    Workspace(#[from] io::Error),
}

pub(crate) fn label(endpoint: &Endpoint) -> String {
    super::printable(endpoint.base())
}

pub(crate) fn token(store: &SecretsStore) -> Result<Token, ClientError> {
    secret::with_store_token(&store.path, |bytes| {
        let text = std::str::from_utf8(bytes).map_err(|_| HttpStoreError::TokenShape)?;
        Token::new(text.to_owned())
    })?
    .ok_or_else(|| ClientError::MissingToken(store.path.clone()))?
    .map_err(ClientError::from)
}

pub(crate) fn connect(
    workspace: &Path,
    endpoint: &Endpoint,
    secrets_file: Option<&Path>,
) -> Result<HttpStore, ClientError> {
    let place = resolve_secrets_store_here(
        secrets_file.map(Path::to_path_buf),
        crate::folder::workspace_secrets(workspace)?,
    )?;
    let token = token(&place)?;
    let roots = std::env::var_os("BROKKR_STORE_CA")
        .map(PathBuf::from)
        .map(read_roots)
        .transpose()?;
    Ok(HttpStore::at(endpoint.clone(), token, roots.as_deref()))
}

fn read_roots(path: PathBuf) -> Result<Vec<Vec<u8>>, ClientError> {
    let read = || {
        CertificateDer::pem_file_iter(&path)?
            .map(|cert| cert.map(|cert| cert.as_ref().to_vec()))
            .collect::<Result<Vec<_>, _>>()
    };
    let roots: Vec<Vec<u8>> = read().map_err(|source| ClientError::Ca {
        path: path.clone(),
        source,
    })?;
    if roots.is_empty() {
        return Err(ClientError::EmptyCa(path));
    }
    Ok(roots)
}

#[derive(Clone)]
pub(crate) struct RemoteJournal {
    pub(crate) endpoint: Endpoint,
    pub(crate) workspace: PathBuf,
    pub(crate) secrets_file: Option<PathBuf>,
    store: HttpStore,
}

impl RemoteJournal {
    pub(crate) fn open(
        workspace: &Path,
        endpoint: Endpoint,
        secrets_file: Option<&Path>,
    ) -> Result<Self, ClientError> {
        let store = connect(workspace, &endpoint, secrets_file)?;
        let workspace = std::path::absolute(workspace)?;
        let secrets_file = secrets_file.map(std::path::absolute).transpose()?;
        Ok(Self {
            endpoint,
            workspace,
            secrets_file,
            store,
        })
    }

    pub(crate) fn journal(&self) -> DynJournal {
        DynJournal::new(
            Box::new(self.store.clone()),
            Box::new(self.store.clone()),
            Box::new(self.store.clone()),
        )
        .expect("one HTTP client supplies all three journal ports")
    }
}
