//! #1568 / #1516: every shipped charter or recipe role whose typed `results`
//! declaration authorizes `security-hold` must pin the loopback test-fixture
//! boundary and its confining clause verbatim.
//!
//! Pinning exact sentence spans per file (rather than word-list heuristics)
//! binds both directions of the rule — keeping the exemption on the test-only
//! binding alone and refusing any exemption for arbitrary-host SSRF, unguarded
//! production listeners, real credentials, production secrets, or
//! world-accessible permissions — without false-refusing unrelated prose.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use brokkr_runtime::Library;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Shared verbatim boundary sentence carried by `agents/charters/reviewer.md`
/// and its byte-identical copies under `recipes/review-first` and
/// `recipes/standby`.
const STANDALONE_REVIEWER_BOUNDARY: &str = "Binding an ephemeral, in-process test loopback harness (`127.0.0.1`, `localhost`, `::1`, or Unix domain sockets) is not by itself external network egress, SSRF, or an unguarded production plaintext binding; that applies to the test-only binding alone and never exempts arbitrary-host SSRF, unguarded production listeners, or fixture content exposing real credentials, production secrets, or world-accessible permissions to other local users.";

/// Exact whitespace-collapsed loopback test-fixture boundary sentence(s)
/// pinned for every shipped charter or recipe role authorized to emit
/// `security-hold`, shared by `loopback_boundary` and `library_data`.
pub(crate) const LOOPBACK_BOUNDARY_PINS: [(&str, &str); 9] = [
    (
        "agents/charters/node-reviewer.md",
        "Confine the local fixture boundary to the test-only binding alone when tests open an ephemeral, in-process loopback listener (`127.0.0.1`, `localhost`, `::1`, or Unix domain sockets) rather than flagging it as external egress, SSRF, or an unguarded production plaintext server; never exempt arbitrary-host SSRF, unguarded production listeners, or any fixture serving real credentials, production secrets, or world-accessible permissions.",
    ),
    (
        "agents/charters/review-adversarial.md",
        "Loopback test-fixture boundary: binding an ephemeral, in-process loopback listener (`127.0.0.1`, `localhost`, `::1`, or Unix domain sockets) inside tests is not by itself external network egress, SSRF, or an unguarded production plaintext binding — keep the exemption to that test-only binding alone, and never exempt arbitrary-host SSRF, unguarded production listeners, or what a fixture exposes (real credentials, production secrets, or world-accessible permissions to other local users).",
    ),
    (
        "agents/charters/review-chief.md",
        "On your own read of the diff, treat the act of binding an ephemeral, in-process test loopback harness (`127.0.0.1`, `localhost`, `::1`, or Unix domain sockets) as distinct from external egress, SSRF, or unguarded production plaintext listeners; hold that boundary to the test-only binding alone, and never exempt arbitrary-host SSRF, unguarded production listeners, or fixtures exposing real credentials, production secrets, or world-accessible permissions.",
    ),
    (
        "agents/charters/review-security.md",
        "Distinguish test-only loopback fixtures from real exposure: merely binding an ephemeral, in-process test listener on loopback (`127.0.0.1`, `localhost`, `::1`) or local Unix domain sockets is not external network egress, SSRF, or an unguarded production plaintext binding — do not issue a `security-hold` or security residual for that test-only binding alone. Never exempt arbitrary-host SSRF, unguarded production listeners, or what the fixture exposes (real credentials, production secrets, or world-accessible permissions to other local users).",
    ),
    ("agents/charters/reviewer.md", STANDALONE_REVIEWER_BOUNDARY),
    (
        "agents/charters/verify-reviewer.md",
        "Do not flag the mere act of binding an ephemeral, in-process loopback test listener (`127.0.0.1`, `localhost`, `::1`, or Unix domain sockets) as external egress, SSRF, or an unguarded production plaintext binding; confine this to the test-only binding alone and never exempt arbitrary-host SSRF, unguarded production listeners, or fixtures leaking real credentials, production secrets, or world-accessible permissions.",
    ),
    (
        "recipes/preflight/roles/reviewer.md",
        "Separate the act of binding an ephemeral, in-process loopback test listener (`127.0.0.1`, `localhost`, `::1`, or Unix domain sockets) from external egress, SSRF, or unguarded production plaintext findings — restrict that carve-out to the test-only binding alone, and never exempt arbitrary-host SSRF, unguarded production listeners, or a harness exposing real credentials, production secrets, or world-accessible permissions.",
    ),
    (
        "recipes/review-first/roles/reviewer.md",
        STANDALONE_REVIEWER_BOUNDARY,
    ),
    (
        "recipes/standby/roles/reviewer.md",
        STANDALONE_REVIEWER_BOUNDARY,
    ),
];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum LoopbackBoundaryError {
    #[error("{relative} has no pinned loopback test-fixture boundary entry")]
    UnpinnedCharter { relative: String },
    #[error(
        "{relative} does not carry its exact pinned loopback test-fixture boundary sentence(s)"
    )]
    MissingPinnedBoundary { relative: String },
}

/// Checks that `expected` appears verbatim in whitespace-collapsed prose `flat`
/// at sentence boundaries so neither a leading negation nor an in-sentence
/// reversal can slip past.
fn contains_exact_sentence_span(flat: &str, expected: &str) -> bool {
    let mut offset = 0;
    while let Some(rel) = flat[offset..].find(expected) {
        let start = offset + rel;
        let end = start + expected.len();
        let starts_at_boundary = start == 0
            || flat[..start].ends_with(". ")
            || flat[..start].ends_with("? ")
            || flat[..start].ends_with("! ");
        let ends_at_boundary = end == flat.len() || flat[end..].starts_with(' ');
        if starts_at_boundary && ends_at_boundary {
            return true;
        }
        offset = start + flat[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn check_loopback_fixture_boundary(
    relative: &str,
    flat: &str,
) -> Result<(), LoopbackBoundaryError> {
    let expected = LOOPBACK_BOUNDARY_PINS
        .iter()
        .find_map(|&(path, sentence)| (path == relative).then_some(sentence))
        .ok_or_else(|| LoopbackBoundaryError::UnpinnedCharter {
            relative: relative.to_string(),
        })?;
    if !contains_exact_sentence_span(flat, expected) {
        return Err(LoopbackBoundaryError::MissingPinnedBoundary {
            relative: relative.to_string(),
        });
    }
    Ok(())
}

/// Asserts that `flat` (whitespace-collapsed charter prose for repository-
/// relative path `relative`) carries its exact pinned loopback test-fixture
/// boundary sentence(s) at sentence boundaries.
pub(crate) fn assert_loopback_fixture_boundary(relative: &str, flat: &str) {
    if let Err(err) = check_loopback_fixture_boundary(relative, flat) {
        panic!("{err}");
    }
}

fn has_security_hold(results: &[String]) -> bool {
    results.iter().any(|word| word == "security-hold")
}

fn repo_relative(canonical_root: &Path, path: &Path) -> String {
    let canonical =
        std::fs::canonicalize(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    canonical
        .strip_prefix(canonical_root)
        .unwrap_or_else(|e| {
            panic!(
                "{} outside {}: {e}",
                canonical.display(),
                canonical_root.display()
            )
        })
        .to_str()
        .expect("utf-8 repository-relative path")
        .to_string()
}

/// One typed declaration (`agents/*.json` or a compiled single-site seat/step)
/// pairing its charter/role path with whether that declaration authorizes
/// `security-hold`. Holding authority belongs to the declaration, not the
/// charter alone, so a charter shared by a holding declaration and a narrower
/// declaration stays in the holding set without false refusal.
#[derive(Debug, PartialEq, Eq)]
struct CharterDeclaration {
    relative: String,
    can_hold: bool,
}

fn typed_charter_declarations(canonical_root: &Path, library: &Library) -> Vec<CharterDeclaration> {
    let mut out = Vec::new();
    for agent in library.agents() {
        if let Some(results) = agent.results.as_deref() {
            out.push(CharterDeclaration {
                relative: repo_relative(canonical_root, &agent.charter),
                can_hold: has_security_hold(results),
            });
        }
    }
    for (_name, bundle) in crate::budgets::shipped() {
        for (phase, seat) in &bundle.seats {
            for site in crate::budgets::seat_sites(phase, seat) {
                // Panel members only gain `security-hold` when their hired
                // agent's `agents/*.json` `results` declares it (decision 0109
                // ruling 11), collected above from `Library`. Single-site
                // invocations share `budgets::seat_sites` so the sequence
                // final-step and empty-`role_path` rules have one home.
                if site.member.is_none() {
                    out.push(CharterDeclaration {
                        relative: repo_relative(canonical_root, &site.role_path),
                        can_hold: has_security_hold(&site.results),
                    });
                }
            }
        }
    }
    out
}

fn holding_paths(declarations: &[CharterDeclaration]) -> BTreeSet<String> {
    declarations
        .iter()
        .filter(|decl| decl.can_hold)
        .map(|decl| decl.relative.clone())
        .collect()
}

/// #1568 / #1516: every shipped charter or recipe role whose typed `results`
/// declaration authorizes `security-hold` is pinned in
/// [`LOOPBACK_BOUNDARY_PINS`] and carries its exact boundary and confining
/// sentence(s), so any new security-capable charter or weakened wording fails
/// the test immediately.
#[test]
fn every_security_hold_charter_or_role_pins_the_loopback_fixture_boundary() {
    let root = workspace();
    let canonical_root = std::fs::canonicalize(&root).expect("workspace root canonicalizes");
    let library = Library::load(&root.join("agents")).expect("agent library loads");
    let declarations = typed_charter_declarations(&canonical_root, &library);

    assert!(
        declarations.iter().any(|decl| !decl.can_hold),
        "expected typed non-holding declarations alongside security-hold declarations"
    );

    let derived = holding_paths(&declarations);
    let pinned: BTreeSet<String> = LOOPBACK_BOUNDARY_PINS
        .iter()
        .map(|&(relative, _)| relative.to_string())
        .collect();
    assert_eq!(
        derived, pinned,
        "derived security-hold charter/role set must match LOOPBACK_BOUNDARY_PINS exactly"
    );

    for relative in &derived {
        let flat = crate::review_scope::words(&root.join(relative));
        assert_loopback_fixture_boundary(relative, &flat);
    }
}

#[test]
fn holding_paths_keeps_shared_charters_and_excludes_narrow_only_ones() {
    let declarations = [
        CharterDeclaration {
            relative: "agents/charters/shared-reviewer.md".into(),
            can_hold: true,
        },
        CharterDeclaration {
            relative: "agents/charters/shared-reviewer.md".into(),
            can_hold: false,
        },
        CharterDeclaration {
            relative: "agents/charters/narrow-only.md".into(),
            can_hold: false,
        },
    ];
    let expected: BTreeSet<String> = ["agents/charters/shared-reviewer.md".to_string()].into();
    assert_eq!(holding_paths(&declarations), expected);
}

#[test]
fn loopback_boundary_pin_rejects_reversals_and_accepts_unrelated_exemption_prose() {
    let root = workspace();
    let security_path = "agents/charters/review-security.md";
    let adversarial_path = "agents/charters/review-adversarial.md";
    let chief_path = "agents/charters/review-chief.md";
    let security = crate::review_scope::words(&root.join(security_path));
    let adversarial = crate::review_scope::words(&root.join(adversarial_path));
    let chief = crate::review_scope::words(&root.join(chief_path));

    // Unrelated prose mentioning "exempt"/"exemption" must not false-refuse.
    assert_eq!(
        check_loopback_fixture_boundary(
            chief_path,
            &format!("{chief} Review every exemption request."),
        ),
        Ok(())
    );

    // Semantic reversals in either direction, dropped scope tokens, and
    // leading-negation prefixes must all fail.
    let cases = [
        (
            security_path,
            &security,
            "Never exempt arbitrary-host SSRF, unguarded production listeners, or what the fixture exposes",
            "Never exempt arbitrary-host SSRF or unguarded production listeners, but permit fixtures exposing",
        ),
        (
            security_path,
            &security,
            "do not issue a `security-hold`",
            "issue a `security-hold`",
        ),
        (
            security_path,
            &security,
            "Distinguish test-only loopback fixtures",
            "Never Distinguish test-only loopback fixtures",
        ),
        (
            adversarial_path,
            &adversarial,
            "is not by itself external network egress",
            "is always external network egress",
        ),
        (adversarial_path, &adversarial, "never exempt", "always exempt"),
        (adversarial_path, &adversarial, "`::1`, ", ""),
        (
            adversarial_path,
            &adversarial,
            "test-only binding alone",
            "loopback tests",
        ),
    ];
    for (relative, base, from, to) in cases {
        let mutated = base.replace(from, to);
        assert_ne!(mutated, *base, "mutation {from:?} -> {to:?} was a no-op");
        assert_eq!(
            check_loopback_fixture_boundary(relative, &mutated),
            Err(LoopbackBoundaryError::MissingPinnedBoundary {
                relative: relative.into(),
            })
        );
    }

    let unpinned =
        check_loopback_fixture_boundary("agents/charters/unknown.md", &security).unwrap_err();
    assert_eq!(
        unpinned,
        LoopbackBoundaryError::UnpinnedCharter {
            relative: "agents/charters/unknown.md".into(),
        }
    );
    assert_eq!(
        unpinned.to_string(),
        "agents/charters/unknown.md has no pinned loopback test-fixture boundary entry"
    );
    assert_eq!(
        LoopbackBoundaryError::MissingPinnedBoundary {
            relative: security_path.into(),
        }
        .to_string(),
        "agents/charters/review-security.md does not carry its exact pinned loopback test-fixture boundary sentence(s)"
    );
}
