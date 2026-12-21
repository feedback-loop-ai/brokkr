//! Rebuild the serving argv for the final native-controls check.

use super::{claude_serving, dsh_command};
use crate::adapter_data::ServingShape;

/// The complete serving command one built-in driver spawns for a composed
/// launch and the engine's serving choices (rebuild unit 13-fix-c, R4),
/// built by the builders the drivers themselves call — [`super::claude_serving`],
/// [`crate::drivers::codex::codex_cold`] and [`crate::drivers::codex::codex_rejoin`], [`dsh_command`] and
/// the prompt it ends with — so the command [`super::check_final`] rebuilds is the
/// command the driver spawns. `Err` is the fixed reason no command is
/// served: a choice the harness's shape has no place for, or the token a
/// rejoin is declined by.
///
/// The harness is its [`ServingShape`], so a harness no driver builds a
/// command for has no value to ask with (operator ruling of 2026-09-30,
/// unit 26c). A claude command is built from the whole composition, its
/// managed part behind its extras as [`super::check_final`] reads it: the claude
/// composition leaves that part empty, and one that did not would depart
/// from the command the driver spawned.
pub(crate) fn serving_command(
    shape: ServingShape,
    serving: &crate::native_controls::Serving<'_>,
    composed: &crate::native_controls::Composed,
    boxed_hands: Option<std::ops::Range<usize>>,
) -> Result<Vec<String>, crate::native_controls::RebuildRefusal> {
    use crate::native_controls::RebuildRefusal;
    let program = serving.program;
    let dsh_only =
        serving.overlay.is_some() || serving.stream.is_some() || serving.prompt.is_some();
    match shape {
        ServingShape::Claude | ServingShape::Codex if dsh_only => {
            Err(RebuildRefusal::DshOnlyOnStdinHarness)
        }
        ServingShape::Claude => Ok(claude_serving(
            program,
            &[composed.extra.as_slice(), &composed.managed].concat(),
            serving.session,
        )),
        ServingShape::Codex => {
            crate::drivers::codex::rejoin::codex_serving_command(serving, composed, boxed_hands)
        }
        ServingShape::Dsh => dsh_serving_command(serving),
        ServingShape::Qoder => Err(RebuildRefusal::UnmodelledQoder),
        ServingShape::Opencode => Err(RebuildRefusal::UnmodelledOpencode),
        ServingShape::Agy => Err(RebuildRefusal::UnmodelledAgy),
        ServingShape::Pi => Err(RebuildRefusal::UnmodelledPi),
        ServingShape::Grok => Err(RebuildRefusal::UnmodelledGrok),
        ServingShape::Muse => Err(RebuildRefusal::UnmodelledMuse),
        ServingShape::Vibe => Err(RebuildRefusal::UnmodelledVibe),
    }
}

fn dsh_serving_command(
    serving: &crate::native_controls::Serving<'_>,
) -> Result<Vec<String>, crate::native_controls::RebuildRefusal> {
    use crate::native_controls::RebuildRefusal;
    let (Some(overlay), Some(prompt)) = (serving.overlay, serving.prompt) else {
        return Err(RebuildRefusal::DshMissingOverlayOrPrompt);
    };
    if serving.session.is_some() && serving.stream.is_none() {
        return Err(RebuildRefusal::DshRejoinWithoutStream);
    }
    let mut command = dsh_command(serving.program, overlay, serving.stream, serving.session);
    command.push(prompt.to_string());
    Ok(command)
}
