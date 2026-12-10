//! Decision 0113 ruling 6 through the binary: the flat spellings 0.16 to
//! 0.18 kept as hidden aliases are gone. Each is refused as clap refuses
//! any verb it does not know, with the usage exit, nothing on stdout and
//! no note naming a new spelling, and `help` names none of them either.

/// Each root that moved under a family, by the old name it no longer
/// answers to (the decision's table).
const OLD: [&str; 30] = [
    "inspect",
    "seats",
    "transcript",
    "compare",
    "replay",
    "rerun",
    "conclude",
    "operator",
    "muninn",
    "export",
    "import",
    "verify-run",
    "backup",
    "restore",
    "anchor",
    "keep-refs",
    "evidence",
    "recipes",
    "agents",
    "compile",
    "dispatch",
    "sweep",
    "analytics",
    "graph",
    "costs",
    "ledger",
    "realms",
    "secrets",
    "probe",
    "ui",
];

#[test]
fn every_old_flat_spelling_is_refused_as_a_verb_brokkr_does_not_know() {
    let dir = tempfile::tempdir().unwrap();
    for old in OLD {
        for argv in [[old, "--help"], ["help", old]] {
            let out = crate::built::brokkr(argv)
                .current_dir(dir.path())
                .output()
                .expect("brokkr starts");
            assert_eq!(out.status.code(), Some(2), "{argv:?}: {out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "", "{argv:?}");
            let said = String::from_utf8_lossy(&out.stderr);
            let first = said.lines().next().unwrap_or_default();
            assert_eq!(
                first,
                format!("error: unrecognized subcommand '{old}'"),
                "{argv:?}: {said}"
            );
            assert!(!said.contains("is now 'brokkr"), "{argv:?}: {said}");
        }
    }
}
