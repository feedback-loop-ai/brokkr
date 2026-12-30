//! Declarative bundles: policy + one seat per phase (decision 0005).
//! `compile` validates before anything runs and produces the pinned
//! content-addressed manifest. Rejections here are the executable slice
//! of the constitutional lint: a bundle that could reach ship around the
//! protected review phase, name a result no rule covers, or reference a
//! missing role never loads at all.

use brokkr_hands::hands::HandsSpec;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::policy::Machine;
// The test modules reach it through `use super::*`.
#[cfg(test)]
use brokkr_core::policy::is_declarable;
use brokkr_core::realms::Boundary;
use serde_json::{json, Map, Value};
use thiserror::Error;

/// A `SequenceStep` a test writes by hand, with no compiled endings: a
/// step the compiler never saw has none (decision 0050, ruling 7). The
/// `#[macro_use]` on the module imports it for every in-crate test.
#[cfg(test)]
macro_rules! uncompiled_sequence_step {
    ($($field:tt)*) => {
        $crate::bundle::SequenceStep {
            $($field)*
            ends_on: Vec::new(),
            hard_results: Vec::new(),
            residual: brokkr_core::findings::ResidualPair::declared_in::<&str>(&[]),
            declares_change: false,
        }
    };
}

mod agent_site;
use agent_site::*;
mod addresses;
pub(crate) use addresses::bounded_site;
use addresses::*;
mod local_tools;
pub(crate) use local_tools::inline_codex_refusal;
pub use local_tools::RESULT_PATH;
use local_tools::*;
mod sandbox_admission;
use sandbox_admission::*;
mod site_policy;
pub(crate) use site_policy::dispatch_driver;
use site_policy::*;
mod binding;
use binding::*;
pub(crate) use binding::{
    bound_input_under, bounded_reference, missing_clause, owned_input_under, Binding, BoundInput,
    Held, InputFault, OwnerIdentity, Place, ReadStage, Supplied,
};
#[cfg(test)]
pub(crate) use binding::{owned_input, READ_HOOK};
mod charter_verification;
use charter_verification::*;
pub use charter_verification::{
    charter_text, charters_as_started, charters_intact, site_charter_text,
};
mod manifest;
pub(crate) use manifest::layer_drift;
use manifest::*;
mod declarations;
use declarations::*;
mod aggregate;
mod approval;
pub use approval::ApprovalCompileError;
mod assemble;
mod capability_record;
pub mod chain;
pub use chain::ChainError;
mod charters;
pub mod compose;
pub mod crew;
pub use crew::{CrewError, CrewRequest, CrewSeatSpec, CrewSource, DEFAULT_CREWS_DIR};
pub mod entry;
mod expand;
mod gate;
mod gate_read;
mod harness_gate;
pub use gate::{GateAssessment, WorkSite};
pub use gate_read::GateReadCompileError;
mod invocation;
use invocation::body_manifest;
mod mcp;
mod model_policy;
mod opened;
mod origins;
mod parse;
mod phases;
mod pinned_refusal;
use pinned_refusal::pinned_script_under;
#[cfg(test)]
use pinned_refusal::{pinned_key, pinned_script, PinnedScriptRefusal};
mod pins;
mod reference;
mod replay;
mod route_credential;
pub use route_credential::RouteCredentialSite;
mod route_policy;
mod sandbox;
pub(crate) mod sequence;
mod site_form;
mod site_key;
mod survey;
mod tier;
mod walk;

pub(crate) use aggregate::{
    laws_of, MemberFindings, MemberLaw, MemberLaws, MemberVerdict, PanelJoin,
};
pub use aggregate::{Aggregate, BodyRefusal, SelectCase};
use capability_record::{record_capabilities, CapabilityWalk};
#[cfg(test)]
use charters::parse_role;
use charters::parse_role_under;
pub(crate) use compose::CONTAINER_PROFILE_KEY;
use compose::{Ancestor, COMPOSE_PREFIX};
pub use expand::expand_command;
pub(crate) use expand::expand_lowering;
use harness_gate::{admit_harness_gate, measured, SiteLaw};
pub use invocation::Invocation;
pub(crate) use mcp::{McpContribution, McpIntent};
pub(crate) use model_policy::{built_in_model_driver, short_flag};
#[cfg(test)]
use model_policy::{command_pins_model, effort_exempt};
use model_policy::{enforce_model_pins, inline_route_pin, model_unpinned, route_pin};
use model_policy::{ModelPin, MODEL_FLAG};
use opened::Opened;
#[cfg(test)]
use parse::SeatScope;
use parse::SiteCompiler;
use reference::{
    bind_charter, inline_adapter, judge_mapped_hands, resolved_candidates, ReferenceAt,
};
use route_policy::{judge_link, RouteLink};
use sandbox::{inline_codex_fragment, judge_sandbox_link, refuse_authored_sandbox, SandboxAsk};
use sequence::parse_sequence;
use site_form::SiteRole;
#[cfg(test)]
use site_form::{refuse_amendments, refuse_boundary_key, refuse_confine};
pub(crate) use site_key::SiteKey;
pub use survey::{survey, survey_at, survey_with, Survey};
pub use tier::{ProvisionalRefusal, RealmLaw};
use walk::{
    refuse_oversized, refuse_unlisted_consumed, skipped_path_under, unpinned_active_input,
    walk_digests, walk_keys, Walk,
};

#[cfg(test)]
use crate::agents::{resolve_route, Lowering, TrustTier};
use crate::agents::{Adapter, Adapters, Candidate, EgressClass, HandsNotice, Sandbox};
use crate::argv::{Dispatch, Executable};
use crate::dialect::{Dialect, DialectPhase};
use crate::phase_name;
use crate::places::Shelves;
use brokkr_protocol::native_controls::{Origin, Segment, TemplateExpectation};

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DRIVER_PROTOCOL: u32 = 1;

#[derive(Debug, Error)]
pub enum CompileError {
    #[error("bundle: {0}")]
    Invalid(String),
    /// A refusal by capability authority (decision 0065): a grant, an
    /// abstract definition, a tool dialect or a seat's resolution. It
    /// reads exactly as `Invalid` does; it is a variant of its own so that
    /// `brokkr resume` can tell "the pinned authority cannot be
    /// reproduced here" from any other compile failure and refuse through
    /// the manifest-mismatch door with capabilities named (design D7).
    /// The whole line, `bundle: ` and any composition-chain note included,
    /// renders through the protocol's one refusal sink: one line, at most
    /// 512 scalar values (rebuild unit 12-fix-e; design D6).
    #[error("{}", capability_line(.0))]
    Capability(String),
    #[error("bundle io: {0}")]
    Io(#[from] std::io::Error),
    #[error("bundle json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("bundle policy: {0}")]
    Policy(#[from] brokkr_core::PolicyError),
    /// A composed bundle's `Policy` refusal and its chain note.
    #[error("bundle: bundle policy: {0} ({1})")]
    ComposedPolicy(Box<brokkr_core::PolicyError>, String),
    #[error("bundle: {0}")]
    Provisional(ProvisionalRefusal),
    /// GP2 (decision 0065 slice two, U3c): an inline site's verified
    /// charter names an ask it writes in no DATA paragraph.
    #[error("bundle: {0}")]
    Charter(crate::agents::charter_data::CharterRefusal),
    /// A layer naming what its origin may not compose from (#697).
    #[error("bundle: {0}")]
    Shelf(crate::places::ShelfRefusal),
    /// A seat that cannot be the folder's own (decision 0091 ruling 1).
    #[error("bundle: {0}")]
    Folder(compose::FolderSeatRefusal),
    /// A body the engine can never take (decision 0109 follow-ups, #1221).
    #[error("bundle: {0}")]
    Body(BodyRefusal),
    /// A crew binding refusal (decision 0136, Slice 1).
    #[error("bundle: {0}")]
    Crew(#[from] crew::CrewError),
    /// A recipe outline or ordered chain refusal (decision 0136, Slice 2).
    #[error("bundle: {0}")]
    Chain(Box<chain::ChainError>),
    /// An opt-in `approvals` gate declaration refusal (decision 0147).
    #[error("bundle: {0}")]
    Approval(#[from] approval::ApprovalCompileError),
    /// An invalid or disallowed opt-in `gate_read` policy (decision 0109 ruling 11; decision 0154).
    #[error("bundle: {0}")]
    GateRead(#[from] GateReadCompileError),
}
impl From<chain::ChainError> for CompileError {
    fn from(error: chain::ChainError) -> Self {
        CompileError::Chain(Box::new(error))
    }
}

/// How [`CompileError::Capability`] renders.
fn capability_line(reason: &str) -> String {
    brokkr_protocol::native_controls::bounded_line(&format!("bundle: {reason}"))
}
/// The engine-owned inputs live with the policy that reads them, because
/// the loader's presence refusal (decision 0050, ruling 1) exempts them.
pub use brokkr_core::policy::{is_engine_owned, ENGINE_OWNED_INPUTS, REALM_FACTS};

/// The two results synthesized by a dialect exec for each phase. This is
/// also the vocabulary recorded on every compiled dialect step, so dispatch
/// and sequence-boundary reasoning cannot drift apart.
pub(crate) fn dialect_results(phase: &str) -> [&'static str; 2] {
    match DialectPhase::parse(phase) {
        Some(DialectPhase::Clarify) => ["clear", "ambiguous"],
        Some(DialectPhase::Analyze) => ["consistent", "drift"],
        None if phase == phase_name::VERIFY => ["pass", "fail"],
        Some(DialectPhase::Specify | DialectPhase::Design | DialectPhase::Tasks) | None => {
            ["drafted", "fail"]
        }
    }
}
#[derive(Debug, Clone)]
pub struct Seat {
    /// True when every invocation site in this seat is a gate. The runtime
    /// uses the compiled fact to enforce a stable repository HEAD around the
    /// whole effect — but only where the effect has no inner spans of its
    /// own. A sequence, all-gate or mixed, is watched per step instead: a
    /// step carries its own class, and that step is the gate.
    pub gate: GateAssessment,
    pub results: Vec<String>,
    pub limits: Limits,
    /// Typed facts this seat may supply (decision 0007). Anything else a
    /// seat sends is dropped before evaluation and never enters the
    /// journal record. Defaults to the non-engine-owned inputs the
    /// phase's own rules reference.
    pub inputs: Vec<String>,
    /// Secret NAMES this seat binds (decision 0012) — exactly parallel
    /// to the 0007 input declaration: declared or dropped. Bundles and
    /// digests carry names only; values live in the operator-side store
    /// and are resolved by the exec driver at spawn time, never here.
    pub secrets: Vec<String>,
    pub body: SeatBody,
    pub gate_read: Option<brokkr_core::gate_read::GateReadPolicy>,
}
/// One agent session, a parallel panel joined by a declared
/// deterministic rule, or a serial sequence of named steps (decision
/// 0002's sanctioned forms: composition INSIDE the executor — one
/// effect, one typed result at the boundary; inner structure is
/// journaled as checkpoint evidence).
///
/// Decision 0008's `driver.confine` no longer rides here: decision 0046
/// ruling 5 retired it into the `container` boundary the realm declares,
/// and the field is refused by name until slice (iii) measures that
/// boundary (see [`site_form::refuse_confine`]).
#[derive(Debug, Clone)]
pub enum SeatBody {
    /// One driver or a panel, the single carrying its own class.
    Invocation(Invocation),
    /// Named steps run one after another INSIDE one effect: later steps
    /// see earlier steps' result objects as context, and the FINAL
    /// step's result is the effect's single typed result.
    Sequence { steps: Vec<SequenceStep> },
    /// A strategy-selected body (decision 0041 ruling 7). Cases contain
    /// only the three executable body forms above; selection itself never
    /// nests, so one journal fact resolves this to one ordinary body.
    Select {
        cases: BTreeMap<String, SeatBody>,
        default: Option<Box<SeatBody>>,
    },
}
#[derive(Clone, Copy)]
pub enum ExecutableBody<'a> {
    Invocation(&'a Invocation),
    Sequence { steps: &'a [SequenceStep] },
}

/// The delivery classes which can reach a selected seat. `escalate` parks
/// in triage and therefore is not a selectable delivery route.
pub const SELECT_STRATEGIES: [&str; 4] = ["chore", "feature", "design", "engine"];

impl SeatBody {
    /// Resolve the body from the folded journal. `None` means the journal
    /// carries no triage result and this selector has no default.
    pub fn selected<'a>(
        &'a self,
        strategy: Option<&str>,
    ) -> Option<(ExecutableBody<'a>, Option<&'a str>)> {
        let (body, case) = match self {
            SeatBody::Select { cases, default, .. } => {
                match strategy.and_then(|key| cases.get_key_value(key)) {
                    Some((key, body)) => (body, Some(key.as_str())),
                    None => (default.as_deref()?, Some("default")),
                }
            }
            body => (body, None),
        };
        let executable = match body {
            SeatBody::Invocation(invocation) => ExecutableBody::Invocation(invocation),
            SeatBody::Sequence { steps } => ExecutableBody::Sequence { steps },
            SeatBody::Select { .. } => return None,
        };
        Some((executable, case))
    }

    pub fn selected_is_gate(&self, strategy: Option<&str>, ordinary: bool) -> bool {
        match self {
            SeatBody::Select { cases, default } => strategy
                .and_then(|case| cases.get(case))
                .or(default.as_deref())
                .is_some_and(SeatBody::is_gate),
            _ => ordinary,
        }
    }

    pub(crate) fn is_gate(&self) -> bool {
        matches!(self.assess(), GateAssessment::AllGate)
    }
}

impl Seat {
    pub fn has_gate(&self) -> bool {
        matches!(self.gate, GateAssessment::AllGate)
    }
}

#[derive(Debug, Clone)]
pub struct SequenceStep {
    pub name: String,
    pub class: SeatClass,
    /// A non-final step's own closed vocabulary. The final step is the
    /// seat boundary and therefore receives the seat's vocabulary.
    pub results: Vec<String>,
    pub body: StepBody,
    /// The words this non-final step reports that end the sequence
    /// (decision 0050, ruling 7): the seat's words no later step the
    /// sequence can reach can emit, plus the phase's hard words. Derived
    /// at compile from the step's words, the seat's vocabulary and the
    /// composed table; never serialized, recomputed at compile and on
    /// resume. Empty for the final step, which ends the sequence.
    pub ends_on: Vec<String>,
    /// The subset of `ends_on` that is the phase's hard vocabulary, so the
    /// journal can say a hard word ended the sequence rather than an
    /// unreachable one.
    pub hard_results: Vec<String>,
    /// The residual pair its seat compiles, which a gate step's or a panel
    /// step's word is bound to before a later step runs (decision 0109).
    pub residual: brokkr_core::findings::ResidualPair,
    /// Whether its seat's compiled input set declares `change`, read at
    /// compile from the seat scope, a select case's included (#1221 E).
    pub declares_change: bool,
}

#[derive(Debug, Clone)]
pub struct DialectExecution {
    pub argv: Vec<String>,
    pub state: Option<Vec<String>>,
}

/// A sequence step's body: one driver, or a panel joined by a declared
/// aggregate — the same two forms a seat itself may take.
#[derive(Debug, Clone)]
pub enum StepBody {
    /// One driver or a panel; the step holds the single's class.
    Invocation(Invocation<()>),
    /// A realm-dialect validator or deterministic loop check.
    Dialect { execution: DialectExecution },
}

#[derive(Debug, Clone)]
pub struct PanelMember {
    pub name: String,
    pub role_path: PathBuf,
    pub command: Vec<String>,
    pub candidates: Vec<Candidate>,
    pub written: Vec<String>,
    pub class: SeatClass,
    /// What its word answers to, compiled at its site (decision 0109).
    pub(crate) law: MemberLaw,
}

pub(crate) const MICROVM_GATE: &str = "microvm cannot attest a gate";

/// Which side of decision 0021 ruling 1 a driver-bearing site sits on.
/// Work sites produce output the machine checks; gate sites ARE the
/// check, and nobody stands behind the judges. The division is bundle
/// data declared per site — the engine holds no roster of which phase
/// judges, exactly as it holds no roster of which vendor is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatClass {
    Work,
    Gate,
}

impl SeatClass {
    fn parse(name: &str) -> Option<SeatClass> {
        match name {
            "work" => Some(SeatClass::Work),
            "gate" => Some(SeatClass::Gate),
            _ => None,
        }
    }

    /// The class of a whole that judges exactly when `gate` says it does.
    fn of(gate: bool) -> SeatClass {
        match gate {
            true => SeatClass::Gate,
            false => SeatClass::Work,
        }
    }
}

/// Per-seat autonomy limits (decision 0006). Defaults keep the old
/// behavior: one attempt, one-hour deadline.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_attempts: u64,
    pub timeout_seconds: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_attempts: 1,
            timeout_seconds: 3600,
        }
    }
}

/// The confinement state of one execution site's hands (design D10 F1).
///
/// `Unknown` is not `none`: a site the compiler registered but never
/// resolved must never read as an affirmative no-hands fact, because the
/// adapter gate spends that absence as permission.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum HandsState {
    /// Registered, but no declaration established whether this site has
    /// hands. Never reads as `none`.
    #[default]
    Unknown,
    /// The site's own declaration was read successfully and establishes
    /// no hands.
    NoHands,
    /// The site's declaration (or resolved agent) carries these hands.
    Hands(HandsSpec),
}

/// One site's pinned driver digests, keyed by provider: the shape both
/// decision 0021's witness and decision 0035's effortless-listing witness
/// carry, merged into the manifest's `drivers` projection.
pub type DriverDigests = Map<String, Value>;

/// Every execution-site-owned fact of one compiled label (design D10 F1):
/// the resume assessment, the pinned driver digests, the hands state, the
/// agent resolution record and the inline driver evidence. One value, so
/// the whole family relocates at once when a dialect wrapper changes the
/// executing coordinate — a sixth field follows the value rather than
/// needing a fifth remembered move.
#[derive(Debug, Clone, Default)]
pub struct SiteFacts {
    pub inline_resume: Option<Value>,
    pub pin_drivers: Option<DriverDigests>,
    /// Operator-declared replay mode for this site (`none` unless a single-body
    /// `exec` site declared `deduplicates`, decision 0006 2026-10-11 addendum).
    pub replay: brokkr_core::replay::ReplayMode,
    pub hands: HandsState,
    pub record: Option<Value>,
    pub driver: Option<DriverDigests>,
    /// The resolved chain of an agent-backed site, kept beside its record
    /// so the capability pass judges exactly the candidates the site will
    /// run (decision 0065). Empty for an inline site.
    pub chain: Vec<Candidate>,
    /// Decision 0065 ruling 5: what this site asks for and, per provider
    /// candidate, what it holds. `None` only until the capability pass has
    /// run; the engine refuses to launch a model site that still has none.
    pub capabilities: Option<crate::capabilities::SiteCapabilities>,
    /// #430: the model ids each of those candidates is served on, as the
    /// compile read them, in candidate order; sealed beside them.
    pub(crate) pins: Vec<crate::capabilities::manifest::ModelPins>,
    pub(crate) snapshot: Option<crate::snapshot::SnapshotConfig>,
    /// Second council H6: the charter this site's AGENT was resolved with,
    /// bound to the pin its library record carries. An agent's charter
    /// stands outside every layer's file map, so nothing at the dispatch
    /// door used to compare it — `charter_drift` answered `None` and the
    /// launch went ahead on whatever the file said by then. The binding is
    /// carried outside the manifest, because the path is the host's and
    /// bundle identity is not.
    /// Rebuild unit 17: every site with a charter carries it, an inline
    /// site's bound to the layer that declared its role, so its owner is
    /// selected where the site is compiled and never guessed from a path.
    /// `None` at an exec site, which has no charter.
    pub charter: Option<CharterPin>,
    /// Decision 0065 slice one (design D5.2): the EFFECTIVE typed local
    /// declaration of this executable site — the office's narrowed by the
    /// site's, or the inline site's own. `None` is a site the local pass
    /// never visited; `Some` with both fields unspecified is a visited site
    /// that declared nothing. Containers never own one. Private compile
    /// data: not a manifest field and not a grant.
    pub local: Option<crate::agents::LocalTools>,
    /// #896 round 2: the office's declared hands access; `None` inline.
    pub access: Option<brokkr_protocol::native_controls::Access>,
    /// Rebuild unit 5b (design D5.3, D5.7): an inline Claude or LaneTally
    /// site's typed allow, lowered by the engine onto its adapter's tool
    /// permissions. The engine appends it behind the authored command as
    /// its own `local` segment at dispatch; the authored command never
    /// carries it. `None` at every other site.
    pub inline_local: Option<crate::agents::LocalLowering>,
    /// Rebuild unit 5c (operator ruling of 2026-09-24): the permission
    /// template the site's adapter declares behind its driver verb, taken
    /// where `inline_local` is and nowhere else. The engine appends it as
    /// its own `template` segment between the authored command and the
    /// lowered list. `None` where the allow does not lower or the adapter
    /// declares no template.
    pub inline_template: Option<Segment>,
    /// Rebuild unit 5c-fix (operator ruling of 2026-09-24, item 2): the
    /// adapter's declaration of that template as a typed fact, separate
    /// from the segment above, which is what is emitted. The engine fills
    /// the expected state from this fact alone, so a template omitted or
    /// altered on its way into the command has something to contradict.
    /// Recorded exactly where `inline_local` is — `Declared` with the
    /// expanded argv, or `None` for an adapter that declares no template —
    /// and `None` (unrecorded) at every other site.
    pub declared_template: Option<TemplateExpectation>,
    /// Rebuild unit 5d (operator ruling of 2026-09-25, "narrow"): an inline
    /// Codex seat's typed sandbox class, lowered onto the fragment its
    /// adapter declares for the seat's class. The engine appends it behind
    /// the authored command as its own `local` segment at dispatch, as it
    /// appends `inline_local`. `None` at every other site.
    pub inline_sandbox: Option<InlineSandbox>,
    /// Rebuild unit 14a1: the adapter's declared dialect an inline site's
    /// command is composed from, recorded where its typed declaration was
    /// lowered — the permission flag its allow lowered onto, and the
    /// fragment its class lowered onto as declared, tokens unexpanded, and
    /// (operator ruling (B) of 2026-09-27) where the site has hands, the
    /// `hands.workspace` fragment its driver's adapter declares.
    /// `Some` at every inline site [`record_inline_tools`] visited, `None`
    /// at every other; read through [`SiteFacts::inline_serving`].
    pub inline_dialect: Option<crate::agents::DeclaredDialect>,
    /// Rebuild unit 14a4a (operator ruling (B) of 2026-09-27): an inline
    /// site's hands, served like an agent's — the `hands.workspace` fragment
    /// its dialect carries, through the compile's expansion as an agent's
    /// `hands` segment is. The engine appends it behind every other segment
    /// of the site's command at dispatch, and the box expands its tokens.
    /// `None` at a site whose dialect carries no hands fragment.
    pub inline_hands: Option<Segment>,
    /// Inline built-in model driver notice (decision 0069), read only when no candidate serves the
    /// site; agent sites carry theirs on each `Candidate`, witnessed through `pin_drivers`.
    pub inline_hands_notice: Option<HandsNotice>,
    /// Decision 0065 slice two, U1f (SI2, MB1): inline site MCP server set from hands & driver
    /// (dialect steps record `NoModelSurface`; `None` at agent, panel, sequence, select, or
    /// unsupported sites; agent candidates carry theirs in their own composition).
    pub(crate) inline_mcp: Option<McpIntent>,
    /// Adapter-declared route credential for an INLINE site (R1, R2; names only).
    pub(crate) inline_route_credential: Option<crate::agents::RouteCredential>,
}

/// One inline Codex seat's lowered sandbox (rebuild unit 5d): the class
/// its typed declaration names, the engine's `local` segment expressing
/// it — the adapter's `hands.harness` fragment for the seat's class, whose
/// `{result_path}` the engine fills at dispatch — and the result door that
/// fragment opens: `last-message` at a gate, `file` at a work seat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSandbox {
    pub class: Sandbox,
    pub segment: Segment,
    pub door: crate::agents::ResultDoor,
}

/// Every charter one compile bound, keyed by the path the seat will be told
/// from, with every binding a site selected for that path. Held on the
/// [`Bundle`] rather than only per site, so the pin survives every
/// projection of the site facts (second council H6; rebuild unit 17).
pub type CharterPins = BTreeMap<PathBuf, BTreeSet<CharterPin>>;

/// One charter as the compile bound it (second council H6; rebuild unit 17,
/// design D7): the owner selected with the site, the reference as written,
/// the path the seat is told, and the digest the owner already pins for
/// those bytes. Rebuild unit 18-fix-b (council F1, F2): with the [`Binding`]
/// the compile's bound read verified — both keys and the file it read — and
/// who the owner's directory was when that same read reached it. A pin is
/// built only from such a read ([`CharterPin::of`]), never from a path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CharterPin {
    pub owner: CharterOwner,
    pub reference: String,
    pub path: PathBuf,
    pub digest: String,
    pub(crate) binding: Binding,
    pub(crate) directory: OwnerIdentity,
}

/// Who pins a charter (rebuild unit 17): the layer that declared an inline
/// role, with the key its file map pins the role under, or the library an
/// agent was loaded from, with its own contained root.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum CharterOwner {
    Layer { dir: PathBuf, key: String },
    Library { agent: String, root: PathBuf },
}

impl CharterOwner {
    /// The owner's canonical directory: the declaring layer's, or the
    /// library's own.
    pub fn root(&self) -> &PathBuf {
        match self {
            CharterOwner::Layer { dir, .. } => dir,
            CharterOwner::Library { root, .. } => root,
        }
    }
}

impl CharterPin {
    /// The pin of the charter `bound` read from `owner`'s directory by
    /// [`owned_input`]: its digest, its binding and who that read found the
    /// owner's directory to be, all from the one read.
    pub(crate) fn of(
        owner: CharterOwner,
        reference: &str,
        path: PathBuf,
        bound: &BoundInput,
    ) -> CharterPin {
        CharterPin {
            owner,
            reference: reference.to_string(),
            path,
            digest: sha256_bytes(&bound.bytes),
            binding: bound.held.binding.clone(),
            directory: bound
                .held
                .owner
                .clone()
                .expect("a charter is read through its owner's directory"),
        }
    }

    /// The owner and the key a dispatch refusal names. A layer is found by
    /// its exact directory, never by the longest root a path starts with;
    /// `None` where no layer of this bundle is that directory.
    fn named(&self, bundle: &Bundle) -> Option<(String, String)> {
        match &self.owner {
            CharterOwner::Layer { dir, key } => {
                let name = compose::layer_name(bundle, dir)?;
                Some((format!("layer '{name}'"), key.clone()))
            }
            CharterOwner::Library { agent, .. } => Some((
                format!("agent '{agent}'"),
                self.path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            )),
        }
    }
}

impl SiteFacts {
    /// The hands this site resolved, when it has any. `Unknown` and
    /// `NoHands` both answer `None`; the two are told apart by the
    /// `hands` state itself, never by this answer.
    pub fn hands_spec(&self) -> Option<&HandsSpec> {
        match &self.hands {
            HandsState::Hands(spec) => Some(spec),
            _ => None,
        }
    }

    /// Rebuild unit 14a1: an inline site's typed serving inputs — its
    /// recorded dialect, no pins (the recipe writes its own model and
    /// effort) and the typed hands this site resolved. `None` at a site
    /// with no inline composition, whose candidates carry theirs.
    pub fn inline_serving(&self) -> Option<crate::agents::ServingInputs> {
        Some(crate::agents::ServingInputs {
            dialect: self.inline_dialect.clone()?,
            pins: Vec::new(),
            spec: self.hands_spec().cloned(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Bundle {
    pub name: String,
    /// Human-facing library metadata. Empty only for legacy or system
    /// bundles that predate the contributor recipe catalogue.
    pub description: String,
    /// A relative cost band, not a quote; provider rates remain outside
    /// the control-plane contract.
    pub cost: String,
    pub dir: PathBuf,
    /// Every layer's directory, leaf first — `[dir]` for a recipe that
    /// composed nothing. The box binds the root that owns an exec site's
    /// script, and the unboxed dispatch checks its script directory at spawn
    /// (decision 0046 ruling 4), so an inherited seat's script is judged
    /// against the layer that wrote it.
    pub roots: Vec<PathBuf>,
    /// Every layer's origin, leaf first, as `roots` (#697 ruling 5).
    pub origins: Vec<crate::places::Origin>,
    /// The boundary this bundle was compiled under (decision 0046 ruling
    /// 1): the operated realm's word, `namespace` in no realm. Pinned per
    /// hands site in the manifest's `boundary` map, and the one word the
    /// engine composes every site with hands from (design DD3).
    pub boundary: Boundary,
    /// The engine executable every `{brokkr}` was expanded to (#349, ask
    /// 8), carried to the engine so its spawns name the same binary.
    /// Machine-local, so never digested.
    pub executable: Executable,
    /// The composition chain, nearest ancestor first (decision 0017).
    /// Empty unless the recipe extends another.
    pub chain: Vec<Ancestor>,
    /// The folder layer a seat was taken from, last in `roots` (0091).
    pub folder: Option<Ancestor>,
    pub machine: Machine,
    pub seats: BTreeMap<String, Seat>,
    pub manifest: Value,
    /// Decision 0043: the sites whose hands are one boxed tool, keyed as
    /// the manifest's `hands` key is — seat, `seat:member`, `seat:step`,
    /// `seat:step:member` — and as the engine labels the driver seat.
    pub hands: BTreeMap<String, HandsSpec>,
    /// The resume assessment each INLINE driver-bearing site's adapter
    /// declares, keyed as `hands` is. An agent-resolved site carries its
    /// assessment on the selected `Candidate`; a raw `driver.command`
    /// does not resolve through the library, so the compiler reads the
    /// adapter it names and carries the closed assessment here for the
    /// engine to place in the driver's private start context (proposed
    /// decision 0056 ruling 5). Absent for a site whose driver no adapter
    /// declares, which the driver reads as unmeasured — never implicit
    /// support.
    pub inline_resume: BTreeMap<String, Value>,
    /// The canonical execution-site family (design D10 F1). Every fact a
    /// dialect wrapper must carry to the executing coordinate lives in
    /// one `SiteFacts` per label, so relocation moves the whole family.
    /// The engine reads confinement and assessment facts from here;
    /// `hands` and `inline_resume` beside it are serialization
    /// projections, never separately mutable authorities.
    pub sites: BTreeMap<String, SiteFacts>,
    /// Second council H6: the library pin of every agent charter this
    /// compile resolved, consulted at the dispatch door for a charter no
    /// layer's file map keys.
    pub charters: CharterPins,
    /// The resolved host/realm container profile pinned for `boundary: container`
    /// runs (from `request.workspace`, never the mutable worktree, #1570).
    pub container_profile: Option<brokkr_hands::hands::ContainerProfile>,
    /// The phase every path to a non-stop terminal must traverse.
    pub protected_phase: String,
    /// Every protected phase enforced across standalone or chain stages.
    pub protected_phases: Vec<String>,
    /// Resolved typed recipe outline (decision 0136, Slice 2).
    pub outline: brokkr_core::chain::RecipeOutline,
    /// Flattened chain runtime state (default/empty for standalone recipes).
    pub chain_state: chain::ChainState,
    /// Typed crew manifest record when a crew was bound to this bundle.
    pub crew_record: Option<brokkr_core::crew::CrewManifestRecord>,
    /// Dialect-owned prose, resolved once at compile time and keyed by the
    /// phase whose office receives it. Review is supplied only to the
    /// spec-compliance member by the engine.
    pub dialect_prompts: BTreeMap<String, String>,
    pub(crate) approvals: BTreeMap<String, brokkr_core::approval::ApprovalGateRule>,
    /// The kinds this compile's adapters let a seat write (decision 0075 ruling 2); never digested.
    pub declared_kinds: crate::agents::DeclaredKinds,
}

/// The default library roots, resolved against the current working
/// directory exactly as `--recipes-dir` is. Read ONLY when a seat, panel
/// member or sequence step actually references an agent, which is what
/// makes a missing library a non-event for every bundle that inlines.
pub const DEFAULT_AGENTS_DIR: &str = "agents";
pub const DEFAULT_ADAPTERS_DIR: &str = "adapters";

/// The adapters a capability pass resolves against, and why there are none
/// where a load failed: what [`mcp::candidate_capabilities`] and
/// [`mcp::inline_capabilities`] are handed.
#[derive(Clone, Copy)]
struct CapabilityAdapters<'a> {
    adapters: Option<&'a Adapters>,
    unloaded: Option<&'a str>,
}

impl<'a> CapabilityAdapters<'a> {
    fn loaded(adapters: &'a Adapters) -> Self {
        CapabilityAdapters {
            adapters: Some(adapters),
            unloaded: None,
        }
    }

    /// Adapters no site opened, or an optional read that failed to load;
    /// adapters that loaded are read as `loaded` ([`Opened`]).
    fn unloaded(pinned: Option<&'a Result<Adapters, String>>) -> Self {
        CapabilityAdapters {
            adapters: None,
            unloaded: pinned
                .and_then(|loaded| loaded.as_ref().err())
                .map(String::as_str),
        }
    }
}

/// The realm one compile stands in: the name it pins, the dialect it was
/// given, and the law its boundary and provisional offices come from. A
/// parameter object so `compile_as` and `assemble` do not repeat the same
/// tuple, which also keeps the two signatures from reading as one clone.
pub(in crate::bundle) struct CompileRealm<'a> {
    pub(in crate::bundle) name: Option<&'a str>,
    pub(in crate::bundle) dialect: Option<&'a Dialect>,
    pub(in crate::bundle) law: RealmLaw,
    pub(in crate::bundle) crew: Option<crew::CrewInput<'a>>,
}

impl Bundle {
    /// Compile against the default `agents/` and `adapters/` roots.
    pub fn compile(dir: &Path) -> Result<Bundle, CompileError> {
        Bundle::compile_with(
            dir,
            Path::new(DEFAULT_AGENTS_DIR),
            Path::new(DEFAULT_ADAPTERS_DIR),
        )
    }

    /// Compile in no realm: the library's default dialect and the
    /// `namespace` boundary, which is what every bundle meant before
    /// decision 0046 named the word.
    pub fn compile_with(
        dir: &Path,
        library_root: &Path,
        adapters_root: &Path,
    ) -> Result<Bundle, CompileError> {
        Self::compile_under(dir, library_root, adapters_root, Boundary::Namespace)
    }

    /// Compile in no named realm but under a stated boundary — what
    /// `brokkr doctor` does for the realm it discovered, whose dialect it
    /// reports separately — or under a stated law, which also names the
    /// world's provisional offices.
    pub fn compile_under(
        dir: &Path,
        library_root: &Path,
        adapters_root: &Path,
        law: impl Into<RealmLaw>,
    ) -> Result<Bundle, CompileError> {
        Self::compile_unmapped(
            dir,
            library_root,
            adapters_root,
            law,
            library_root.parent().unwrap_or(Path::new("")),
        )
    }

    /// [`Bundle::compile_under`] with the operator's configuration
    /// directory named rather than inferred (decision 0065; design D2):
    /// without a map, the abstract definitions and tool dialects are read
    /// under the OPERATED repository, which a `--repo` makes a different
    /// directory from the one the library stands in. The context grants
    /// nothing either way; the root only locates what a seat's ask is
    /// checked against.
    pub fn compile_unmapped(
        dir: &Path,
        library_root: &Path,
        adapters_root: &Path,
        law: impl Into<RealmLaw>,
        operator_root: &Path,
    ) -> Result<Bundle, CompileError> {
        let leaf = (dir, &Shelves::default());
        Self::compile_unmapped_on(leaf, library_root, adapters_root, law, operator_root, None)
    }

    /// [`Bundle::compile_unmapped`] of the bundle at `leaf`'s directory,
    /// composed across `leaf`'s shelves (#697).
    pub(crate) fn compile_unmapped_on(
        leaf: (&Path, &Shelves),
        library_root: &Path,
        adapters_root: &Path,
        law: impl Into<RealmLaw>,
        operator_root: &Path,
        crew: Option<&crew::CrewRequest>,
    ) -> Result<Bundle, CompileError> {
        let default_path = library_root
            .parent()
            .unwrap_or(Path::new(""))
            .join("dialects/openspec.json");
        let default = if default_path.is_file() {
            Some(
                Dialect::load(&default_path)
                    .map_err(|error| CompileError::Invalid(error.to_string()))?
                    .0,
            )
        } else {
            None
        };
        Self::compile_as_with_crew(
            &Executable::current(),
            leaf,
            (library_root, adapters_root),
            (None, default.as_ref(), law.into()),
            &crate::capabilities::CapabilityContext::no_grants(
                crate::capabilities::UNMAPPED,
                operator_root,
            ),
            (operator_root, crew),
        )
    }

    /// Compile in a named realm. Supplying this context makes the dialect
    /// requirement enforceable before any journal is opened, and pins the
    /// realm's boundary into the bundle's identity (decision 0046 ruling
    /// 1). Compilation consults no machine: a realm declaring `seatbelt`
    /// compiles and pins the word, and the refusal that stops a run under
    /// it comes at start.
    pub fn compile_with_realm(
        dir: &Path,
        library_root: &Path,
        adapters_root: &Path,
        realm_name: Option<&str>,
        dialect: Option<&Dialect>,
        boundary: Boundary,
    ) -> Result<Bundle, CompileError> {
        // No grant context was supplied, so there is none: the explicit
        // no-grant context, never a skipped denial (decision 0065 ruling
        // 4). The operator's configuration directory is the one the
        // library and the default dialect already stand in.
        let capabilities = crate::capabilities::CapabilityContext::no_grants(
            realm_name.unwrap_or(crate::capabilities::UNMAPPED),
            library_root.parent().unwrap_or(Path::new("")),
        );
        Self::compile_with_capabilities(
            dir,
            library_root,
            adapters_root,
            realm_name,
            dialect,
            boundary,
            &capabilities,
        )
    }

    /// Compile under an explicit capability context (decision 0065; design
    /// D2): the operated realm, what it grants, and where the operator's
    /// definitions and tool dialects live. Every other entry point reaches
    /// here with the no-grant context; only a caller that read the
    /// operator's realm map can supply a grant, which is what makes the
    /// realm the one place a capability is granted.
    pub fn compile_with_capabilities(
        dir: &Path,
        library_root: &Path,
        adapters_root: &Path,
        realm_name: Option<&str>,
        dialect: Option<&Dialect>,
        law: impl Into<RealmLaw>,
        capabilities: &crate::capabilities::CapabilityContext,
    ) -> Result<Bundle, CompileError> {
        let (leaf, roots) = ((dir, &Shelves::default()), (library_root, adapters_root));
        let engine = Executable::current();
        Self::compile_as(
            &engine,
            leaf,
            roots,
            (realm_name, dialect, law.into()),
            capabilities,
            library_root.parent().unwrap_or(Path::new("")),
        )
    }

    /// [`Bundle::compile_with_capabilities`] of the bundle at `leaf`'s
    /// directory, composed across `leaf`'s shelves (#697 ruling 3), for the
    /// engine executable `engine`, the one value its every `{brokkr}`
    /// expands to and the compiled bundle carries to the engine (#349, ask
    /// 8).
    pub(crate) fn compile_as(
        engine: &Executable,
        leaf: (&Path, &Shelves),
        roots: (&Path, &Path),
        realm: (Option<&str>, Option<&Dialect>, RealmLaw),
        capabilities: &crate::capabilities::CapabilityContext,
        workdir: &Path,
    ) -> Result<Bundle, CompileError> {
        Self::compile_as_with_crew(engine, leaf, roots, realm, capabilities, (workdir, None))
    }

    /// The agent roots ride through: composition resolves the bundle,
    /// then agent references inside the RESOLVED seats resolve against
    /// the library and adapters (decisions 0016 and 0017 layered), and
    /// every `{brokkr}` expands to `engine`.
    pub(in crate::bundle) fn assemble(
        dir: &Path,
        mut resolved: compose::Resolved,
        (library_root, adapters_root): (&Path, &Path),
        engine: &Executable,
        realm: CompileRealm<'_>,
        capabilities: &crate::capabilities::CapabilityContext,
        workdir: &Path,
    ) -> Result<Bundle, CompileError> {
        let CompileRealm {
            name: realm_name,
            dialect,
            law,
            crew,
        } = realm;
        // Decision 0065 (design D4 steps 1 and 2): the operated realm's
        // grants are judged BEFORE any seat is looked at — every
        // definition, every selected dialect, every restriction, and the
        // two realm-wide refusals. None of them can become an optional
        // drop, because no ask has been read yet.
        let authority = crate::capabilities::Authority::load(capabilities.clone())
            .map_err(CompileError::Capability)?;
        let config = &resolved.document;
        let name = resolved.name.clone();
        let description = assemble::config_text(config, "description");
        let cost = assemble::config_text(config, "cost");
        let table = phases::table(&resolved, realm_name, dialect)?;
        let outline = chain::outline::resolve_standalone_outline(&name, config, &table.machine)?;
        let authority = authority.with_minimum(table.declared_minimum);
        let wrapped_verify = assemble::wrapped_verify(table.uses_dialect, dialect);
        let charters = Charters::default();
        let roots = (library_root, adapters_root);
        let crew = crew
            .map(|input| input.into_resolved(&crew::crews_dir_for(library_root), workdir))
            .transpose()?
            .flatten();
        let at = (&authority, &resolved, engine, &charters);
        let mut seated = survey::seat(at, roots, (dialect, law), &table, workdir, crew)?;
        let compile = &mut survey::Refusals::Compile;
        seated.settle(&table.machine, adapters_root, compile)?;
        seated.wrap(wrapped_verify, compile)?;
        // Every compiled step's endings, after the dialect wrapper has
        // written the synthetic verify sequence (decision 0050, ruling 7).
        for (phase, seat) in &mut seated.seats {
            let protected = *phase == table.protected_phase;
            sequence::stamp_endings(
                &table.machine,
                &resolved.name,
                (phase, protected),
                &seat.results,
                &mut seat.body,
            )?;
        }
        let assemble::Seated {
            boundary,
            agents,
            sites,
            seats,
            crew,
            ..
        } = seated;
        let phases::Table {
            machine,
            dialect_prompts,
            protected_phase,
            ..
        } = table;

        let declared_kinds = crate::agents::DeclaredKinds::of(agents.loaded());
        let capability_record = assemble::capability_record(&authority, &agents, &sites);
        let select_records = assemble::select_records(&seats);
        let projections = assemble::projections(&sites);
        assemble::seal_layers(&agents.reads, &mut resolved, charters)?;
        let mut manifest = manifest_for(
            dir,
            &name,
            &resolved.chain,
            projections.manifest_records(&select_records, capability_record),
            (boundary, crate::container::hands_boundary(boundary)),
            &resolved.leaf_digests(),
        )?;
        let folder = resolved.pin_folder(&mut manifest);
        let ext =
            assemble::pin_extensions(crew.as_ref(), &sites, &resolved, &machine, &mut manifest)?;
        Ok(Bundle {
            declared_kinds,
            hands: projections.hands,
            inline_resume: projections.inline_resume,
            sites,
            charters: ext.charters,
            name,
            description,
            cost,
            dir: dir.to_path_buf(),
            roots: resolved.roots,
            origins: resolved.origins,
            boundary,
            executable: engine.clone(),
            chain: resolved.chain,
            folder,
            machine,
            seats,
            manifest,
            protected_phases: vec![protected_phase.clone()],
            container_profile: None,
            protected_phase,
            outline,
            chain_state: chain::ChainState::default(),
            crew_record: ext.crew_record,
            dialect_prompts,
            approvals: ext.approvals,
        })
    }

    /// Returns `true` when `phase` is a protected review phase of this bundle
    /// or of any stage in a flattened chain (decision 0005; decision 0136).
    pub(crate) fn is_protected_phase(&self, phase: &str) -> bool {
        self.protected_phases.iter().any(|p| p == phase)
    }

    pub fn manifest_digest(&self) -> String {
        brokkr_core::canonical::sha256_hex(&self.manifest)
    }
}

/// The box the compiler builds for every dialect `validate`/`check` step
/// (decision 0042 ruling 4). Public so `brokkr doctor` probes the
/// dialect's tool inside the SAME box its gate will run in, instead of
/// answering for the host PATH while the gate runs with `$HOME` unbound
/// (issue #218). One function, two readers: a spec that changes here
/// changes both the box that runs and the box doctor measures.
pub fn dialect_gate_hands() -> HandsSpec {
    HandsSpec::default()
}

/// The synthetic boxed exec gate the compiler builds for a dialect
/// validate or check step (decision 0042 ruling 4), shared by the two
/// sites that build one. Under `harness` and `open` the step is refused
/// here, before the gate law runs: its argv is the realm's dialect
/// declaration and not the bundle's own pinned script, which is the one
/// thing decision 0046 ruling 4 admits at an unboxed gate, and a design
/// note may not widen a ruling (design DD8; decision 0042's addendum,
/// ruling 1). A decision that admits the step deletes this arm.
fn dialect_gate_site(what: &str, boundary: Boundary) -> Result<Value, CompileError> {
    if !boundary.is_boxed() {
        return Err(CompileError::Invalid(format!(
            "dialect step '{what}' holds its gate boxed (decision 0042 ruling 4), and under \
             the `{boundary}` boundary no box stands: its command is the realm's dialect \
             declaration, not the bundle's own pinned script, which is all decision 0046 \
             ruling 4 admits at an unboxed gate. Run the realm under a boxed boundary \
             (namespace) until a decision admits the dialect step on the pinned-script terms"
        )));
    }
    Ok(json!({
        "class": "gate",
        "hands": dialect_gate_hands().to_value(),
        "driver": {"command": ["{brokkr}", "driver", "exec", "--"]}
    }))
}

#[cfg(test)]
mod agent_tests;
#[cfg(test)]
mod compose_tests;

#[cfg(test)]
mod model_policy_tests;

#[cfg(test)]
mod sequence_tests;

#[cfg(test)]
pub(crate) mod secret_binding_tests;

#[cfg(test)]
mod tests;
