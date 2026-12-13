//! The DSH operator console's argv contract against this tree's CLI.
//!
//! `extensions/dsh/brokkr-console/tests/support/console-commands.json` is
//! pinned on the Node side by `tests/cli-commands.test.js` (against every
//! method of `brokkrOf` and every read tool of `toolsOf`) and checked here
//! against clap's own `Cli` tree and `OperatorCommand::parse`, so a rename or
//! drift on either side fails CI.

use std::collections::BTreeSet;
use std::path::Path;

use brokkr_core::fold::OperatorCommand;
use clap::{Command, CommandFactory, Parser};
use serde::Deserialize;
use thiserror::Error;

use crate::Cli;

const MANIFEST_REL: &str =
    "../../extensions/dsh/brokkr-console/tests/support/console-commands.json";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsoleCommand {
    name: String,
    path: Vec<String>,
    argv: Vec<String>,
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
    #[error("{name}: `{word}` is not a recognized operator command")]
    UnknownOperatorCommand { name: String, word: String },
    #[error("{name}: clap rejected argv: {detail}")]
    ClapRejected { name: String, detail: String },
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
            if OperatorCommand::parse(word)
                .filter(|verb| *verb != OperatorCommand::Lift)
                .is_none()
            {
                return Err(ConsoleCommandError::UnknownOperatorCommand {
                    name: entry.name.clone(),
                    word: word.clone(),
                });
            }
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

fn verify_console_command(
    root: &Command,
    entry: &ConsoleCommand,
) -> Result<(), ConsoleCommandError> {
    check_command_path(root, entry)?;
    Cli::try_parse_from(std::iter::once("brokkr").chain(entry.argv.iter().map(String::as_str)))
        .map(|_| ())
        .map_err(|err| ConsoleCommandError::ClapRejected {
            name: entry.name.clone(),
            detail: err.to_string(),
        })
}

#[test]
fn every_console_command_is_accepted_by_the_cli_tree() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_REL);
    let raw = std::fs::read_to_string(&manifest_path)
        .unwrap_or_else(|err| panic!("reading {}: {err}", manifest_path.display()));
    let entries: Vec<ConsoleCommand> = serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("parsing {}: {err}", manifest_path.display()));
    assert!(
        !entries.is_empty(),
        "console-commands.json must list every console command"
    );

    let root = Cli::command();
    let mut names = BTreeSet::new();
    for entry in &entries {
        assert!(
            names.insert(entry.name.as_str()),
            "duplicate console command entry: {}",
            entry.name
        );
        verify_console_command(&root, entry).unwrap_or_else(|err| panic!("{err}"));
    }
}

#[test]
fn console_command_check_refuses_removed_flat_spellings_and_unknown_verbs() {
    let root = Cli::command();
    let sample = |name: &str, path: &[&str], argv: &[&str]| ConsoleCommand {
        name: name.to_owned(),
        path: path.iter().map(|s| (*s).to_owned()).collect(),
        argv: argv.iter().map(|s| (*s).to_owned()).collect(),
    };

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
        let entry = sample(name, path, argv);
        assert_eq!(
            verify_console_command(&root, &entry),
            Err(ConsoleCommandError::UnknownSubcommand {
                name: name.to_owned(),
                parent: "brokkr".to_owned(),
                word: path[0].to_owned(),
            })
        );
    }

    let renamed = sample("renamed", &["runs", "renamed"], &["runs", "renamed"]);
    assert_eq!(
        verify_console_command(&root, &renamed),
        Err(ConsoleCommandError::UnknownSubcommand {
            name: "renamed".to_owned(),
            parent: "brokkr runs".to_owned(),
            word: "renamed".to_owned(),
        })
    );

    let bad_op = sample(
        "bad_op",
        &["runs", "operator", "bogus"],
        &["runs", "operator", "bogus", "--run=r1", "--reason=ok"],
    );
    assert_eq!(
        verify_console_command(&root, &bad_op),
        Err(ConsoleCommandError::UnknownOperatorCommand {
            name: "bad_op".to_owned(),
            word: "bogus".to_owned(),
        })
    );

    let bad_flag = sample(
        "bad_flag",
        &["stats", "analytics"],
        &["stats", "analytics", "--bogus=1", "--json"],
    );
    assert!(matches!(
        verify_console_command(&root, &bad_flag),
        Err(ConsoleCommandError::ClapRejected { name, .. }) if name == "bad_flag"
    ));
}
