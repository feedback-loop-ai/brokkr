//! Validation of the frozen seat-record contract — v1 (decision 0034)
//! and v2 (decision 0035) through v10 (decision 0179), never one
//! pretending to be another.
//!
//! Every schema is embedded, so a packaged `brokkr` remains an offline
//! verifier. Its one home is the published file in `contracts/` (#1358):
//! the path beside this module is a link to it, which `cargo package`
//! follows, packing the published bytes. brokkr-cli's packaging test
//! refuses a copy in a link's place.
//!
//! **A record is validated against the version its run's engine wrote**
//! (decision 0035 ruling 7). There is no per-record version marker and
//! the journal is append-only, so the discriminator has to be a fact the
//! run already carries: the `engine` string in the `run/started`
//! manifest, which both manifest lineages keep. An engine older than the
//! one v2 landed in wrote v1 records and is read under v1 — which is
//! what keeps decision 0034 ruling 5's "old journals remain readable"
//! true, and what makes a v2-only field on such a record a refusal
//! rather than a quiet admission.
//!
//! This module is the version table and its dispatch; the checks that
//! judge a record or a journal against the chosen version are
//! [`validation`]'s, re-exported here at their old paths.

use std::sync::OnceLock;

use thiserror::Error;

mod validation;

pub use validation::validate_seat_record;
pub(crate) use validation::{
    marked_member, needs_validation, record_of, settled_attempts, settled_of, validate_events,
    validate_incoming, validate_incoming_with_marked, validate_settled, version_of_events,
};

const SCHEMA_V1: &str = include_str!("seat-record.v1.schema.json");
const SCHEMA_V2: &str = include_str!("seat-record.v2.schema.json");
const SCHEMA_V3: &str = include_str!("seat-record.v3.schema.json");
const SCHEMA_V4: &str = include_str!("seat-record.v4.schema.json");
const SCHEMA_V5: &str = include_str!("seat-record.v5.schema.json");
const SCHEMA_V6: &str = include_str!("seat-record.v6.schema.json");
const SCHEMA_V7: &str = include_str!("seat-record.v7.schema.json");
const SCHEMA_V8: &str = include_str!("seat-record.v8.schema.json");
const SCHEMA_V9: &str = include_str!("seat-record.v9.schema.json");
const SCHEMA_V10: &str = include_str!("seat-record.v10.schema.json");

const CONTRACT_V1: &str = "contracts/seat-record.v1.schema.json";
const CONTRACT_V2: &str = "contracts/seat-record.v2.schema.json";
const CONTRACT_V3: &str = "contracts/seat-record.v3.schema.json";
const CONTRACT_V4: &str = "contracts/seat-record.v4.schema.json";
const CONTRACT_V5: &str = "contracts/seat-record.v5.schema.json";
const CONTRACT_V6: &str = "contracts/seat-record.v6.schema.json";
const CONTRACT_V7: &str = "contracts/seat-record.v7.schema.json";
const CONTRACT_V8: &str = "contracts/seat-record.v8.schema.json";
const CONTRACT_V9: &str = "contracts/seat-record.v9.schema.json";
const CONTRACT_V10: &str = "contracts/seat-record.v10.schema.json";

/// The engine line in which seat-record v2 landed. A run whose
/// `run/started` manifest names an older engine is read under v1.
///
/// The manifest's `engine` is the crate version and carries no position
/// WITHIN a line, so the boundary is the line rather than a tag: v2
/// landed inside 0.8.0's development line, after the 0.8.0 tag, and a
/// constant naming a future release would misfile every record this
/// engine writes before that release ships. Reading a tagged-0.8.0
/// journal under v2 refuses nothing it wrote — v2 adds optional
/// properties and takes none away, so every valid v1 record is a valid
/// v2 record — while every engine before that line is dispatched to v1
/// exactly.
///
/// Seat-record v3 (decision 0034 ruling 7) landed in this same line, and
/// so shares this boundary. `engine` carries no position WITHIN a line,
/// so v2 and v3 cannot be told apart by it — both landed after the 0.8.0
/// tag. The newest contract in a line therefore wins, on exactly the
/// argument above: v3 adds an optional property and takes none away, so
/// every valid v2 record is a valid v3 record. The consequence is that
/// no engine string selects v2; it stays published, pinned and directly
/// nameable, but dispatch never chooses it.
const V2_ENGINE: (u64, u64, u64) = (0, 8, 0);

/// The engine line in which seat-record v4 landed (decision 0046 ruling
/// 3, with the commission's erratum: v4, additive on v3). Drawn at the
/// 0.9 line on the same argument as `V2_ENGINE`: `engine` carries no
/// position within a line, v4 adds one optional property and takes none
/// away, so a journal the tagged 0.9.0 or 0.9.1 engine wrote — which
/// carries no `boundary` — validates under v4 exactly as it did under
/// v3, and every engine before the line is dispatched to v3 exactly.
const V4_ENGINE: (u64, u64, u64) = (0, 9, 0);

/// The engine line in which seat-record v5 landed (proposed decision
/// 0056 ruling 7, under the `boundary-record` requirement's amended
/// dispatch). Drawn at the 0.10 line on the same argument as `V2_ENGINE`
/// and `V4_ENGINE`: `engine` carries no position within a line, v5 adds
/// only optional properties and widens only existing enums, so every
/// record the shipped 0.10.0 engine already wrote — the codex launch row
/// carrying `launch: resumed` with no root among them — validates under
/// v5 exactly as it did under v4, and every engine before the line is
/// dispatched to v4 exactly.
///
/// The two conditions v5 adds are scoped on `site_ref`, the one
/// within-row fact only an engine enacting 0056 writes, precisely so
/// that widening this boundary to cover already-written 0.10.0 rows
/// refuses none of them.
const V5_ENGINE: (u64, u64, u64) = (0, 10, 0);

/// The engine line in which seat-record v6 landed (decision 0065 ruling
/// 8, the slice-two CC3/SC4 contract). Drawn at the 0.12 line, the
/// development line on main after the 0.12.0 tag, on the same argument
/// as `V2_ENGINE`: `engine` carries no position within a line, and v6
/// adds only optional properties, keeps v5's 80-byte bound and turn
/// dependency on every unattributed row, and scopes both widenings on
/// the attribution group no earlier engine wrote. So every record the
/// tagged 0.12.0 engine already wrote validates under v6 exactly as it
/// did under v5, and the 0.10 and 0.11 lines are dispatched to v5.
const V6_ENGINE: (u64, u64, u64) = (0, 12, 0);

/// The engine line in which seat-record v7 landed (decision 0109 ruling
/// 1, slice 0109a1). Drawn at the 0.14 line, on the same argument as
/// `V2_ENGINE`: `engine` carries no position within a line. The tagged
/// 0.14.0 and 0.15.0 engines are v6-era writers in that line, and main's
/// version still reads 0.15.0 after the tag, so the version cannot tell
/// them from this contract's writer. v7 therefore adds only optional
/// properties — `findings`, `follow_ups`, `covered` and `checked_head` on
/// the successful result, and `authored` on a checkpoint — and its one
/// new refusal, a checkpoint's nested `result` closed as a successful
/// result is, is scoped on `authored`, as `V5_ENGINE`'s conditions are
/// on `site_ref`: the within-row fact only this contract's writer emits,
/// which v6's closed checkpoint refuses, so no v6-era row carries it
/// (fix round 0109a1r4, K5). So every record the tagged 0.14.0 and 0.15.0
/// engines wrote validates under v7 exactly as it did under v6, and the
/// 0.12 and 0.13 lines are dispatched to v6, where any of the five is
/// refused.
const V7_ENGINE: (u64, u64, u64) = (0, 14, 0);

/// The engine line in which seat-record v8 landed (decision 0075 ruling
/// 2, with its addendum of 2026-11-21). Drawn at v7's own line, on the
/// same argument as `V2_ENGINE`: `engine` carries no position within a
/// line, and v8 only opens `transcript.kind` and `root_session.kind` from
/// closed lists to a grammar every listed kind fits. Its one refusal
/// beyond the grammar, `none` as a root session kind, v7's closed list
/// already made. So every record any 0.14-line or later engine wrote
/// validates under v8 exactly as it did under v7, and, as with v2, no
/// engine string selects v7: the newest contract in a line wins.
const V8_ENGINE: (u64, u64, u64) = V7_ENGINE;

/// The engine line in which seat-record v9 landed: cache-write tier
/// breakdown (`cache_write_5m_tokens`, `cache_write_1h_tokens`) and bounded
/// per-model `model_usage`. Drawn at the 0.17 line on the same argument as
/// `V5_ENGINE` and `V7_ENGINE`: `engine` carries no position within a line,
/// and the tagged 0.17.0 engine wrote v8 records. Built-in 0.17.0 drivers
/// serialize Rust `u64` integers and validate under v9, while strict `u64`
/// count decoding on 0.17+ deliberately refuses hypothetical tagged 0.17.0
/// custom `exec`-script float-encoded counts such as `output_tokens: 5.0`
/// (per the 2026-12-06 operator ruling on Decision 0035's 2026-12-05
/// addendum); engines before 0.17 dispatch to non-strict v1..v8 and refuse
/// v9-only fields.
const V9_ENGINE: (u64, u64, u64) = (0, 17, 0);

/// The engine line in which seat-record v10 landed (decision 0179):
/// credits, billed requests and the context usage ratio. Drawn at the 0.20
/// line, the development line on main after the 0.20.0 tag, on the same
/// argument as `V2_ENGINE`: `engine` carries no position within a line, and
/// v10 adds only optional properties and keeps v9's strict count decoding,
/// so every record the tagged 0.20.0 engine wrote validates under v10
/// exactly as it did under v9. The 0.17 through 0.19 lines are dispatched
/// to v9, where any of the new properties is refused.
const V10_ENGINE: (u64, u64, u64) = (0, 20, 0);

macro_rules! seat_record_versions {
    ($($version:ident => $contract:ident),+ $(,)?) => {
        /// Which seat-record contract a record is judged against.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum SeatRecordVersion {
            $($version),+
        }

        impl SeatRecordVersion {
            /// The published file this version validates against, named in
            /// the refusal so a reader knows which contract was applied.
            pub fn contract(self) -> &'static str {
                match self {
                    $(Self::$version => $contract),+
                }
            }

            /// Resolve the published contract path carried by a refusal.
            pub fn from_contract(contract: &str) -> Option<Self> {
                match contract {
                    $($contract => Some(Self::$version),)+
                    _ => None,
                }
            }
        }
    };
}

seat_record_versions! {
    V1 => CONTRACT_V1,
    V2 => CONTRACT_V2,
    V3 => CONTRACT_V3,
    V4 => CONTRACT_V4,
    V5 => CONTRACT_V5,
    V6 => CONTRACT_V6,
    V7 => CONTRACT_V7,
    V8 => CONTRACT_V8,
    V9 => CONTRACT_V9,
    V10 => CONTRACT_V10,
}

impl SeatRecordVersion {
    /// The contract the named engine wrote. An engine string that does
    /// not parse as `major.minor.patch` is treated as older than the
    /// boundary: a version this binary cannot read is not a licence to
    /// admit fields its writer could not have produced.
    pub fn of_engine(engine: &str) -> SeatRecordVersion {
        // Three arms, not four, and the missing one is the point: v2 and
        // v3 share the 0.8.0 line (see `V2_ENGINE`), so no engine string
        // can select v2 — the newest contract in a line always wins. v2
        // stays a published, pinned contract and a version a caller can
        // name directly to judge a record against it; it is simply never
        // what dispatch chooses. `V2_ENGINE` still draws v1's boundary,
        // `V4_ENGINE` draws v3's (decision 0046), `V5_ENGINE` draws v4's
        // (proposed decision 0056 ruling 7), `V6_ENGINE` draws v5's
        // (decision 0065 ruling 8), and `V8_ENGINE`, which is `V7_ENGINE`,
        // draws v6's (decision 0109 ruling 1). v7 is v2's case again: v8
        // shares its line (see `V8_ENGINE`), so dispatch never chooses v7.
        // `V9_ENGINE` draws v8's boundary and `V10_ENGINE` draws v9's
        // (decision 0179).
        match semver_triple(engine) {
            Some(version) if version >= V10_ENGINE => SeatRecordVersion::V10,
            Some(version) if version >= V9_ENGINE => SeatRecordVersion::V9,
            Some(version) if version >= V8_ENGINE => SeatRecordVersion::V8,
            Some(version) if version >= V6_ENGINE => SeatRecordVersion::V6,
            Some(version) if version >= V5_ENGINE => SeatRecordVersion::V5,
            Some(version) if version >= V4_ENGINE => SeatRecordVersion::V4,
            Some(version) if version >= V2_ENGINE => SeatRecordVersion::V3,
            _ => SeatRecordVersion::V1,
        }
    }

    /// The contract a run writes under, from the `engine` its manifest
    /// names. The append fence and the export and verify sweeps all ask
    /// this, so they cannot read one run two ways. A manifest that names
    /// no engine is read under v1: the older contract refuses fields newer
    /// contracts added (while `v9` and later additionally tightens count decoding on
    /// `0.17`+ records by refusing JSON float-encoded integers like `5.0`).
    pub(crate) fn of_manifest(engine: Option<&str>) -> SeatRecordVersion {
        engine.map_or(SeatRecordVersion::V1, SeatRecordVersion::of_engine)
    }

    /// The older of two seat-record contract versions, capping admitted
    /// fields at the older contract (while `v9` additionally tightens
    /// integer count decoding on `0.17`+ records over `v1..v8`).
    fn stricter(self, other: Self) -> Self {
        if (self as u8) <= (other as u8) {
            self
        } else {
            other
        }
    }

    /// Every distinct contract version in the intersection of `self` and
    /// `other` (`older` first, then `newer` when they differ), so both
    /// [`crate::chain::fence`] and [`crate::ports::validate_seat_records`]
    /// enforce older-contract additive refusals first and then any
    /// non-monotonic newer rules (such as v9 strict-integer count decoding).
    pub(crate) fn intersection(self, other: Self) -> impl Iterator<Item = SeatRecordVersion> {
        let older = self.stricter(other);
        let newer = (self != other).then_some(if older == self { other } else { self });
        std::iter::once(older).chain(newer)
    }

    fn source(self) -> &'static str {
        match self {
            SeatRecordVersion::V1 => SCHEMA_V1,
            SeatRecordVersion::V2 => SCHEMA_V2,
            SeatRecordVersion::V3 => SCHEMA_V3,
            SeatRecordVersion::V4 => SCHEMA_V4,
            SeatRecordVersion::V5 => SCHEMA_V5,
            SeatRecordVersion::V6 => SCHEMA_V6,
            SeatRecordVersion::V7 => SCHEMA_V7,
            SeatRecordVersion::V8 => SCHEMA_V8,
            SeatRecordVersion::V9 => SCHEMA_V9,
            SeatRecordVersion::V10 => SCHEMA_V10,
        }
    }

    /// Whether this version carries decision 0109 ruling 1's gate report
    /// and the engine's `authored` checkpoint: v7, and every later version,
    /// each of which keeps it.
    pub(crate) fn carries_gate_report(self) -> bool {
        match self {
            SeatRecordVersion::V1
            | SeatRecordVersion::V2
            | SeatRecordVersion::V3
            | SeatRecordVersion::V4
            | SeatRecordVersion::V5
            | SeatRecordVersion::V6 => false,
            SeatRecordVersion::V7
            | SeatRecordVersion::V8
            | SeatRecordVersion::V9
            | SeatRecordVersion::V10 => true,
        }
    }

    /// Whether this version enforces v9 accounting invariants, as v9 and
    /// every later version do (cache-write
    /// tiers, per-model `model_usage`, and strict `u64` integer decoding on
    /// accounting count fields).
    pub(crate) fn carries_v9_accounting(self) -> bool {
        match self {
            SeatRecordVersion::V1
            | SeatRecordVersion::V2
            | SeatRecordVersion::V3
            | SeatRecordVersion::V4
            | SeatRecordVersion::V5
            | SeatRecordVersion::V6
            | SeatRecordVersion::V7
            | SeatRecordVersion::V8 => false,
            SeatRecordVersion::V9 | SeatRecordVersion::V10 => true,
        }
    }

    /// Where this version's compiled validator is kept, compiled once on
    /// first use by [`validation`]. A version's bytes, contract and cache
    /// are its row of this table, so a new version is added here alone.
    fn compiled(self) -> &'static OnceLock<jsonschema::Validator> {
        match self {
            SeatRecordVersion::V1 => &VALIDATOR_V1,
            SeatRecordVersion::V2 => &VALIDATOR_V2,
            SeatRecordVersion::V3 => &VALIDATOR_V3,
            SeatRecordVersion::V4 => &VALIDATOR_V4,
            SeatRecordVersion::V5 => &VALIDATOR_V5,
            SeatRecordVersion::V6 => &VALIDATOR_V6,
            SeatRecordVersion::V7 => &VALIDATOR_V7,
            SeatRecordVersion::V8 => &VALIDATOR_V8,
            SeatRecordVersion::V9 => &VALIDATOR_V9,
            SeatRecordVersion::V10 => &VALIDATOR_V10,
        }
    }
}

/// `major.minor.patch`, ignoring any pre-release or build suffix.
fn semver_triple(version: &str) -> Option<(u64, u64, u64)> {
    let core = version
        .split(['-', '+'])
        .next()
        .filter(|core| !core.is_empty())?;
    let mut parts = core.split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let triple = (next()?, next()?, next()?);
    match parts.next() {
        Some(_) => None,
        None => Some(triple),
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("seat record at journal seq {seq} violates {contract} at {path}")]
pub struct SeatRecordError {
    pub seq: u64,
    pub path: String,
    /// The published contract the record was judged against.
    pub contract: &'static str,
    /// The settled member whose marked payload the fence refused, by its
    /// exact tag, carried as data where the refusal is made (fix round
    /// 0109a1r8, M4), so no reader recovers it from `path`, which a tag
    /// holding `/` would cut. `None` for every other refusal. Boxed, so the
    /// errors that carry a refusal grow by one pointer, within clippy's
    /// large-error bound.
    pub settled_member: Option<Box<String>>,
}

static VALIDATOR_V1: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V2: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V3: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V4: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V5: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V6: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V7: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V8: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V9: OnceLock<jsonschema::Validator> = OnceLock::new();
static VALIDATOR_V10: OnceLock<jsonschema::Validator> = OnceLock::new();

#[cfg(test)]
mod tests;
#[cfg(test)]
mod v10_tests;
#[cfg(test)]
mod v7_tests;
#[cfg(test)]
mod v8_tests;
#[cfg(test)]
mod v9_tests;
