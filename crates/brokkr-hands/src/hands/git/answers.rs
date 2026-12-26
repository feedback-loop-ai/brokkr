//! Whole Git answers. Parse framing before interpreting any values.

use std::collections::BTreeSet;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::ask::Listing;
use super::route::SpelledPath;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnswerShape {
    #[error("unknown configuration origin")]
    UnknownOrigin,
    #[error("unparsable git version")]
    UnparsableVersion,
    #[error("unknown record")]
    UnknownLine,
    #[error("unknown configuration scope")]
    UnknownScope,
    #[error("incomplete record")]
    IncompleteRecord,
    #[error("command-scope key does not match its indexed variable")]
    UnmatchedCommandKey,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::hands) enum ListedScope {
    System,
    Global,
    Local,
    Worktree,
    Command,
}

impl ListedScope {
    pub(in crate::hands) fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        match bytes {
            b"system" => Ok(Self::System),
            // Apple Git reads Xcode's system gitconfig under scope `unknown`.
            #[cfg(target_os = "macos")]
            b"unknown" => Ok(Self::System),
            b"global" => Ok(Self::Global),
            b"local" => Ok(Self::Local),
            b"worktree" => Ok(Self::Worktree),
            b"command" => Ok(Self::Command),
            _ => Err(AnswerShape::UnknownScope),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) enum ConfigValue {
    Bare,
    Explicit(Vec<u8>),
}

impl ConfigValue {
    pub(in crate::hands) fn is_git_bool_enabled(&self) -> bool {
        match self {
            Self::Bare => true,
            Self::Explicit(value) => {
                !(value.is_empty()
                    || value.eq_ignore_ascii_case(b"false")
                    || value.eq_ignore_ascii_case(b"no")
                    || value.eq_ignore_ascii_case(b"off")
                    || value == b"0")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) enum ConfigOrigin {
    File(SpelledPath),
    CommandLine,
}

impl ConfigOrigin {
    fn parse(field: &[u8]) -> Result<Self, AnswerShape> {
        if field == b"command line:" {
            return Ok(Self::CommandLine);
        }
        let path = field
            .strip_prefix(b"file:")
            .ok_or(AnswerShape::UnknownOrigin)?;
        if path.is_empty() {
            return Err(AnswerShape::IncompleteRecord);
        }
        Ok(Self::File(SpelledPath::observed(Path::new(
            OsStr::from_bytes(path),
        ))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) enum ConfigSource {
    File,
    Guard(ListedScope),
    Report(ListedScope, ConfigOrigin),
}

impl ConfigSource {
    pub(super) fn scope(&self) -> Option<ListedScope> {
        match self {
            Self::File => None,
            Self::Guard(scope) | Self::Report(scope, _) => Some(*scope),
        }
    }
}

#[derive(Clone, Copy)]
enum Prefix {
    None,
    Scope,
    ScopeAndOrigin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hands) struct ConfigEntry {
    pub(in crate::hands) source: ConfigSource,
    pub(in crate::hands) key: Vec<u8>,
    pub(in crate::hands) value: ConfigValue,
}

impl ConfigEntry {
    fn parse(record: &[u8], source: ConfigSource) -> Result<Self, AnswerShape> {
        let mut fields = record.splitn(2, |&b| b == b'\n');
        let key = fields
            .next()
            .filter(|key| !key.is_empty())
            .ok_or(AnswerShape::IncompleteRecord)?;
        let value = match fields.next() {
            None => ConfigValue::Bare,
            Some(bytes) => ConfigValue::Explicit(bytes.to_vec()),
        };
        Ok(Self {
            source,
            key: key.to_vec(),
            value,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigListing(pub(super) Vec<ConfigEntry>);

impl ConfigListing {
    pub(in crate::hands) fn entries(&self) -> &[ConfigEntry] {
        &self.0
    }

    pub fn guard(bytes: &[u8]) -> Result<Self, AnswerShape> {
        Self::parse(bytes, Listing::Guard)
    }

    pub(super) fn parse(bytes: &[u8], listing: Listing) -> Result<Self, AnswerShape> {
        let prefix = match listing {
            Listing::Guard => Prefix::Scope,
            Listing::OwnFile | Listing::IncludingFile => Prefix::None,
        };
        Self::read(bytes, prefix)
    }

    pub(super) fn report(bytes: &[u8]) -> Result<Self, AnswerShape> {
        Self::read(bytes, Prefix::ScopeAndOrigin)
    }

    fn read(bytes: &[u8], prefix: Prefix) -> Result<Self, AnswerShape> {
        let mut fields = records(bytes);
        let mut entries = Vec::new();
        while let Some(first) = fields.next() {
            let first = first?;
            let mut next = || fields.next().ok_or(AnswerShape::IncompleteRecord)?;
            let (source, record) = match prefix {
                Prefix::None => (ConfigSource::File, first),
                Prefix::Scope => (ConfigSource::Guard(ListedScope::parse(first)?), next()?),
                Prefix::ScopeAndOrigin => {
                    let scope = ListedScope::parse(first)?;
                    let origin = ConfigOrigin::parse(next()?)?;
                    if scope == ListedScope::Worktree && origin == ConfigOrigin::CommandLine {
                        return Err(AnswerShape::UnknownOrigin);
                    }
                    let source = ConfigSource::Report(scope, origin);
                    (source, next()?)
                }
            };
            entries.push(ConfigEntry::parse(record, source)?);
        }
        Ok(Self(entries))
    }

    /// The last value in one listing wins. A bare key enables the
    /// extension even at repository format zero (decision 0164).
    pub(super) fn enables_worktree_config(&self) -> bool {
        self.0
            .iter()
            .rev()
            .find(|entry| entry.key == b"extensions.worktreeconfig")
            .is_some_and(|entry| entry.value.is_git_bool_enabled())
    }

    pub(super) fn reported_worktree_file(&self) -> Option<&Path> {
        self.0.iter().find_map(|row| {
            if let ConfigSource::Report(ListedScope::Worktree, ConfigOrigin::File(file)) =
                &row.source
            {
                Some(file.path())
            } else {
                None
            }
        })
    }

    fn worktree_row(&self) -> Option<&ConfigEntry> {
        self.0
            .iter()
            .find(|entry| entry.source.scope() == Some(ListedScope::Worktree))
    }

    pub fn refuses_worktree_config(&self) -> bool {
        self.enables_worktree_config() || self.worktree_row().is_some()
    }
}

/// A NUL terminator belongs to every record, including the last.
fn records(bytes: &[u8]) -> impl Iterator<Item = Result<&[u8], AnswerShape>> {
    bytes.split_inclusive(|&byte| byte == 0).map(|record| {
        record
            .strip_suffix(b"\0")
            .filter(|record| !record.is_empty())
            .ok_or(AnswerShape::IncompleteRecord)
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexStage {
    pub gitlinks: BTreeSet<Vec<u8>>,
    pub(super) tracked: BTreeSet<Vec<u8>>,
}

impl IndexStage {
    pub fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        let mut stage = Self::default();
        for record in records(bytes) {
            let record = record?;
            let tab = record
                .iter()
                .position(|&b| b == b'\t')
                .ok_or(AnswerShape::IncompleteRecord)?;
            let path = &record[tab + 1..];
            let mut fields = record[..tab].split(|&b| b == b' ');
            let (Some(mode), Some(oid), Some(number)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err(AnswerShape::IncompleteRecord);
            };
            if path.is_empty() || oid.is_empty() || number.is_empty() {
                return Err(AnswerShape::IncompleteRecord);
            }
            if fields.next().is_some() || !valid_header(mode, oid, number) {
                return Err(AnswerShape::UnknownLine);
            }
            if mode == b"160000" {
                stage.gitlinks.insert(path.to_vec());
            }
            for (at, &byte) in path.iter().enumerate() {
                if byte == b'/' {
                    stage.tracked.insert(path[..at].to_vec());
                }
            }
            stage.tracked.insert(path.to_vec());
        }
        Ok(stage)
    }
}

fn valid_header(mode: &[u8], oid: &[u8], number: &[u8]) -> bool {
    mode.len() == 6
        && mode.iter().all(|byte| matches!(byte, b'0'..=b'7'))
        && matches!(oid.len(), 40 | 64)
        && oid.iter().all(u8::is_ascii_hexdigit)
        && matches!(number, [b'0'..=b'3'])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ignored(pub(super) BTreeSet<Vec<u8>>);

impl Ignored {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        let mut paths = BTreeSet::new();
        for record in records(bytes) {
            let path = record?;
            paths.insert(path.strip_suffix(b"/").unwrap_or(path).to_vec());
        }
        Ok(Self(paths))
    }
}

pub(super) fn directory(bytes: &[u8]) -> Result<PathBuf, AnswerShape> {
    let path = bytes
        .strip_suffix(b"\n")
        .ok_or(AnswerShape::IncompleteRecord)?;
    if path.is_empty() || path.contains(&0) {
        return Err(AnswerShape::UnknownLine);
    }
    Ok(PathBuf::from(OsStr::from_bytes(path)))
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = Result<&[u8], AnswerShape>> {
    bytes.split_inclusive(|&byte| byte == b'\n').map(|line| {
        line.strip_suffix(b"\n")
            .ok_or(AnswerShape::IncompleteRecord)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GitVersion {
    major: u32,
    minor: u32,
}

impl GitVersion {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        let fail = AnswerShape::UnparsableVersion;
        let version = bytes
            .strip_prefix(b"git version ")
            .and_then(|v| v.strip_suffix(b"\n"))
            .filter(|v| !v.contains(&b'\n'))
            .ok_or(fail)?;
        let mut parts = version.split(|&byte| byte == b'.' || byte == b' ');
        let mut number = || {
            let part = parts
                .next()
                .filter(|n| n.iter().all(u8::is_ascii_digit))
                .ok_or(fail)?;
            std::str::from_utf8(part)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or(fail)
        };
        Ok(Self {
            major: number()?,
            minor: number()?,
        })
    }

    pub(super) fn reports_global(self) -> bool {
        (self.major, self.minor) >= (2, 42)
    }
}

pub(super) fn global_paths(bytes: &[u8]) -> Result<Vec<PathBuf>, AnswerShape> {
    lines(bytes)
        .map(|line| {
            let path = PathBuf::from(OsStr::from_bytes(line?));
            path.is_absolute()
                .then_some(path)
                .ok_or(AnswerShape::UnknownLine)
        })
        .collect()
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct CountObjects(pub(super) Vec<PathBuf>);

impl CountObjects {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        let mut alternates = Vec::new();
        for line in lines(bytes) {
            let line = line?;
            let colon = line
                .iter()
                .position(|&b| b == b':')
                .ok_or(AnswerShape::UnknownLine)?;
            let value = line[colon..]
                .strip_prefix(b": ")
                .filter(|v| !v.is_empty() && colon != 0)
                .ok_or(AnswerShape::UnknownLine)?;
            if &line[..colon] == b"alternate" {
                let value = unquote(value)?;
                let path = PathBuf::from(OsStr::from_bytes(&value));
                if !path.is_absolute() {
                    return Err(AnswerShape::UnknownLine);
                }
                alternates.push(path);
            }
        }
        Ok(Self(alternates))
    }
}

pub(in crate::hands) fn unquote(bytes: &[u8]) -> Result<Vec<u8>, AnswerShape> {
    let Some(quoted) = bytes.strip_prefix(b"\"") else {
        return Ok(bytes.to_vec());
    };
    let body = quoted
        .strip_suffix(b"\"")
        .ok_or(AnswerShape::IncompleteRecord)?;
    let mut decoded = Vec::with_capacity(body.len());
    let mut input = body.iter().copied();
    while let Some(byte) = input.next() {
        decoded.push(match byte {
            b'"' => return Err(AnswerShape::UnknownLine),
            b'\\' => unescape(&mut input)?,
            literal => literal,
        });
    }
    Ok(decoded)
}

fn unescape(input: &mut impl Iterator<Item = u8>) -> Result<u8, AnswerShape> {
    let next = |b: Option<u8>| b.ok_or(AnswerShape::IncompleteRecord);
    Ok(match next(input.next())? {
        c @ (b'"' | b'\\') => c,
        b'a' => 7,
        b'b' => 8,
        b't' => b'\t',
        b'n' => b'\n',
        b'v' => 11,
        b'f' => 12,
        b'r' => b'\r',
        first @ b'0'..=b'3' => {
            let mut value = first - b'0';
            for _ in 0..2 {
                let digit = next(input.next())?;
                if !(b'0'..=b'7').contains(&digit) {
                    return Err(AnswerShape::UnknownLine);
                }
                value = value * 8 + (digit - b'0');
            }
            value
        }
        _ => return Err(AnswerShape::UnknownLine),
    })
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct Worktree {
    pub(super) path: PathBuf,
    pub(super) bare: bool,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct WorktreeList(pub(super) Vec<Worktree>);

impl WorktreeList {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        let mut fields = bytes.split_inclusive(|&b| b == 0).map(|field| {
            field
                .strip_suffix(b"\0")
                .ok_or(AnswerShape::IncompleteRecord)
        });
        let mut entries = Vec::new();
        while let Some(first) = fields.next() {
            let raw = first?
                .strip_prefix(b"worktree ")
                .ok_or(AnswerShape::UnknownLine)?;
            let path = PathBuf::from(OsStr::from_bytes(raw));
            if !path.is_absolute() {
                return Err(AnswerShape::UnknownLine);
            }
            let mut bare = false;
            loop {
                let field = fields.next().ok_or(AnswerShape::IncompleteRecord)??;
                if field.is_empty() {
                    break;
                }
                match field.split(|&b| b == b' ').next() {
                    Some(b"bare") => bare = true,
                    Some(b"HEAD" | b"branch" | b"detached" | b"locked" | b"prunable") => {}
                    _ => return Err(AnswerShape::UnknownLine),
                }
            }
            entries.push(Worktree { path, bare });
        }
        Ok(Self(entries))
    }
}

#[cfg(test)]
#[path = "tests/answers.rs"]
mod tests;
