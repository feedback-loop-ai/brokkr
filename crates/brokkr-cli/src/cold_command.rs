//! The built-in drivers' own reading of one adapter-level cold command
//! (design D8), which `Authority::assess` is handed, so the engine's crate
//! runs no driver (decision 0129 ruling 8).

use brokkr_protocol::adapters::{
    claude_command, codex_command, dsh_cold_command, lanetally_command, AdapterKind,
};
use serde_json::Value;

/// The overlay and prompt an adapter-level DSH command names: every DSH
/// command carries both, and the final check reads each only as the
/// argument it is, so neither is staged or written.
const OVERLAY: &str = "/adapter-plan/overlay.json";
const PROMPT: &str = "adapter-plan";

/// A kind with no reading of its own refuses: nothing is admitted unread.
const UNREAD: &str = "no driver reads an adapter-level cold command of this kind, so its plan is \
                      not reported as admitted (decision 0129 ruling 8)";

/// The driver of `kind`'s reading of the cold command an adapter-level plan
/// serves, from the engine's `extras`, `workdir` and sealed `input`. Each
/// reading composes, builds and checks the command as its launch does and
/// spawns nothing. DSH and LaneTally commands are judged by the readings
/// their launches' own final validation exports (operator ruling of
/// 2026-09-30, unit 22-fix-b): a DSH command names an overlay and a prompt
/// it never stages.
pub(crate) fn check(
    kind: AdapterKind,
    extras: &[String],
    workdir: &str,
    input: &Value,
) -> Result<(), String> {
    match kind {
        AdapterKind::Claude => claude_command("claude", extras, None, input),
        AdapterKind::Lanetally => lanetally_command("lanetally", extras, None, input),
        AdapterKind::Codex => codex_command("codex", extras, workdir, None, input),
        AdapterKind::Dsh => dsh_cold_command("dsh", extras, workdir, OVERLAY, PROMPT, input),
        AdapterKind::Qoder | AdapterKind::Agy | AdapterKind::Exec => Err(UNREAD.to_string()),
    }
    .map(drop)
}

#[cfg(test)]
mod tests;
