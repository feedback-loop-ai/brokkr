//! Stage Vibe's isolated home: only the measured credentials and config.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::drivers::ultra_json::RawJson;

use super::super::secret_mask::StagedRead;

pub(crate) type BoxedHands = (String, Vec<String>);

/// The only files copied from the operator's `~/.vibe` directory.
pub(crate) const CREDENTIAL_FILES: [&str; 3] = [
    "auth_mechanism.json",
    "oidc_tokens.json",
    "model_catalog_cache.json",
];
const CONFIG_FILE: &str = "config.toml";
const CREDENTIAL_LIMIT: u64 = 1024 * 1024;
pub(super) const OIDC_FILE: &str = "oidc_tokens.json";
const SECRET_NAME: &str = "VIBE_OIDC_TOKEN";
const CONFIG_DEFAULTS: [&str; 7] = [
    "enable_telemetry = false",
    "enable_auto_update = false",
    "enable_update_checks = false",
    "enable_otel = false",
    "enable_subagents = false",
    "enable_connectors = false",
    "enable_background_processes = false",
];

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(
        "vibe sign-in is unavailable: set MISTRAL_API_KEY or sign in to ~/.vibe/oidc_tokens.json"
    )]
    Credential,
    #[error(
        "vibe OIDC credential requires boxed hands: an unboxed seat can read VIBE_HOME/oidc_tokens.json"
    )]
    OidcUnboxed,
    #[error("vibe credential file '{0}' is not a regular file")]
    CredentialFile(&'static str),
    #[error("vibe credential file '{file}' exceeds the {limit}-byte staging bound")]
    CredentialTooLarge { file: &'static str, limit: u64 },
    #[error("vibe credential file '{0}' is not valid JSON")]
    CredentialMalformed(&'static str),
    #[error("vibe credential file '{0}' carries no credential entry")]
    CredentialEmpty(&'static str),
    #[error("vibe credential file '{0}' contains a duplicate JSON member")]
    CredentialDuplicate(&'static str),
    #[error("vibe home refuses staged entry '{0}' that is not a regular file")]
    StagedEntry(&'static str),
    #[error("could not stage the vibe home: {}", .0.kind())]
    Io(#[source] io::Error),
}

/// Which credential the launch stages: the operator's environment key or the
/// account's OIDC token files.
#[derive(Debug, Clone)]
pub(crate) enum Credential {
    ApiKey { key: OsString },
    Oidc { source: PathBuf },
}

/// The staged OIDC file watched for in-turn refreshes.
pub(crate) struct WatchedOidc {
    pub(crate) path: PathBuf,
    pub(crate) digest: [u8; 32],
    pub(crate) secrets: Vec<(&'static str, Vec<u8>)>,
}

/// Resolve the one credential mode before any home is created or staged.
pub(crate) fn resolve_credential_with(
    key: Option<OsString>,
    operator_home: Option<PathBuf>,
    boxed: bool,
) -> Result<Credential, Error> {
    if let Some(key) = key.filter(|value| !value.is_empty()) {
        return Ok(Credential::ApiKey { key });
    }
    let home = operator_home.ok_or(Error::Credential)?;
    let source = home.join(".vibe");
    let oidc = source.join(OIDC_FILE);
    let meta = fs::symlink_metadata(&oidc).map_err(|_| Error::Credential)?;
    if !meta.file_type().is_file() {
        return Err(Error::CredentialFile(OIDC_FILE));
    }
    if !boxed {
        return Err(Error::OidcUnboxed);
    }
    Ok(Credential::Oidc { source })
}

pub(crate) fn key_bytes(key: &OsString) -> Vec<u8> {
    key.as_os_str().as_bytes().to_vec()
}

/// Apply the seat's private VIBE_HOME: remove any stale staged credential,
/// copy only the measured credential files with mode 0600, and write the
/// strict isolation config.toml.
pub(crate) fn apply(
    home: &Path,
    credential: &Credential,
    boxed_hands: Option<&BoxedHands>,
) -> Result<Option<WatchedOidc>, Error> {
    ensure_private_dir(home)?;
    clear_staged_files(home)?;
    let mut watched = None;
    if let Credential::Oidc { source } = credential {
        watched = stage_credentials(source, home)?;
    }
    let config = config_toml(boxed_hands);
    write_private(&home.join(CONFIG_FILE), config.as_bytes()).map_err(Error::Io)?;
    Ok(watched)
}

fn ensure_private_dir(home: &Path) -> Result<(), Error> {
    let meta = fs::symlink_metadata(home).map_err(Error::Io)?;
    if !meta.file_type().is_dir() {
        return Err(Error::StagedEntry("VIBE_HOME"));
    }
    fs::set_permissions(home, fs::Permissions::from_mode(0o700)).map_err(Error::Io)
}

fn clear_staged_files(home: &Path) -> Result<(), Error> {
    for name in CREDENTIAL_FILES.into_iter().chain([CONFIG_FILE]) {
        let path = home.join(name);
        match existing(&path)? {
            Some(meta) if meta.file_type().is_file() => {
                fs::remove_file(&path).map_err(Error::Io)?;
            }
            Some(_) => return Err(Error::StagedEntry(name)),
            None => {}
        }
    }
    Ok(())
}

/// A path's metadata, `None` only for a confirmed absence; every other
/// lookup error fails closed.
pub(super) fn existing(path: &Path) -> Result<Option<fs::Metadata>, Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(error)),
    }
}

fn stage_credentials(source: &Path, home: &Path) -> Result<Option<WatchedOidc>, Error> {
    let mut watched = None;
    for name in CREDENTIAL_FILES {
        let from = source.join(name);
        let meta = match fs::symlink_metadata(&from) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if name == OIDC_FILE {
                    return Err(Error::Credential);
                }
                continue;
            }
            Err(error) => return Err(Error::Io(error)),
        };
        if !meta.file_type().is_file() {
            return Err(Error::CredentialFile(name));
        }
        let bytes = read_bounded(&from, name)?;
        write_private(&home.join(name), &bytes).map_err(Error::Io)?;
        if name == OIDC_FILE {
            let secrets = parse_oidc(&bytes, name)?;
            watched = Some(WatchedOidc {
                path: home.join(name),
                digest: super::super::secret_mask::sha256(&bytes),
                secrets,
            });
        }
    }
    Ok(watched)
}

pub(super) fn read_bounded(path: &Path, name: &'static str) -> Result<Vec<u8>, Error> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(Error::Io)?;
    let mut bytes = Vec::new();
    file.take(CREDENTIAL_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(Error::Io)?;
    if bytes.len() as u64 > CREDENTIAL_LIMIT {
        return Err(Error::CredentialTooLarge {
            file: name,
            limit: CREDENTIAL_LIMIT,
        });
    }
    Ok(bytes)
}

/// What a preview found: every string leaf for the attempt mask, and the
/// verdict on whether the document is a usable credential. Masks travel even
/// when the verdict is an error so a later pin refusal cannot quote a value.
pub(crate) struct OidcPreview {
    pub(crate) secrets: Vec<(&'static str, Vec<u8>)>,
    pub(crate) error: Option<Error>,
}

/// Read and validate the operator's OIDC document before model validation so
/// every string leaf is in the attempt mask before an error can quote raw seat
/// input. The file's bytes are never quoted in errors.
pub(crate) fn preview_oidc(source: &Path) -> OidcPreview {
    let path = source.join(OIDC_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return OidcPreview {
                secrets: Vec::new(),
                error: Some(Error::Credential),
            };
        }
        Err(error) => {
            return OidcPreview {
                secrets: Vec::new(),
                error: Some(Error::Io(error)),
            };
        }
    };
    if !meta.file_type().is_file() {
        return OidcPreview {
            secrets: Vec::new(),
            error: Some(Error::CredentialFile(OIDC_FILE)),
        };
    }
    let bytes = match read_bounded(&path, OIDC_FILE) {
        Ok(bytes) => bytes,
        Err(error) => {
            return OidcPreview {
                secrets: Vec::new(),
                error: Some(error),
            };
        }
    };
    let Some(parsed) = decode_oidc(&bytes) else {
        return OidcPreview {
            secrets: Vec::new(),
            error: Some(Error::CredentialMalformed(OIDC_FILE)),
        };
    };
    let error = validate_oidc(&parsed, OIDC_FILE).err();
    OidcPreview {
        secrets: parsed.secrets,
        error,
    }
}

fn parse_oidc(raw: &[u8], name: &'static str) -> Result<Vec<(&'static str, Vec<u8>)>, Error> {
    let parsed = decode_oidc(raw).ok_or(Error::CredentialMalformed(name))?;
    validate_oidc(&parsed, name)?;
    Ok(parsed.secrets)
}

fn validate_oidc(parsed: &ParsedOidc, name: &'static str) -> Result<(), Error> {
    if parsed.duplicate {
        return Err(Error::CredentialDuplicate(name));
    }
    if !parsed.credential_entry {
        return Err(Error::CredentialEmpty(name));
    }
    Ok(())
}

struct ParsedOidc {
    secrets: Vec<(&'static str, Vec<u8>)>,
    duplicate: bool,
    credential_entry: bool,
}

/// Decode the OIDC document losslessly: every string leaf is kept (including
/// decoded leaves inside Vibe 3.2.7's JSON-encoded `entries` map), duplicate
/// object members at outer or inner level included, and a duplicate member is
/// flagged rather than hidden behind the last value a `Value` map would retain.
fn decode_oidc(raw: &[u8]) -> Option<ParsedOidc> {
    let document: RawJson = serde_json::from_slice(raw).ok()?;
    let mut secrets = Vec::new();
    collect_strings(&document, &mut secrets);
    let mut duplicate = duplicate_member(&document);
    let mut credential_entry = has_credential_entry(&document);
    if let RawJson::Object(members) = &document {
        for (key, value) in members {
            if key == "entries" {
                decode_envelope_entries(value, &mut secrets, &mut duplicate, &mut credential_entry);
            }
        }
    }
    Some(ParsedOidc {
        secrets,
        duplicate,
        credential_entry,
    })
}

fn decode_envelope_entries(
    value: &RawJson,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
    duplicate: &mut bool,
    credential_entry: &mut bool,
) {
    let RawJson::Object(entries) = value else {
        return;
    };
    for (_, entry) in entries {
        let RawJson::String(text) = entry else {
            continue;
        };
        let Ok(inner) = serde_json::from_str::<RawJson>(text) else {
            continue;
        };
        collect_strings(&inner, secrets);
        *duplicate |= duplicate_member(&inner);
        *credential_entry |= has_credential_entry(&inner);
    }
}

/// A usable credential carries a non-empty, non-whitespace `access_token` or
/// `refresh_token` directly in the object; unrelated string leaves and a
/// `token_type` alone do not prove the child can sign in.
fn has_credential_entry(document: &RawJson) -> bool {
    let RawJson::Object(entries) = document else {
        return false;
    };
    entries.iter().any(|(key, value)| {
        matches!(key.as_str(), "access_token" | "refresh_token")
            && matches!(value, RawJson::String(text) if !text.trim().is_empty())
    })
}

fn duplicate_member(value: &RawJson) -> bool {
    match value {
        RawJson::Object(entries) => {
            let mut seen = HashSet::new();
            entries.iter().any(|(key, _)| !seen.insert(key.as_str()))
                || entries.iter().any(|(_, item)| duplicate_member(item))
        }
        RawJson::Array(items) => items.iter().any(duplicate_member),
        RawJson::String(_) | RawJson::Scalar(_) => false,
    }
}

/// Walk a parsed OIDC document at the edge and keep every non-empty string leaf
/// as a mask-only secret. The file's bytes are never quoted in errors.
pub(crate) fn read_oidc_secrets(raw: &[u8]) -> StagedRead {
    let Some(parsed) = decode_oidc(raw) else {
        return StagedRead::Unparseable;
    };
    if validate_oidc(&parsed, OIDC_FILE).is_ok() {
        StagedRead::Valid(parsed.secrets)
    } else {
        StagedRead::Invalid {
            secrets: parsed.secrets,
        }
    }
}

fn collect_strings(value: &RawJson, out: &mut Vec<(&'static str, Vec<u8>)>) {
    match value {
        RawJson::String(text) => {
            if !text.is_empty() {
                out.push((SECRET_NAME, text.as_bytes().to_vec()));
            }
        }
        RawJson::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        RawJson::Object(entries) => entries
            .iter()
            .for_each(|(_, item)| collect_strings(item, out)),
        RawJson::Scalar(_) => {}
    }
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)
}

pub(crate) fn config_toml(boxed_hands: Option<&(String, Vec<String>)>) -> String {
    let mut lines: Vec<String> = CONFIG_DEFAULTS
        .iter()
        .map(|line| (*line).to_string())
        .collect();
    if let Some((command, args)) = boxed_hands {
        lines.push("enable_mcp = true".into());
        lines.push("enabled_tools = [\"brokkr*\"]".into());
        lines.push(String::new());
        lines.push("[[mcp_servers]]".into());
        lines.push("name = \"brokkr\"".into());
        lines.push("transport = \"stdio\"".into());
        lines.push(format!("command = {}", toml_string(command)));
        let args = args
            .iter()
            .map(|arg| toml_string(arg))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("args = [{args}]"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn toml_string(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if control.is_control() => {
                out.push_str(&format!("\\u{:04X}", control as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// The child's complete environment: only the engine's staged paths, the
/// selected credential and the non-secret host search/locale variables.
pub(crate) fn environment(
    root: &Path,
    vibe_home: &Path,
    credential: &Credential,
) -> BTreeMap<String, OsString> {
    let mut env = BTreeMap::new();
    for (key, path) in [
        ("HOME", root.join("home")),
        ("XDG_CONFIG_HOME", root.join("xdg/config")),
        ("XDG_DATA_HOME", root.join("xdg/data")),
        ("XDG_CACHE_HOME", root.join("xdg/cache")),
        ("XDG_STATE_HOME", root.join("xdg/state")),
        ("TMPDIR", root.join("tmp")),
    ] {
        env.insert(key.to_string(), path.into());
    }
    env.insert("VIBE_HOME".into(), vibe_home.as_os_str().to_owned());
    env.insert("VIBE_TOKEN_STORE".into(), "file".into());
    let path = std::env::var_os("PATH")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
    env.insert("PATH".into(), path);
    let lang = std::env::var_os("LANG")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("C.UTF-8"));
    env.insert("LANG".into(), lang);
    if let Some(lc_all) = std::env::var_os("LC_ALL").filter(|value| !value.is_empty()) {
        env.insert("LC_ALL".into(), lc_all);
    }
    if let Credential::ApiKey { key } = credential {
        env.insert("MISTRAL_API_KEY".into(), key.clone());
    }
    env
}

/// Make every directory and file under `path` user-writable before removal.
/// Vibe writes 0555 files under VIBE_HOME/logs/session/plugins/packages, which
/// plain remove_dir_all can leave behind with EACCES.
pub(crate) fn make_writable_tree(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_file() {
        make_writable(path, &meta, 0o600);
        return;
    }
    if !meta.file_type().is_dir() {
        return;
    }
    make_writable(path, &meta, 0o700);
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        make_writable_tree(&entry.path());
    }
}

fn make_writable(path: &Path, meta: &fs::Metadata, add: u32) {
    let mode = meta.permissions().mode() | add;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}
