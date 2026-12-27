//! One provider's `brokkr doctor` line (#288): what [`super::probe_providers`]
//! observes of each provider an adapter file declares, the line it prints,
//! and the availability fact it records.

use brokkr_runtime::agents::Adapter;
use brokkr_runtime::{Availability, Presence};

use super::version::{Ended, Probe, Probed, VersionAnswer, VERSION_BOUND};
use super::{safe, CompositeProbe, Observed, Report};
use crate::render::Safe;

mod version_check;
use version_check::{
    check_measured_versions, downgrade_blank_answer, model_cli_floor_warnings, VersionRow,
};

/// Probe one provider and report its line: its version where the probe
/// answered, why it was not probed where selection refused, what its
/// binary did where it was found and did not answer (#515), and the
/// binary it could not find otherwise.
pub(super) fn probe_provider(
    report: &mut Report,
    availability: &mut Availability,
    adapter: &Adapter,
    probe: fn(&str) -> Probe,
    composite: CompositeProbe,
) {
    let serves = serves(adapter);
    // DSH resolves its own executable through the adapter seam, so
    // its version and its composite describe one installation; every
    // other provider keeps the declared name and the bare probe.
    let (observed, seen) = match adapter.provider.as_str() {
        "dsh" => (composite(adapter, probe), None),
        _ => {
            let (observed, seen) = observe_binary(adapter, probe);
            (observed, Some(seen))
        }
    };
    // A binary that answered with no line is there and ran: it stays
    // available, as before #515, and only its words changed.
    let silent = seen.as_ref().is_some_and(|it| it.probed == Probed::Silent);
    let presence = match silent {
        true => Presence::Available,
        false => Presence::Unavailable,
    };
    let found = seen.and_then(found);
    match (&observed.version, found) {
        (Some(version), _) => {
            availability.record(&adapter.provider, Presence::Available);
            emit_answered(report, adapter, version, &serves, &observed);
        }
        // Selected, and deliberately NOT probed: the refusal that
        // stopped the probe rides in the suffix. It is not a missing
        // binary, and saying so would send an operator holding a
        // malformed pnpm lock to reinstall an executable that is
        // there; nothing is recorded about an availability that was
        // never asked.
        (None, _) if !observed.suffix.is_empty() => {
            let binary = Safe::new(&observed.binary).as_str().to_string();
            report.warn(
                &adapter.provider,
                format!(
                    "binary '{binary}' selected and not probed · {serves} · {}",
                    observed.suffix
                ),
            );
        }
        // Found, and no version: what it did, and neither the hint nor
        // the spawn failure, since the binary is there (#515). Only a
        // silent one is available.
        (None, Some(found)) => {
            availability.record(&adapter.provider, presence);
            let binary = safe(&observed.binary);
            report.warn(
                &adapter.provider,
                format!("binary '{binary}' {found} · {serves}"),
            );
        }
        (None, None) => {
            availability.record(&adapter.provider, Presence::Unavailable);
            report_not_found(report, adapter, observed, &serves);
        }
    }
}

/// Probe a non-dsh provider binary. A provider whose adapter declares no
/// measured shapes keeps its pre-#1240 [`Probed::Silent`] classification for a
/// blank first line unless it declares model `min_cli_version` floors and a
/// later line carries a readable version token (proposed decision 0185).
fn observe_binary(adapter: &Adapter, probe: fn(&str) -> Probe) -> (Observed, Probe) {
    let mut seen = probe(&adapter.binary);
    if matches!(
        &seen.probed,
        Probed::Answered(answer)
            if answer.display.is_empty()
                && downgrade_blank_answer(adapter, answer.token.is_some())
    ) {
        seen.probed = Probed::Silent;
    }
    let observed = Observed {
        binary: adapter.binary.clone(),
        version: seen.probed.clone().answer(),
        warning: false,
        suffix: String::new(),
        cause: None,
    };
    (observed, seen)
}

/// Format the pre-version-clause body of an answered provider row:
/// `[<shown> · ]<serves>[ · <suffix>]`. When the first line is blank, fall back
/// to the parsed token; when neither exists, omit the empty display slot so no
/// row prints a leading ` · `.
fn row_base(version: &VersionAnswer, serves: &str, suffix: &str) -> String {
    let shown = match version.display.is_empty() {
        false => Some(version.display.as_str()),
        true => version.token.as_deref(),
    };
    let head = match shown {
        Some(shown) => format!("{shown} · {serves}"),
        None => serves.to_string(),
    };
    match suffix.is_empty() {
        true => head,
        false => format!("{head} · {suffix}"),
    }
}

/// Emit one answered provider row, comparing its observed version token
/// against any `measured_on.version` shapes the adapter declares (#1240).
fn emit_answered(
    report: &mut Report,
    adapter: &Adapter,
    version: &VersionAnswer,
    serves: &str,
    observed: &Observed,
) {
    let base = row_base(version, serves, &observed.suffix);
    match check_measured_versions(adapter, version.token.as_deref()) {
        VersionRow::Unchanged if observed.warning => report.warn(&adapter.provider, base),
        VersionRow::Unchanged => report.ok(&adapter.provider, base),
        VersionRow::Warn(clause) => report.warn(&adapter.provider, format!("{base} · {clause}")),
        VersionRow::Missing(clause) => {
            report.missing(&adapter.provider, format!("{base} · {clause}"))
        }
    }
    for warning in model_cli_floor_warnings(adapter, version.token.as_deref()) {
        report.warn(&adapter.provider, warning);
    }
}

/// What a binary did where it is there and gave no version, in the words
/// its line prints after its name; `None` where it answered or was not
/// found. The path is the file the probe spawned, through `Safe`.
fn found(Probe { probed, at }: Probe) -> Option<String> {
    let at = || match &at {
        Some(path) => format!("found at '{}'", safe(&path.display().to_string())),
        None => "found on PATH".to_string(),
    };
    let probe = "and its version probe";
    let words = match probed {
        Probed::Answered(_) | Probed::NotFound => return None,
        Probed::NotAsked => {
            "was not probed: doctor could not hold SIGCHLD at its default".to_string()
        }
        Probed::Exited { ended, said } => format!("{}, {probe} {}", at(), exited(ended, &said)),
        Probed::Silent => format!("{}, {probe} printed no version", at()),
        Probed::Unanswered => format!(
            "{}, {probe} did not answer within {} s",
            at(),
            VERSION_BOUND.as_secs()
        ),
        Probed::Unstarted(error) => {
            format!("{}, {probe} could not start it: {}", at(), safe(&error))
        }
    };
    Some(words)
}

/// How a probe that failed ended, with what it said; `said` is through
/// `Safe` already.
fn exited(ended: Ended, said: &str) -> String {
    let ended = match ended {
        Ended::Code(code) => format!("exited {code}"),
        Ended::Signal(signal) => format!("was ended by signal {signal}"),
    };
    match said.is_empty() {
        true => ended,
        false => format!("{ended}: {said}"),
    }
}

/// What a provider serves: each alias with the model id it resolves to
/// (#1204). The id is adapter-file text bound for a terminal, so it goes
/// through `Safe` as the binary name does; parentheses, because the agent
/// line's " → " already means its fallback chain.
fn serves(adapter: &Adapter) -> String {
    let models: Vec<String> = adapter
        .models
        .iter()
        .map(|(alias, id)| format!("{alias} ({})", safe(id)))
        .collect();
    match models.is_empty() {
        true => "serves no abstract model yet".to_string(),
        false => format!("serves {}", models.join(", ")),
    }
}

/// One `info` line per alias the adapter maps to a different id than
/// this release's `init` writes for it (#1204): pinning an older model
/// can be deliberate, so it is information, and doctor never edits the
/// file (decision 0012). A provider `init` does not scaffold, or an alias
/// its scaffold does not define, has nothing to compare with.
pub(super) fn report_scaffold_drift(report: &mut Report, adapter: &Adapter) {
    let Some(scaffold) = crate::init::scaffold_models(&adapter.provider) else {
        return;
    };
    for (alias, id) in &adapter.models {
        if let Some(written) = scaffold.get(alias).filter(|written| *written != id) {
            report.info(
                &adapter.provider,
                format!(
                    "{alias} maps to {}; this release's init writes {}",
                    safe(id),
                    safe(written)
                ),
            );
        }
    }
}

/// The line for a provider whose binary was not found, with the cause
/// selection gave and the operator's hint.
fn report_not_found(report: &mut Report, adapter: &Adapter, observed: Observed, serves: &str) {
    // The advice, where the operator wrote one, comes from
    // the adapter file: it belongs beside the binary name,
    // not in a Rust constant that needs a release to fix.
    let hint = match &adapter.hint {
        Some(hint) => format!(" ({hint})"),
        None => String::new(),
    };
    // The binary is an operator's override or a seam's
    // selection and the cause came from a filesystem lookup:
    // neither is output doctor authored, so both go through
    // `Safe` at this, their only interpolation. Rendered raw,
    // a nonexistent override carrying a newline and a
    // clear-screen sequence reached the terminal verbatim
    // (security hold 2026-09-20, S2).
    let binary = Safe::new(&observed.binary).as_str().to_string();
    let cause = match observed.cause {
        Some(cause) => format!(": {}", Safe::new(&cause).as_str()),
        None => String::new(),
    };
    report.warn(
        &adapter.provider,
        format!(
            "binary '{binary}' not found{cause} — seats resolving to this \
             provider will fail to spawn{hint} · {serves}"
        ),
    );
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) mod version_tests;
