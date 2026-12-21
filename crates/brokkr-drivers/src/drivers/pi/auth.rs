//! Stage pi's Ultra login in the private launch directory (decision 0166).

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;

use crate::adapters::mcp::UltraStageDir;
use crate::drivers::secret_mask::{sha256, StagedRead};
#[cfg(test)]
pub(super) use crate::drivers::ultra_json::RawJsonVisitor;
pub(super) use crate::drivers::ultra_json::SecretWalkError;
use crate::drivers::ultra_json::{
    recorded_entry_metadata, repeated_keys, safe_field_segment, walk_members, walk_value, RawJson,
    WalkLevel, WalkRules, WalkViolation,
};

use super::{AGENT_DIR_ENV, PI_ULTRA_ROUTE};

const FILE: &str = "auth.json";
const MASK_NAME: &str = "GOOGLE_AI_ULTRA_CREDENTIAL";
pub(super) const SIGN_IN: &str = "pi auth login google-ai-ultra";

/// Recorded public schema field names of pi 1.9's `google-ai-ultra` entry.
/// Any other JSON member name is redacted before reaching an error message so
/// initial validation (before a mask exists) never echoes raw sensitive keys.
const KNOWN_FIELDS: &[&str] = &[
    "type",
    "refresh",
    "access",
    "expires",
    "dpopKey",
    "dpopNonce",
    "kty",
    "crv",
    "x",
    "y",
    "d",
];

enum AuthDoc {
    SingleValid {
        entry: Vec<(String, RawJson)>,
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
    Invalid {
        error: StageError,
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
}

pub(super) struct StagedAuth {
    pub(super) path: PathBuf,
    pub(super) digest: [u8; 32],
    pub(super) secrets: Vec<(&'static str, Vec<u8>)>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StageError {
    #[error("not_logged_in: pi could not read a {PI_ULTRA_ROUTE} credential; run `{SIGN_IN}`")]
    SignIn,
    #[error(transparent)]
    Walk(#[from] SecretWalkError),
    #[error("could not write pi's private {PI_ULTRA_ROUTE} credential file: {}", .0.kind())]
    Write(#[source] io::Error),
}

fn walk_error(violation: WalkViolation) -> StageError {
    StageError::Walk(violation.into_error("pi", PI_ULTRA_ROUTE))
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(super) fn operator_file() -> Result<PathBuf, StageError> {
    let agent = match non_empty_env(AGENT_DIR_ENV) {
        Some(dir) => dir,
        None => non_empty_env("HOME")
            .ok_or(StageError::SignIn)?
            .join(".pi/agent"),
    };
    Ok(agent.join(FILE))
}

pub(super) fn stage(dir: &UltraStageDir) -> Result<StagedAuth, StageError> {
    let source = File::open(operator_file()?).map_err(|_| StageError::SignIn)?;
    let root: RawJson = serde_json::from_reader(source).map_err(|_| StageError::SignIn)?;
    let (entry, secrets) = match inspect_document(root, false) {
        AuthDoc::SingleValid { entry, secrets } => (entry, secrets),
        AuthDoc::Invalid { error, .. } => return Err(error),
    };
    let body = format!(
        r#"{{"{PI_ULTRA_ROUTE}":{}}}"#,
        RawJson::Object(entry).into_value()
    );
    let mut target = dir.create_private_file(FILE).map_err(StageError::Write)?;
    target
        .write_all(body.as_bytes())
        .map_err(StageError::Write)?;
    Ok(StagedAuth {
        path: dir.path().join(FILE),
        digest: sha256(body.as_bytes()),
        secrets,
    })
}

/// Re-read secret strings from a staged `auth.json` after an in-turn refresh.
/// Uses the same lossless decode, duplicate-member refusal, recursive walk,
/// recorded-type, length, and non-string rules as [`stage`], while always
/// collecting every string leaf reached even when a violation is present so
/// learning and refusing stay separate.
pub(super) fn read_refreshed_secrets(raw: &[u8]) -> StagedRead {
    let Ok(root) = serde_json::from_slice::<RawJson>(raw) else {
        return StagedRead::Unparseable;
    };
    match inspect_document(root, true) {
        AuthDoc::SingleValid { secrets, .. } => StagedRead::Valid(secrets),
        AuthDoc::Invalid { secrets, .. } => StagedRead::Invalid { secrets },
    }
}

/// Collect every string leaf reachable from the document. For an operator's
/// `auth.json` (`walk_extras` false) only the Ultra entries matter; for a
/// staged refresh (`walk_extras` true) every non-Ultra member is walked too
/// so a secret anywhere in a parseable document is either masked or refused,
/// never dropped or returned as unparseable.
fn inspect_document(root: RawJson, walk_extras: bool) -> AuthDoc {
    let members = match root {
        RawJson::Object(members) => members,
        other => {
            let mut secrets = Vec::new();
            let mut violation = None;
            walk_value(
                &WALK_RULES,
                PI_ULTRA_ROUTE,
                false,
                &other,
                &mut secrets,
                &mut violation,
                walk_error,
            );
            return AuthDoc::Invalid {
                error: StageError::SignIn,
                secrets,
            };
        }
    };
    let has_top_dup = !repeated_keys(&members).is_empty();
    let mut ultra_entries = Vec::new();
    let mut extras = Vec::new();
    for (key, value) in members {
        if key == PI_ULTRA_ROUTE {
            ultra_entries.push(value);
        } else if walk_extras {
            extras.push((key, value));
        }
    }
    if has_top_dup {
        let mut secrets = Vec::new();
        let mut violation = Some(walk_error(WalkViolation::DuplicateMember));
        collect_entries(ultra_entries, &mut secrets, &mut violation);
        collect_extras(extras, &mut secrets, &mut violation);
        return AuthDoc::Invalid {
            error: walk_error(WalkViolation::DuplicateMember),
            secrets,
        };
    }
    let Some(only) = ultra_entries.pop() else {
        let mut secrets = Vec::new();
        let mut violation = None;
        collect_extras(extras, &mut secrets, &mut violation);
        return AuthDoc::Invalid {
            error: StageError::SignIn,
            secrets,
        };
    };
    let mut secrets = Vec::new();
    let mut violation = None;
    let entry = match only {
        RawJson::Object(entry) => {
            walk_entry(&entry, true, &mut secrets, &mut violation);
            Some(entry)
        }
        other => {
            walk_value(
                &WALK_RULES,
                PI_ULTRA_ROUTE,
                false,
                &other,
                &mut secrets,
                &mut violation,
                walk_error,
            );
            None
        }
    };
    let has_extras = !extras.is_empty();
    collect_extras(extras, &mut secrets, &mut violation);
    if has_extras {
        violation.get_or_insert(StageError::SignIn);
    }
    let Some(entry) = entry else {
        return AuthDoc::Invalid {
            error: StageError::SignIn,
            secrets,
        };
    };
    match violation {
        Some(error) => AuthDoc::Invalid { error, secrets },
        None => AuthDoc::SingleValid { entry, secrets },
    }
}

fn collect_entries(
    entries: Vec<RawJson>,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    for entry in entries {
        match entry {
            RawJson::Object(fields) => walk_entry(&fields, false, secrets, violation),
            other => walk_value(
                &WALK_RULES,
                PI_ULTRA_ROUTE,
                false,
                &other,
                secrets,
                violation,
                walk_error,
            ),
        }
    }
}

fn collect_extras(
    extras: Vec<(String, RawJson)>,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    for (key, value) in extras {
        walk_value(
            &WALK_RULES,
            safe_field_segment(&key, KNOWN_FIELDS),
            false,
            &value,
            secrets,
            violation,
            walk_error,
        );
    }
}

/// Entry fields that the pi 1.9 Ultra record shows are non-secret metadata
/// when carrying their recorded JSON type: `type` (string `"oauth"`) and
/// `expires` (numeric millisecond epoch).
fn is_recorded_entry_metadata(key: &str, value: &RawJson) -> bool {
    recorded_entry_metadata(key, value, &["type"])
}

fn is_recorded_dpop_metadata(key: &str, value: &RawJson) -> bool {
    matches!((key, value), ("kty" | "crv", RawJson::String(_)))
}

fn walk_entry(
    entries: &[(String, RawJson)],
    allow_metadata: bool,
    out: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    walk_members(
        &WALK_RULES,
        "",
        entries,
        WalkLevel {
            skip_entry_metadata: allow_metadata,
            allow_dpop_at_level: allow_metadata,
        },
        out,
        violation,
        &walk_error,
    );
}

const WALK_RULES: WalkRules = WalkRules {
    mask_name: MASK_NAME,
    known_fields: KNOWN_FIELDS,
    dpop_metadata: is_recorded_dpop_metadata,
    entry_metadata: is_recorded_entry_metadata,
    metadata_container: None,
};
