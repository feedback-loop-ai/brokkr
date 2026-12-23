//! A harness's stderr evidence shared by the Qoder (#1178) and Antigravity
//! (#1200) drivers. The escape-sequence primitive it reads through lives in
//! `secret`, below the adapters (decision 0132, slice one), and is
//! re-exported here for the drivers.

use crate::secret;

pub(crate) use crate::secret::without_ansi;

/// A harness's raw stderr as evidence, masked through the seat's bindings.
pub(crate) fn plain_evidence(raw: &[u8], bindings: &[secret::BoundSecret]) -> String {
    secret::BoundSecret::mask_ansi_evidence(raw, bindings)
}

/// `word` as one shell word: single-quoted, each `'` closed, escaped and
/// reopened.
pub(crate) fn shell_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
const EVIDENCE_CASES: [(&str, &str); 4] = [
    ("bloom\u{1b}[31mpond", "bloom\u{1b}[31mpond"),
    (
        "bloom\u{1b}]0;window\u{7}pond",
        "bloom\u{1b}]0;window\u{7}pond",
    ),
    ("bloompond", "bloom\u{1b}[31mpond"),
    ("bloompond", "bloompond"),
];

#[cfg(test)]
pub(super) fn assert_stderr_evidence(
    name: &str,
    evidence: impl Fn(&str, &[secret::BoundSecret]) -> String,
) {
    let partial_escapes = [
        ("ABCDEFGH", "\x1bABCDEFGH"),
        ("12345678abcdefgh", "\x1b[12345678abcdefgh"),
        ("[31mSECRETVALUE", "\x1b[31mSECRETVALUE"),
        ("sk-abcd1234", "\x1b[sk-abcd1234"),
        ("ABCD5678wxyz", "\x1bABCD5678wxyz"),
        ("ab\x1b[31mc", "ab\x1b[31mc"),
        (
            "window-title\x07SENSITIVE",
            "\x1b]window-title\x07SENSITIVE",
        ),
        ("ABCDEFGH", "\x1bQUJDREVGR0g="),
    ];
    for (value, written) in EVIDENCE_CASES.into_iter().chain(partial_escapes) {
        let bindings = [evidence_binding(name, value.as_bytes())];
        assert_eq!(
            evidence(&format!("diagnostic: {written}\n"), &bindings),
            format!("diagnostic: [secret:{name}]\n"),
            "{value:?} written as {written:?}"
        );
    }

    let short = [
        evidence_binding(name, b"ABC"),
        evidence_binding("ANSI", b"xy\x1b[0mz"),
    ];
    assert_eq!(
        evidence("diagnostic: ABC \x1bABC xyz\n", &short),
        format!("diagnostic: [secret:{name}] [secret:{name}] xyz\n")
    );

    let overlapping = [
        evidence_binding(name, b"ABCDEFGH"),
        evidence_binding("OVERLAP", b"EFGHIJKL"),
        evidence_binding("ADJACENT", b"QRSTUVWX"),
    ];
    assert_eq!(
        evidence(
            "\x1b]ABCDEFGH\x07diagnostic: \x1bABCDEFGH\x1b[0mIJKLQR\x1b[0mSTUVWX \
             / QR\x1b[0mSTUVWX\x1bABCDEFGH / EFGH\x1b[0mIJKL\n",
            &overlapping,
        ),
        format!("diagnostic: [secret:{name}] / [secret:ADJACENT] / [secret:OVERLAP]\n")
    );

    let tied = [
        evidence_binding(name, b"ABCDEFGH"),
        evidence_binding("VISIBLE", b"BCDEFGH"),
    ];
    assert_eq!(
        evidence("diagnostic: \x1bABCDEFGH\n", &tied),
        "diagnostic: [secret:VISIBLE]\n"
    );
}

/// Bind directly from a handwritten store, including values too short
/// for the operator's set command and values that are not UTF-8.
#[cfg(test)]
pub(super) fn evidence_binding(name: &str, value: &[u8]) -> secret::BoundSecret {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("secrets.env");
    std::fs::write(&store, [name.as_bytes(), b"=", value, b"\n"].concat()).unwrap();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut bindings = secret::resolve_bindings(&store, &[name.to_string()]).unwrap();
    bindings.pop().unwrap()
}
