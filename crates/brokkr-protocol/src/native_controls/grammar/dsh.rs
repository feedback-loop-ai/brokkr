//! DSH's fixed-position final serving command parser (rebuild unit 13;
//! design D6; proposed decision 0056 addendum of 2026-12-08).

use crate::adapter_data::plain_dsh_session_id;

use super::{reads_as_option, Command, Final, Grammar, Problem, POSITIONAL_LABEL};

pub(super) fn parse_dsh_final(grammar: &Grammar, argv: &[String]) -> Result<Final, Problem> {
    let overlay = parse_dsh_lead(grammar, argv)?;
    match argv {
        [_, _, _, _] => grammar.refuse_positional(
            argv,
            4,
            "stands where the seat's prompt, the one positional a dsh serving command \
             ends with, belongs, and is none",
        ),
        [_, _, _, _, prompt] => Ok(dsh_final(&overlay, None, prompt)),
        _ if argv[4] == "--json" => parse_dsh_native_tail(grammar, argv, &overlay),
        _ => parse_dsh_legacy_tail(grammar, argv, &overlay),
    }
}

/// The fixed `--profile headless --patch <overlay>` lead every DSH serving
/// command opens with, answering the one staged overlay's path.
fn parse_dsh_lead(grammar: &Grammar, argv: &[String]) -> Result<String, Problem> {
    let word = |at: usize| argv.get(at).map(String::as_str);
    for (at, fixed) in ["--profile", "headless", "--patch"].into_iter().enumerate() {
        if word(at) != Some(fixed) {
            return grammar.refuse_positional(
                argv,
                at,
                "stands where the '--profile headless --patch' lead a dsh serving command \
                 opens with belongs",
            );
        }
    }
    match word(3) {
        Some(path) if !path.is_empty() && !reads_as_option(path) => Ok(path.to_string()),
        _ => grammar.refuse_positional(
            argv,
            3,
            "stands where the path of the one staged overlay belongs, and is none",
        ),
    }
}

/// The one final a DSH serving command parses to: no subcommand or
/// command, the staged overlay, the rejoined session if any, and the prompt.
fn dsh_final(overlay: &str, session: Option<String>, prompt: &str) -> Final {
    Final {
        subcommands: Vec::new(),
        command: Command::default(),
        session,
        overlay: Some(overlay.to_string()),
        prompt: Some(prompt.to_string()),
    }
}

/// Parse the legacy `0.1.5-rc.1` tail of a DSH serving command:
/// `--output-format stream-json`, then `--new` or `--session <plain_id>`,
/// and the final prompt positional.
fn parse_dsh_legacy_tail(
    grammar: &Grammar,
    argv: &[String],
    overlay: &str,
) -> Result<Final, Problem> {
    for (at, fixed) in [(4, "--output-format"), (5, "stream-json")] {
        if argv.get(at).map(String::as_str) != Some(fixed) {
            return grammar.refuse_positional(
                argv,
                at,
                "stands after the overlay, where only the seat's prompt as the last argument, \
                 or '--output-format stream-json', belongs",
            );
        }
    }
    match &argv[6..] {
        [new, prompt] if new == "--new" => Ok(dsh_final(overlay, None, prompt)),
        [flag, id, prompt] if flag == "--session" && plain_dsh_session_id(id) => {
            Ok(dsh_final(overlay, Some(id.clone()), prompt))
        }
        _ => grammar.refuse_positional(
            argv,
            6,
            "stands where '--new', or '--session' and a plain session identifier of ASCII \
             letters, digits, underscores and dashes, and then the seat's prompt, end a dsh \
             serving command",
        ),
    }
}

/// Parse the native `0.2.2-rc.5` `--json` tail of a DSH serving command:
/// optional `--session-id <plain_id>`, `--approval-policy never`, and the final
/// prompt positional. Never admits `--permission-mode` (decision 0054 ruling 2).
fn parse_dsh_native_tail(
    grammar: &Grammar,
    argv: &[String],
    overlay: &str,
) -> Result<Final, Problem> {
    let mut tail = &argv[5..];
    let session = match tail {
        [flag, id, rest @ ..] if flag == "--session-id" && plain_dsh_session_id(id) => {
            tail = rest;
            Some(id.clone())
        }
        _ => None,
    };
    if let [flag, policy, prompt] = tail {
        if flag == "--approval-policy" && policy == "never" {
            return Ok(dsh_final(overlay, session, prompt));
        }
    }
    Err(Problem {
        label: POSITIONAL_LABEL.to_string(),
        ..grammar.problem(
            5,
            argv.get(5).map(String::as_str).unwrap_or_default(),
            "stands after '--json', where only optional '--session-id <id>', \
             '--approval-policy never', and then the seat's prompt end a native dsh serving \
             command",
        )
    })
}
