//! The DSH operator console's argv and wire contract against this tree's CLI.
//!
//! `extensions/dsh/brokkr-console/tests/support/console-commands.json` is
//! pinned on the Node side by `tests/cli-commands.test.js` (against every
//! method of `brokkrOf`, every tool of `toolsOf`, and the wire pins of
//! `readouts.js`) and checked here against clap's own `Cli` tree,
//! `verbs::delivery` dispatch, and `brokkr-view`, so a rename or wire drift
//! on either side fails CI.

use std::collections::BTreeSet;
use std::path::Path;

use brokkr_store::Store;
use brokkr_view::Standing;
use clap::{Command, CommandFactory, Parser};
use serde::Deserialize;
use thiserror::Error;

use crate::selector::{refusal_kind, Refusal};
use crate::{Cli, Cmd};

const MANIFEST_REL: &str =
    "../../extensions/dsh/brokkr-console/tests/support/console-commands.json";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsoleManifest {
    wire: ConsoleWire,
    commands: Vec<ConsoleCommand>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsoleWire {
    view_version: u32,
    graph_view_version: u32,
    muninn_record_version: u32,
    transcript_schema: String,
    standings: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsoleCommand {
    name: String,
    path: Vec<String>,
    argv: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Error)]
enum ConsoleWireError {
    #[error("console pins view_version {found}, but brokkr-view emits {expected}")]
    ViewVersion { expected: u32, found: u32 },
    #[error("console pins graph_view_version {found}, but brokkr-view emits {expected}")]
    GraphViewVersion { expected: u32, found: u32 },
    #[error("console pins muninn_record_version {found}, but brokkr-cli emits {expected}")]
    MuninnRecordVersion { expected: u32, found: u32 },
    #[error("console pins transcript_schema {found:?}, but brokkr-view emits {expected:?}")]
    TranscriptSchema { expected: String, found: String },
    #[error("console standings {found:?} do not match brokkr-view standings {expected:?}")]
    Standings {
        expected: Vec<String>,
        found: Vec<String>,
    },
}

#[derive(Debug, PartialEq, Eq, Error)]
enum ConsoleCommandError {
    #[error("{name}: command path must not be empty")]
    EmptyPath { name: String },
    #[error("{name}: path {path:?} does not match argv command words {argv_words:?}")]
    PathMismatch {
        name: String,
        path: Vec<String>,
        argv_words: Vec<String>,
    },
    #[error("{name}: `{word}` is not a visible subcommand of `{parent}`")]
    UnknownSubcommand {
        name: String,
        parent: String,
        word: String,
    },
    #[error("{name}: clap rejected argv: {detail}")]
    ClapRejected { name: String, detail: String },
    #[error("{name}: delivery dispatch rejected command: {detail}")]
    DispatchRejected { name: String, detail: String },
}

fn all_standing_wire_words() -> Vec<String> {
    const ALL: [Standing; 8] = [
        Standing::Quarantined,
        Standing::Parked,
        Standing::Running,
        Standing::Waiting,
        Standing::Stopping,
        Standing::Shipped,
        Standing::Stopped,
        Standing::OperatorStopped,
    ];
    // Exhaustive match with no wildcard: adding a Standing variant in
    // brokkr-view fails compilation here until the console accepts it too.
    ALL.into_iter()
        .map(|standing| {
            let serialized = match standing {
                Standing::Quarantined
                | Standing::Parked
                | Standing::Running
                | Standing::Waiting
                | Standing::Stopping
                | Standing::Shipped
                | Standing::Stopped
                | Standing::OperatorStopped => {
                    serde_json::to_string(&standing).expect("Standing serializes as a JSON string")
                }
            };
            serde_json::from_str::<String>(&serialized)
                .expect("Standing JSON representation is a string")
        })
        .collect()
}

fn verify_console_wire(wire: &ConsoleWire) -> Result<(), ConsoleWireError> {
    if wire.view_version != brokkr_view::VIEW_VERSION {
        return Err(ConsoleWireError::ViewVersion {
            expected: brokkr_view::VIEW_VERSION,
            found: wire.view_version,
        });
    }
    if wire.graph_view_version != brokkr_view::GRAPH_VIEW_VERSION {
        return Err(ConsoleWireError::GraphViewVersion {
            expected: brokkr_view::GRAPH_VIEW_VERSION,
            found: wire.graph_view_version,
        });
    }
    if wire.muninn_record_version != crate::muninn::RECORD_VERSION {
        return Err(ConsoleWireError::MuninnRecordVersion {
            expected: crate::muninn::RECORD_VERSION,
            found: wire.muninn_record_version,
        });
    }
    if wire.transcript_schema != brokkr_view::transcript::TRANSCRIPT_SCHEMA {
        return Err(ConsoleWireError::TranscriptSchema {
            expected: brokkr_view::transcript::TRANSCRIPT_SCHEMA.to_owned(),
            found: wire.transcript_schema.clone(),
        });
    }
    let expected = all_standing_wire_words();
    if wire.standings != expected {
        return Err(ConsoleWireError::Standings {
            expected,
            found: wire.standings.clone(),
        });
    }
    Ok(())
}

fn accepts_positional_command(cmd: &Command) -> bool {
    cmd.get_positionals()
        .any(|arg| arg.get_id().as_str() == "command")
}

fn check_command_path(root: &Command, entry: &ConsoleCommand) -> Result<(), ConsoleCommandError> {
    if entry.path.is_empty() {
        return Err(ConsoleCommandError::EmptyPath {
            name: entry.name.clone(),
        });
    }
    let argv_words: Vec<String> = entry
        .argv
        .iter()
        .filter(|word| !word.starts_with('-'))
        .cloned()
        .collect();
    if entry.path != argv_words {
        return Err(ConsoleCommandError::PathMismatch {
            name: entry.name.clone(),
            path: entry.path.clone(),
            argv_words,
        });
    }

    let mut current = root;
    let mut trail = String::from("brokkr");
    for (index, word) in entry.path.iter().enumerate() {
        if let Some(sub) = current
            .get_subcommands()
            .find(|sub| !sub.is_hide_set() && sub.get_name() == word)
        {
            trail.push(' ');
            trail.push_str(word);
            current = sub;
            continue;
        }
        let is_last = index + 1 == entry.path.len();
        if is_last && accepts_positional_command(current) {
            // The positional verb is validated by `verbs::delivery::operator`
            // itself after clap parses the argv, so no exclusion rule is
            // restated here.
            return Ok(());
        }
        return Err(ConsoleCommandError::UnknownSubcommand {
            name: entry.name.clone(),
            parent: trail,
            word: word.clone(),
        });
    }
    Ok(())
}

fn verify_delivery_dispatch(
    name: &str,
    command: Cmd,
    workspace: &Path,
    empty_db: &Path,
) -> Result<(), ConsoleCommandError> {
    let outcome = match command {
        Cmd::Operator(mut args) => {
            args.journal.db = Some(empty_db.to_path_buf());
            args.journal.realms = None;
            args.store = None;
            crate::verbs::delivery::operator(workspace, *args)
        }
        Cmd::Conclude(mut args) => {
            args.journal.db = Some(empty_db.to_path_buf());
            args.journal.realms = None;
            args.store = None;
            crate::verbs::delivery::conclude(workspace, args)
        }
        _ => return Ok(()),
    };
    match outcome {
        Err(err) if refusal_kind(&err) == Some(Refusal::Missing) => Ok(()),
        Err(err) => Err(ConsoleCommandError::DispatchRejected {
            name: name.to_owned(),
            detail: err.to_string(),
        }),
        Ok(code) => Err(ConsoleCommandError::DispatchRejected {
            name: name.to_owned(),
            detail: format!("unexpectedly succeeded on an empty journal ({code:?})"),
        }),
    }
}

fn verify_console_command(
    root: &Command,
    entry: &ConsoleCommand,
    workspace: &Path,
    empty_db: &Path,
) -> Result<(), ConsoleCommandError> {
    check_command_path(root, entry)?;
    let cli =
        Cli::try_parse_from(std::iter::once("brokkr").chain(entry.argv.iter().map(String::as_str)))
            .map_err(|err| ConsoleCommandError::ClapRejected {
                name: entry.name.clone(),
                detail: err.to_string(),
            })?;
    verify_delivery_dispatch(&entry.name, cli.command, workspace, empty_db)
}

fn empty_journal(dir: &Path) -> std::path::PathBuf {
    let db = dir.join("forge.db");
    Store::open(&db).expect("open empty temp journal");
    db
}

fn read_manifest() -> ConsoleManifest {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_REL);
    let raw = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|err| panic!("reading {}: {err}", manifest_path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("parsing {}: {err}", manifest_path.display()))
}

#[test]
fn every_console_command_and_wire_pin_is_accepted_by_this_tree() {
    let manifest = read_manifest();
    verify_console_wire(&manifest.wire).unwrap_or_else(|err| panic!("{err}"));
    assert!(
        !manifest.commands.is_empty(),
        "console-commands.json must list every console command"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let db = empty_journal(dir.path());
    let root = Cli::command();
    let mut names = BTreeSet::new();
    for entry in &manifest.commands {
        assert!(
            names.insert(entry.name.as_str()),
            "duplicate console command entry: {}",
            entry.name
        );
        verify_console_command(&root, entry, dir.path(), &db).unwrap_or_else(|err| panic!("{err}"));
    }
}

fn sample_command(name: &str, path: &[&str], argv: &[&str]) -> ConsoleCommand {
    ConsoleCommand {
        name: name.to_owned(),
        path: path.iter().map(|s| (*s).to_owned()).collect(),
        argv: argv.iter().map(|s| (*s).to_owned()).collect(),
    }
}

#[test]
fn console_command_check_refuses_removed_flat_spellings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = empty_journal(dir.path());
    let root = Cli::command();

    let flat_cases = [
        ("flat.realms", &["realms"][..], &["realms", "--json"][..]),
        (
            "flat.inspect",
            &["inspect"][..],
            &["inspect", "--run=r1", "--json"][..],
        ),
        (
            "flat.transcript",
            &["transcript"][..],
            &["transcript", "--run=r1", "--seat=s1", "--json"][..],
        ),
        (
            "flat.analytics",
            &["analytics"][..],
            &["analytics", "--range=7d", "--json"][..],
        ),
        (
            "flat.graph",
            &["graph"][..],
            &["graph", "--range=7d", "--json"][..],
        ),
        (
            "flat.muninn",
            &["muninn", "list"][..],
            &["muninn", "list", "--json"][..],
        ),
        (
            "flat.operator",
            &["operator", "retry"][..],
            &["operator", "retry", "--run=r1", "--reason=ok"][..],
        ),
        (
            "flat.conclude",
            &["conclude"][..],
            &["conclude", "--run=r1", "--cause=withdrawn", "--reason=ok"][..],
        ),
    ];
    for (name, path, argv) in flat_cases {
        let entry = sample_command(name, path, argv);
        assert_eq!(
            verify_console_command(&root, &entry, dir.path(), &db),
            Err(ConsoleCommandError::UnknownSubcommand {
                name: name.to_owned(),
                parent: "brokkr".to_owned(),
                word: path[0].to_owned(),
            })
        );
    }
}

#[test]
fn console_command_check_refuses_unknown_verbs_and_rejected_dispatch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = empty_journal(dir.path());
    let root = Cli::command();

    let renamed = sample_command("renamed", &["runs", "renamed"], &["runs", "renamed"]);
    assert_eq!(
        verify_console_command(&root, &renamed, dir.path(), &db),
        Err(ConsoleCommandError::UnknownSubcommand {
            name: "renamed".to_owned(),
            parent: "brokkr runs".to_owned(),
            word: "renamed".to_owned(),
        })
    );

    for (name, argv) in [
        (
            "bad_op",
            &["runs", "operator", "bogus", "--run=r1", "--reason=ok"][..],
        ),
        (
            "excluded_lift",
            &["runs", "operator", "lift", "--run=r1", "--reason=ok"][..],
        ),
        (
            "retry_with_cause",
            &[
                "runs",
                "operator",
                "retry",
                "--run=r1",
                "--cause=withdrawn",
                "--reason=ok",
            ][..],
        ),
    ] {
        let path: Vec<&str> = argv
            .iter()
            .copied()
            .filter(|w| !w.starts_with('-'))
            .collect();
        let entry = sample_command(name, &path, argv);
        assert!(matches!(
            verify_console_command(&root, &entry, dir.path(), &db),
            Err(ConsoleCommandError::DispatchRejected { name: rejected, .. }) if rejected == name
        ));
    }

    let bad_flag = sample_command(
        "bad_flag",
        &["stats", "analytics"],
        &["stats", "analytics", "--bogus=1", "--json"],
    );
    assert!(matches!(
        verify_console_command(&root, &bad_flag, dir.path(), &db),
        Err(ConsoleCommandError::ClapRejected { name, .. }) if name == "bad_flag"
    ));
}

#[test]
fn console_wire_check_refuses_stale_version_and_missing_standing() {
    let wire = read_manifest().wire;
    let stale_version = ConsoleWire {
        view_version: 29,
        ..wire.clone()
    };
    assert_eq!(
        verify_console_wire(&stale_version),
        Err(ConsoleWireError::ViewVersion {
            expected: brokkr_view::VIEW_VERSION,
            found: 29,
        })
    );

    let missing_waiting = ConsoleWire {
        standings: wire
            .standings
            .iter()
            .filter(|word| word.as_str() != "waiting")
            .cloned()
            .collect(),
        ..wire
    };
    assert_eq!(
        verify_console_wire(&missing_waiting),
        Err(ConsoleWireError::Standings {
            expected: all_standing_wire_words(),
            found: missing_waiting.standings.clone(),
        })
    );
}
