//! The queue verb's arguments (decision 0068 ruling 1).

use std::path::PathBuf;

use super::{JournalArgs, LaunchArgs};

/// The queue's operator commands (decision 0068 ruling 1). Each one that
/// changes the queue is journaled with its reason.
#[derive(clap::Subcommand)]
pub(crate) enum QueueCmd {
    /// Queue a new run, taking `brokkr run`'s arguments, last among the
    /// entries of its priority. Nothing starts: the entry waits for the
    /// dispatcher.
    #[command(group(clap::ArgGroup::new("delivery").args(["bundle", "recipe"])))]
    Add(Box<QueueAddArgs>),
    /// The queue in order (the realms taking turns, each realm's entries
    /// by priority, higher first, then place): each
    /// waiting entry's place in its realm, state, priority,
    /// waits, launch and admission (admissible, or why it waits or is
    /// held), then the entries that started a run, with it. Lists the active
    /// realm by default. If no realm resolves, lists every realm, warns on
    /// stderr and labels each row by realm. `--json` emits the view model for
    /// scripts.
    List(QueueShowArgs),
    /// The provider cool-downs in force now: each provider and route that
    /// admission holds back, until when, and why. `--json` emits them for
    /// scripts.
    Cooldowns(QueueCooldownsArgs),
    /// Judge the queue as `list` shows it, and first latch on each waiting
    /// entry the realm drift found: from then on it is held until the
    /// operator re-pins, re-queues or drops it, whatever the map comes to.
    /// Each latch is journaled with the reason. Reports latches across the
    /// whole journal, including realms outside the listing. An unresolved
    /// repository is refused unless `--realm` or `--all-realms` is given.
    Judge(QueueJudgeArgs),
    /// Put an entry at another place in its realm's queue, among the
    /// entries of its own priority: priority always wins, so a place above
    /// a higher priority or below a lower one leaves it first or last among
    /// its own. Says the place it holds after. An entry of a realm other
    /// than the active one is refused unless `--realm` names it or
    /// `--all-realms`. An unresolved repository is refused unless
    /// `--realm` or `--all-realms` is given.
    Move(QueueMoveArgs),
    /// Keep an entry in its place, not to be started until released.
    Hold(QueueEntryArgs),
    /// Let a held entry be started again.
    Release(QueueEntryArgs),
    /// Re-pin a waiting entry to the realms map that would govern it now:
    /// how the operator releases an entry `judge` latched a realm-drift
    /// hold on, accepting the differences it found. Refused when the map
    /// on disk is not the one the latch found; judge the queue again.
    Repin(QueueRepinArgs),
    /// Take an entry out of the queue. One that started a run cannot be.
    Drop(QueueEntryArgs),
    /// Record that an entry's work merged, journaled with the reason (name
    /// the pull request and its merge commit): an entry waiting on
    /// ENTRY:merged may start from then on. Brokkr reads no code host, so this
    /// record is the merge's one witness. Only an entry that started a run
    /// can be recorded merged.
    Merged(QueueEntryArgs),
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueAddArgs {
    #[command(flatten)]
    pub(crate) launch: LaunchArgs,
    /// The entry's priority, which orders the queue first: a higher
    /// priority is judged and started first, and `move` orders an entry
    /// only among those of its own priority.
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    pub(crate) priority: i64,
    /// An earlier entry this one waits for, and on what: `3:completed`
    /// (its run completed), `3:ended` (its run ended at all), or a named
    /// ending, as `3:shipped` (its run is over and ended so; one that
    /// ended otherwise holds this entry). The named endings are shipped,
    /// shipped-flagged, refused, failed, blocked, exhausted, superseded,
    /// infrastructure, delivered-elsewhere, withdrawn and
    /// operator-stopped. Or `3:merged` (the operator recorded its work
    /// merged with `brokkr queue merged`; a run over with no such record
    /// holds this entry). Repeatable.
    #[arg(long, value_name = "ENTRY:CONDITION")]
    pub(crate) after: Vec<brokkr_store::Wait>,
    /// Base Git revision for the entry's worktree. Resolved to a full
    /// commit OID at `queue add` time; defaults to the head of the realm's
    /// default branch when operating a Git repository.
    #[arg(long, value_name = "REV")]
    pub(crate) base: Option<String>,
    /// Why, journaled with the command.
    #[arg(long)]
    pub(crate) reason: String,
    #[command(flatten)]
    pub(crate) backend: QueueStoreArg,
}

/// The storage backend a queue verb accepts (decision 0131 R5).
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueStoreArg {
    /// Storage backend target (`sqlite:<path>`, `fs:<dir>`, `postgres://`, or `https://` (loopback `http://`)). Falls back to
    /// `BROKKR_STORE_URL` when `--store`, `--db`, and `--realms` are all omitted.
    #[arg(long, value_name = "TARGET", conflicts_with = "db")]
    pub(crate) store: Option<String>,
}

/// The storage backend selector on SQLite-journal-only queue verbs (`hold`,
/// `release`, `move`, `drop`, `merged`, `judge`; decision 0131 R5).
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueJournalStoreArg {
    /// Storage backend target (`sqlite:<path>` only; `fs:<dir>`, `postgres://`, and `https://` (loopback `http://`) are refused because this command acts on the SQLite journal only). Falls back to
    /// `BROKKR_STORE_URL` when `--store`, `--db`, and `--realms` are all omitted.
    #[arg(long, value_name = "TARGET", conflicts_with = "db")]
    pub(crate) store: Option<String>,
    /// Operator-side secrets store (accepted on every `--store` verb; SQLite-only
    /// queue commands still refuse remote HTTP backends).
    #[arg(long)]
    pub(crate) secrets_file: Option<PathBuf>,
}

/// `queue list` over the journal or a storage backend.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueShowArgs {
    #[command(flatten)]
    pub(crate) list: QueueListArgs,
    #[command(flatten)]
    pub(crate) backend: QueueStoreArg,
    /// Operator-side secrets store for HTTP store tokens (default: workspace
    /// store if it exists, else host store if it exists, else
    /// .brokkr/state/secrets.env or .forge/secrets.env).
    #[arg(long)]
    pub(crate) secrets_file: Option<PathBuf>,
}

/// `queue cooldowns` over the journal or a storage backend.
#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueCooldownsArgs {
    #[command(flatten)]
    pub(crate) journal: JournalArgs,
    #[command(flatten)]
    pub(crate) backend: QueueStoreArg,
    /// Operator-side secrets store for HTTP store tokens (default: workspace
    /// store if it exists, else host store if it exists, else
    /// .brokkr/state/secrets.env or .forge/secrets.env).
    #[arg(long)]
    pub(crate) secrets_file: Option<PathBuf>,
    /// Emit the cool-downs verbatim — this is what scripts read.
    #[arg(long)]
    pub(crate) json: bool,
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueListArgs {
    #[command(flatten)]
    pub(crate) journal: JournalArgs,
    #[command(flatten)]
    pub(crate) scope: QueueScopeArgs,
    /// Emit the view model verbatim — this is what scripts read.
    #[arg(long)]
    pub(crate) json: bool,
}

/// Which realms' queues a queue verb covers (decision 0152 ruling 7): the
/// active realm's by default, resolved from `--realm`, else the realm the
/// repository at `--repo` (else the working directory) is in the map;
/// every realm with `--all-realms`. Only listings accept an unresolved
/// repository and report the fallback.
#[derive(clap::Args, Default)]
#[group(skip)]
pub(crate) struct QueueScopeArgs {
    /// The realm whose queue this covers, by its name in the map.
    #[arg(long, value_name = "NAME", conflicts_with = "all_realms")]
    pub(crate) realm: Option<String>,
    /// The repository whose realm's queue this covers.
    #[arg(long, value_name = "PATH", conflicts_with_all = ["realm", "all_realms"])]
    pub(crate) repo: Option<PathBuf>,
    /// Cover every realm's queue, each entry labelled with its realm.
    #[arg(long)]
    pub(crate) all_realms: bool,
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueJudgeArgs {
    /// Why, journaled with each latch.
    #[arg(long)]
    pub(crate) reason: String,
    #[command(flatten)]
    pub(crate) list: QueueListArgs,
    #[command(flatten)]
    pub(crate) backend: QueueJournalStoreArg,
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueMoveArgs {
    #[command(flatten)]
    pub(crate) entry: QueueEntryArgs,
    /// The place to put it at, from 1, as `brokkr queue list` shows it.
    #[arg(long)]
    pub(crate) to: u32,
    #[command(flatten)]
    pub(crate) scope: QueueScopeArgs,
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueEntryCore {
    /// The entry's id, as `brokkr queue list` prints it.
    pub(crate) entry: brokkr_store::EntryId,
    /// Why, journaled with the command.
    #[arg(long)]
    pub(crate) reason: String,
    #[command(flatten)]
    pub(crate) journal: JournalArgs,
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueEntryArgs {
    #[command(flatten)]
    pub(crate) core: QueueEntryCore,
    #[command(flatten)]
    pub(crate) backend: QueueJournalStoreArg,
}

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct QueueRepinArgs {
    #[command(flatten)]
    pub(crate) core: QueueEntryCore,
    #[command(flatten)]
    pub(crate) backend: QueueStoreArg,
    /// Operator-side secrets store for HTTP store tokens (default: workspace
    /// store if it exists, else host store if it exists, else
    /// .brokkr/state/secrets.env or .forge/secrets.env).
    #[arg(long)]
    pub(crate) secrets_file: Option<PathBuf>,
}
