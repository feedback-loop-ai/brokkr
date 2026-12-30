use super::*;

/// `codex exec` takes no effort FLAG: the level is a configuration key
/// (`model_reasoning_effort`, verified against codex-cli 0.153.0, whose
/// own error names the vocabulary), and `-c key=value` is the channel
/// for one. So the adapter data says `effort_flag: "--effort"` — the
/// pinning grammar every provider shares, and decision 0035's own
/// spelling — and this driver is where `--effort <level>` becomes the
/// override codex actually reads. The pair is the analogue of the dsh
/// arm's `--model` → overlay translation, for the same reason.
pub(crate) fn codex_effort_config(effort: &str) -> String {
    format!("model_reasoning_effort=\"{effort}\"")
}

/// The seat's pinned effort, taken out of its own passthrough. Shared,
/// because `--effort <level>` is the pinning grammar every provider's
/// adapter data declares (decision 0035 ruling 5) while only one built-in
/// takes it as a flag under that name: `claude --effort <level>` is
/// native (verified against the installed CLI, which names its levels
/// low, medium, high, xhigh, max), so the claude arm passes the pin
/// straight through and never calls this. The arms whose harness spells
/// it differently split it out here first.
///
/// A flag with nothing after it, or a level that is not one bounded
/// word, stays in the argv, so the harness refuses it loudly rather
/// than this adapter dropping a pin in silence.
pub(crate) fn split_effort(extra: &[String]) -> (Option<String>, Vec<String>) {
    split_effort_as("codex", extra)
}

/// [`split_effort`] under `harness`'s grammar: DSH reads its own.
pub(crate) fn split_effort_as(harness: &str, extra: &[String]) -> (Option<String>, Vec<String>) {
    let (effort, kept) = effort_split_as(harness, extra);
    (effort.map(|(level, _)| level), picked(extra, &kept))
}

/// The seat's argv as its harness's grammar places it (rebuild unit 13;
/// design D6): the ONE parse the selector, extraction and resume readers
/// below share, so a value such as the word `resume` after `--image` is
/// never re-read as an option or a subcommand. `None` where the argv does
/// not parse whole — a by-hand driver's option the grammar does not model,
/// a dangling value or a doubled option — and there no token can be told
/// from a value, so each reader keeps its conservative reading by
/// spelling, which only refuses or declines. An engine launch parses every
/// origin and refuses what does not parse before it composes (decision
/// 0066 ruling 6).
pub(crate) fn placed(
    harness: &str,
    argv: &[String],
) -> Option<crate::native_controls::grammar::Command> {
    crate::native_controls::grammar::parse(harness, argv).and_then(Result::ok)
}

/// Whether `node` carries its value attached to a short option, `-nVALUE`,
/// rather than split or after `=`. The readers before rebuild unit 13 read
/// no attached spelling as a class or an admitted flag, and eligibility
/// stays exactly theirs.
pub(crate) fn attached(argv: &[String], node: &crate::native_controls::grammar::Node) -> bool {
    node.joined && !argv[node.at].starts_with(&format!("{}=", node.spelling))
}

/// [`split_effort`] by position: the level with the index of the part that
/// carried it, and the indices of the parts that pass through, so the
/// final judgment can name the origin of every part it reads (rebuild unit
/// 5d-fix-c2).
pub(super) fn effort_split(extra: &[String]) -> (Option<(String, usize)>, Vec<usize>) {
    effort_split_as("codex", extra)
}

/// [`effort_split`] under `harness`'s grammar. Where the argv parses, the
/// pin is its one `--effort` node, read as that node's value and never by
/// scanning for the spelling (rebuild unit 13).
fn effort_split_as(harness: &str, extra: &[String]) -> (Option<(String, usize)>, Vec<usize>) {
    if let Some(command) = placed(harness, extra) {
        let pin = command
            .nodes
            .iter()
            .filter(|node| node.name() == "--effort")
            .find_map(|node| effort_token(&node.values[0]).map(|level| (level, node)));
        let taken = pin
            .as_ref()
            .map_or(0..0, |(_, node)| node.at..node.at + node.tokens);
        let kept = (0..extra.len()).filter(|at| !taken.contains(at)).collect();
        return (pin.map(|(level, node)| (level, node.at)), kept);
    }
    let mut effort = None;
    let mut kept = Vec::with_capacity(extra.len());
    let mut at = 0;
    while at < extra.len() {
        let part = &extra[at];
        // `--effort <level>` and `--effort=<level>`: the value is
        // whichever spelling carried it, and a bare `--effort` at the
        // end of the argv carries none. Only a value that arrived as its
        // OWN argv part is a second part; an `--effort=…` spelling
        // carries its level inside its one part.
        let (level, width) = match part.strip_prefix("--effort=") {
            Some(value) => (Some(value.to_string()), 1),
            None if part == "--effort" => match extra.get(at + 1) {
                Some(value) => (Some(value.clone()), 2),
                None => (None, 1),
            },
            None => (None, 1),
        };
        match level.as_deref().and_then(effort_token) {
            Some(level) if effort.is_none() => effort = Some((level, at)),
            _ => kept.extend(at..at + width),
        }
        at += width;
    }
    (effort, kept)
}

/// The parts of `argv` at `kept`, in order.
pub(super) fn picked(argv: &[String], kept: &[usize]) -> Vec<String> {
    kept.iter().map(|&at| argv[at].clone()).collect()
}

/// The seat's declared sandbox class, taken out of its own passthrough.
/// `codex exec resume` accepts neither `-C/--cd` nor `-s/--sandbox`
/// (verified: `codex exec resume --help`, codex-cli 0.148.0), so the
/// class has to leave the argv here and go back in as
/// `-c sandbox_mode="<class>"`. A flag with nothing after it declares
/// nothing, and the resume refuses itself rather than inventing a class.
pub(crate) fn split_codex_sandbox(extra: &[String]) -> (Option<String>, Vec<String>) {
    let (class, kept) = sandbox_split(extra);
    (class, picked(extra, &kept))
}

/// [`split_codex_sandbox`] by position: the class, and the indices of the
/// parts that pass through (rebuild unit 5d-fix-c2). Where the argv parses,
/// the class is its one `--sandbox` node written `--sandbox CLASS`,
/// `--sandbox=CLASS` or `-s CLASS` (rebuild unit 13); a short `-s=CLASS` or
/// `-sCLASS` stays in the passthrough, as it always has.
pub(super) fn sandbox_split(extra: &[String]) -> (Option<String>, Vec<usize>) {
    if let Some(command) = placed("codex", extra) {
        let node = command.nodes.iter().find(|node| {
            node.name() == "--sandbox" && (!node.joined || node.spelling.starts_with("--"))
        });
        let taken = node.map_or(0..0, |node| node.at..node.at + node.tokens);
        let kept = (0..extra.len()).filter(|at| !taken.contains(at)).collect();
        return (node.map(|node| node.values[0].clone()), kept);
    }
    let mut class = None;
    let mut kept = Vec::with_capacity(extra.len());
    let mut at = 0;
    while at < extra.len() {
        let part = &extra[at];
        if let Some(value) = part.strip_prefix("--sandbox=") {
            class = Some(value.to_string());
        } else if part == "--sandbox" || part == "-s" {
            match extra.get(at + 1) {
                Some(value) => {
                    class = Some(value.clone());
                    at += 1;
                }
                None => kept.push(at),
            }
        } else {
            kept.push(at);
        }
        at += 1;
    }
    (class, kept)
}

/// What the engine's plan composes one provider's launch into: the seat's
/// argv with every consumed control folded in, and the managed argv that is
/// appended last (decision 0066 rulings 1 to 4). A driver run by hand
/// carries no plan, and its argv is the operator's own, untouched.
///
/// An engine launch is judged part by part: the provenance the engine
/// recorded must reassemble the argv actually handed over; the AUTHORED
/// part may not contend with a managed native control, nor configure a
/// capability server; and the plan must be ready for this provider and
/// carry only representations its launch consumes.
pub(crate) fn composed_launch(
    provider: &str,
    extra: &[String],
    input: &Value,
) -> Result<crate::native_controls::Composed, String> {
    compose_launch_parts(provider, extra, input).map(|(argv, _, _)| argv)
}

pub(crate) fn composed_launch_with_overlay(
    provider: &str,
    extra: &[String],
    input: &Value,
) -> Result<
    (
        crate::native_controls::Composed,
        Option<crate::native_controls::dsh::Web>,
    ),
    String,
> {
    compose_launch_parts(provider, extra, input).map(|(argv, web, _)| (argv, web))
}

pub(crate) fn composed_launch_with_controls(
    provider: &str,
    extra: &[String],
    input: &Value,
) -> Result<
    (
        crate::native_controls::Composed,
        Option<crate::native_controls::Controls>,
    ),
    String,
> {
    compose_launch_parts(provider, extra, input).map(|(argv, _, plan)| (argv, plan))
}

fn compose_launch_parts(
    provider: &str,
    extra: &[String],
    input: &Value,
) -> Result<
    (
        crate::native_controls::Composed,
        Option<crate::native_controls::dsh::Web>,
        Option<crate::native_controls::Controls>,
    ),
    String,
> {
    use crate::native_controls as controls;
    let Some(plan) = controls::managed(input).map_err(|refusal| refusal.to_string())? else {
        return Ok((
            controls::Composed {
                extra: extra.to_vec(),
                managed: Vec::new(),
            },
            None,
            None,
        ));
    };
    controls::verified_role(input).map_err(|refusal| refusal.to_string())?;
    let (authored, fragment) =
        controls::launch_arguments(input, extra).map_err(|refusal| refusal.to_string())?;
    // The authored part is parsed against the harness's grammar before it
    // is judged, at this boundary exactly as at compile: one parser, so a
    // spelling admitted here cannot be one the compiler read differently
    // (decision 0066 ruling 6).
    let conflict = controls::authored_conflict(provider, &authored, &plan.guards)
        .map_err(|refusal| refusal.at_launch(input))?;
    if let Some(conflict) = conflict {
        return Err(controls::conflict_refusal(input, &conflict));
    }
    let (composed, web) = controls::compose_launch(provider, &authored, &fragment, &plan)
        .map_err(|refusal| refusal.at_launch(input))?;
    Ok((composed, web, Some(plan)))
}
