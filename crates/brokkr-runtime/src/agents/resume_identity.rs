//! Whose behaviour a resume shape's assessment describes (decision 0056
//! ruling 5).

use serde_json::{json, Value};

/// Whose behaviour the assessment describes. Two explicit forms, and the
/// second exists because an honest `unmeasured` declaration has to be
/// WRITABLE before anything is measured: a shape whose CLI or wrapper
/// nobody has identified yet says so, with its reason, rather than
/// inventing a version or being omitted.
///
/// Only `Measured` can support enablement, which is what leaves the
/// per-invocation version check a pinned version to compare the observed
/// one against wherever resume is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeIdentity {
    Measured {
        /// The CLI or wrapper version the assessment was measured on.
        version: String,
        /// The installed version it is claimed to apply to. Where the
        /// two differ, a NEW, never-supported shape must not be
        /// `supported`: its measurement does not transfer. A shape main
        /// already ships is preserved across that drift — the operator's
        /// 2026-09-15 ruling, “keep decision 0030's rejoin live, do not
        /// regress codex” — with every observed/origin identity,
        /// boundary, hands and accounting check still binding (proposed
        /// decision 0056 ruling 5).
        applies_to: String,
        /// The optional declared composite identity for a provider whose
        /// runner is a composed set of packages rather than a single
        /// binary (design D6). 64 lowercase hex, checked at load; absent
        /// for every provider whose identity is the version alone.
        wrapper_digest: Option<String>,
        /// Whether later releases of `applies_to`'s major version may rejoin
        /// without a measurement of their own (decision 0056 addendum of
        /// 2026-12-23). The rule is `ResumePin`'s.
        semver_compatible: bool,
    },
    Unknown {
        reason: String,
    },
}

impl ResumeIdentity {
    pub(super) fn value(&self) -> Value {
        match self {
            ResumeIdentity::Measured {
                version,
                applies_to,
                wrapper_digest,
                semver_compatible,
            } => {
                let mut object = json!({"version": version, "applies_to": applies_to});
                if let Some(digest) = wrapper_digest {
                    object["wrapper_digest"] = Value::String(digest.clone());
                }
                if *semver_compatible {
                    object["semver_compatible"] = Value::Bool(true);
                }
                object
            }
            ResumeIdentity::Unknown { reason } => json!({"unknown": reason}),
        }
    }

    pub(super) fn is_measured(&self) -> bool {
        matches!(self, ResumeIdentity::Measured { .. })
    }
}
