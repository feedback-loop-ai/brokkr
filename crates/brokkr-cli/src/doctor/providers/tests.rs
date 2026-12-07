//! A provider's line for each thing its probe saw (#515), with the probe
//! injected so no test runs a tool.

use std::ffi::OsStr;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_runtime::agents::Adapter;
use brokkr_runtime::{Adapters, Availability, Presence};

use super::*;
use crate::doctor::no_composite;
use crate::doctor::version::{candidates, tool_probed};
#[cfg(target_os = "linux")]
use crate::doctor::version::{probed_on, tests::planted};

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
fn reported(probe: fn(&str) -> Probe) -> (String, Presence) {
    reported_as(AT, probe)
}

/// [`reported`], with the adapter's binary `binary`.
fn reported_as(binary: &str, probe: fn(&str) -> Probe) -> (String, Presence) {
    let mut adapter = lanetally();
    adapter.binary = binary.to_string();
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

/// What a probe saw of the file at [`AT`], as the probe spawned it.
fn at(probed: Probed) -> Probe {
    let at = Some(AT.into());
    Probe { probed, at }
}

/// An injected probe, with the words its line says after the binary and
/// the presence it records.
type Arm = (fn(&str) -> Probe, String, Presence);

/// Each probe that saw no version. The first is the issue's own wrapper.
fn unanswered() -> [Arm; 8] {
    let found = format!("found at '{AT}', and its version probe");
    let unavailable = Presence::Unavailable;
    [
        (
            |_| {
                at(Probed::Exited {
                    ended: Ended::Code(1),
                    said: "REFUSE: UNSTAMPED repo (no settings)".into(),
                })
            },
            format!("{found} exited 1: REFUSE: UNSTAMPED repo (no settings)"),
            unavailable,
        ),
        (
            |_| {
                at(Probed::Exited {
                    ended: Ended::Code(1),
                    said: String::new(),
                })
            },
            format!("{found} exited 1"),
            unavailable,
        ),
        (
            |_| {
                at(Probed::Exited {
                    ended: Ended::Signal(9),
                    said: String::new(),
                })
            },
            format!("{found} was ended by signal 9"),
            unavailable,
        ),
        (
            |_| at(Probed::Silent),
            format!("{found} printed no version"),
            Presence::Available,
        ),
        (
            |_| at(Probed::Unanswered),
            format!("{found} did not answer within 5 s"),
            unavailable,
        ),
        (
            |_| at(Probed::Unstarted("denied\u{1b}[2J".into())),
            format!("{found} could not start it: denied[2J"),
            unavailable,
        ),
        (
            |_| at(Probed::NotAsked),
            "was not probed: doctor could not hold SIGCHLD at its default".into(),
            unavailable,
        ),
        (
            |_| at(Probed::NotFound),
            format!("not found — seats resolving to this provider will fail to spawn ({HINT})"),
            unavailable,
        ),
    ]
}

/// A binary that exited 0 and printed no line ran, so it stays available,
/// as it was before #515: only its words changed.
#[test]
fn each_unanswered_probe_has_its_own_line_and_only_a_silent_one_is_available() {
    let serves = serves(&lanetally());
    for (probe, words, presence) in unanswered() {
        let expected = format!("warn     lanetally: binary '{AT}' {words} · {serves}");
        assert_eq!(reported(probe), (expected, presence));
    }
}

/// The binary's name and the path it was found at are not doctor's: a
/// found line strips their escape and their newline.
#[test]
fn a_found_lines_binary_and_path_are_escaped() {
    let serves = serves(&lanetally());
    let (line, _) = reported_as("lane\u{1b}[2J\ntally", |_| Probed::Silent.into());
    let words = "found on PATH, and its version probe printed no version";
    let expected = format!("warn     lanetally: binary 'lane[2Jtally' {words} · {serves}");
    assert_eq!(line, expected);
    let expected = "found at '/b[2Jin/tool', and its version probe exited 1";
    let probed = Probed::Exited {
        ended: Ended::Code(1),
        said: String::new(),
    };
    let at = Some("/b\u{1b}[2J\nin/tool".into());
    assert_eq!(found(Probe { probed, at }).as_deref(), Some(expected));
}

#[test]
fn only_a_binary_not_found_carries_the_hint_and_the_spawn_failure() {
    for (probe, _, _) in unanswered() {
        let (line, _) = reported(probe);
        let missing = probe(AT).probed == Probed::NotFound;
        assert_eq!(line.contains(HINT), missing, "{line}");
        assert_eq!(line.contains("will fail to spawn"), missing, "{line}");
    }
}

#[test]
fn an_answered_probe_is_the_providers_version_and_available() {
    let serves = serves(&lanetally());
    let expected = format!(
        "warn     lanetally: lanetally 0.3 · {serves} · observed '0.3' cannot be compared with \
         measured 'unpublished: launcher sha256 \
         b886c95ab275956bfef3ba0d9e6c617ec0878abdbddbd7369d2fe27903205dfb running \
         session-wrapper.sh 4614bb7 sha256 \
         ecac09b98a39eeb618812e4d5838c35f0b9ed48482d345befed4f198fbc325d7 over claude 2.1.287', \
         'unpublished: launcher sha256 \
         b886c95ab275956bfef3ba0d9e6c617ec0878abdbddbd7369d2fe27903205dfb running \
         session-wrapper.sh 4614bb7 sha256 \
         ecac09b98a39eeb618812e4d5838c35f0b9ed48482d345befed4f198fbc325d7 over claude 2.1.308'"
    );
    let answered = reported(|_| Probed::Answered("lanetally 0.3".into()).into());
    assert_eq!(answered, (expected, Presence::Available));
}

/// The files `execvp` may run: those of the name with an execute bit, a
/// path searched for not at all, and none where no file of the name runs.
#[test]
fn a_binary_is_found_where_execvp_would_run_it() {
    let dir = tempfile::tempdir().unwrap();
    let [plain, runs] = tools(dir.path(), [("plain", 0o644), ("runs", 0o755)]);
    let search = std::env::join_paths([&plain, &runs]).unwrap();
    let found_at = |binary: &str, search: &OsStr| -> Vec<PathBuf> {
        candidates(binary, Some(search)).collect()
    };
    assert_eq!(found_at("tool", &search), [runs.join("tool")]);
    let none = Vec::<PathBuf>::new();
    assert_eq!(found_at("tool", plain.as_os_str()), none);
    let runs_at = runs.join("tool");
    assert_eq!(found_at(runs_at.to_str().unwrap(), &search), none);
    let words = found(Probed::Silent.into());
    let expected = "found on PATH, and its version probe printed no version";
    assert_eq!(words.as_deref(), Some(expected));
}

/// A binary configured under a file, whose spawn fails with ENOTDIR, is
/// not found and carries the hint (#515). Nothing is spawned, so the test
/// needs no PID namespace.
#[test]
fn a_binary_under_a_file_is_not_found_and_carries_the_hint() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let under = file.join("tool");
    let binary = under.to_str().unwrap();
    assert_eq!(tool_probed(binary).probed, Probed::NotFound);
    let words = format!("not found — seats resolving to this provider will fail to spawn ({HINT})");
    let serves = serves(&lanetally());
    let line = format!("warn     lanetally: binary '{binary}' {words} · {serves}");
    let reported = reported_as(binary, tool_probed);
    assert_eq!(reported, (line, Presence::Unavailable));
}

/// `execvp` goes past a file whose spawn fails with ENOENT, here a `#!`
/// naming no interpreter, so the probe does too, and its line names the
/// file it ran (#515). Where every file fails so, the first is named.
#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_spawn_finds_no_interpreter_is_passed_over_and_the_next_named() {
    let Some((dir, [a, b, c])) = walk_dirs([("a", 0o755), ("b", 0o755), ("c", 0o755)]) else {
        return;
    };
    for missing in [&a, &c] {
        planted(missing, "tool", &dir.path().join("absent"), "exit 0");
    }
    planted(&b, "tool", Path::new("/bin/sh"), "exit 1");
    let search = std::env::join_paths([&a, &b]).unwrap();
    let probe = probed_on("tool", Some(&search));
    let expected = format!(
        "found at '{}', and its version probe exited 1",
        b.join("tool").display()
    );
    assert_eq!(found(probe).as_deref(), Some(expected.as_str()));
    let probed = Probed::Unstarted("No such file or directory (os error 2)".into());
    let at = Some(a.join("tool"));
    let search = std::env::join_paths([&a, &c]).unwrap();
    assert_eq!(probed_on("tool", Some(&search)), Probe { probed, at });
}

/// `execvp` goes past a file whose exec is denied (EACCES), here a `#!`
/// naming an interpreter no one may execute, so the probe does too (#515).
/// Where every file fails, the first denied one is named with its error.
#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_exec_is_denied_is_passed_over_and_named_when_all_fail() {
    let runs = 0o755;
    let modes = [
        ("a", runs),
        ("b", runs),
        ("c", runs),
        ("d", runs),
        ("plain", 0o644),
    ];
    let Some((dir, [a, b, c, d, plain])) = walk_dirs(modes) else {
        return;
    };
    let walked = |dirs: &[&Path]| {
        let search = std::env::join_paths(dirs).unwrap();
        probed_on("tool", Some(&search))
    };
    let denied = plain.join("tool");
    planted(&a, "tool", &denied, "exit 0");
    planted(&b, "tool", Path::new("/bin/sh"), "exit 1");
    let ran = b.join("tool");
    let line = format!(
        "found at '{}', and its version probe exited 1",
        ran.display()
    );
    assert_eq!(found(walked(&[&a, &b])), Some(line));
    planted(&a, "tool", &dir.path().join("absent"), "exit 0");
    for denied_at in [&c, &d] {
        planted(denied_at, "tool", &denied, "exit 0");
    }
    let probed = Probed::Unstarted("Permission denied (os error 13)".into());
    let at = Some(c.join("tool"));
    let first_denied = Probe { probed, at };
    assert_eq!(walked(&[&a, &c]), first_denied);
    assert_eq!(walked(&[&a, &c, &d]), first_denied);
}

/// `execvpe`'s rule on `version.rs:274`, for an errno outside its six: a
/// file whose spawn fails so ends the walk there, here ETXTBSY because a
/// writer holds it open (#255), and the probe is that file's failure
/// (#515). The next file on the search is never spawned.
#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_spawn_fails_outside_the_passed_over_errors_ends_the_walk() {
    let Some((_dir, [a, b])) = walk_dirs([("a", 0o755), ("b", 0o755)]) else {
        return;
    };
    let busy = planted(&a, "tool", Path::new("/bin/sh"), "exit 0");
    planted(&b, "tool", Path::new("/bin/sh"), "exit 1");
    let writer = std::fs::OpenOptions::new().write(true).open(&busy).unwrap();
    let walked = probed_on("tool", Some(&std::env::join_paths([&a, &b]).unwrap()));
    let probed = Probed::Unstarted("Text file busy (os error 26)".into());
    let at = Some(busy);
    assert_eq!(walked, Probe { probed, at });
    drop(writer);
}

/// `execvp` skips a file whose only execute bit is someone else's, so the
/// path named is the next. Root may execute either, so it skips.
#[test]
fn a_binary_this_user_may_not_execute_is_passed_over() {
    if rustix::process::geteuid().is_root() {
        eprintln!("skipped: root may execute a file any execute bit allows");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let [others, owner] = tools(dir.path(), [("others", 0o601), ("owner", 0o755)]);
    let search = std::env::join_paths([&others, &owner]).unwrap();
    let first = candidates("tool", Some(&search)).next();
    assert_eq!(first, Some(owner.join("tool")));
}

/// The walk tests' opening: `None` where the test skips, rerun alone
/// ([`rerun_alone`](crate::doctor::hermetic_tests::rerun_alone)), and
/// otherwise the tempdir, which the caller keeps alive, with [`tools`]'
/// directories in it.
#[cfg(target_os = "linux")]
fn walk_dirs<const N: usize>(modes: [(&str, u32); N]) -> Option<(tempfile::TempDir, [PathBuf; N])> {
    if crate::doctor::hermetic_tests::rerun_alone(&[]) {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let dirs = tools(dir.path(), modes);
    Some((dir, dirs))
}

/// One directory under `root` per name, each holding an empty `tool` at
/// its mode.
fn tools<const N: usize>(root: &Path, modes: [(&str, u32); N]) -> [PathBuf; N] {
    modes.map(|(name, mode)| {
        let at = root.join(name);
        std::fs::create_dir(&at).unwrap();
        std::fs::write(at.join("tool"), "").unwrap();
        std::fs::set_permissions(at.join("tool"), Permissions::from_mode(mode)).unwrap();
        at
    })
}
