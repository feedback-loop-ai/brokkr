//! The grammar's own readings below the final check, moved back from the
//! drivers' isolation suite when the drivers became a crate of their own
//! (decision 0132 slice 2B): they read nothing of a driver.

use super::*;
use crate::native_controls::read::{read_state, Unread};
use grammar::{Bound, ManagedPatternRefusal, SettingRefusal, Unisolated};

/// The paths every fixture command is bound to.
const BOUND: Bound<'static> = Bound {
    workdir: "/w",
    store: Some("/store"),
};

/// R2 of U9c1's second review (decision 0071 ruling 8): what a command's
/// state cannot be read for is typed, each variant read at its argument
/// and its words written out by hand once; an isolation fault keeps its
/// own words.
#[test]
fn each_unread_state_is_a_typed_fault_in_its_own_words() {
    let enable = Unisolated::Enabled(5);
    for (harness, options, fault, words) in [
        (
            "codex",
            argv(&["--sandbox", "nowhere"]),
            Unread::Classless("--sandbox", 5),
            "carries '--sandbox' (argument 5), whose value names no sandbox class: read-only, \
             workspace-write or danger-full-access",
        ),
        (
            "codex",
            argv(&["-s", "read-only", "-c", "sandbox_mode=\"read-only\""]),
            Unread::Reclassed(7),
            "expresses the sandbox class a second time (argument 7)",
        ),
        (
            "codex",
            argv(&["-c", "unassigned"]),
            Unread::Unbounded(5, SettingRefusal::NotAssignment),
            "carries '--config' (argument 5), whose value is not a KEY=VALUE configuration \
             assignment",
        ),
        (
            "codex",
            argv(&["-c", "sandbox_mode=\"nowhere\""]),
            Unread::Unestablished(5, "sandbox_mode"),
            "carries '--config' (argument 5) into the 'sandbox_mode' configuration in a spelling \
             or with a value whose meaning is not established, so it is read as neither ON nor OFF",
        ),
        ("codex", argv(&["--enable", "apps"]), enable.into(), ""),
        (
            "claude",
            argv(&["--session-id", "session-1"]),
            Unread::Selector("--session-id", 1),
            "carries '--session-id' (argument 1), a session selector other than a rejoin's",
        ),
        (
            "claude",
            argv(&["--allowedTools", "Read,,Edit"]),
            Unread::Listed("--allowedTools", 1, ManagedPatternRefusal::EmptyPattern),
            "carries '--allowedTools' (argument 1), whose value joins an empty pattern: a \
             doubled, leading or trailing separator",
        ),
        (
            "claude",
            argv(&["--allowedTools", "1Read"]),
            Unread::Listed("--allowedTools", 1, ManagedPatternRefusal::InvalidName),
            "carries '--allowedTools' (argument 1), whose value names a tool that is not a plain \
             name of ASCII letters, digits and '_' leading with a letter, within 128 bytes",
        ),
    ] {
        // Codex's options follow its cold lead; Claude's stand alone.
        let command = if harness == "codex" {
            [argv(&["exec", "--json", "-C", "/w"]), options.clone()].concat()
        } else {
            options.clone()
        };
        let parsed = grammar::parse_final(harness, &command).expect("modelled");
        let read = read_state(&parsed.expect("placed").command, BOUND);
        assert_eq!(read.map(|_| ()), Err(fault), "{options:?}");
        let words = if words.is_empty() {
            enable.to_string()
        } else {
            words.to_string()
        };
        assert_eq!(fault.to_string(), words);
    }
}

/// The feature-toggle shorthand builds what `--enable` and `--disable`
/// are: one value, split or equals-joined, repeatable, and a control of the
/// power it names. The tables call it only in constant evaluation, so this
/// is its one run.
#[test]
fn the_feature_shorthand_builds_a_repeatable_control_of_its_power() {
    use grammar::{feature, Arity, Power};
    let toggle = feature("--w", Power::Mcp);
    assert_eq!(toggle.canonical, "--w");
    assert!(toggle.aliases.is_empty());
    assert_eq!(toggle.arity, Arity::One);
    assert!(toggle.equals && !toggle.attached && toggle.repeat);
    assert_eq!(toggle.effect, Effect::Control(Power::Mcp));
}
