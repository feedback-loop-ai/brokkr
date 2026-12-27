//! Raw harness structure and masked text (decision 0114).

use std::ops::Range;

use serde_json::Value;

use super::capability_calls::{Tool, MCP_PREFIX, MCP_SEPARATOR};
use super::plain_thread_id;
use super::qoder::ModelPin;
use super::refusal::{
    bounded_wire_line, parse_nanos, stated_reset, LocalTime, REFUSAL_TOKEN_LIMIT,
};
use super::stream_turn::plain;
use crate::secret::{self, BoundSecret, MaskedSplit};
use crate::PreSessionRefusal;

pub(crate) struct Row<'a> {
    raw: &'a Value,
    raw_line: Option<&'a str>,
    bindings: &'a [BoundSecret],
    fallback: Option<&'a Value>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Pin {
    Pinned,
    Other { plain: bool },
    Absent,
}

impl<'a> Row<'a> {
    pub(crate) fn new(raw: &'a Value, bindings: &'a [BoundSecret]) -> Self {
        Self {
            raw,
            raw_line: None,
            bindings,
            fallback: None,
        }
    }

    pub(crate) fn with_raw_line(
        raw: &'a Value,
        raw_line: &'a str,
        bindings: &'a [BoundSecret],
    ) -> Self {
        Self {
            raw,
            raw_line: Some(raw_line),
            bindings,
            fallback: None,
        }
    }

    pub(super) fn raw_line(&self) -> Option<&'a str> {
        self.raw_line
    }

    /// A Codex machine field falls back to the nested error only when
    /// the outer field is absent. An explicit null takes precedence.
    pub(super) fn with_fallback(&self, path: &str) -> Self {
        Self {
            fallback: self.raw.pointer(path),
            ..*self
        }
    }

    fn value(&self, path: &str) -> Option<&'a Value> {
        self.raw
            .pointer(path)
            .or_else(|| self.fallback?.pointer(path))
    }

    pub(super) fn kind<T: Copy>(&self, path: &str, table: &[(&str, T)]) -> Option<T> {
        let word = self.string(path)?;
        table
            .iter()
            .find_map(|&(key, kind)| (word == key).then_some(kind))
    }

    pub(crate) fn is(&self, path: &str, word: &str) -> bool {
        self.equals(path, word)
    }

    pub(super) fn equals(&self, path: &str, expected: &str) -> bool {
        self.string(path) == Some(expected)
    }

    pub(super) fn since(&self, path: &str, boundary: i128) -> Option<bool> {
        parse_nanos(self.string(path)?).map(|time| time >= boundary)
    }

    pub(super) fn present(&self, path: &str) -> bool {
        self.value(path).is_some_and(|value| !value.is_null())
    }

    pub(super) fn is_object(&self, path: &str) -> bool {
        self.value(path).is_some_and(Value::is_object)
    }

    pub(super) fn has(&self, path: &str) -> bool {
        self.value(path).is_some()
    }

    pub(crate) fn is_init(&self) -> bool {
        self.is("/type", "system") && self.is("/subtype", "init")
    }

    pub(super) fn pin(&self, path: &str, pin: &ModelPin) -> Pin {
        match self.string(path) {
            Some(model) if model == pin.as_str() => Pin::Pinned,
            Some(model) => Pin::Other {
                plain: plain(model),
            },
            None => Pin::Absent,
        }
    }

    pub(super) fn flag(&self, path: &str) -> Option<bool> {
        self.value(path)?.as_bool()
    }

    pub(crate) fn count(&self, path: &str) -> Option<i64> {
        self.value(path)?.as_i64()
    }

    pub(super) fn unsigned_count(&self, path: &str) -> Option<u64> {
        self.value(path)?.as_u64()
    }

    pub(super) fn number(&self, path: &str) -> Option<f64> {
        self.value(path)?.as_f64()
    }

    /// A stated time can leave the row only when its parsed span is clear.
    pub(super) fn reset(&self, path: &str) -> Option<LocalTime> {
        let raw = self.string(path)?;
        let (reset, span) = stated_reset(raw)?;
        (!secret::mask_intersects(raw, self.bindings, span)).then_some(reset)
    }

    pub(super) fn token<T: Copy>(&self, path: &str, table: &[(&str, T)]) -> Option<T> {
        let word = bounded_wire_line(self.string(path)?, REFUSAL_TOKEN_LIMIT);
        table
            .iter()
            .find_map(|&(key, kind)| (word == key).then_some(kind))
    }

    pub(super) fn ident(&self, path: &str) -> Option<Ident> {
        Some(Ident(self.string(path)?.to_owned()))
    }

    pub(crate) fn text(&self, path: &str) -> Option<String> {
        self.string(path).map(|text| self.masked(text))
    }

    /// The harness's raw string at `path` before secret masking, for a wire
    /// grammar check at the edge (decision 0071 ruling 3). A reported value
    /// is displayed masked, through [`Self::text`].
    pub(super) fn wire_text(&self, path: &str) -> Option<&'a str> {
        self.string(path)
    }

    pub(super) fn tool(&self, path: &str) -> Tool {
        let Some(name) = self.string(path) else {
            return Tool::Missing;
        };
        let Some(rest) = name.strip_prefix(MCP_PREFIX) else {
            return Tool::Named {
                name: self.masked(name),
            };
        };
        let Some(separator) = mcp_separator(rest) else {
            return Tool::McpUnidentified {
                reported: self.masked(name),
            };
        };
        let prefix = MCP_PREFIX.len();
        let separator = prefix + separator.start..prefix + separator.end;
        match secret::mask_split(name, self.bindings, prefix, separator) {
            MaskedSplit::Parts { left, right } => Tool::Mcp {
                server: left,
                tool: right,
            },
            MaskedSplit::Whole(reported) => Tool::McpUnidentified { reported },
        }
    }

    fn masked(&self, text: &str) -> String {
        secret::mask_text(text.as_bytes(), self.bindings)
    }

    pub(super) fn at(&self, path: &str) -> Option<Row<'a>> {
        Some(Self::new(self.value(path)?, self.bindings))
    }

    pub(crate) fn items(&self, path: &str) -> Option<impl Iterator<Item = Row<'a>>> {
        let bindings = self.bindings;
        Some(
            self.value(path)?
                .as_array()?
                .iter()
                .map(move |item| Row::new(item, bindings)),
        )
    }

    pub(super) fn entries(
        &self,
        path: &str,
    ) -> Option<impl Iterator<Item = (String, Row<'a>)> + 'a> {
        let bindings = self.bindings;
        Some(
            self.value(path)?
                .as_object()?
                .iter()
                .map(move |(key, value)| {
                    (
                        secret::mask_text(key.as_bytes(), bindings),
                        Row::new(value, bindings),
                    )
                }),
        )
    }

    fn string(&self, path: &str) -> Option<&'a str> {
        self.value(path)?.as_str()
    }
}

/// The first separator after the MCP prefix, with a name on either side.
pub(super) fn mcp_separator(rest: &str) -> Option<Range<usize>> {
    let start = rest.find(MCP_SEPARATOR)?;
    let end = start + MCP_SEPARATOR.len();
    (start != 0 && end < rest.len()).then_some(start..end)
}

/// A raw session id is only compared. Its spelling never reaches the wire.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Ident(String);

impl Ident {
    pub(crate) fn from_offered(handle: &str) -> Self {
        Self(handle.to_owned())
    }

    pub(super) fn is_offered(&self, handle: &str) -> bool {
        self.0 == handle
    }

    /// Whether the raw identifier satisfies DSH's plain session-id grammar.
    pub(super) fn is_plain_dsh_session_id(&self) -> bool {
        crate::adapter_data::plain_dsh_session_id(&self.0)
    }

    /// Admit only a plain thread to the rollout walk, independently of
    /// whether its file has appeared yet.
    pub(super) fn for_rollout(id: Self) -> Option<Self> {
        plain_thread_id(&id.0).then_some(id)
    }

    pub(super) fn names_rollout(&self, name: &str) -> bool {
        plain_thread_id(&self.0)
            && name.match_indices(&self.0).any(|(at, _)| {
                let before = name[..at].chars().next_back();
                let after = name[at + self.0.len()..].chars().next();
                !before.is_some_and(|c| c.is_ascii_alphanumeric())
                    && !after.is_some_and(|c| c.is_ascii_alphanumeric())
            })
    }
}

/// One announced id paired with the only spelling a checkpoint can show.
pub(crate) struct CapturedId {
    pub(super) ident: Ident,
    pub(crate) display: String,
}

impl CapturedId {
    #[cfg(test)]
    pub(super) fn from_offered(handle: &str) -> Self {
        Self {
            ident: Ident::from_offered(handle),
            display: handle.to_owned(),
        }
    }

    /// Whether this announced session identity is non-empty, shared by
    /// [`crate::adapters::LaunchHold::observe`] and Codex usage confirmation
    /// so both latch on the exact same event (decision 0071 ruling 5).
    pub(super) fn is_non_empty(&self) -> bool {
        !self.ident.is_offered("")
    }

    fn read(row: &Row<'_>, path: &str) -> Option<Self> {
        Some(Self {
            ident: row.ident(path)?,
            display: row.text(path)?,
        })
    }

    pub(super) fn init(row: &Row<'_>) -> Option<Self> {
        row.is_init()
            .then(|| Self::read(row, "/session_id"))
            .flatten()
    }

    /// DSH `0.2.2-rc.5` native `--json` session event:
    /// `{"type":"session","sessionId":"session-..."}`.
    pub(super) fn dsh_native_session(row: &Row<'_>) -> Option<Self> {
        row.is("/type", "session")
            .then(|| Self::read(row, "/sessionId"))
            .flatten()
    }

    pub(super) fn claude(row: &Row<'_>) -> Option<Self> {
        if row.is("/type", "result") {
            Self::read(row, "/session_id")
        } else {
            Self::init(row)
        }
    }

    pub(super) fn codex(row: &Row<'_>) -> Option<Self> {
        if row.is("/type", "thread.started") {
            Self::read(row, "/thread_id")
        } else if row.is("/type", "result") {
            Self::read(row, "/session_id")
        } else {
            None
        }
    }
}

/// The input and prior decisions for one family fold.
pub(super) struct FoldInput<R> {
    pub(super) row: R,
    pub(super) refusal: Option<PreSessionRefusal>,
    pub(super) identity: Option<CapturedId>,
}

impl<R> FoldInput<R> {
    /// Run the family fold unless the raw row was already
    /// classified as a refusal to start: that refusal ends the row first,
    /// and the fold never reads it. This rule is shared by the family folds.
    pub(super) fn fold(
        self,
        fold: impl FnOnce(R, Option<CapturedId>) -> Option<PreSessionRefusal>,
    ) -> Option<PreSessionRefusal> {
        match self.refusal {
            Some(refusal) => Some(refusal),
            None => fold(self.row, self.identity),
        }
    }
}

#[cfg(test)]
mod tests;
