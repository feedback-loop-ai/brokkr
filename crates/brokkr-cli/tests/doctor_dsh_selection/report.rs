//! Helpers for extracting and checking the `dsh:` row in `brokkr doctor` output.

/// Shared row suffix for a readable DSH composite whose binary answered with no
/// readable version token (#1240).
pub(super) const DSH_NO_VERSION_TAIL: &str =
    "(no declared wrapper_digest) · no version could be read from the binary's answer";

/// The body after a `dsh:` row's status prefix (`ok`, `warn`, or `MISSING`).
pub(super) fn dsh_body(line: &str) -> Option<&str> {
    ["ok       dsh: ", "warn     dsh: ", "MISSING  dsh: "]
        .into_iter()
        .find_map(|prefix| line.strip_prefix(prefix))
}

/// The report's `dsh` line, whichever status it carries.
pub(super) fn dsh_line(stdout: &str) -> String {
    stdout
        .lines()
        .find(|line| dsh_body(line).is_some())
        .unwrap_or_else(|| panic!("a dsh line in the report:\n{stdout}"))
        .to_string()
}

/// Whether `line` is a `dsh:` row (under any status prefix) whose version
/// display is `version` followed by ` · serves`.
pub(super) fn dsh_serves(line: &str, version: &str) -> bool {
    dsh_body(line).is_some_and(|body| body.starts_with(&format!("{version} · serves")))
}

#[test]
fn dsh_row_helpers_match_ok_warn_and_missing_prefixes() {
    let ok = "ok       dsh: 0.2.1-rc.2 · serves flash (m)";
    let warn = format!(
        "warn     dsh: /usr/bin/node · serves flash (m) · composite abc plugin def {DSH_NO_VERSION_TAIL}"
    );
    let missing = "MISSING  dsh: brokkr 1.0.0 · serves flash (m) · observed 1.0.0 differs from measured 0.1.5-rc.1, 0.2.1-rc.2 (different major version is not compatible)";

    assert_eq!(dsh_body("ok       claude: 2.1.316 · serves x"), None);
    assert_eq!(dsh_line(&format!("ok       git: 2.0\n{ok}\n")), ok);
    assert_eq!(dsh_line(&format!("ok       git: 2.0\n{warn}\n")), warn);
    assert_eq!(
        dsh_line(&format!("ok       git: 2.0\n{missing}\n")),
        missing
    );
    assert!(dsh_serves(ok, "0.2.1-rc.2"));
    assert!(dsh_serves(&warn, "/usr/bin/node"));
    assert!(dsh_serves(missing, "brokkr 1.0.0"));
    assert!(warn.ends_with(DSH_NO_VERSION_TAIL));
}
