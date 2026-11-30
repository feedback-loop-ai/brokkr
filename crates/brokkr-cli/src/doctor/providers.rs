//! One provider's `brokkr doctor` line (#288): what [`super::probe_providers`]
//! observes of each provider an adapter file declares, the line it prints,
//! and the availability fact it records.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_runtime::agents::Adapter;
use brokkr_runtime::{Availability, Presence};

use super::version::{Ended, Probed, VERSION_BOUND};
use super::{safe, CompositeProbe, Observed, Report};
use crate::render::Safe;

/// Probe one provider and report its line: its version where the probe
/// answered, why it was not probed where selection refused, what its
/// binary did where it was found and did not answer (#515), and the
/// binary it could not find otherwise.
pub(super) fn probe_provider(
    report: &mut Report,
    availability: &mut Availability,
    adapter: &Adapter,
    probe: fn(&str) -> Probed,
    composite: CompositeProbe,
) {
    let serves = serves(adapter);
    // DSH resolves its own executable through the adapter seam, so
    // its version and its composite describe one installation; every
    // other provider keeps the declared name and the bare probe.
    let (observed, probed) = match adapter.provider.as_str() {
        "dsh" => (composite(adapter, probe), None),
        _ => {
            let probed = probe(&adapter.binary);
            let observed = Observed {
                binary: adapter.binary.clone(),
                // Only an answer with a line is a version here, so a
                // binary that printed none is reported as such.
                version: probed.clone().answer(),
                warning: false,
                suffix: String::new(),
                cause: None,
            };
            (observed, Some(probed))
        }
    };
    let path = std::env::var_os("PATH");
    let found = probed.and_then(|probed| found(&adapter.binary, path.as_deref(), probed));
    match (&observed.version, found) {
        (Some(version), _) => {
            availability.record(&adapter.provider, Presence::Available);
            let detail = match observed.suffix.is_empty() {
                true => format!("{version} · {serves}"),
                false => format!("{version} · {serves} · {}", observed.suffix),
            };
            if observed.warning {
                report.warn(&adapter.provider, detail);
            } else {
                report.ok(&adapter.provider, detail);
            }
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
        // the spawn failure, since the binary is there (#515).
        (None, Some(found)) => {
            availability.record(&adapter.provider, Presence::Unavailable);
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

/// What `binary` did where it is there and gave no version, in the words
/// its line prints after its name; `None` where it answered or was not
/// found. The path is where `search` puts it, through `Safe`.
fn found(binary: &str, search: Option<&OsStr>, probed: Probed) -> Option<String> {
    let at = || match found_at(binary, search) {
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

/// The file `execvp` runs for `binary`: the binary itself when it names a
/// path, and otherwise the first regular file of that name on `search`
/// with an execute bit. `boundary::on_path` asks no execute bit, so the
/// bit is asked here.
fn found_at(binary: &str, search: Option<&OsStr>) -> Option<PathBuf> {
    if binary.contains('/') {
        return Some(PathBuf::from(binary));
    }
    std::env::split_paths(search?)
        .map(|dir| dir.join(binary))
        .find(|candidate| executable(candidate))
}

/// A regular file, after links, with an execute bit.
fn executable(candidate: &Path) -> bool {
    let metadata = std::fs::metadata(candidate);
    metadata.is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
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
