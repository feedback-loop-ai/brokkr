//! A journal owner holds the local dispatch lock while the HTTP server
//! grants the remote dispatch lease and serves the three storage ports.

use std::io::{self, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{atomic::AtomicBool, Arc};

use anyhow::Result;
use base64::Engine as _;
use brokkr_runtime::dispatch;
use brokkr_store::ports::{
    normalize_storage_path, DynJournal, OwnedSqlitePorts, PortLock, PortLockOutcome,
};
use brokkr_store::StoreError;
use brokkr_store_http::{Ports, Scope, Server, Token, TokenDigests};
use ring::rand::{SecureRandom, SystemRandom};
use rustls_pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use signal_hook::consts::{SIGINT, SIGTERM};
use thiserror::Error;

use crate::store_target::journal::{open_port_journal, PortTarget};
use crate::store_target::{env_non_empty, StoreTarget, PGPASSWORD_ENV};
use crate::{open_journal, Access, Exit};

#[derive(clap::Args)]
#[group(skip)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct ServeArgs {
    /// Journal to serve (sqlite:<path>, fs:<dir>, or postgres://).
    #[arg(long)]
    store: Option<String>,
    /// Address and port to bind. An address outside loopback requires TLS.
    #[arg(long, default_value = "127.0.0.1:8431")]
    listen: SocketAddr,
    /// File of scope and SHA-256 digest pairs, one per line.
    #[arg(long)]
    tokens: Option<PathBuf>,
    /// Server certificate chain in PEM format.
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// Server private key in PEM format.
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<ServeCommand>,
}

#[derive(clap::Subcommand)]
enum ServeCommand {
    /// Mint a token on stdout and print its digest line on stderr.
    Token {
        /// Scope to grant the token.
        #[arg(long, value_parser = parse_scope)]
        scope: Scope,
    },
}

#[derive(Debug, Error)]
enum ServeError {
    #[error("serve requires --store and --tokens")]
    MissingArguments,
    #[error("serve requires a journal on this host or PostgreSQL")]
    RemoteBackend,
    #[error("cannot listen on {0} without TLS")]
    Cleartext(SocketAddr),
    #[error("unknown token scope; expected read, worker or admin")]
    Scope,
    #[error("could not generate a store token")]
    Random,
    #[error("could not read token digests from '{}': {source}", path.display())]
    TokenFile { path: PathBuf, source: io::Error },
    #[error("could not read TLS PEM from '{}': {source}", path.display())]
    Pem {
        path: PathBuf,
        source: rustls_pki_types::pem::Error,
    },
}

pub(crate) fn serve(args: ServeArgs) -> Result<ExitCode> {
    if let Some(ServeCommand::Token { scope }) = args.command {
        mint(scope)?;
        return Ok(Exit::Completed.into());
    }
    let (Some(store), Some(tokens)) = (args.store.as_deref(), args.tokens.as_deref()) else {
        return Err(ServeError::MissingArguments.into());
    };
    let tls = args.tls_cert.as_deref().zip(args.tls_key.as_deref());
    if !args.listen.ip().is_loopback() && tls.is_none() {
        return Err(ServeError::Cleartext(args.listen).into());
    }
    let tls = tls.map(|(cert, key)| load_tls(cert, key)).transpose()?;
    let text = std::fs::read_to_string(tokens).map_err(|source| ServeError::TokenFile {
        path: tokens.to_path_buf(),
        source,
    })?;
    let tokens = TokenDigests::parse(&text)?;
    let target = StoreTarget::parse(store, env_non_empty(PGPASSWORD_ENV).as_deref())?;
    let stop = Stop::register()?;
    let (journal, guard) = ServedJournal::take(target)?;
    let server = Server::for_journal(
        journal,
        ServedJournal::ports,
        tokens,
        guard,
        ServedJournal::try_lock_run,
    );
    let listener = TcpListener::bind(args.listen)?;
    writeln!(io::stdout(), "listening on {}", listener.local_addr()?)?;
    server.serve_until(&listener, tls.as_ref(), &stop.flag)?;
    Ok(Exit::Completed.into())
}

fn parse_scope(name: &str) -> Result<Scope, ServeError> {
    Scope::parse(name).ok_or(ServeError::Scope)
}

fn mint(scope: Scope) -> Result<()> {
    let mut random = [0; 32];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| ServeError::Random)?;
    let text = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random);
    let token = Token::new(text.clone())?;
    writeln!(io::stdout(), "{text}")?;
    writeln!(io::stderr(), "{}", token.digest_line(scope))?;
    Ok(())
}

fn read_pem<T>(
    path: &Path,
    read: impl FnOnce() -> Result<T, rustls_pki_types::pem::Error>,
) -> Result<T, ServeError> {
    read().map_err(|source| ServeError::Pem {
        path: path.to_path_buf(),
        source,
    })
}

fn load_tls(cert: &Path, key: &Path) -> Result<Arc<rustls::ServerConfig>> {
    let chain = read_pem(cert, || CertificateDer::pem_file_iter(cert)?.collect())?;
    let key = read_pem(key, || PrivateKeyDer::from_pem_file(key))?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(chain, key)?;
    Ok(Arc::new(config))
}

/// Canonicalize a SQLite journal path before opening SQLite or deriving its
/// `.dispatch.lock` and `.runs/` lock paths so aliases (including symlinks and
/// symlinked parents) contend on the exact same lock files.
fn canonical_sqlite_path(path: &Path) -> Result<PathBuf, StoreError> {
    let normalized = normalize_storage_path(path)?;
    match std::fs::canonicalize(&normalized) {
        Ok(canon) => Ok(canon),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let resolved = match std::fs::read_link(&normalized) {
                Ok(target) => {
                    let base = normalized.parent().expect("absolute non-root has parent");
                    normalize_storage_path(&base.join(target))?
                }
                Err(_) => normalized,
            };
            let parent = resolved.parent().expect("absolute non-root has parent");
            let name = resolved
                .file_name()
                .expect("absolute non-root has file name");
            std::fs::create_dir_all(parent)?;
            Ok(std::fs::canonicalize(parent)?.join(name))
        }
        Err(err) => Err(StoreError::Io(err)),
    }
}

enum JournalBackend {
    Sqlite(Box<OwnedSqlitePorts>),
    Ports(DynJournal),
}

struct ServedJournal {
    backend: JournalBackend,
    local_root: Option<PathBuf>,
}

impl ServedJournal {
    fn take(target: StoreTarget) -> Result<(Self, PortLock)> {
        let target = match target {
            StoreTarget::Sqlite(path) => {
                let canonical = canonical_sqlite_path(&path)?;
                let mut store = open_journal(&canonical, Access::Append)?;
                let held = dispatch::take_dispatch(&mut store)??;
                return Ok((
                    Self {
                        backend: JournalBackend::Sqlite(Box::new(OwnedSqlitePorts::new(store))),
                        local_root: Some(canonical),
                    },
                    PortLock::new(move || drop(held)),
                ));
            }
            StoreTarget::Fs(path) => PortTarget::Fs(path),
            StoreTarget::Postgres(config) => PortTarget::Postgres(config),
            StoreTarget::Http(_) => return Err(ServeError::RemoteBackend.into()),
        };
        let (journal, local_path) = open_port_journal(&target)?;
        let held = dispatch::take_port_dispatch(&journal, local_path.as_deref())??;
        Ok((
            Self {
                backend: JournalBackend::Ports(journal),
                local_root: local_path,
            },
            held.into_lock(),
        ))
    }

    fn ports(&self) -> Ports<'_> {
        match &self.backend {
            JournalBackend::Sqlite(store) => Ports {
                event_log: store.as_ref(),
                projections: store.as_ref(),
                coordination: store.as_ref(),
            },
            JournalBackend::Ports(journal) => Ports {
                event_log: journal.event_log().as_ref(),
                projections: journal.projections().as_ref(),
                coordination: journal.coordination().as_ref(),
            },
        }
    }

    fn try_lock_run(&self, run_id: &str) -> Result<PortLockOutcome, StoreError> {
        match &self.local_root {
            Some(root) => dispatch::try_lock_run_file(root, run_id),
            None => self.ports().coordination.try_lock_run(run_id),
        }
    }
}

struct Stop {
    flag: Arc<AtomicBool>,
    registrations: Vec<signal_hook::SigId>,
}

impl Stop {
    fn register() -> io::Result<Self> {
        let mut stop = Self {
            flag: Arc::default(),
            registrations: Vec::new(),
        };
        for signal in [SIGINT, SIGTERM] {
            stop.registrations
                .push(signal_hook::flag::register(signal, Arc::clone(&stop.flag))?);
        }
        Ok(stop)
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        for &id in &self.registrations {
            signal_hook::low_level::unregister(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_sqlite_path_resolves_symlinks_dangling_links_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.db");
        std::fs::write(&real, b"").unwrap();
        let link = dir.path().join("current.db");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            canonical_sqlite_path(&link).unwrap(),
            std::fs::canonicalize(&real).unwrap()
        );

        let missing_target = dir.path().join("future.db");
        let dangling = dir.path().join("dangling.db");
        std::os::unix::fs::symlink("future.db", &dangling).unwrap();
        assert_eq!(
            canonical_sqlite_path(&dangling).unwrap(),
            std::fs::canonicalize(dir.path()).unwrap().join("future.db")
        );
        assert_eq!(
            canonical_sqlite_path(&missing_target).unwrap(),
            std::fs::canonicalize(dir.path()).unwrap().join("future.db")
        );

        // Non-NotFound I/O error (ENOTDIR) propagates cleanly.
        assert!(canonical_sqlite_path(&real.join("child.db")).is_err());
    }
}
