//! The phases of [`Bundle::assemble`](super::Bundle) after the table
//! (#288, slice F; the table's own is `phases::table`): what the seats
//! open, the seat loop and each seat's results, driver class, limits and
//! inputs, the model pins, the capability pass, the dialect `verify`
//! wrapper, and the manifest's projections of the one canonical site
//! family. `assemble` reads as their sequence.

mod inputs;
mod seat_refusal;

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::findings::ResidualPair;
use brokkr_core::policy::Machine;
use brokkr_core::realms::Boundary;
use brokkr_hands::hands::HandsSpec;
use serde_json::{Map, Value};

use inputs::seat_inputs;
use seat_refusal::{covered_results, declared_results, known_phase, refused, wrapped_body};

use super::parse::{declares_change, SeatScope, SiteCompiler};
use super::site_form::{classify, SEAT};
use super::survey::Refusals;
use super::{
    body_manifest, claim_address, compose, dialect_gate_site, dialect_results, enforce_model_pins,
    enforce_model_policy, fold_driver_facts, owner_index, parse_limits, parse_secrets, phases,
    pins, record_capabilities, record_hands, record_judged_tools, refuse_aliasing_sites,
    refuse_class_without_a_driver, refuse_global_aliasing, relocate_verify_facts, resolved_hands,
    site_facts, Aggregate, CapabilityWalk, CharterPins, Charters, CompileError, Dialect,
    DialectExecution, Invocation, LibraryRead, Limits, Opened, ResolvedSeat, Seat, SeatBody,
    SeatClass, SequenceStep, SiteFacts, SiteKey, SiteLaw, StepBody,
};
use crate::agents::EgressClass;
use crate::argv::Executable;
use crate::capabilities::{Authority, Definitions};
use crate::dialect::Command;
use crate::phase_name;

/// One authoring owner the wrapper moves: its label, its destination under
/// `checks`, and its key.
type Moved = (String, String, SiteKey);

/// The bundle document's top-level `key` text, empty when it writes none.
pub(super) fn config_text(config: &Value, key: &str) -> String {
    config
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// What the COMPOSED seats open, each when a site first needs it: a base
/// may be what carries the agent reference. A dialect phase's wrapper and
/// steps consult the adapters, so they open here.
pub(super) fn open_agents<'a>(
    roots: (&'a Path, &'a Path),
    definitions: &'a Definitions,
    egress_minimum: EgressClass,
    provisional_offices: Vec<String>,
    uses_dialect: bool,
) -> Result<Opened<'a>, CompileError> {
    let mut agents = Opened::new(roots, definitions, egress_minimum, provisional_offices);
    if uses_dialect {
        agents.adapters()?;
    }
    Ok(agents)
}

/// The dialect's `verify` wrapper, applied only AFTER the authoring
/// census (design D10 F2). Wrapping renames the wrapped seat's whole
/// subtree, so a collision it creates or disguises must be decided against
/// every authoring owner before any fact moves.
pub(super) fn wrapped_verify(uses_dialect: bool, dialect: Option<&Dialect>) -> Option<&Command> {
    if uses_dialect {
        dialect.and_then(|dialect| match &dialect.verify {
            crate::dialect::CommandOrUnsupported::Command(command) => Some(command),
            crate::dialect::CommandOrUnsupported::Unsupported(_) => None,
        })
    } else {
        None
    }
}

/// Every composed seat, each through [`compile_seat`], with the resolved
/// agent hands the wrapped verify seat carried.
pub(super) fn compile_seats(
    compiler: &mut SiteCompiler<'_>,
    machine: &Machine,
    resolved: &compose::Resolved,
    wrapped_verify: Option<&Command>,
) -> Result<(BTreeMap<String, Seat>, Option<HandsSpec>), CompileError> {
    // The resolved agent hands the wrapped verify seat carried, kept for
    // the synthetic validator's hands law in the wrapper pass. Only
    // `verify` is ever wrapped, so one slot answers.
    let mut verify_agent_hands: Option<HandsSpec> = None;

    let mut seats = BTreeMap::new();
    for (phase, raw) in &resolved.seats {
        // An inherited seat's `role` and `./`-prefixed argv resolve
        // against the layer that WROTE them, found by name — the
        // resolver never looked inside the seat to learn this.
        let dir = &resolved.roots[resolved.seat_origin[phase]];
        known_phase(machine, phase).map_err(refused)?;
        let seat = compile_seat(
            compiler,
            machine,
            dir,
            phase,
            raw,
            wrapped_verify,
            &mut verify_agent_hands,
        )?;
        seats.insert(phase.clone(), seat);
    }
    if let Some(crew) = &compiler.crew {
        crew.refuse_unmatched()?;
    }
    Ok((seats, verify_agent_hands))
}

/// Decision 0091 refusal 4, where a folder supplied a seat: the recipe's
/// own declaration of it, which the folder's driver and hands replaced
/// before any parser read it, compiles as a compile with no folder
/// compiles it, by the same seat reading ([`compile_seat`]) under the same
/// boundary, adapters and engine, on a scratch compiler whose facts are
/// dropped. Its class, results and limits are the seat's and compiled
/// already, so what this refuses is its driver or its hands, with refusal
/// 4's text. The passes after the seat loop read a model's candidates or a
/// site's asks, and such a seat names no model, as it writes no `role` and
/// a role-less site runs `exec` alone (bound for a model driver by
/// `a_folder_seat_whose_own_driver_a_compile_with_no_folder_refuses_refuses`),
/// and asks what its class asks, as the folder's declaration of the same
/// class does in this compile. The resolver holds refusal 4 at its ruled
/// place for the decision's own case, a seat that declares no driver. A
/// seat whose driver is present but which a compile with no folder would
/// not run is refused as refusal 4 after the resolver's refusals (5, 1, 3,
/// 2, 7), once the seats are compiled.
pub(super) fn hold_own_drivers(
    compiler: &SiteCompiler<'_>,
    machine: &Machine,
    resolved: &compose::Resolved,
    wrapped_verify: Option<&Command>,
) -> Result<(), CompileError> {
    for (phase, own) in &resolved.own_seats {
        let dir = &resolved.roots[own.origin];
        let (mut scratch, mut hands) = (compiler.scratch(), None);
        let compiled = compile_seat(
            &mut scratch,
            machine,
            dir,
            phase,
            &own.raw,
            wrapped_verify,
            &mut hands,
        );
        if compiled.is_err() {
            let seat = phase.clone();
            return Err(CompileError::Folder(
                compose::FolderSeatRefusal::NoOwnDriver { seat },
            ));
        }
    }
    Ok(())
}

/// One seat of a phase the policy has: its form, results, body, driver
/// class, limits and inputs.
fn compile_seat(
    compiler: &mut SiteCompiler<'_>,
    machine: &Machine,
    dir: &Path,
    phase: &str,
    raw: &Value,
    wrapped_verify: Option<&Command>,
    verify_agent_hands: &mut Option<HandsSpec>,
) -> Result<Seat, CompileError> {
    let shape = classify(phase, raw, &SEAT)?;
    let results = seat_results(machine, phase, raw)?;
    let secrets = parse_secrets(phase, raw)?;
    let snapshot = crate::snapshot::parse_seat_snapshot(phase, raw)?;
    // A seat that holds panel members hires no agent of its own, so its
    // input set is read before its body is: every review-panel member is
    // bound to that set's residual pair (decision 0109 ruling 2). Its
    // refusal waits for the body's, which is reported first (#1221 C).
    let unhired = seat_inputs(machine, phase, raw, &None);
    let declared = unhired.as_deref().unwrap_or_default();
    let at = SeatScope {
        dir,
        results: &results,
        secrets: &secrets,
        residual: ResidualPair::declared_in(declared),
        declares_change: declares_change(declared),
    };
    let (agent_seat, body, sequence_gate) = compiler.parse_seat_body(at, phase, raw, shape)?;
    apply_verify_snapshot(compiler, snapshot);
    let unhired = unhired?;
    record_wrapped_verify_hands(phase, raw, wrapped_verify, &agent_seat, verify_agent_hands)?;
    judge_seat_driver(compiler, at, phase, raw, &body, &agent_seat, wrapped_verify)?;
    let limits = seat_limits(phase, raw, &agent_seat)?;
    let limits = super::crew::bind::apply_seat_limits(limits, compiler.crew.as_ref(), phase);
    let inputs = match &agent_seat {
        Some(_) => seat_inputs(machine, phase, raw, &agent_seat)?,
        None => unhired,
    };
    let gate = sequence_gate.unwrap_or_else(|| body.assess());
    let security = |name: &str| {
        compiler
            .agents
            .library()
            .and_then(|library| library.agent(name))
            .is_some_and(|agent| agent.security)
    };
    let gate_read =
        super::gate_read::parse_seat_gate_read(phase, raw, &gate, &results, &body, security)?;
    Ok(Seat {
        gate,
        results,
        limits,
        inputs,
        secrets,
        body,
        gate_read,
    })
}

/// The dialect wrapper is applied after the seat loop, once every
/// authoring owner is registered (design D10 F2). Record the agent hands
/// the wrapped seat resolved so the synthetic validator's hands law sees
/// the same site it always did.
fn record_wrapped_verify_hands(
    phase: &str,
    raw: &Value,
    wrapped_verify: Option<&Command>,
    agent_seat: &Option<ResolvedSeat>,
    verify_agent_hands: &mut Option<HandsSpec>,
) -> Result<(), CompileError> {
    if phase == phase_name::VERIFY && wrapped_verify.is_some() {
        super::replay::refuse_deduplicates(
            phase,
            raw,
            super::replay::ReplaySiteContext::WrappedVerify,
        )?;
        *verify_agent_hands = agent_seat.as_ref().and_then(resolved_hands);
    }
    Ok(())
}

/// Attach an opted-in verify snapshot config to every verify seat site.
fn apply_verify_snapshot(
    compiler: &mut SiteCompiler<'_>,
    snapshot: Option<crate::snapshot::SnapshotConfig>,
) {
    let Some(cfg) = snapshot else { return };
    for (key, facts) in &mut compiler.sites {
        if crate::snapshot::is_verify_seat(key) {
            facts.snapshot = Some(cfg.clone());
        }
    }
}

/// A seat's non-empty `results`, each covered by a rule from its phase.
fn seat_results(machine: &Machine, phase: &str, raw: &Value) -> Result<Vec<String>, CompileError> {
    let results = declared_results(phase, raw).map_err(refused)?;
    Aggregate::refuse_member_marker(&results, &format!("seat '{phase}'"))?;
    covered_results(machine, phase, &results).map_err(refused)?;
    Ok(results)
}

/// Decision 0021, at the seat's own driver-bearing site. A panel or a
/// sequence has none: its members and steps were each checked where they
/// were built.
fn judge_seat_driver(
    compiler: &mut SiteCompiler<'_>,
    at: SeatScope<'_>,
    phase: &str,
    raw: &Value,
    body: &SeatBody,
    agent_seat: &Option<ResolvedSeat>,
    wrapped_verify: Option<&Command>,
) -> Result<(), CompileError> {
    match body {
        SeatBody::Invocation(Invocation::Single { candidates, .. }) => {
            let hands = agent_seat.as_ref().and_then(resolved_hands);
            compiler.judge(at, phase, raw, candidates, hands)?;
        }
        SeatBody::Select { .. } => refuse_class_without_a_driver(phase, raw)?,
        // A to-be-wrapped seat's class belongs to its members or
        // its synthetic validator, exactly as it did when the
        // wrapper ran inline; the wrapper pass applies the same
        // refusal for a shape it cannot wrap.
        _ if phase == phase_name::VERIFY && wrapped_verify.is_some() => {}
        _ => refuse_class_without_a_driver(phase, raw)?,
    }
    Ok(())
}

/// Decision 0006 bounds belong to the strategy seat, not the office it
/// hires. A roster entry supplies the default, while an explicit seat
/// limit (night-shift's one-attempt gates) wins.
fn seat_limits(
    phase: &str,
    raw: &Value,
    agent_seat: &Option<ResolvedSeat>,
) -> Result<Limits, CompileError> {
    let limits = if raw.get("limits").is_some() {
        parse_limits(phase, raw)?
    } else {
        match agent_seat.as_ref().and_then(|agent_seat| agent_seat.limits) {
            Some(limits) => limits,
            None => parse_limits(phase, raw)?,
        }
    };
    Ok(limits)
}

/// Decision 0031 over the TYPED, flattened seats before the wrapper moves
/// an address: one refusal names the whole repair set, and the maps it
/// returns seed the manifest's `drivers` pin and the resume.
fn pin_drivers(
    seats: &BTreeMap<String, Seat>,
    agents: &Opened<'_>,
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let witness = enforce_model_pins(seats, agents.loaded())?;
    for (label, value) in witness.exempted.into_iter().chain(witness.resume_witness) {
        site_facts(sites, &label).pin_drivers = Some(value);
    }
    for (label, value) in witness.resume {
        site_facts(sites, &label).inline_resume = Some(value);
    }
    for (label, notice) in witness.hands_notice {
        site_facts(sites, &label).inline_hands_notice = Some(notice);
    }
    for (label, cred) in witness.route_credential {
        site_facts(sites, &label).inline_route_credential = Some(cred);
    }
    Ok(())
}

/// Decision 0065 ruling 5, over the COMPOSED seats and before the wrapper
/// moves anything: every executable site — seat, member, step, selected
/// body, inherited or not — resolves office asks minus seat subtractions
/// against the realm's grants, once per provider candidate, and the
/// outcome lands in the one canonical site family so relocation carries it
/// like every other fact.
fn record_seat_capabilities(
    (authority, agents): (&Authority, &Opened<'_>),
    at: (Boundary, &Executable),
    resolved: &compose::Resolved,
    sites: &mut BTreeMap<String, SiteFacts>,
    refusals: &mut Refusals<'_>,
) -> Result<(), CompileError> {
    let walk = CapabilityWalk::of(authority, agents, at, resolved);
    for (phase, raw) in &resolved.seats {
        // The layer that wrote the seat, as its agent's hands
        // segment is expanded against (review return F1).
        let dir = &resolved.roots[resolved.seat_origin[phase]];
        record_capabilities(&walk, dir, (phase, raw), sites, refusals)?;
    }
    Ok(())
}

/// One compile once its seats are read, in one parameter object (decision
/// 0071 ruling 10): the realm's authority and boundary, the engine
/// executable a `{brokkr}` expands to, the composition, what the sites
/// opened, the one canonical site family, the seats, and the agent hands
/// the wrapped verify seat resolved. Each phase after the seat loop is one
/// of its methods.
pub(super) struct Seated<'s, 'a> {
    pub(super) authority: &'s Authority,
    pub(super) boundary: Boundary,
    pub(super) engine: &'s Executable,
    pub(super) resolved: &'s compose::Resolved,
    pub(super) agents: Opened<'a>,
    pub(super) sites: BTreeMap<String, SiteFacts>,
    pub(super) seats: BTreeMap<String, Seat>,
    pub(super) verify_agent_hands: Option<HandsSpec>,
    pub(super) crew: Option<super::crew::ResolvedCrew>,
}

impl Seated<'_, '_> {
    /// What the seats opened, settled; their model pins; the table's seat
    /// and ruling lints; the capability pass, meeting each seat's refusal
    /// as `refusals` says; and the adapters' own load.
    pub(super) fn settle(
        &mut self,
        machine: &Machine,
        adapters_root: &Path,
        refusals: &mut Refusals<'_>,
    ) -> Result<(), CompileError> {
        self.agents.settle(&self.resolved.seats)?;
        pin_drivers(&self.seats, &self.agents, &mut self.sites)?;

        phases::seated_and_ruled(machine, &self.seats)?;

        record_seat_capabilities(
            (self.authority, &self.agents),
            (self.boundary, self.engine),
            self.resolved,
            &mut self.sites,
            refusals,
        )?;
        // Decision 0069: a PRESENT adapters root that does not load is
        // refused with the loader's own words, so a malformed discovery
        // notice never passes itself off as an adapter that declares none.
        // Judged after the capability pass, which already refuses a seat
        // the failed load leaves with no valid denial, naming that same
        // cause (decision 0066 ruling 1). An absent root reads as no notice.
        if let Some(problem) = self.agents.unloadable().filter(|_| adapters_root.exists()) {
            return Err(CompileError::Invalid(problem.to_string()));
        }
        Ok(())
    }

    /// The authoring census, the dialect wrapper where the realm's dialect
    /// wraps a parsed verify seat, its validator's capability record met by
    /// `refusals`, and the final aliasing walk.
    pub(super) fn wrap(
        &mut self,
        wrapped_verify: Option<&Command>,
        refusals: &mut Refusals<'_>,
    ) -> Result<(), CompileError> {
        // The authoring census (design D10 F2): every structural owner is
        // registered, and a raw collision refused, BEFORE the wrapper
        // changes an address or any destination fact is written. The
        // within-body pass keeps its narrower diagnostic first, and the
        // census then catches what wrapping would disguise or create.
        refuse_aliasing_sites(&self.seats)?;
        let census = owner_index(&self.seats)?;

        let verify = phase_name::VERIFY;
        if let Some(command) = wrapped_verify.filter(|_| self.seats.contains_key(verify)) {
            self.wrap_verify(command, census, refusals)?;
        }

        refuse_global_aliasing(&self.seats)?;
        Ok(())
    }

    /// The wrapped verify seat becomes a sequence of its prior body, at
    /// `checks`, and the dialect's validator, every address it introduces
    /// claimed against the authoring census first.
    fn wrap_verify(
        &mut self,
        command: &Command,
        census: BTreeMap<String, SiteKey>,
        refusals: &mut Refusals<'_>,
    ) -> Result<(), CompileError> {
        let verify = phase_name::VERIFY;
        let (prior_body, moved) = wrapped_owners(&self.seats)?;
        claim_wrapped_addresses(census, &moved)?;
        let dialect_site = "verify:dialect-verify";
        self.seat_validator(dialect_site, refusals)?;
        relocate_verify_facts(&mut self.sites, &moved);
        refusals.relocate(&moved);
        let residual = ResidualPair::declared_in(&self.seats[verify].inputs);
        let change = declares_change(&self.seats[verify].inputs);
        let prior = SequenceStep {
            name: "checks".into(),
            class: SeatClass::of(self.seats[verify].has_gate()),
            results: self.seats[verify].results.clone(),
            body: prior_body,
            ends_on: Vec::new(),
            hard_results: Vec::new(),
            residual,
            declares_change: change,
        };
        self.seats.get_mut(verify).expect("parsed above").body = SeatBody::Sequence {
            steps: vec![
                prior,
                SequenceStep {
                    name: "dialect-verify".into(),
                    class: SeatClass::Gate,
                    results: dialect_results(verify)
                        .into_iter()
                        .map(str::to_string)
                        .collect(),
                    body: StepBody::Dialect {
                        execution: DialectExecution {
                            argv: command.argv.clone(),
                            state: command.state.clone(),
                        },
                    },
                    ends_on: Vec::new(),
                    hard_results: Vec::new(),
                    residual,
                    declares_change: change,
                },
            ],
        };
        Ok(())
    }

    /// The injected validator's site facts: its model policy, hands,
    /// capability outcome and judged tools.
    fn seat_validator(
        &mut self,
        dialect_site: &str,
        refusals: &mut Refusals<'_>,
    ) -> Result<(), CompileError> {
        let verify = phase_name::VERIFY;
        let (boundary, resolved) = (self.boundary, self.resolved);
        let synthetic = dialect_gate_site(dialect_site, boundary)?;
        let verify_raw = &resolved.seats[verify];
        let secrets = parse_secrets(verify, verify_raw)?;
        let law = SiteLaw {
            boundary,
            dir: &resolved.roots[resolved.seat_origin[verify]],
            agent_hands: self.verify_agent_hands.as_ref(),
        };
        enforce_model_policy(
            dialect_site,
            &synthetic,
            &[],
            &secrets,
            &mut self.agents,
            law,
            &mut self.sites,
        )?;
        record_hands(dialect_site, &synthetic, None, &secrets, &mut self.sites)?;
        // The one site the engine generated was written by no author
        // and asks for nothing, and it still gets an explicit outcome
        // through the same walk every authored site takes: "no
        // capability" is a recorded fact, never a missing one (design
        // D5). ONLY this site is given one here — an authored site the
        // walk above missed keeps none, and a site with no outcome is
        // refused at dispatch rather than launched on its defaults.
        // And it is refused like one: an `exec` harness declared with
        // a native power it cannot switch off does not seat the
        // validator either (ruling 4).
        {
            // A dialect phase opened the adapters above, and the
            // validator's gate law read them.
            let at = (boundary, self.engine);
            let walk = CapabilityWalk::of(self.authority, &self.agents, at, resolved);
            let site = (dialect_site, &synthetic);
            record_capabilities(&walk, law.dir, site, &mut self.sites, refusals)?;
        }
        // The generated validator declares no `tools`, and like every
        // other visited executable it records that as a CHECKED
        // unspecified value rather than an unvisited one (design
        // D5.2; review return F3).
        let unspecified = crate::agents::LocalTools::unspecified();
        record_judged_tools(
            (self.engine, law.dir),
            dialect_site,
            unspecified,
            None,
            None,
            &mut self.sites,
        );
        Ok(())
    }
}

/// The wrapped seat's exact authoring owners — its own single label or its
/// own panel members, never a prefix sweep that would also drag an
/// unrelated literal phase onto a wrapper coordinate — each beside its
/// destination, and its body as the sequence's prior step.
fn wrapped_owners(seats: &BTreeMap<String, Seat>) -> Result<(StepBody, Vec<Moved>), CompileError> {
    let verify = phase_name::VERIFY;
    let body = &seats
        .get(verify)
        .expect("the wrapper is applied only to a parsed verify seat")
        .body;
    let (executable, invocation) = wrapped_body(body).map_err(refused)?;
    let moved: Vec<(String, String, SiteKey)> =
        crate::engine::resume::owner_sites(executable, verify, None)
            .into_iter()
            .map(|owner| {
                let destination = match owner.tag() {
                    None => "verify:checks".to_string(),
                    Some(tag) => format!("verify:checks:{tag}"),
                };
                (owner.label(), destination, owner)
            })
            .collect();
    let prior_body = StepBody::Invocation(invocation.to_step());
    Ok((prior_body, moved))
}

/// Every address the wrapper introduces, claimed against the census.
fn claim_wrapped_addresses(
    census: BTreeMap<String, SiteKey>,
    moved: &[Moved],
) -> Result<(), CompileError> {
    let verify = phase_name::VERIFY;
    // The validator's address is claimed against the WHOLE census,
    // before any source is drained (operator ruling of 2026-09-30,
    // unit 26c): its facts are written before the wrapped body's
    // move, so a member named for it would take them along.
    claim_address(
        &census,
        verify,
        "verify:dialect-verify",
        "the injected dialect validator",
    )?;
    // Drain every source reservation before claiming any
    // destination: a member `x` beside `checks:x` has the second
    // member's source as its destination, which stays legal.
    let mut remaining = census;
    for (source, _, _) in moved {
        remaining.remove(source);
    }
    for (_, destination, owner) in moved {
        claim_address(&remaining, verify, destination, &owner.describe())?;
    }
    Ok(())
}

/// The manifest's capability record: the realm's authority over every ask
/// a site or the library consulted, and each site's outcome.
pub(super) fn capability_record(
    authority: &Authority,
    agents: &Opened<'_>,
    sites: &BTreeMap<String, SiteFacts>,
) -> Value {
    let capability_sites = pins::capability_sites(sites);
    let consulted: Vec<String> = sites
        .values()
        .filter_map(|facts| facts.capabilities.as_ref())
        .flat_map(|site| site.asks.asks.keys().chain(&site.asks.subtracted).cloned())
        .chain(agents.library_asks())
        .collect();
    let mut capability_record = authority.manifest(&consulted);
    capability_record["sites"] = Value::Object(capability_sites);
    capability_record
}

/// Each select seat's body, as the manifest records it.
pub(super) fn select_records(seats: &BTreeMap<String, Seat>) -> Map<String, Value> {
    seats
        .iter()
        .filter_map(|(site, seat)| match &seat.body {
            SeatBody::Select { .. } => Some((site.clone(), body_manifest(&seat.body))),
            _ => None,
        })
        .collect()
}

/// The manifest's and the bundle's projections of the site family.
pub(super) struct Projections {
    pub(super) hands: BTreeMap<String, HandsSpec>,
    pub(super) inline_resume: BTreeMap<String, Value>,
    pub(super) records: Map<String, Value>,
    pub(super) drivers: Map<String, Value>,
}

impl Projections {
    pub(super) fn manifest_records<'a>(
        &'a self,
        select: &'a Map<String, Value>,
        capabilities: Value,
    ) -> super::ManifestRecords<'a> {
        super::ManifestRecords {
            agents: Some(&self.records),
            drivers: (!self.drivers.is_empty()).then_some(&self.drivers),
            hands: &self.hands,
            select,
            capabilities: Some(capabilities),
        }
    }
}

/// Decision 0035 addendum 2026-09-11: the adapter digests whose effortless
/// listings exempted inline seats ride beside decision 0021's — un-listing
/// a route moves the digest of every bundle it excused, and a bundle no
/// listing excused keeps its shape. The manifest fields are serialization
/// projections of the one canonical family table (design D10 F1), read in
/// one place and never separately mutated.
pub(super) fn projections(sites: &BTreeMap<String, SiteFacts>) -> Projections {
    let hands: BTreeMap<String, HandsSpec> = sites
        .iter()
        .filter_map(|(label, facts)| facts.hands_spec().map(|spec| (label.clone(), spec.clone())))
        .collect();
    let inline_resume: BTreeMap<String, Value> = sites
        .iter()
        .filter_map(|(label, facts)| {
            facts
                .inline_resume
                .clone()
                .map(|value| (label.clone(), value))
        })
        .collect();
    let records: Map<String, Value> = sites
        .iter()
        .filter_map(|(label, facts)| facts.record.clone().map(|record| (label.clone(), record)))
        .collect();
    let mut drivers: Map<String, Value> = Map::new();
    fold_driver_facts(&mut drivers, sites);
    Projections {
        hands,
        inline_resume,
        records,
        drivers,
    }
}

/// Design D7 (rebuild unit 16-fix-b, F3): every layer's identity is sealed
/// from the buffers it was composed from and the charters its seats were
/// bound to, ancestors first, so no consumed file is read again by a walk.
/// The leaf's walk takes its own the same way, and each input must still
/// stand as it was read or nothing seals. Rebuild unit 18-fix-b (council
/// F2): who each charter's owner is was taken by the read that bound the
/// charter, and the seal's check compares it; no later walk records
/// another. Its return (council F2): a library charter, which no layer's
/// walk pins, is checked by the read that bound it, owner included, before
/// any identity is sealed.
pub(super) fn seal_layers(
    reads: &[LibraryRead],
    resolved: &mut compose::Resolved,
    charters: Charters,
) -> Result<(), CompileError> {
    for read in reads {
        read.check()?;
    }
    resolved.seal(charters.into_inner())?;
    Ok(())
}

/// Second council H6: every charter this compile bound, kept where a
/// projection of the site facts cannot lose it, with each binding a site
/// selected for its path (rebuild unit 17).
pub(super) fn charter_pins(sites: &BTreeMap<String, SiteFacts>) -> CharterPins {
    let mut charters = CharterPins::new();
    for charter in sites.values().filter_map(|site| site.charter.clone()) {
        charters
            .entry(charter.path.clone())
            .or_default()
            .insert(charter);
    }
    charters
}

/// Only namespace sites can use the Unix proxy. Preserve the frozen hands
/// shape, pinning the policy digest as a virtual file like a container profile.
pub(super) fn pin_hands(
    manifest: &mut Value,
    hands: &BTreeMap<String, HandsSpec>,
    boundary: Boundary,
) -> Result<(), CompileError> {
    if boundary == Boundary::MicroVm {
        manifest["turn_executor"] = brokkr_protocol::turn::pin();
        if hands.is_empty() {
            return Ok(());
        }
    }
    let mut specs = Map::new();
    let mut boundaries = Map::new();
    for (site, spec) in hands {
        specs.insert(site.clone(), manifest_hands_spec(spec));
        boundaries.insert(site.clone(), Value::String(boundary.word().to_string()));
        if let Some(policy) = &spec.egress {
            if boundary != Boundary::Namespace {
                return Err(CompileError::Invalid(format!(
                    "seat '{site}' hands.egress requires the namespace boundary"
                )));
            }
            for name in policy.credential_names() {
                brokkr_hands::secret::validate_name(name).map_err(CompileError::Invalid)?;
            }
            let digest = policy
                .canonical_digest()
                .map_err(|cause| CompileError::Invalid(cause.to_string()))?;
            manifest["files"][brokkr_core::egress::manifest_key(site)] = Value::String(digest);
        }
    }
    manifest["hands"] = Value::Object(specs);
    manifest["boundary"] = Value::Object(boundaries);
    Ok(())
}

/// Serialize a site's [`HandsSpec`] for frozen `run-manifest.v14` (and `v15`):
/// keeps `kind`, `network`, and `binds` while omitting runtime `max_cpus`
/// (`additionalProperties: false`).
pub(super) fn manifest_hands_spec(spec: &brokkr_hands::hands::HandsSpec) -> Value {
    let mut manifest = spec.clone();
    manifest.max_cpus = None;
    manifest.egress = None;
    manifest.to_value()
}

/// Attach optional manifest extensions (`crew` and `replay`) once the base
/// manifest and sites are assembled, keeping `bundle.rs` within its line ceiling.
pub(super) struct Extensions {
    pub(super) crew_record: Option<brokkr_core::crew::CrewManifestRecord>,
    pub(super) approvals: BTreeMap<String, brokkr_core::approval::ApprovalGateRule>,
    pub(super) charters: super::CharterPins,
}

pub(super) fn pin_extensions(
    crew: Option<&super::crew::ResolvedCrew>,
    sites: &BTreeMap<String, super::SiteFacts>,
    resolved: &compose::Resolved,
    machine: &Machine,
    manifest: &mut Value,
) -> Result<Extensions, CompileError> {
    resolved.check_leaf(manifest["files"].as_object().expect("manifest files"))?;
    let crew_record = super::crew::bind::pin_crew_manifest(crew, manifest);
    super::replay::pin_manifest(sites, manifest);
    let approvals = super::approval::parse_gates(&resolved.document, machine)?;
    super::approval::pin_manifest(&approvals, &resolved.table, manifest);
    let charters = charter_pins(sites);
    Ok(Extensions {
        crew_record,
        approvals,
        charters,
    })
}
