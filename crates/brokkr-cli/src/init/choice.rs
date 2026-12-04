//! Which agent CLI a scaffold's seats are hired from (#717): the one
//! `--cli` names, else the first of claude, codex and dsh on PATH. A host
//! whose CLIs share one directory, as volta installs codex and dsh beside
//! npm, could otherwise never be scaffolded for any but the first. File
//! presence is the whole of the evidence, as it is for the stack: nothing
//! is executed, and a named CLI that PATH lacks is scaffolded for all the
//! same, its note naming the binary to install. Each CLI `--cli` names
//! after the first gets its adapter file and a note, and no seat (#1203).

use std::ffi::OsStr;

use super::{adapters, Cli};

/// What a scaffold with no agent CLI on PATH and none named says.
const NONE_FOUND: &str = "No agent CLI (claude, codex or dsh) was found on PATH, so this \
     scaffold is written for `claude`. Install one before the first \
     run; to scaffold for codex or dsh instead, re-run `init` once it \
     is installed.";

/// The CLI the seats are hired from, and the notes that say which rule
/// chose it and what follows from it for the tool grants and the gate.
pub(super) fn chosen(path: &OsStr, named: Option<Cli>) -> (Cli, Vec<String>) {
    let look = crate::boundary::on_path(path);
    let on_path = |cli: Cli| look(cli.binary()).is_some();
    let (cli, said) = match named {
        Some(cli) if on_path(cli) => (
            cli,
            format!("Scaffolded for `{}`, as --cli named.", cli.binary()),
        ),
        Some(cli) => (
            cli,
            format!(
                "Scaffolded for `{0}`, as --cli named, but no `{0}` was found on \
                 PATH. Install `{0}` before the first run.",
                cli.binary()
            ),
        ),
        None => match adapters::DESCRIPTORS
            .iter()
            .map(|entry| entry.cli)
            .find(|&cli| on_path(cli))
        {
            Some(cli) => (
                cli,
                format!(
                    "Scaffolded for `{}`, the first of claude, codex and dsh found on PATH.",
                    cli.binary()
                ),
            ),
            None => (adapters::default_cli(), NONE_FOUND.to_string()),
        },
    };
    let mut notes = vec![said];
    let desc = adapters::descriptor(cli);
    if !desc.tool_permissions {
        notes.push(format!(
            "`{}` cannot express a tool name, so no `{}`-hired agent carries a \
             tool allowance; where this README speaks of tool grants, it speaks \
             of the claude-hired seats only.",
            cli.binary(),
            cli.binary()
        ));
    }
    if !desc.can_hold_gate {
        // PATH order reaches dsh only where claude is absent; `--cli dsh`
        // reaches it beside a claude the gate can already run.
        let claude = if on_path(adapters::default_gate_cli()) {
            "."
        } else {
            ", which is not on PATH — install claude before a run reaches review."
        };
        notes.push(format!(
            "The review gate cannot be held by dsh: its adapter is untrusted and \
             names no judges, and a gate seat judges only on a trusted adapter's \
             judge (decision 0021). So intake and implement are hired from dsh \
             and `agents/reviewer.json` is hired from claude{claude}"
        ));
    }
    (cli, notes)
}

/// A `--cli` list that names one agent CLI twice: refused before anything
/// is written, naming it, never deduplicated (decision 0006).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("--cli names `{}` twice; name each agent CLI once", .0.binary())]
pub(super) struct Twice(pub(super) Cli);

/// `named` as `--cli` listed it, refused where one CLI stands in it twice.
pub(super) fn once(named: &[Cli]) -> Result<(), Twice> {
    let mut seen = Vec::with_capacity(named.len());
    for &cli in named {
        if seen.contains(&cli) {
            return Err(Twice(cli));
        }
        seen.push(cli);
    }
    Ok(())
}

/// The CLIs `--cli` names after the first that no seat is hired from, each
/// with the note that says its adapter was written: they get an adapter
/// file and nothing else, and one PATH lacks is named to install.
pub(super) fn further(path: &OsStr, named: &[Cli], hired: &[Cli]) -> Vec<(Cli, String)> {
    let look = crate::boundary::on_path(path);
    let rest = named.iter().skip(1).filter(|cli| !hired.contains(cli));
    rest.map(|&cli| {
        let install = match look(cli.binary()) {
            Some(_) => String::new(),
            None => format!(
                " No `{0}` was found on PATH. Install `{0}` before a seat is hired from it.",
                cli.binary()
            ),
        };
        let said = format!(
            "Wrote `adapters/{0}.json`, as --cli named `{0}`; no seat is hired from \
             `{0}` yet.{install}",
            cli.binary()
        );
        (cli, said)
    })
    .collect()
}
