//! The final check of a complete serving command before its spawn, on the
//! drivers' side (decision 0132 ruling 8): the judgment of the command
//! against its sealed plan is `native_controls`', and the complete command
//! it is compared with is rebuilt by the drivers' own builder.

use super::serving_command;
use crate::drivers::codex::rejoin::BoxedHandsLayout;
use crate::native_controls::{judge_final_with, Controls, Dialect, Expected, Refusal, Serving};

/// A command whose capability state [`check_final`] proved equal to its
/// sealed plan's (rebuild unit 13; design D6). Its argv can be read or
/// taken whole and nothing else, so no argument is appended, removed or
/// edited between the check and the spawn that consumes it; an argv taken
/// out and changed is another command, which needs a check of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    argv: Vec<String>,
}

impl Checked {
    /// The checked command, its program first.
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The checked command, for the spawn that consumes it.
    pub fn into_argv(self) -> Vec<String> {
        self.argv
    }
}

/// The ONE pure check of a complete serving command before its spawn
/// (rebuild units 13, 13-fix and 13-fix-b; operator ruling 2 of 2026-09-23;
/// design D6). The checker keeps no rulebook of its own: the command is
/// judged against its sealed plan and the command its sealed inputs
/// recompose (`judge_final_with`), then compared token for token with the
/// complete serving command the driver's own builder
/// ([`serving_command`]) rebuilds from that composition: the executable,
/// the lead and its workdir, the Codex effort and rejoin transformations,
/// the session and the prompt as data. A success is the private [`Checked`]
/// value the spawn consumes; every departure refuses with a bounded cause
/// that echoes no value.
pub fn check_final(
    harness: &str,
    command: Vec<String>,
    controls: &Controls,
    expected: &Expected,
    dialect: Dialect<'_>,
    serving: Serving<'_>,
) -> Result<Checked, Refusal> {
    judge_final_with(
        harness,
        &command,
        controls,
        expected,
        dialect,
        serving,
        |shape, composed| {
            let boxed_hands = BoxedHandsLayout {
                stands: dialect.stands,
                hands_intent: expected.hands,
                has_boxed_hands: serving.hands.is_some(),
                hands_len: controls.provenance.hands,
                extra_len: composed.extra.len(),
                boundary_len: dialect.boundary.len(),
                mcp_len: serving.mcp.len(),
            }
            .range();
            serving_command(shape, &serving, composed, boxed_hands)
        },
    )?;
    Ok(Checked { argv: command })
}

#[cfg(test)]
mod tests;
