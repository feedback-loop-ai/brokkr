//! `launch_refusal.rs`'s own unit tests: each check of [`launch_setting`]
//! names its own variant, and every variant's `Display` is pinned once as
//! today's exact bytes (#353).

use super::LaunchSettingRefusal;
use crate::native_controls::grammar::launch_setting;

#[test]
fn each_launch_setting_check_refuses_in_its_own_variant() {
    assert_eq!(
        launch_setting("no-equals"),
        Err(LaunchSettingRefusal::NotAssignment)
    );
    assert_eq!(
        launch_setting("a..b=1"),
        Err(LaunchSettingRefusal::MalformedKey)
    );
    assert_eq!(
        launch_setting("web_search="),
        Err(LaunchSettingRefusal::NoValue)
    );
    assert_eq!(
        launch_setting(r#""web_search"="disabled""#),
        Err(LaunchSettingRefusal::NonCanonical)
    );
    assert_eq!(
        launch_setting(r#"web_search= "disabled""#),
        Err(LaunchSettingRefusal::NonCanonical)
    );
    assert_eq!(
        launch_setting(r#"mcp_servers.foo.command="x""#),
        Err(LaunchSettingRefusal::CapabilityTable {
            table: "mcp_servers"
        })
    );
    assert_eq!(
        launch_setting(r#"model="gpt-5""#),
        Err(LaunchSettingRefusal::UnknownKey)
    );
    assert_eq!(
        launch_setting(r#"web_search="live""#),
        Err(LaunchSettingRefusal::OutOfBounds { key: "web_search" })
    );
    assert_eq!(launch_setting(r#"web_search="disabled""#), Ok("web_search"));
}

#[test]
fn every_launch_setting_refusal_reads_as_it_always_has() {
    assert_eq!(
        LaunchSettingRefusal::NotAssignment.to_string(),
        "is not a KEY=VALUE configuration assignment"
    );
    assert_eq!(
        LaunchSettingRefusal::MalformedKey.to_string(),
        "assigns through a key the grammar cannot read: each dotted part is a bare name or a \
 quoted one without escapes, within 16 parts and 256 bytes"
    );
    assert_eq!(
        LaunchSettingRefusal::NoValue.to_string(),
        "assigns no value"
    );
    assert_eq!(
        LaunchSettingRefusal::NonCanonical.to_string(),
        "assigns through a key not spelled canonically: the harness splits an \
 assignment at its first '=', trims it and splits the key at every \
 '.', reading a quote or an escape as part of the name (codex-cli \
 rust-v0.154.0, codex-rs/utils/cli/src/config_override.rs and \
 codex-rs/config/src/overrides.rs), so only dot-separated bare names \
 of ASCII letters, digits, '_' and '-', with nothing around the '=', \
 are read as the key they spell"
    );
    assert_eq!(
        LaunchSettingRefusal::CapabilityTable {
            table: "mcp_servers"
        }
        .to_string(),
        "assigns into the 'mcp_servers' configuration, which is outside the closed set of \
 keys an inline Codex launch admits"
    );
    assert_eq!(
        LaunchSettingRefusal::UnknownKey.to_string(),
        "assigns a key outside the closed set an inline Codex launch admits"
    );
    assert_eq!(
        LaunchSettingRefusal::OutOfBounds { key: "web_search" }.to_string(),
        "assigns 'web_search' a value outside the bounded ones its declaration admits"
    );
}

#[test]
fn every_setting_refusal_variant_reads_as_it_always_has() {
    use super::SettingRefusal;
    for (refusal, expected) in [
 (
 SettingRefusal::NotAssignment,
 "is not a KEY=VALUE configuration assignment",
 ),
 (
 SettingRefusal::MalformedKey,
 "assigns through a key the grammar cannot read: each dotted part is a bare name or a quoted one without escapes, within 16 parts and 256 bytes",
 ),
 (SettingRefusal::NoValue, "assigns no value"),
 (
 SettingRefusal::Unclassified,
 "assigns a key no bounded meaning is modelled for, so it is refused rather than passed through as opaque configuration",
 ),
 (
 SettingRefusal::EffortOutOfBounds,
 "assigns 'model_reasoning_effort' a value outside its bounded levels (none, minimal, low, medium, high, xhigh, max)",
 ),
    ] {
 assert_eq!(refusal.to_string(), expected);
    }
}
