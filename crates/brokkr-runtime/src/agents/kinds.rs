//! The kinds a seat record names (decision 0075 ruling 2, seat-record v8):
//! a transcript kind and a root session kind are declared by the harness's
//! adapter, not listed in a frozen contract. The schema admits the
//! grammar; the engine's writer, here, refuses a kind the seat's own
//! harness does not declare, and anything at a kind place that is not a
//! declared kind, on every road, whether or not a schema judges it after.
//! A verifier judges a record by the schema alone; a reader acts on a kind
//! only at a seat-record place and only where it was judged, as item 3 of
//! decision 0075's addendum of 2026-11-21 states once.
//!
//! A seat's harness is the built-in driver its own command runs and the
//! adapter its site answers to (the selected candidate's provider, or the
//! adapter the compile pins for an inline model-bearing built-in driver).
//! Each adapter is judged apart: loading another adapter changes no
//! seat's admission (the controller's rulings Q1, R1 and R3 of
//! 2026-11-21).

use std::collections::BTreeMap;

use brokkr_protocol::adapter_data::{
    AdapterKind, CodexRejoinStanding, DeclaredRootRejoin, TranscriptKind, V7RejoinPolicy,
    AGY_REJOIN_STANDINGS, REJOIN_SEAT_CLASS,
};
use brokkr_protocol::{driver_kind, driver_kinds, AttemptOutcome, AttemptReport};
use serde::de::IgnoredAny;
use serde::Deserialize;
use serde_json::Value;

use super::{Adapter, Adapters, ResumeAssessment, ResumeShape, ResumeStatus};
use crate::argv::Dispatch;
use crate::bundle::built_in_model_driver;

/// Whether `name` holds a secret marker, `[secret:NAME]` with `NAME` in
/// the binding grammar (decision 0012's #1213 addendum, K2): the form the
/// mask writes over a bound value, and nothing a name merely shares with
/// it. A rewritten name cannot identify a kind place or a native tool.
pub(crate) fn masked(name: &str) -> bool {
    (name.split("[secret:").skip(1)).any(|rest| {
        rest.split_once(']')
            .is_some_and(|(binding, _)| brokkr_hands::secret::valid_name(binding))
    })
}

/// The transcript kind that locates nothing, and needs no declaration.
const NONE: &str = "none";

/// The one seat-record v8 kind grammar in `brokkr-core`, held to the
/// contract's pattern by `kinds::tests::the_kind_grammar_is_the_contracts`
/// (#1227 Y2).
pub(crate) use brokkr_core::seat::is_record_kind_word as kind_word;

/// Whether `kind` is one of v7's closed vocabulary: a kind a built-in
/// driver writes, or `none`. A reader acts on these as it did before v8.
pub(crate) fn v7_kind(kind: &str) -> bool {
    kind == NONE || driver_kinds().contains(&kind)
}

/// Which place of a seat record names a kind. Seat-record v8 defines
/// three: a checkpoint's `transcript` and `root_session`
/// (`$defs/checkpoint`), and a result's `transcript` (`$defs/result`),
/// whether the result stands alone or is nested in a checkpoint beside
/// `authored`. A checkpoint's nested `result` is otherwise any object,
/// which the schema judges for nothing, so the writer judges both of its
/// places there too; a nested `root_session` is refused by the closed
/// `$defs/result` wherever the schema judges one.
///
/// `$defs/record_fields` names a `transcript` too, and no definition
/// refers to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Member {
    Transcript,
    RootSession,
    ResultTranscript,
    ResultRootSession,
}

impl Member {
    fn is_transcript(self) -> bool {
        match self {
            Member::Transcript | Member::ResultTranscript => true,
            Member::RootSession | Member::ResultRootSession => false,
        }
    }
}

impl std::fmt::Display for Member {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Member::Transcript => "transcript",
            Member::RootSession => "root session",
            Member::ResultTranscript => "nested result's transcript",
            Member::ResultRootSession => "nested result's root session",
        })
    }
}

/// An adapter's `record_kinds`: the transcript kind its harness writes,
/// and the root session kind where the harness confirms one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordKinds {
    pub(crate) transcript: String,
    pub(crate) root_session: Option<RootKind>,
}

/// A declared root session kind, and `resume_shape`, the non-empty list
/// of distinct shapes of the adapter's `resume` its seats rejoin by
/// (the controller's ruling R14 of 2026-11-22; decision 0075 addendum
/// of 2026-12-01, #1492). A string and a one-member list normalize to
/// the same vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RootKind {
    pub(crate) kind: String,
    pub(crate) resume_shape: Vec<String>,
}

/// How an adapter's `record_kinds` fails to name the shape or non-empty
/// list of distinct shapes its root session kind rejoins by (ruling R14;
/// decision 0075 addendum of 2026-12-01, #1492).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RootShapeUnmet {
    #[error("declares a 'root_session' kind and no 'resume_shape' it rejoins by")]
    Unnamed,
    #[error("names a 'resume_shape' and declares no 'root_session' kind to rejoin")]
    Rootless,
    #[error("names an empty 'resume_shape' list")]
    Empty,
    #[error("names 'resume_shape' '{0}' more than once")]
    Repeated(String),
    #[error("names 'resume_shape' '{0}', which its 'resume' does not declare")]
    Undeclared(String),
}

/// What one seat's harness declares (the controller's rulings R1 to R3 of
/// 2026-11-21): the adapter its site answers to, where it answers to one,
/// and the built-in driver the seat's own command runs, read from the
/// argv the site spawns and never from an adapter. A site that answers to
/// no adapter — an inline raw command, an inline exec site, a site no
/// plan covers — keeps v7's closed vocabulary, which is what it could
/// write before v8: no adapter exists to hold a declaration for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SeatKinds {
    adapter: Option<AdapterKinds>,
    driver: Option<AdapterKind>,
}

/// What one adapter adds to a seat's harness: its `record_kinds`, and where
/// `record_kinds` names a root session kind and `resume_shape`, the root kind
/// paired with the adapter's rejoin set — only the shapes named in
/// `resume_shape` whose status is `supported`, the only status a driver's
/// resume gate enables (decision 0056 ruling 5). Both [`SeatKinds::rejoins`]
/// and [`SeatKinds::rejoin_assessment`] read that one rejoin set so an unnamed
/// shape buys no offer and never enters the driver's assessment (ruling R14;
/// decision 0075 addendum of 2026-12-01, rule R5; #1492). Never a driver.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AdapterKinds {
    declared: Option<RecordKinds>,
    rejoin: Option<(String, ResumeAssessment)>,
    resume: ResumeAssessment,
}

impl AdapterKinds {
    fn of(adapter: &Adapter) -> AdapterKinds {
        let root = (adapter.record_kinds.as_ref()).and_then(|kinds| kinds.root_session.as_ref());
        let rejoin = root.map(|root| {
            let shapes = root
                .resume_shape
                .iter()
                .filter_map(|name| {
                    let shape = adapter
                        .resume
                        .shape(name)
                        .filter(|shape| shape.status == ResumeStatus::Supported)?;
                    Some((name.clone(), shape.clone()))
                })
                .collect();
            (root.kind.clone(), ResumeAssessment::new(shapes))
        });
        AdapterKinds {
            declared: adapter.record_kinds.clone(),
            rejoin,
            resume: adapter.resume.clone(),
        }
    }
}

/// The harness of a site no plan covers, which spawns no driver of a
/// harness and answers to no adapter: v7's closed vocabulary.
pub(crate) static UNDECLARED: SeatKinds = SeatKinds {
    adapter: None,
    driver: None,
};

/// What stands at one site, in the words the engine writes into its
/// driver's input as `boundary` and `hands` (decision 0046 ruling 3,
/// decision 0043) and the driver's resume gate matches against the shape
/// it rejoins under. A site whose boundary or hands the engine cannot
/// state has no standing, and is offered no root of a new kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Standing {
    pub(crate) boundary: &'static str,
    pub(crate) hands: &'static str,
}

impl SeatKinds {
    pub(crate) fn keeps_sessions_in_engine_tree(&self, standing: Option<Standing>) -> bool {
        self.driver.is_some_and(|driver| {
            let standing = standing.map(|s| (s.boundary, s.hands));
            standing.is_some_and(|wanted| {
                driver
                    .kept_rejoin_standings()
                    .iter()
                    .any(|&((boundary, hands), _)| wanted == (boundary, hands))
            })
        }) && self.declared_root_session_kind().is_some()
    }

    /// Whether this harness may write `kind` at `member`: the check every
    /// write takes, and the one a stamped offer's transcript takes too
    /// (the controller's ruling R32).
    pub(crate) fn declares(&self, member: Member, kind: &str) -> bool {
        if member.is_transcript() && kind == NONE {
            return true;
        }
        let Some(adapter) = &self.adapter else {
            return driver_kinds().contains(&kind);
        };
        let declared = adapter.declared.as_ref();
        let named = declared.and_then(|declared| match member.is_transcript() {
            true => Some(declared.transcript.as_str()),
            false => (declared.root_session.as_ref()).map(|root| root.kind.as_str()),
        });
        named == Some(kind) || self.driver.and_then(driver_kind) == Some(kind)
    }

    /// The transcript kind this seat's loaded adapter declares in
    /// `record_kinds`, if any (#1227 W6). Carried to the driver through
    /// [`brokkr_protocol::DeclaredTranscriptKind`] so a built-in driver writes
    /// a v8 adapter-declared transcript kind only when the seat's adapter
    /// declares it.
    pub(crate) fn declared_transcript_kind(
        &self,
    ) -> Option<brokkr_protocol::DeclaredTranscriptKind> {
        (self.adapter.as_ref())
            .and_then(|adapter| adapter.declared.as_ref())
            .and_then(|declared| {
                brokkr_protocol::DeclaredTranscriptKind::parse(&declared.transcript).ok()
            })
    }

    /// The root session kind this seat's loaded adapter declares in
    /// `record_kinds`, if any (#1227). Carried to the driver for work seats so
    /// a built-in driver writes a v8 adapter-declared `root_session` kind only
    /// when the seat's adapter declares it.
    pub(crate) fn declared_root_session_kind(
        &self,
    ) -> Option<brokkr_protocol::DeclaredTranscriptKind> {
        (self.adapter.as_ref())
            .and_then(|adapter| adapter.declared.as_ref())
            .and_then(|declared| declared.root_session.as_ref())
            .and_then(|root| brokkr_protocol::DeclaredTranscriptKind::parse(&root.kind).ok())
    }

    /// Whether this harness's adapter declares its kinds (`record_kinds`),
    /// so its only road to an offer is its declared root session kind and
    /// never decision 0030's flat session id (the controller's ruling R5).
    pub(crate) fn declares_its_kinds(&self) -> bool {
        (self.adapter.as_ref()).is_some_and(|adapter| adapter.declared.is_some())
    }

    /// Whether this harness may be offered decision 0030's flat session
    /// id: never where its adapter declares its kinds (the controller's
    /// ruling R5), nor where its driver keeps v7's roads to a rejoin closed
    /// ([`keeps_v7_rejoin`]).
    pub(crate) fn rejoins_by_legacy(&self, standing: Option<Standing>) -> bool {
        if self.declares_its_kinds() {
            return false;
        }
        match keeps_v7_rejoin(self.driver) {
            V7RejoinPolicy::Open => true,
            V7RejoinPolicy::Closed => false,
            V7RejoinPolicy::StandingBound => standing.is_some_and(|s| {
                matches!(
                    CodexRejoinStanding::lookup(s.boundary, s.hands),
                    Some(
                        CodexRejoinStanding::WorkSiteHarness | CodexRejoinStanding::WorkSiteInline
                    )
                ) && codex_standing_supported(s, self.adapter.as_ref())
            }),
        }
    }

    /// Whether a work site of this harness standing at `standing` may be
    /// offered a root of `kind` (the controller's rulings R4 and R11 of
    /// 2026-11-21): one of the three kinds a built-in driver writes, only
    /// where this driver keeps v7's roads open ([`keeps_v7_rejoin`]);
    /// otherwise, only the root session kind this harness's adapter declares
    /// where this driver rejoins a declared root at `standing` under its
    /// named `supported` covering shapes ([`rejoins_declared_root`]), so the
    /// engine offers no wider than the driver's resume gate would rejoin (the
    /// controller's ruling R14 of 2026-11-22). Unknown standing declines. A
    /// Qoder seat reaches only its declared root at a standing paired in its
    /// descriptor (decision 0075 level 2); an agy
    /// seat keeps v7's roads closed and reaches only its declared root at a
    /// standing listed in [`AGY_REJOIN_STANDINGS`] when the shape paired with
    /// that standing is named in `resume_shape`, `supported`, and covers the
    /// site — an adapter's declaration can narrow this and cannot widen it
    /// (#1227 slices 3 and 4, #1492, decision 0075 addendum of 2026-12-01,
    /// rules R2, R4 and R5).
    pub(crate) fn rejoins(&self, kind: &str, standing: Option<Standing>) -> bool {
        if driver_kinds().contains(&kind) {
            return match keeps_v7_rejoin(self.driver) {
                V7RejoinPolicy::Open => true,
                V7RejoinPolicy::Closed => false,
                V7RejoinPolicy::StandingBound => {
                    codex_rejoins(kind, standing, self.adapter.as_ref())
                }
            };
        }
        let (Some(adapter), Some(standing)) = (&self.adapter, standing) else {
            return false;
        };
        adapter.rejoin.as_ref().is_some_and(|(root_kind, shapes)| {
            root_kind == kind
                && rejoins_declared_root(
                    self.driver,
                    standing,
                    shapes,
                    AdapterKind::kept_rejoin_standings,
                )
        })
    }

    /// The resume assessment this harness hands its driver (decision 0075
    /// addendum of 2026-12-01, rule R5; #1492): for an adapter that declares
    /// `record_kinds.resume_shape`, only the shapes in its rejoin set (named
    /// in `resume_shape` and `supported`), taken from the same value
    /// [`Self::rejoins`] decides declared-root offers by, whatever its driver.
    /// A built-in driver whose adapter declares `record_kinds.resume_shape`
    /// without naming its own built-in shape is still offered its v7 root and
    /// fails closed (`unsupported-resume`) because the narrowed assessment
    /// omits the unnamed shape. An adapter with no `resume_shape` (every
    /// shipped built-in) keeps `full` unchanged.
    pub(crate) fn rejoin_assessment(&self, full: Value) -> Value {
        match self
            .adapter
            .as_ref()
            .and_then(|adapter| adapter.rejoin.as_ref())
        {
            Some((_, shapes)) => shapes.value(),
            None => full,
        }
    }

    /// `record`, which seat `seat` wrote, refused unless each of its kind
    /// places is absent or names a kind this harness declares (the
    /// controller's ruling R13 of 2026-11-22). A place outside the
    /// grammar — a string the grammar refuses, a value that is no string,
    /// a place that is not the object the grammar gives — is refused here
    /// on every road, whether or not a schema judges that road after, and
    /// so is a record that is not an object, whose places cannot be read.
    pub(crate) fn admit(&self, record: &Value, seat: &str) -> Result<(), UndeclaredKind> {
        for (member, place) in Named::places(record, seat)? {
            let kind = match place.recorded() {
                None => continue,
                Some(Recorded::Word(word)) if self.declares(member, &word) => continue,
                Some(kind) => kind,
            };
            let seat = seat.to_owned();
            return Err(UndeclaredKind::Named { seat, member, kind });
        }
        Ok(())
    }

    /// `report` with its successful result refused, as a refused
    /// checkpoint's is (decision 0034 ruling 6), when the result names a
    /// kind this harness does not declare. A refusal already in place
    /// stands, and keeps its words. Either way the received result is
    /// judged too, and one naming an undeclared kind is received as the
    /// kind refusal in its place, so no evidence an unresolved cleanup
    /// journals carries the kind (the controller's ruling R10 of
    /// 2026-11-21). A result naming declared kinds is received as it came.
    pub(crate) fn refused(&self, seat: &str, mut report: AttemptReport) -> AttemptReport {
        if let AttemptOutcome::Succeeded { result } = &report.outcome {
            if let Err(refusal) = self.admit(result, seat) {
                let error = refusal.to_string();
                let refusal = AttemptOutcome::Failed { error };
                report.refused.get_or_insert_with(|| refusal.clone());
                report.outcome = refusal;
            }
        }
        report
    }
}

/// Whether a seat whose own command runs `driver` keeps v7's two roads to
/// a rejoin: a root of a kind a built-in driver writes, and decision
/// 0030's flat session id. Qoder's level 1 keeps no session and its level 2
/// driver reaches only its declared kept root (decision 0075), so neither v7
/// road is its road (the controller's ruling Y1 of 2026-11-22). Agy keeps
/// both v7 roads closed too (#1200, #1227 slice 3): an agy seat's only road to an
/// offer is its adapter's declared root under a `supported` covering shape
/// ([`rejoins_declared_root`]).
fn keeps_v7_rejoin(driver: Option<AdapterKind>) -> V7RejoinPolicy {
    driver.map_or(V7RejoinPolicy::Open, AdapterKind::v7_rejoin_policy)
}

/// The resume shape name paired in [`AGY_REJOIN_STANDINGS`] with `standing`
/// (#1227 slices 3 and 4, #1492, decision 0075 addendum of 2026-12-01,
/// rule R5). Its one home is
/// `brokkr_protocol::adapter_data::AGY_REJOIN_STANDINGS`, which the driver
/// reads at the launch (rule R6).
fn agy_rejoin_shape(standing: Standing) -> Option<&'static str> {
    AGY_REJOIN_STANDINGS
        .iter()
        .find(|&((boundary, hands), _)| Standing { boundary, hands } == standing)
        .map(|(_, shape)| *shape)
}

/// Whether `standing` is listed in [`CodexRejoinStanding`] and its paired shape
/// (`work-site` or `boxed-workspace`) is `supported` in `adapter` and covers
/// the site (proposed decision 0056 addendum of 2026-12-08).
fn codex_standing_supported(standing: Standing, adapter: Option<&AdapterKinds>) -> bool {
    let Some(adapter) = adapter else {
        return false;
    };
    let Some(codex_standing) = CodexRejoinStanding::lookup(standing.boundary, standing.hands)
    else {
        return false;
    };
    adapter
        .resume
        .shape(codex_standing.shape())
        .is_some_and(|shape| {
            shape.status == ResumeStatus::Supported
                && shape.covers(REJOIN_SEAT_CLASS, standing.boundary, standing.hands)
        })
}

/// Whether a Codex work site at `standing` may be offered a `codex-thread`
/// root under [`codex_standing_supported`].
fn codex_rejoins(kind: &str, standing: Option<Standing>, adapter: Option<&AdapterKinds>) -> bool {
    kind == TranscriptKind::CodexThread.label()
        && standing.is_some_and(|s| codex_standing_supported(s, adapter))
}

/// Whether a seat whose own command runs `driver` at `standing` may be offered
/// its adapter's declared `record_kinds.root_session` given the adapter's
/// named `supported` `rejoin` shapes. Qoder reaches it only at the
/// standings paired in its descriptor (decision 0075 level 2); Agy reaches
/// it only at a standing listed in
/// [`AGY_REJOIN_STANDINGS`] when the paired shape name is among `rejoin` and
/// covers the site — a declaration can narrow this and cannot widen it (#1492,
/// decision 0075 addendum of 2026-12-01, rule R5). An engine-kept root requires
/// the descriptor's standing and paired shape. Other adapters can use any
/// named `supported` shape that covers the site.
fn rejoins_declared_root(
    driver: Option<AdapterKind>,
    standing: Standing,
    rejoin: &ResumeAssessment,
    kept_standings: impl FnOnce(AdapterKind) -> &'static [((&'static str, &'static str), &'static str)],
) -> bool {
    let policy = driver.map_or(
        DeclaredRootRejoin::AnyCoveringShape,
        AdapterKind::declared_root_rejoin,
    );
    rejoins_declared_root_by(policy, driver, standing, rejoin, kept_standings)
}

fn rejoins_declared_root_by(
    policy: DeclaredRootRejoin,
    driver: Option<AdapterKind>,
    standing: Standing,
    rejoin: &ResumeAssessment,
    kept_standings: impl FnOnce(AdapterKind) -> &'static [((&'static str, &'static str), &'static str)],
) -> bool {
    let covers = |shape: &ResumeShape| {
        shape.covers(
            brokkr_protocol::adapter_data::REJOIN_SEAT_CLASS,
            standing.boundary,
            standing.hands,
        )
    };
    match policy {
        DeclaredRootRejoin::Closed => false,
        DeclaredRootRejoin::KeptStandingOnly => driver.is_some_and(|driver| {
            kept_standings(driver)
                .iter()
                .any(|&((boundary, hands), shape)| {
                    standing == Standing { boundary, hands }
                        && rejoin.shape(shape).is_some_and(covers)
                })
        }),
        DeclaredRootRejoin::MeasuredStandings => agy_rejoin_shape(standing)
            .and_then(|paired| rejoin.shape(paired))
            .is_some_and(covers),
        DeclaredRootRejoin::AnyCoveringShape => match driver.map(kept_standings) {
            Some(standings) if !standings.is_empty() => {
                standings.iter().any(|&((boundary, hands), shape)| {
                    standing == Standing { boundary, hands }
                        && rejoin.shape(shape).is_some_and(covers)
                })
            }
            _ => rejoin.0.values().any(covers),
        },
    }
}

/// The built-in driver `argv` dispatches, if it names one.
fn built_in(argv: &[String]) -> Option<AdapterKind> {
    match Dispatch::of(argv) {
        Dispatch::Driver { kind, .. } => AdapterKind::parse(kind),
        Dispatch::Raw => None,
    }
}

/// What each loaded adapter adds to a seat's harness, by provider. The
/// built-in drivers' kinds are declared by the drivers that write them
/// ([`driver_kind`]) and are never held in an adapter, so no shipped
/// adapter carries them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclaredKinds(BTreeMap<String, AdapterKinds>);

impl DeclaredKinds {
    /// Every adapter's declarations; nothing when no library was loaded.
    pub(crate) fn of(adapters: Option<&Adapters>) -> DeclaredKinds {
        let adapters = adapters.into_iter().flat_map(Adapters::providers);
        DeclaredKinds(
            adapters
                .map(|adapter| (adapter.provider.clone(), AdapterKinds::of(adapter)))
                .collect(),
        )
    }

    /// Merge another stage's adapter declarations into this set (decision 0136,
    /// Slice 2).
    pub(crate) fn extend(&mut self, other: DeclaredKinds) {
        self.0.extend(other.0);
    }

    /// The harness of a site that spawns `argv`, for `provider` where a
    /// candidate was selected (the controller's rulings R1 and R3): the
    /// built-in driver `argv` runs, beside the selected provider's
    /// adapter, or, at an inline site, the adapter the compile pins for
    /// that site's model-bearing built-in driver ([`built_in_model_driver`])
    /// and no other. Inline exec and an inline raw command answer to none.
    pub(crate) fn seat(&self, provider: Option<&str>, argv: &[String]) -> SeatKinds {
        let driver = built_in(argv);
        let pinned = provider.or_else(|| {
            driver
                .filter(|kind| kind.keeps_sessions_in_engine_tree())
                .map(AdapterKind::command_name)
                .or_else(|| built_in_model_driver(argv))
        });
        SeatKinds {
            adapter: pinned.and_then(|provider| self.0.get(provider)).cloned(),
            driver,
        }
    }
}

/// The kind places of one record, read once as types. A place that does
/// not read as a kind is read as what it is, refused by [`Place::recorded`],
/// and never keeps its siblings from being read.
#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    transcript: Place,
    #[serde(default)]
    root_session: Place,
    #[serde(default)]
    result: Nested,
}

impl Named {
    fn places(record: &Value, seat: &str) -> Result<[(Member, Place); 4], UndeclaredKind> {
        // Only the record and its result name kind places. Keys deeper
        // inside either object are judged by the grammar of the place,
        // where it reads them, or are outside kind admission altogether.
        let root = record.as_object();
        let result = record.get("result").and_then(Value::as_object);
        let mut keys = [root, result]
            .into_iter()
            .flatten()
            .flat_map(|map| map.keys());
        if keys.any(|key| masked(key)) {
            return Err(UndeclaredKind::Masked {
                seat: seat.to_owned(),
            });
        }
        let named = root
            .and_then(|_| Self::deserialize(record).ok())
            .ok_or_else(|| UndeclaredKind::Unread {
                seat: seat.to_owned(),
            })?;
        let nested = match named.result {
            Nested::Members(nested) => nested,
            Nested::Sequence(_) | Nested::Other(_) | Nested::Absent => Members::default(),
        };
        // A nested result's root session is no place seat-record v8
        // defines: the closed result of an authored row refuses it, and
        // the open object of any other row is judged for nothing. The
        // check stays, and fails closed (the controller's ruling R30).
        Ok([
            (Member::Transcript, named.transcript),
            (Member::RootSession, named.root_session),
            (Member::ResultTranscript, nested.transcript),
            (Member::ResultRootSession, nested.root_session),
        ])
    }
}

/// A record's nested `result`: an object whose kind places are read, or
/// anything else, which names no kind place. An array is held apart so it
/// is never read as an object's members by position.
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum Nested {
    Sequence(Sequence),
    Members(Members),
    Other(IgnoredAny),
    #[default]
    Absent,
}

/// Any array, read as nothing but that it is one.
struct Sequence;

impl<'de> Deserialize<'de> for Sequence {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<IgnoredAny>::deserialize(deserializer).map(|_| Sequence)
    }
}

#[derive(Default, Deserialize)]
struct Members {
    #[serde(default)]
    transcript: Place,
    #[serde(default)]
    root_session: Place,
}

/// One kind place as it read: absent, an object naming a string `kind`,
/// or anything else (an array first, so it is never read as an object by
/// position). `Absent` is only ever the default of a missing place:
/// `Other` reads every present value the variants before it do not,
/// `null` included.
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum Place {
    Sequence(Sequence),
    Kinded {
        kind: String,
    },
    Other(IgnoredAny),
    #[default]
    Absent,
}

impl Place {
    /// What this place records: nothing where it is absent, its kind
    /// where that is one word of v8's grammar, and otherwise a kind
    /// outside the grammar, whatever it holds.
    fn recorded(self) -> Option<Recorded> {
        match self {
            Place::Absent => None,
            Place::Kinded { kind } if kind_word(&kind) => Some(Recorded::Word(kind)),
            Place::Kinded { .. } | Place::Sequence(_) | Place::Other(_) => Some(Recorded::Outside),
        }
    }
}

/// A kind a record names, as a refusal may echo it: one word of v8's
/// grammar, quoted, or a place outside the grammar, which is never
/// echoed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recorded {
    Word(String),
    Outside,
}

impl std::fmt::Display for Recorded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Recorded::Word(word) => write!(f, "'{word}'"),
            Recorded::Outside => f.write_str("outside seat-record v8's grammar"),
        }
    }
}

/// A record that names a kind the seat's harness does not declare, or
/// whose kind places cannot be read, refused, naming the seat that wrote
/// it (decision 0075 ruling 2; the controller's ruling R13 of 2026-11-22).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum UndeclaredKind {
    #[error(
        "seat '{seat}' recorded {member} kind {kind}, which the seat's harness does not \
         declare (decision 0075 ruling 2)"
    )]
    Named {
        seat: String,
        member: Member,
        kind: Recorded,
    },
    /// A record that is not an object: its root is the place, outside the
    /// grammar, in [`Recorded::Outside`]'s words (the controller's ruling
    /// R21 of 2026-11-22).
    #[error(
        "seat '{seat}' recorded its record's root {}, so the kinds it names cannot be read \
         (decision 0075 ruling 2)",
        Recorded::Outside
    )]
    Unread { seat: String },
    /// A masked member name may have hidden one of the kind places.
    #[error(
        "seat '{seat}' recorded a masked key where kind places are read \
         (decision 0075 ruling 2)"
    )]
    Masked { seat: String },
}

#[cfg(test)]
pub(crate) mod tests;
