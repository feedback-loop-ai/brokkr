//! The model-facing result door and workspace guidance.

use serde_json::Value;

use super::{last_message_door, AdapterKind, HandsNotice, DEFAULT_WORKSPACE_TOOL};

/// The engine-supplied notice for this invocation, when the input carries
/// a valid one. Read only inside the boxed arm of [`paragraph`], so
/// an unboxed seat never consults it. The carrier is written by the engine
/// alone; an absent or malformed one supplies nothing.
fn applicable_notice(input: &Value) -> Option<HandsNotice> {
    input
        .get("hands_notice")
        .and_then(|value| HandsNotice::parse(value).ok())
}

/// The discovery paragraph (decision 0069): which tool is the
/// workspace, how to load it when the harness has deferred it, and that
/// the native writes the box refuses are refused by design.
fn discovery_paragraph(notice: &HandsNotice) -> String {
    format!(
        "\n\nYour workspace tool is `{workspace}`. If it is not listed, use `{discovery}` to \
         load it before doing workspace work. Native shell and apply_patch writes are refused \
         by design; this is not a blocker. Use the workspace tool for all workspace writes, \
         including the result file.",
        workspace = notice.workspace_tool(),
        discovery = notice.discovery_tool(),
    )
}

/// The hands paragraph a model-backed seat reads inside its result
/// contract (decision 0043; decision 0046 rulings 3 and 4). Keyed off
/// the input's `hands` marker and `boundary` word:
///
/// - `hands: boxed` — the workspace tool is the seat's write path into
///   the box, whatever the boxed word is. The tool is the one the
///   provider's notice declares, when one applies, or the default tool.
///   opencode uses its MCP name directly and needs no discovery;
/// - `boundary: harness` — the harness's own sandbox stands, no
///   workspace tool is served, and the result reaches the engine through
///   the door the input names: a file the seat writes, under whatever its
///   sandbox lets it write, or the seat's final message, which it captures;
/// - `boundary: open` — nothing of Brokkr's stands; the seat writes the
///   file;
/// - neither — no paragraph, as before the box existed.
pub(super) fn paragraph(input: &Value, kind: AdapterKind) -> String {
    let word = input.get("boundary").and_then(Value::as_str);
    if super::mcp::hands_are_boxed(input) {
        let (workspace, discovery) = boxed_tool(input, kind);
        return format!(
            "\n\nYour hands are boxed: write the worktree, and this result file, \
         through the `{workspace}` tool. Your \
         harness's own shell runs outside the box and cannot write here — a \
         file written through it never reaches the engine. Write the result \
         file with the workspace tool.{discovery}"
        );
    }
    match word {
        Some("harness") if last_message_door(input) => "\n\nYour hands stand under the \
         `harness` boundary: no workspace tool of Brokkr's is served, and you run under \
         your harness's own read-only sandbox. Your FINAL message must be exactly the \
         result object above and nothing else — the harness writes that message to the \
         result path, so you do not write the file yourself."
            .to_string(),
        Some("harness") => "\n\nYour hands stand under the `harness` boundary: no workspace \
         tool of Brokkr's is served, and you run under your harness's own sandbox, which \
         may let you write more than the result path above. Write that file yourself."
            .to_string(),
        Some("open") => "\n\nYour hands stand under the `open` boundary: nothing of \
         Brokkr's stands between you and the machine, and no workspace tool is served. \
         Write the result file yourself."
            .to_string(),
        _ => String::new(),
    }
}

fn boxed_tool(input: &Value, kind: AdapterKind) -> (String, String) {
    if kind == AdapterKind::Opencode {
        return (crate::drivers::opencode::workspace_tool(), String::new());
    }
    if kind == AdapterKind::Muse {
        return (crate::drivers::muse::workspace_tool(), String::new());
    }
    if kind == AdapterKind::Grok {
        let workspace = crate::drivers::grok::workspace_tool();
        let guidance = format!(
            "\n\nYour workspace tool is `{workspace}`. Use `search_tool` to find it and \
             `use_tool` with `tool_name` set to `{workspace}` for all workspace work, \
             including writing the result file."
        );
        return (workspace, guidance);
    }
    match applicable_notice(input) {
        Some(notice) => (
            notice.workspace_tool().to_owned(),
            discovery_paragraph(&notice),
        ),
        None => (DEFAULT_WORKSPACE_TOOL.into(), String::new()),
    }
}
