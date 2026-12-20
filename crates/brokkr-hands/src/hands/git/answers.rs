//! Whole Git answers. Parse framing before interpreting any values.

use super::ask::Listing;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AnswerShape {
    #[error("unknown configuration scope")]
    UnknownScope,
    #[error("incomplete record")]
    IncompleteRecord,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ListedScope {
    System,
    Global,
    Local,
    Worktree,
    Command,
}

impl ListedScope {
    fn parse(bytes: &[u8]) -> Result<Self, AnswerShape> {
        match bytes {
            b"system" => Ok(Self::System),
            b"global" => Ok(Self::Global),
            b"local" => Ok(Self::Local),
            b"worktree" => Ok(Self::Worktree),
            b"command" => Ok(Self::Command),
            _ => Err(AnswerShape::UnknownScope),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ConfigValue {
    Bare,
    Explicit(Vec<u8>),
}

impl ConfigValue {
    fn is_git_bool_enabled(&self) -> bool {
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
pub(super) struct ConfigEntry {
    pub(super) scope: Option<ListedScope>,
    pub(super) key: Vec<u8>,
    pub(super) value: ConfigValue,
}

impl ConfigEntry {
    fn parse(record: &[u8], scope: Option<ListedScope>) -> Result<Self, AnswerShape> {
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
            scope,
            key: key.to_vec(),
            value,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigListing(pub(super) Vec<ConfigEntry>);

impl ConfigListing {
    pub fn guard(bytes: &[u8]) -> Result<Self, AnswerShape> {
        Self::parse(bytes, Listing::Guard)
    }

    pub(super) fn parse(bytes: &[u8], listing: Listing) -> Result<Self, AnswerShape> {
        if bytes.is_empty() {
            return Ok(Self(Vec::new()));
        }
        let bytes = bytes
            .strip_suffix(b"\0")
            .ok_or(AnswerShape::IncompleteRecord)?;
        let mut fields = bytes.split(|&byte| byte == 0);
        let mut entries = Vec::new();
        while let Some(first) = fields.next() {
            let (scope, record) = match listing {
                Listing::Guard => {
                    let record = fields.next().ok_or(AnswerShape::IncompleteRecord)?;
                    (Some(ListedScope::parse(first)?), record)
                }
                Listing::OwnFile | Listing::IncludingFile => (None, first),
            };
            entries.push(ConfigEntry::parse(record, scope)?);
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

    pub(super) fn worktree_row(&self) -> Option<&ConfigEntry> {
        self.0
            .iter()
            .find(|entry| entry.scope == Some(ListedScope::Worktree))
    }

    pub fn refuses_worktree_config(&self) -> bool {
        self.enables_worktree_config() || self.worktree_row().is_some()
    }
}

#[cfg(test)]
#[path = "tests/answers.rs"]
mod tests;
