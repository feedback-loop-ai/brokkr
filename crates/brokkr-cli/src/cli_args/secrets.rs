//! `brokkr system secrets` subcommands and flags (decision 0012 addendum, #1461).

use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub(crate) enum SecretsCmd {
    /// Bind NAME to a value read from STDIN (never argv — the CLI obeys
    /// its own injection discipline). Creates the store 0600 (and with
    /// --host, any missing configuration directory 0700).
    Set {
        /// The name a seat's declared binding asks for.
        name: String,
        /// Write to the machine-wide host store ($XDG_CONFIG_HOME/brokkr/secrets.env,
        /// else $HOME/.config/brokkr/secrets.env). Conflicts with --secrets-file.
        #[arg(long, conflicts_with = "secrets_file")]
        host: bool,
        /// The store file, created 0600 when absent (default: workspace store if it exists,
        /// else host store if it exists, else .brokkr/state/secrets.env or .forge/secrets.env).
        #[arg(long, conflicts_with = "host")]
        secrets_file: Option<PathBuf>,
    },
    /// Print bound names, one per line — names, never values.
    List {
        /// Read the machine-wide host store ($XDG_CONFIG_HOME/brokkr/secrets.env,
        /// else $HOME/.config/brokkr/secrets.env). Conflicts with --secrets-file.
        #[arg(long, conflicts_with = "secrets_file")]
        host: bool,
        /// The store file to read (default: workspace store if it exists, else host store if
        /// it exists, else .brokkr/state/secrets.env or .forge/secrets.env).
        #[arg(long, conflicts_with = "host")]
        secrets_file: Option<PathBuf>,
    },
    /// Remove NAME from the store.
    Remove {
        /// The bound name to remove.
        name: String,
        /// Remove from the machine-wide host store ($XDG_CONFIG_HOME/brokkr/secrets.env,
        /// else $HOME/.config/brokkr/secrets.env). Conflicts with --secrets-file.
        #[arg(long, conflicts_with = "secrets_file")]
        host: bool,
        /// The store file to remove it from (default: workspace store if it exists, else host
        /// store if it exists, else .brokkr/state/secrets.env or .forge/secrets.env).
        #[arg(long, conflicts_with = "host")]
        secrets_file: Option<PathBuf>,
    },
}
