//! Grok's fail-closed PreToolUse hook (decision 0071 rulings 2, 3 and 10).

use std::{
    borrow::Cow,
    io::{self, BufRead, Write},
};

use serde_json::json;

use super::{
    rows,
    wire::{req, FieldSchema, Object, Schema},
};

pub(super) const MODE: &str = "--gate";
pub(super) const SHELL_TOOL: &str = "run_terminal_command";
pub(super) const READ_TOOL: &str = "read_file";

/// The PreToolUse members this gate judges by, beside `toolInput`. They are not
/// the whole envelope: the lab hook that wrote `.gate.txt` logged these four
/// members and dropped the rest of each event (`tools/gate.py`). So a member
/// outside this table is no sign of a malformed event. It is left unread, and
/// the first whole capture must replace this with the envelope's shape
/// (decision 0172 ruling 12).
pub(super) const EVENT_ENVELOPE_FIELDS: &[FieldSchema] = &[
    req!("toolName", &Schema::Str),
    req!("toolInputTruncated", &Schema::Bool),
    req!("permissionMode", &Schema::Str),
];

enum EventError {
    Unreadable,
    Truncated,
}

struct Event<'a> {
    tool_name: String,
    tool_input: Option<Object<'a>>,
}

impl<'a> Event<'a> {
    fn read(line: &'a str) -> Result<Self, EventError> {
        let object = Object::read(line).map_err(|_| EventError::Unreadable)?;
        object
            .check_known(&["toolInputTruncated"], EVENT_ENVELOPE_FIELDS)
            .map_err(|_| EventError::Unreadable)?;
        if object.get("toolInputTruncated") != Some("false") {
            return Err(EventError::Truncated);
        }
        Ok(Self {
            tool_name: object.read_opt("toolName").unwrap_or_default(),
            tool_input: object.read_object("toolInput"),
        })
    }
}

enum Decision {
    Allow { reason: &'static str },
    Deny { reason: Cow<'static, str> },
}

impl Decision {
    fn deny(reason: &'static str) -> Self {
        Self::Deny {
            reason: Cow::Borrowed(reason),
        }
    }

    fn parts(&self) -> (&'static str, &str) {
        match self {
            Self::Allow { reason } => ("allow", reason),
            Self::Deny { reason } => ("deny", reason),
        }
    }
}

const EVENT_NAME: &str = "PreToolUse";

pub(super) fn write_decision(
    grants: &[String],
    mut input: impl BufRead,
    mut output: impl Write,
) -> io::Result<()> {
    let mut line = String::new();
    let decision = match input.read_line(&mut line) {
        Err(_) => Decision::deny("brokkr gate: could not read hook event"),
        Ok(_) => match Event::read(&line) {
            Ok(event) => decide(grants, event),
            Err(EventError::Truncated) => {
                Decision::deny("brokkr gate: toolInputTruncated must be false")
            }
            Err(EventError::Unreadable) => Decision::deny("brokkr gate: unreadable hook event"),
        },
    };
    let (verdict, reason) = decision.parts();
    let reply = json!({
        "hookSpecificOutput": {
            "hookEventName": EVENT_NAME,
            "permissionDecision": verdict,
            "permissionDecisionReason": reason,
        }
    });
    let mut wire = serde_json::to_string(&reply).expect("gate reply serializes");
    wire.push('\n');
    output.write_all(wire.as_bytes())
}

fn decide(grants: &[String], event: Event<'_>) -> Decision {
    let Some(tool) = rows::admitted_tool(&event.tool_name) else {
        return Decision::Deny {
            reason: Cow::Owned(format!(
                "brokkr gate: tool '{}' is not admitted",
                event.tool_name
            )),
        };
    };
    if tool.name == SHELL_TOOL {
        let command = event
            .tool_input
            .filter(|input| input.check(tool.hook_args).is_ok())
            .and_then(|input| input.read_opt("command"));
        return judge_shell(grants, command);
    }
    match event.tool_input {
        Some(input) if input.check(tool.hook_args).is_ok() => Decision::Allow {
            reason: "admitted native tool",
        },
        _ => Decision::deny("brokkr gate: unreadable or missing tool input"),
    }
}

fn judge_shell(grants: &[String], command: Option<String>) -> Decision {
    let Some(command) = command else {
        return Decision::deny("brokkr gate: unreadable or truncated terminal input");
    };
    if command.contains([
        ';', '&', '|', '\x60', '$', '<', '>', '(', ')', '\n', '\\', '\r', '\0',
    ]) {
        return Decision::deny("brokkr gate: one granted program per call, no shell operators");
    }
    if grants.iter().any(|grant| matches_prefix(grant, &command)) {
        Decision::Allow {
            reason: "granted terminal command",
        }
    } else {
        Decision::deny("brokkr gate: terminal command is outside the granted prefixes")
    }
}

/// Match literal words with the shell's horizontal separators. Characters
/// that change a prefix's interpretation cannot match a validated grant.
fn matches_prefix(grant: &str, command: &str) -> bool {
    let mut words = command.split([' ', '\t']).filter(|word| !word.is_empty());
    valid_grant(grant) && grant.split(' ').all(|word| words.next() == Some(word))
}

pub(super) fn valid_grant(grant: &str) -> bool {
    grant.split(' ').all(|word| {
        word.starts_with(|c: char| c.is_ascii_alphanumeric())
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

pub(super) fn config(executable: &str, grants: &[&str]) -> String {
    let words = [executable, "driver", super::PROVIDER, "--", MODE]
        .into_iter()
        .chain(grants.iter().copied())
        .map(crate::adapters::escapes::shell_word)
        .collect::<Vec<_>>()
        .join(" ");
    let command = serde_json::to_string(&words).expect("a shell command serializes");
    format!(
        "[[hooks.{EVENT_NAME}]]\nhooks = [{{type = \"command\", command = {command}, timeout = 10, failClosed = true}}]\n"
    )
}

#[cfg(test)]
mod tests;
