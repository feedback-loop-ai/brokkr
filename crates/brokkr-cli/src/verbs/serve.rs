//! A journal owner holds the local dispatch lock while the HTTP server
//! grants the remote dispatch lease and serves the three storage ports.

use std::io::{self, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use anyhow::Result;
use base64::Engine as _;
use brokkr_runtime::dispatch;
use brokkr_store::ports::{catch_up_runs, DynJournal, OwnedSqlitePorts, PortLock, PortLockOutcome};
use brokkr_store::StoreError;
use brokkr_store_http::{Ports, Scope, Server, Token, TokenDigests};
use brokkr_store_pg::{PgConfig, PgError, PgStore};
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
    /// Operator-side secrets store (refused by `serve`, which takes its journal
    /// from `--store` and its tokens from `--tokens` and also refuses remote
    /// HTTP backends).
    #[arg(long, value_parser = refuse_secrets_file)]
    secrets_file: Option<PathBuf>,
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
    #[error(
        "serve does not accept --secrets-file: it takes its journal from --store and its tokens \
         from --tokens"
    )]
    SecretsFile,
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
    let postgres = postgres_of(&target);
    let stop = Stop::register()?;
    let (journal, guard) = ServedJournal::take(target)?;
    let server = Server::for_journal(
        journal,
        ServedJournal::ports,
        tokens,
        guard,
        ServedJournal::try_lock_run,
    );
    // `ServedJournal::take` yields three ports over one journal, so
    // `Server::for_journal`'s topology check always succeeds after it and this
    // `?` only propagates `Ok`. Its `Err` arm is unreachable and kept as the
    // single propagation point; `served_journal_builds_a_topology_consistent_server`
    // (serve/tests.rs) is the removal control for that invariant.
    let server = server?;
    let listener = TcpListener::bind(args.listen)?;
    writeln!(io::stdout(), "listening on {}", listener.local_addr()?)?;
    serve_and_keep(
        &server,
        &listener,
        tls.as_ref(),
        postgres.as_ref(),
        &stop.flag,
    )?;
    Ok(Exit::Completed.into())
}

/// The PostgreSQL journal `target` names, whose runs' rows the server keeps.
fn postgres_of(target: &StoreTarget) -> Option<PgConfig> {
    match target {
        StoreTarget::Postgres(config) => Some(config.clone()),
        _ => None,
    }
}

/// Answer requests until the stop, and keep the rows of a `postgres` journal
/// beside them.
fn serve_and_keep<J: Send>(
    server: &Server<J>,
    listener: &TcpListener,
    tls: Option<&Arc<rustls::ServerConfig>>,
    postgres: Option<&PgConfig>,
    stop: &AtomicBool,
) -> io::Result<()> {
    std::thread::scope(|scope| {
        if let Some(config) = postgres {
            scope.spawn(|| keep_rows(config, stop, KEEP_REST));
        }
        server.serve_until(listener, tls, stop)
    })
}

/// How long the kept rows rest between two passes, and how often a pass at
/// rest looks for the stop.
const KEEP_REST: Duration = Duration::from_secs(30);
const STOP_LOOK: Duration = Duration::from_millis(200);

/// Keep every run's page row at its head (decision 0089) until `stop`, on a
/// session of its own: a run's fold never holds the served one, and no
/// reader waits for the runs that moved since the last. A pass that fails
/// is taken again on a new session after the rest; a listing folds what it
/// finds behind meanwhile.
fn keep_rows(config: &PgConfig, stop: &AtomicBool, rest: Duration) {
    let stopping = || stop.load(Ordering::SeqCst);
    let mut session = None;
    while !stopping() {
        if let Err(error) = keep_pass(&mut session, config, &stopping) {
            session = None;
            let _ = writeln!(io::stderr(), "the runs' page rows wait: {error}");
        }
        let rested = Instant::now();
        while !stopping() && rested.elapsed() < rest {
            std::thread::sleep(STOP_LOOK);
        }
    }
}

/// One pass over the runs behind, on `session` or on a new one.
fn keep_pass(
    session: &mut Option<PgStore>,
    config: &PgConfig,
    stopping: &dyn Fn() -> bool,
) -> Result<usize, StoreError> {
    let store = match session.take() {
        Some(store) => store,
        None => PgStore::connect(config).map_err(PgError::into_store_error)?,
    };
    let caught = catch_up_runs(&store, &store, stopping)?;
    *session = Some(store);
    Ok(caught)
}

fn parse_scope(name: &str) -> Result<Scope, ServeError> {
    Scope::parse(name).ok_or(ServeError::Scope)
}

fn refuse_secrets_file(_: &str) -> Result<PathBuf, ServeError> {
    Err(ServeError::SecretsFile)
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
                let canonical = dispatch::resolve_lock_root(&path)?;
                let mut store = open_journal(&canonical, Access::Append)?;
                let held = dispatch::take_dispatch(&mut store)??;
                return Ok((
                    Self {
                        backend: JournalBackend::Sqlite(Box::new(OwnedSqlitePorts::new(store))),
                        local_root: Some(canonical),
                    },
                    held.into_lock(),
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
mod tests;
