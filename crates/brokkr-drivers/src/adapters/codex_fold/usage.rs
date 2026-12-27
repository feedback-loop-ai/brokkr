//! Fail-closed pre-resume rollout baseline and incremental delta accounting for
//! `codex exec resume --json` (proposed decision 0056 addendum of 2026-12-08).
//!
//! Starting with `codex-cli` 0.166.0 (also observed on 0.174.0), `codex exec
//! resume --json` emits session-cumulative `total_token_usage` in
//! `turn.completed.usage` across invocations. Before spawning a rejoin, the
//! driver snapshots the rollout's last `token_count` `total_token_usage` under
//! the shared bounded, non-symlink-following walk (`walk_codex_threads`). On
//! each resumed `turn.completed`, this module subtracts the previous baseline
//! with strict `u64` decoding and `checked_sub` across every counter; any
//! missing, ambiguous, symlinked, oversize, malformed, duplicate-key, or
//! regressing data marks the baseline unusable and emits no token counts rather
//! than double-counting or emitting partial deltas.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::marker::PhantomData;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::super::codex_thread_echo::CODEX_THREAD_DEPTH;
use super::super::refusal::{walk_codex_threads, WalkOutcome, CODEX_WALK_MAX_DIRS};
use super::super::row::Ident;

/// Maximum byte length of a pre-resume rollout file read for baseline totals.
const MAX_ROLLOUT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum JSONL lines scanned in a pre-resume rollout file.
const MAX_ROLLOUT_LINES: usize = 200_000;

/// The ONE mapping from Codex stream/rollout token counter pointers to Brokkr's
/// journaled usage keys (decision 0071 ruling 5: shared by `fold_usage` and
/// `CodexUsageCounts::entries`).
pub(super) struct UsageKey {
    pub(super) pointer: &'static str,
    pub(super) journal: &'static str,
    pub(super) get: fn(CodexUsageCounts) -> u64,
    /// The journal key this counter is a v9 subset of, if any.
    pub(super) subset_of: Option<&'static str>,
}

pub(super) const CODEX_USAGE_KEYS: [UsageKey; 5] = [
    UsageKey {
        pointer: "/input_tokens",
        journal: "input_tokens",
        get: |c| c.input_tokens,
        subset_of: None,
    },
    UsageKey {
        pointer: "/cached_input_tokens",
        journal: "cache_read_tokens",
        get: |c| c.cached_input_tokens,
        subset_of: Some("input_tokens"),
    },
    UsageKey {
        pointer: "/output_tokens",
        journal: "output_tokens",
        get: |c| c.output_tokens,
        subset_of: None,
    },
    UsageKey {
        pointer: "/cache_write_input_tokens",
        journal: "cache_write_tokens",
        get: |c| c.cache_write_input_tokens,
        subset_of: None,
    },
    // Reasoning is part of output_tokens and keeps its own counter.
    UsageKey {
        pointer: "/reasoning_output_tokens",
        journal: "reasoning_output_tokens",
        get: |c| c.reasoning_output_tokens,
        subset_of: Some("output_tokens"),
    },
];

/// One usage counter as the fold reads it: its journal key, its reported
/// count when that counter was present, and the journal key of the total it
/// is a subset of, if any.
#[derive(Clone, Copy)]
pub(super) struct UsageEntry {
    pub(super) key: &'static str,
    pub(super) value: Option<u64>,
    pub(super) subset_of: Option<&'static str>,
}

/// Strict token counters shared by rollout `total_token_usage` and
/// `turn.completed.usage`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CodexUsageCounts {
    pub(crate) input_tokens: u64,
    pub(crate) cached_input_tokens: u64,
    pub(crate) cache_write_input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) reasoning_output_tokens: u64,
}

impl CodexUsageCounts {
    fn checked_sub(self, prev: Self) -> Option<Self> {
        Some(Self {
            input_tokens: self.input_tokens.checked_sub(prev.input_tokens)?,
            cached_input_tokens: self
                .cached_input_tokens
                .checked_sub(prev.cached_input_tokens)?,
            cache_write_input_tokens: self
                .cache_write_input_tokens
                .checked_sub(prev.cache_write_input_tokens)?,
            output_tokens: self.output_tokens.checked_sub(prev.output_tokens)?,
            reasoning_output_tokens: self
                .reasoning_output_tokens
                .checked_sub(prev.reasoning_output_tokens)?,
        })
    }

    /// The counters derived from [`CODEX_USAGE_KEYS`]: a zero increment is
    /// absent, so a positive subset emitted alone (its total did not advance)
    /// is not checked against a present zero total (decision 0071 rulings 3
    /// and 5).
    pub(super) fn entries(self) -> [UsageEntry; 5] {
        CODEX_USAGE_KEYS.map(|k| {
            let value = (k.get)(self);
            UsageEntry {
                key: k.journal,
                value: (value > 0).then_some(value),
                subset_of: k.subset_of,
            }
        })
    }
}

/// A subset pair's unclaimed total increment from earlier turns: total
/// growth the result has already emitted but the subset has not yet been
/// charged against. It lets a later subset report be emitted while that
/// turn's total stalls, instead of being silently dropped (decision 0071
/// rulings 3 and 5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SubsetCredit {
    cached_input_tokens: u64,
    reasoning_output_tokens: u64,
}

/// Cumulative snapshots held by a confirmed resume: `seen` detects a
/// regression against the latest reported totals, while `accounted` is the
/// baseline each emitted delta is measured from. A subset advances its
/// `accounted` value only by the increment emitted this turn, keeping the
/// unemitted remainder pending for a later turn instead of silently losing
/// it (decision 0071 rulings 3 and 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodexUsageCursor {
    seen: CodexUsageCounts,
    accounted: CodexUsageCounts,
    credit: SubsetCredit,
}

impl CodexUsageCursor {
    pub(crate) fn new(counts: CodexUsageCounts) -> Self {
        Self {
            seen: counts,
            accounted: counts,
            credit: SubsetCredit::default(),
        }
    }
}

/// The subset increment emitted this turn: no more than the subset reported
/// and no more than the total increment this turn's checkpoint can pair it
/// with. When the total stalls, earlier unclaimed total increments still
/// admit the held subset; the unemitted remainder stays pending for a later
/// turn (decision 0071 rulings 3 and 5).
fn advance_subset(delta_subset: u64, delta_total: u64, credit: &mut u64) -> u64 {
    let capacity = if delta_total > 0 {
        delta_total
    } else {
        *credit
    };
    let emitted = delta_subset.min(capacity);
    *credit = *credit + delta_total - emitted;
    emitted
}

/// Pre-resume baseline state for one Codex invocation attempt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum CodexUsageBaseline {
    /// A cold invocation (including a cold replacement after a rejected
    /// rejoin): `turn.completed.usage` is folded directly as per-turn totals.
    #[default]
    Cold,
    /// A resumed invocation with a verified cumulative baseline to diff
    /// against; advances to each accepted `turn.completed.usage` snapshot.
    Ready(CodexUsageCursor),
    /// A resumed invocation whose pre-resume rollout or stream usage could not
    /// be verified: emit no token usage fields (fail closed).
    Unusable,
}

impl CodexUsageBaseline {
    /// Snapshot the pre-resume rollout baseline for `thread_id` under `home`
    /// before spawning `codex exec resume`.
    pub(crate) fn snapshot(home: &Path, thread_id: &str) -> Self {
        Self::snapshot_with(
            home,
            thread_id,
            CODEX_THREAD_DEPTH,
            CODEX_WALK_MAX_DIRS,
            MAX_ROLLOUT_BYTES,
            MAX_ROLLOUT_LINES,
        )
    }

    pub(super) fn snapshot_with(
        home: &Path,
        thread_id: &str,
        max_depth: usize,
        max_dirs: usize,
        max_bytes: u64,
        max_lines: usize,
    ) -> Self {
        let Some(ident) = Ident::for_rollout(Ident::from_offered(thread_id)) else {
            return Self::Unusable;
        };
        let sessions = home.join("sessions");
        let Some(path) = locate_unique_rollout(&sessions, &ident, max_depth, max_dirs) else {
            return Self::Unusable;
        };
        match read_rollout_baseline(&path, max_bytes, max_lines) {
            Some(counts) => Self::Ready(CodexUsageCursor::new(counts)),
            None => Self::Unusable,
        }
    }

    /// Poison any active resumed baseline so subsequent `turn.completed` rows
    /// emit no fabricated or absorbed deltas; cold launches stay `Cold`.
    pub(crate) fn fail_closed(&mut self) {
        if matches!(self, Self::Ready(_)) {
            *self = Self::Unusable;
        }
    }

    /// Compute the incremental delta for one resumed `turn.completed` raw JSON
    /// line, advancing the baseline on success and failing closed to
    /// [`Self::Unusable`] on any missing raw line, duplicate key, decode error,
    /// or counter regression.
    pub(crate) fn advance(&mut self, raw_line: Option<&str>) -> Option<CodexUsageCounts> {
        let Self::Ready(prev) = *self else {
            return None;
        };
        let Some(current) = raw_line.and_then(parse_stream_usage_line) else {
            *self = Self::Unusable;
            return None;
        };
        // Regression is measured against the last observed cumulative
        // snapshot, even for a subset whose earlier contradictory delta was
        // dropped and held at its older accounted value.
        if current.checked_sub(prev.seen).is_none() {
            *self = Self::Unusable;
            return None;
        }
        let delta = current
            .checked_sub(prev.accounted)
            .expect("the accounted baseline never exceeds the seen snapshot");
        let mut credit = prev.credit;
        let cached_input_tokens = advance_subset(
            delta.cached_input_tokens,
            delta.input_tokens,
            &mut credit.cached_input_tokens,
        );
        let reasoning_output_tokens = advance_subset(
            delta.reasoning_output_tokens,
            delta.output_tokens,
            &mut credit.reasoning_output_tokens,
        );
        let emitted = CodexUsageCounts {
            cached_input_tokens,
            reasoning_output_tokens,
            ..delta
        };
        let mut accounted = current;
        accounted.cached_input_tokens = prev.accounted.cached_input_tokens + cached_input_tokens;
        accounted.reasoning_output_tokens =
            prev.accounted.reasoning_output_tokens + reasoning_output_tokens;
        *self = Self::Ready(CodexUsageCursor {
            seen: current,
            accounted,
            credit,
        });
        Some(emitted)
    }
}

/// Locate the unique regular rollout file matching `ident` under `sessions`
/// through the shared [`walk_codex_threads`] walk. Unrelated sibling symlinks
/// or unreadable sibling directories are skipped; a symlinked `sessions` root,
/// a symlinked matching candidate, duplicate matching rollouts, or exceeding
/// `max_dirs` all return `None` (fail closed).
fn locate_unique_rollout(
    sessions: &Path,
    ident: &Ident,
    max_depth: usize,
    max_dirs: usize,
) -> Option<PathBuf> {
    let root_meta = fs::symlink_metadata(sessions).ok()?;
    if !root_meta.file_type().is_dir() {
        return None;
    }
    let mut found: Option<PathBuf> = None;
    let mut invalid = false;
    let outcome = walk_codex_threads(sessions, max_depth, max_dirs, &mut |path, ft| {
        if !matches_rollout_name(path, ident) {
            return false;
        }
        if !ft.is_some_and(|ft| ft.is_file()) || found.is_some() {
            invalid = true;
            return true;
        }
        found = Some(path.to_path_buf());
        false
    });
    if invalid || outcome == WalkOutcome::BudgetExceeded {
        return None;
    }
    found
}

fn matches_rollout_name(path: &Path, ident: &Ident) -> bool {
    // The walk filters extensions, as pinned by snapshot_matches_only_delimited_jsonl_names.
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| ident.names_rollout(name))
}

fn read_rollout_baseline(
    path: &Path,
    max_bytes: u64,
    max_lines: usize,
) -> Option<CodexUsageCounts> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.file_type().is_file() || meta.len() > max_bytes {
        return None;
    }
    let buf = read_bounded_bytes(file, max_bytes)?;
    let text = std::str::from_utf8(&buf).ok()?;
    if text.is_empty() {
        return None;
    }
    let mut last_token_count: Option<&str> = None;
    let mut lines: usize = 0;
    for raw_line in text.split_inclusive('\n') {
        lines += 1;
        if lines > max_lines {
            return None;
        }
        let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            return None;
        }
        let probe: RolloutLineProbe = serde_json::from_str(line).ok()?;
        if probe.is_token_count() {
            last_token_count = Some(line);
        }
    }
    let line = last_token_count?;
    let parsed: TokenCountLine = serde_json::from_str(line).ok()?;
    Some(parsed.payload.info.total_token_usage.0)
}

fn read_bounded_bytes(reader: impl Read, max_bytes: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    reader
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    Some(buf)
}

struct RolloutLineProbe {
    kind: Option<String>,
    payload: Option<PayloadTypeProbe>,
}

impl RolloutLineProbe {
    fn is_token_count(&self) -> bool {
        self.kind.as_deref() == Some("event_msg")
            && self.payload.as_ref().and_then(|p| p.kind.as_deref()) == Some("token_count")
    }
}

struct RolloutLineVisitor;

impl<'de> Visitor<'de> for RolloutLineVisitor {
    type Value = RolloutLineProbe;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a rollout line object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut kind = None;
        let mut payload = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            match key.as_ref() {
                "type" => take_unique_value(&mut map, &mut kind, "type")?,
                "payload" => take_unique_value(&mut map, &mut payload, "payload")?,
                _ => {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
        }
        Ok(RolloutLineProbe {
            kind: kind.flatten(),
            payload,
        })
    }
}

impl<'de> Deserialize<'de> for RolloutLineProbe {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RolloutLineVisitor)
    }
}

/// Probe `payload.type` on any rollout JSON object without failing on
/// non-object payloads of unrelated event kinds, while still rejecting
/// duplicate `"type"` keys inside an object payload.
struct PayloadTypeProbe {
    kind: Option<String>,
}

struct PayloadVisitor;

impl<'de> Visitor<'de> for PayloadVisitor {
    type Value = PayloadTypeProbe;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a rollout payload with at most one `type` field")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut kind = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            if key != "type" {
                let _: IgnoredAny = map.next_value()?;
                continue;
            }
            take_unique_value_or_else(&mut map, &mut kind, || {
                de::Error::invalid_value(de::Unexpected::Map, &self)
            })?;
        }
        Ok(PayloadTypeProbe {
            kind: kind.flatten(),
        })
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(PayloadTypeProbe { kind: None })
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(PayloadTypeProbe { kind: None })
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(PayloadTypeProbe { kind: None })
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(PayloadTypeProbe { kind: None })
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(PayloadTypeProbe { kind: None })
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(PayloadTypeProbe { kind: None })
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(PayloadTypeProbe { kind: None })
    }
}

impl<'de> Deserialize<'de> for PayloadTypeProbe {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(PayloadVisitor)
    }
}

fn take_unique_value<'de, A: MapAccess<'de>, T: Deserialize<'de>>(
    map: &mut A,
    slot: &mut Option<T>,
    key: &'static str,
) -> Result<(), A::Error> {
    take_unique_value_or_else(map, slot, || de::Error::duplicate_field(key))
}

fn take_unique_value_or_else<'de, A: MapAccess<'de>, T: Deserialize<'de>>(
    map: &mut A,
    slot: &mut Option<T>,
    duplicate: impl FnOnce() -> A::Error,
) -> Result<(), A::Error> {
    if slot.is_some() {
        return Err(duplicate());
    }
    *slot = Some(map.next_value()?);
    Ok(())
}

/// Strictly deserialize a JSON object carrying one unique required field,
/// rejecting positional JSON arrays and duplicate keys (decision 0071 ruling 5).
fn deserialize_map_field<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
    field: &'static str,
) -> Result<T, D::Error> {
    struct FieldVisitor<T>(&'static str, PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for FieldVisitor<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "a JSON object with a unique `{}` field", self.0)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
            let mut value = None;
            while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                if key == self.0 {
                    take_unique_value(&mut map, &mut value, self.0)?;
                } else {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
            value.ok_or_else(|| de::Error::missing_field(self.0))
        }
    }
    deserializer.deserialize_map(FieldVisitor(field, PhantomData))
}

struct TokenCountLine {
    payload: TokenCountPayload,
}

impl<'de> Deserialize<'de> for TokenCountLine {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            payload: deserialize_map_field(deserializer, "payload")?,
        })
    }
}

struct TokenCountPayload {
    info: TokenCountInfo,
}

impl<'de> Deserialize<'de> for TokenCountPayload {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            info: deserialize_map_field(deserializer, "info")?,
        })
    }
}

struct TokenCountInfo {
    total_token_usage: StrictRolloutCounts,
}

impl<'de> Deserialize<'de> for TokenCountInfo {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            total_token_usage: deserialize_map_field(deserializer, "total_token_usage")?,
        })
    }
}

struct TurnCompletedLine {
    usage: StrictStreamCounts,
}

impl<'de> Deserialize<'de> for TurnCompletedLine {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            usage: deserialize_map_field(deserializer, "usage")?,
        })
    }
}

struct StrictU64(u64);

impl<'de> Deserialize<'de> for StrictU64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StrictU64Visitor;
        impl Visitor<'_> for StrictU64Visitor {
            type Value = StrictU64;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a non-negative JSON integer fitting in u64")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(StrictU64(v))
            }
        }
        deserializer.deserialize_any(StrictU64Visitor)
    }
}

struct StrictRolloutCounts(CodexUsageCounts);
struct StrictStreamCounts(CodexUsageCounts);

/// Single strict `MapAccess` counter visitor shared by rollout
/// `total_token_usage` and live stream `turn.completed.usage` (decision 0071
/// ruling 5). Rejects positional arrays, duplicate counter keys, `null`,
/// floats, and negative integers.
struct CountsVisitor {
    require_cached: bool,
}

impl<'de> Visitor<'de> for CountsVisitor {
    type Value = CodexUsageCounts;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a usage object with unique u64 counters")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut slots = CountSlots::default();
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            match slots.slot(&key) {
                Some((slot, field)) => take_unique_value(&mut map, slot, field)?,
                None => {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
        }
        slots.finish(self.require_cached)
    }
}

/// The five counter slots `CountsVisitor` fills, each at most once: the
/// counter key vocabulary and the required-or-defaulted rule for every
/// counter live here, apart from the map walk itself.
#[derive(Default)]
struct CountSlots {
    input: Option<StrictU64>,
    cached: Option<StrictU64>,
    cache_write: Option<StrictU64>,
    output: Option<StrictU64>,
    reasoning: Option<StrictU64>,
}

impl CountSlots {
    /// The slot a counter key fills, with its field name for a duplicate
    /// refusal, or `None` for a key that is not a counter.
    fn slot(&mut self, key: &str) -> Option<(&mut Option<StrictU64>, &'static str)> {
        match key {
            "input_tokens" => Some((&mut self.input, "input_tokens")),
            "cached_input_tokens" => Some((&mut self.cached, "cached_input_tokens")),
            "cache_write_input_tokens" => Some((&mut self.cache_write, "cache_write_input_tokens")),
            "output_tokens" => Some((&mut self.output, "output_tokens")),
            "reasoning_output_tokens" => Some((&mut self.reasoning, "reasoning_output_tokens")),
            _ => None,
        }
    }

    /// Refuse a missing required counter; `cached_input_tokens` is required
    /// only when `require_cached` holds, and the optional counters default to
    /// zero.
    fn finish<E: de::Error>(self, require_cached: bool) -> Result<CodexUsageCounts, E> {
        let cached_input_tokens = if require_cached {
            self.cached
                .ok_or_else(|| de::Error::missing_field("cached_input_tokens"))?
                .0
        } else {
            self.cached.map_or(0, |v| v.0)
        };
        Ok(CodexUsageCounts {
            input_tokens: self
                .input
                .ok_or_else(|| de::Error::missing_field("input_tokens"))?
                .0,
            cached_input_tokens,
            cache_write_input_tokens: self.cache_write.map_or(0, |v| v.0),
            output_tokens: self
                .output
                .ok_or_else(|| de::Error::missing_field("output_tokens"))?
                .0,
            reasoning_output_tokens: self.reasoning.map_or(0, |v| v.0),
        })
    }
}

impl<'de> Deserialize<'de> for StrictRolloutCounts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_map(CountsVisitor {
                require_cached: true,
            })
            .map(Self)
    }
}

impl<'de> Deserialize<'de> for StrictStreamCounts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_map(CountsVisitor {
                require_cached: false,
            })
            .map(Self)
    }
}

fn parse_stream_usage_line(line: &str) -> Option<CodexUsageCounts> {
    serde_json::from_str::<TurnCompletedLine>(line)
        .ok()
        .map(|parsed| parsed.usage.0)
}

#[cfg(test)]
pub(crate) mod tests;
