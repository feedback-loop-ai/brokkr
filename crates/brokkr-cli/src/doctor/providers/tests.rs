//! A provider's line for each thing its probe saw (#515), with the probe
//! injected so no test runs a tool.

use std::path::Path;

use brokkr_runtime::agents::Adapter;
use brokkr_runtime::{Adapters, Availability, Presence};

use super::*;
use crate::doctor::no_composite;

/// Where the issue's wrapper stands: a path, so it is where it was found.
const AT: &str = "/home/op/.local/bin/claude-lanetally";

/// The adapter file's own advice for a missing binary.
const HINT: &str = "expected at ~/.local/bin/claude-lanetally; set BROKKR_LANETALLY_BIN";

/// The shipped lanetally adapter, its binary at [`AT`] and its hint
/// [`HINT`].
fn lanetally() -> Adapter {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let adapters = Adapters::load(&root).unwrap();
    let mut adapter = (adapters.providers())
        .find(|adapter| adapter.provider == "lanetally")
        .expect("the shipped lanetally adapter")
        .clone();
    adapter.binary = AT.to_string();
    adapter.hint = Some(HINT.to_string());
    adapter
}

/// The line `probe` gives the lanetally provider, and what it recorded.
fn reported(probe: fn(&str) -> Probed) -> (String, Presence) {
    let adapter = lanetally();
    let mut report = Report {
        healthy: true,
        lines: Vec::new(),
    };
    let mut availability = Availability::unspecified();
    probe_provider(
        &mut report,
        &mut availability,
        &adapter,
        probe,
        no_composite,
    );
    (report.render(), availability.presence("lanetally"))
}

/// An injected probe, with the words its line says after the binary.
type Arm = (fn(&str) -> Probed, String);

/// Each probe that saw no version. The first is the issue's own wrapper.
fn unanswered() -> [Arm; 8] {
    let found = format!("found at '{AT}', and its version probe");
    [
        (
            |_| Probed::Exited {
                ended: Ended::Code(1),
                said: "REFUSE: UNSTAMPED repo (no settings)".into(),
            },
            format!("{found} exited 1: REFUSE: UNSTAMPED repo (no settings)"),
        ),
        (
            |_| Probed::Exited {
                ended: Ended::Code(1),
                said: String::new(),
            },
            format!("{found} exited 1"),
        ),
        (
            |_| Probed::Exited {
                ended: Ended::Signal(9),
                said: String::new(),
            },
            format!("{found} was ended by signal 9"),
        ),
        (|_| Probed::Silent, format!("{found} printed no version")),
        (
            |_| Probed::Unanswered,
            format!("{found} did not answer within 5 s"),
        ),
        (
            |_| Probed::Unstarted("denied\u{1b}[2J".into()),
            format!("{found} could not start it: denied[2J"),
        ),
        (
            |_| Probed::NotAsked,
            "was not probed: doctor could not hold SIGCHLD at its default".into(),
        ),
        (
            |_| Probed::NotFound,
            format!("not found — seats resolving to this provider will fail to spawn ({HINT})"),
        ),
    ]
}

#[test]
fn each_unanswered_probe_has_its_own_line_and_leaves_the_provider_unavailable() {
    let serves = serves(&lanetally());
    for (probe, words) in unanswered() {
        let expected = format!("warn     lanetally: binary '{AT}' {words} · {serves}");
        assert_eq!(reported(probe), (expected, Presence::Unavailable));
    }
}

#[test]
fn only_a_binary_not_found_carries_the_hint_and_the_spawn_failure() {
    for (probe, _) in unanswered() {
        let (line, _) = reported(probe);
        let missing = probe(AT) == Probed::NotFound;
        assert_eq!(line.contains(HINT), missing, "{line}");
        assert_eq!(line.contains("will fail to spawn"), missing, "{line}");
    }
}

#[test]
fn an_answered_probe_is_the_providers_version_and_available() {
    let serves = serves(&lanetally());
    let expected = format!("ok       lanetally: lanetally 0.3 · {serves}");
    let answered = reported(|_| Probed::Answered("lanetally 0.3".into()));
    assert_eq!(answered, (expected, Presence::Available));
}

/// The file `execvp` runs: the first of the name with an execute bit, a
/// path as itself, and nothing where no file of the name runs.
#[test]
fn a_binary_is_found_where_execvp_would_run_it() {
    let dir = tempfile::tempdir().unwrap();
    let (plain, runs) = (dir.path().join("plain"), dir.path().join("runs"));
    for (at, mode) in [(&plain, 0o644), (&runs, 0o755)] {
        std::fs::create_dir(at).unwrap();
        std::fs::write(at.join("tool"), "").unwrap();
        std::fs::set_permissions(at.join("tool"), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let search = std::env::join_paths([&plain, &runs]).unwrap();
    assert_eq!(found_at("tool", Some(&search)), Some(runs.join("tool")));
    assert_eq!(found_at("tool", Some(plain.as_os_str())), None);
    assert_eq!(found_at(AT, None), Some(AT.into()));
    let words = found("tool", Some(plain.as_os_str()), Probed::Silent);
    let expected = "found on PATH, and its version probe printed no version";
    assert_eq!(words.as_deref(), Some(expected));
}
