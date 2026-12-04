//! Integration proof for decision 0009's `<engine> driver <kind> [--] ...`
//! convention through the built `brokkr` binary (#1481, #1540).
//!
//! Every spelling is checked side by side against `brokkr-protocol`'s
//! canonical parser (`DriverDispatch::parse` and `harness_arguments`) so the
//! CLI can never launch a built-in driver for an argv the engine reads as a
//! custom/raw command (notably `<engine> driver -- <kind> ...`).

use std::io::Write;
use std::process::{Output, Stdio};

use brokkr_protocol::adapter_data::DriverDispatch;
use brokkr_protocol::native_controls::harness_arguments;

const HELLO: &[u8] = b"{\"type\":\"hello\",\"proto\":\"forge-driver/v1\"}\n";

fn run_with_hello(args: &[&str]) -> Output {
    let mut child = crate::built::brokkr(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn built brokkr");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(HELLO);
    }
    child.wait_with_output().expect("wait on built brokkr")
}

fn full_argv(args: &[&str]) -> Vec<String> {
    std::iter::once("brokkr")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect()
}

/// Both `<engine> driver <kind> ...` and `<engine> driver <kind> -- ...`
/// parse identically and launch the built-in `exec` driver.
#[test]
fn built_in_driver_launches_for_both_escaped_and_unescaped_decision_0009_spellings() {
    for args in [
        &["driver", "exec", "true"][..],
        &["driver", "exec", "--", "true"],
    ] {
        let argv = full_argv(args);
        let expected_tail = vec!["true".to_owned()];
        assert_eq!(
            DriverDispatch::parse(&argv),
            DriverDispatch::Driver {
                kind: "exec",
                tail: expected_tail.as_slice(),
            },
            "{args:?}"
        );
        assert_eq!(
            harness_arguments(&argv),
            expected_tail.as_slice(),
            "{args:?}"
        );

        let out = run_with_hello(args);
        assert!(
            out.status.success(),
            "{args:?} failed: status={:?}, stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("\"type\":\"capabilities\""),
            "{args:?} did not answer driver hello: {stdout}"
        );
    }
}

fn assert_refused_raw(args: &[&str], expected_stderr: Option<&str>) {
    let argv = full_argv(args);
    assert_eq!(
        DriverDispatch::parse(&argv),
        DriverDispatch::Raw,
        "{args:?}"
    );
    assert_eq!(harness_arguments(&argv), argv.as_slice(), "{args:?}");

    let out = run_with_hello(args);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{args:?}: expected usage exit 2, stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.is_empty(),
        "{args:?} must never launch a driver: stdout={}",
        String::from_utf8_lossy(&out.stdout)
    );
    if let Some(needle) = expected_stderr {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(needle), "{args:?} stderr: {stderr}");
    }
}

/// The `#1481` divergence case (`<engine> driver -- <kind> ...`), option
/// tokens before `<kind>`, missing kind, unknown kind, and non-driver
/// commands agree across the canonical parser and the built binary: the CLI
/// never runs a built-in driver when `DriverDispatch::parse` returns `Raw`.
#[test]
fn built_binary_refuses_escape_before_kind_missing_kind_unknown_kind_and_non_driver_commands() {
    // `--` preceding `<kind>` must be refused by both parser (Raw) and CLI (exit 2, no driver).
    for args in [
        &["driver", "--", "exec", "true"][..],
        &["driver", "--", "claude", "--model", "opus"],
        &["driver", "--"],
    ] {
        assert_refused_raw(args, Some("unexpected '--' before <KIND>"));
    }

    // Option tokens before `<kind>` parse as Raw and are refused as usage errors (exit 2).
    for args in [
        &["driver", "--foo", "exec", "true"][..],
        &["driver", "-x"],
        &["driver", "-"],
    ] {
        assert_refused_raw(args, Some("before <KIND>"));
    }

    // Missing kind and non-driver commands parse as Raw and never launch a driver.
    for args in [&["driver"][..], &["--", "driver", "exec", "true"]] {
        assert_refused_raw(args, None);
    }

    // Unknown kind parses as Driver { kind: "unknown", .. } and is refused by setup::driver.
    for args in [
        &["driver", "unknown", "--", "--flag"][..],
        &["driver", "unknown", "--flag"],
    ] {
        let argv = full_argv(args);
        let expected_tail = vec!["--flag".to_owned()];
        assert_eq!(
            DriverDispatch::parse(&argv),
            DriverDispatch::Driver {
                kind: "unknown",
                tail: expected_tail.as_slice(),
            },
            "{args:?}"
        );
        assert_eq!(
            harness_arguments(&argv),
            expected_tail.as_slice(),
            "{args:?}"
        );

        let out = run_with_hello(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("unknown driver 'unknown'"), "{stderr}");
    }

    // `brokkr driver --help` and `-h` parse as Raw and print help (exit 0) without running a driver.
    for help_args in [&["driver", "--help"][..], &["driver", "-h"]] {
        let argv = full_argv(help_args);
        assert_eq!(DriverDispatch::parse(&argv), DriverDispatch::Raw);
        assert_eq!(harness_arguments(&argv), argv.as_slice());
        let help = run_with_hello(help_args);
        assert!(help.status.success(), "{help_args:?} must exit 0");
        let help_out = String::from_utf8_lossy(&help.stdout);
        assert!(help_out.contains("Usage: brokkr driver"), "{help_out}");
    }
}

/// Hostile control and format characters in a rejected `<kind>` token never
/// reach stderr raw from the built binary, and an empty `<kind>` pins its
/// exact refusal text.
#[test]
fn built_binary_escapes_control_characters_in_rejected_driver_kind_diagnostic() {
    assert_refused_raw(&["driver", ""], Some("<KIND> must not be empty"));

    let hostile = "--bad\rlabel\x1b[31m\u{202e}x";
    assert_refused_raw(
        &["driver", hostile],
        Some("unexpected argument '--bad\\rlabel\\u{1b}[31m\\u{202e}x' before <KIND>"),
    );

    let out = run_with_hello(&["driver", hostile]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(
        !out.stderr.contains(&b'\r') && !out.stderr.contains(&0x1b),
        "raw CR or ESC byte survived in stderr: {:?}",
        out.stderr
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains('\u{202e}'),
        "raw bidi override survived in stderr: {stderr:?}"
    );
}
