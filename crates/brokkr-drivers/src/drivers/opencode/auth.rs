//! OpenCode Ultra credential policy shared by launch and the seat-state service.

use std::ffi::OsString;
use std::path::PathBuf;

use brokkr_protocol::adapter_data::OPENCODE_ULTRA_ROUTE;
use serde_json::Value;

use crate::drivers::ultra_json::SecretWalkError;
use crate::drivers::ultra_json::{
    recorded_entry_metadata, walk_members, walk_value, RawJson, WalkLevel, WalkRules,
    WalkViolation, MIN_STAGED_SECRET_BYTES,
};

const MASK_NAME: &str = "GOOGLE_AI_PLAN_CREDENTIAL";
pub(crate) const SIGN_IN: &str = "opencode auth login google-ai-plan --standalone";

/// Recorded public schema field names of opencode 2.5+'s `google-ai-plan`
/// credential JSON. Any other member name is redacted before reaching an error
/// message so initial validation never echoes raw sensitive keys.
const KNOWN_FIELDS: &[&str] = &[
    "type",
    "methodID",
    "refresh",
    "access",
    "expires",
    "metadata",
    "email",
    "sub",
    "dpopKey",
    "dpopNonce",
    "kty",
    "crv",
    "x",
    "y",
    "d",
    "ext",
];

const WALK_RULES: WalkRules = WalkRules {
    mask_name: MASK_NAME,
    known_fields: KNOWN_FIELDS,
    dpop_metadata: is_recorded_dpop_metadata,
    entry_metadata: is_recorded_entry_metadata,
    metadata_container: Some("metadata"),
};

fn walk_error(violation: WalkViolation) -> StageError {
    StageError::Walk(violation.into_error("opencode", OPENCODE_ULTRA_ROUTE))
}

#[derive(Debug, thiserror::Error)]
pub enum StageError {
    #[error("opencode {OPENCODE_ULTRA_ROUTE} requires an OpenCode seat state service")]
    MissingService,
    #[error(
        "not_logged_in: opencode could not read a {OPENCODE_ULTRA_ROUTE} credential; run `{SIGN_IN}`"
    )]
    SignIn,
    #[error(
        "opencode's {OPENCODE_ULTRA_ROUTE} store contains multiple active credentials and cannot be safely staged"
    )]
    DuplicateCredential,
    #[error(transparent)]
    Walk(#[from] SecretWalkError),
    #[error("could not write opencode's private {OPENCODE_ULTRA_ROUTE} database: {0}")]
    Write(String),
}

pub(super) fn operator_db() -> Result<PathBuf, StageError> {
    operator_db_from(|name| std::env::var_os(name))
}

fn operator_db_from(read: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf, StageError> {
    let data = match read("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(
            read("HOME")
                .filter(|value| !value.is_empty())
                .ok_or(StageError::SignIn)?,
        )
        .join(".local/share"),
    };
    Ok(data.join("opencode/opencode.db"))
}

/// Include a credential label when it is long enough to mask safely.
pub fn push_label(label: Option<String>, secrets: &mut Vec<(&'static str, Vec<u8>)>) {
    if let Some(label) = label.filter(|label| label.len() >= MIN_STAGED_SECRET_BYTES) {
        secrets.push((MASK_NAME, label.into_bytes()));
    }
}

/// Even invalid JSON entries can carry strings that need masking.
pub enum CredentialCheck {
    Valid(Vec<(&'static str, Vec<u8>)>),
    Invalid {
        error: StageError,
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
    Unparseable,
}

/// Apply the same OAuth and masking rules on initial and refreshed rows.
pub fn check_credential_json(raw: &str) -> CredentialCheck {
    let doc: RawJson = match serde_json::from_str(raw) {
        Ok(doc) => doc,
        Err(_) => return CredentialCheck::Unparseable,
    };
    let entries = match doc {
        RawJson::Object(entries) => entries,
        other => {
            let mut secrets = Vec::new();
            let mut ignored = None;
            walk_value(
                &WALK_RULES,
                OPENCODE_ULTRA_ROUTE,
                false,
                &other,
                &mut secrets,
                &mut ignored,
                walk_error,
            );
            return CredentialCheck::Invalid {
                error: StageError::SignIn,
                secrets,
            };
        }
    };
    let mut secrets = Vec::new();
    let mut violation = None;
    walk_members(
        &WALK_RULES,
        "",
        &entries,
        WalkLevel {
            skip_entry_metadata: true,
            allow_dpop_at_level: true,
        },
        &mut secrets,
        &mut violation,
        &walk_error,
    );
    let error =
        violation.or_else(|| (!has_oauth_credential(&entries)).then_some(StageError::SignIn));
    match error {
        Some(error) => CredentialCheck::Invalid { error, secrets },
        None => CredentialCheck::Valid(secrets),
    }
}

/// The measured `google-ai-plan` row carries the OAuth discriminator
/// (`type: "oauth"`, `methodID: "google"`) and its refresh and access tokens.
/// A row with only metadata, a non-OAuth type or another method is a
/// malformed login and must not reach a launch.
fn has_oauth_credential(entries: &[(String, RawJson)]) -> bool {
    let string_field = |name: &str| {
        entries
            .iter()
            .any(|(key, value)| key == name && matches!(value, RawJson::String(_)))
    };
    string_field("refresh")
        && string_field("access")
        && entries.iter().any(|(key, value)| {
            key == "type" && matches!(value, RawJson::String(text) if text == "oauth")
        })
        && entries.iter().any(|(key, value)| {
            key == "methodID" && matches!(value, RawJson::String(text) if text == "google")
        })
}

fn is_recorded_entry_metadata(key: &str, value: &RawJson) -> bool {
    recorded_entry_metadata(key, value, &["type", "methodID"])
}

fn is_recorded_dpop_metadata(key: &str, value: &RawJson) -> bool {
    matches!(
        (key, value),
        ("kty" | "crv", RawJson::String(_)) | ("ext", RawJson::Scalar(Value::Bool(_)))
    )
}

#[cfg(test)]
pub(crate) mod tests;
