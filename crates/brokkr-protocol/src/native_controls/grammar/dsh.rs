//! DSH's fixed-position final serving command parser (rebuild unit 13;
//! design D6; proposed decision 0056 addendum of 2026-12-08).

use crate::adapter_data::plain_dsh_session_id;

use super::{reads_as_option, Command, Final, Grammar, Problem, POSITIONAL_LABEL};

pub(super) fn parse_dsh_final(grammar: &Grammar, argv: &[String]) -> Result<Final, Problem> {
    let word = |at: usize| argv.get(at).map(String::as_str);
    let refuse = |at, cause| grammar.refuse_positional(argv, at, cause);
    for (at, fixed) in ["--profile", "headless", "--patch"].into_iter().enumerate() {
        if word(at) != Some(fixed) {
            return refuse(
                at,
                "stands where the '--profile headless --patch' lead a dsh serving command \
                 opens with belongs",
            );
        }
    }
    let overlay = match word(3) {
        Some(path) if !path.is_empty() && !reads_as_option(path) => path.to_string(),
        _ => {
            return refuse(
                3,
                "stands where the path of the one staged overlay belongs, and is none",
            )
        }
    };
    let placed = |session: Option<String>, prompt: &String| {
        Ok(Final {
            subcommands: Vec::new(),
            command: Command::default(),
            session,
            overlay: Some(overlay.clone()),
            prompt: Some(prompt.clone()),
        })
    };
    match argv {
        [_, _, _, _] => {
            return refuse(
                4,
                "stands where the seat's prompt, the one positional a dsh serving command \
                 ends with, belongs, and is none",
            )
        }
        [_, _, _, _, prompt] => return placed(None, prompt),
        _ => {}
    }
    if word(4) == Some("--json") {
        return parse_dsh_native_tail(grammar, argv, &overlay);
    }
    for (at, fixed) in [(4, "--output-format"), (5, "stream-json")] {
        if word(at) != Some(fixed) {
            return refuse(
                at,
                "stands after the overlay, where only the seat's prompt as the last argument, \
                 or '--output-format stream-json', belongs",
            );
        }
    }
    match &argv[6..] {
        [new, prompt] if new == "--new" => placed(None, prompt),
        [flag, id, prompt] if flag == "--session" && plain_dsh_session_id(id) => {
            placed(Some(id.clone()), prompt)
        }
        _ => refuse(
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
            return Ok(Final {
                subcommands: Vec::new(),
                command: Command::default(),
                session,
                overlay: Some(overlay.to_string()),
                prompt: Some(prompt.clone()),
            });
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
