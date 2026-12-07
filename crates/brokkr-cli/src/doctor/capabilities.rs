//! Doctor's capability lines (decision 0065 ruling 4): what each realm
//! grants, and every native capability an installed harness declares,
//! read under each realm's own grants. Moved out of `doctor.rs` by slice
//! two's U9a1; every line reads as it did there.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::realms::{Boundary, CapabilityGrant, GrantDialect};
use brokkr_protocol::native_controls::bounded_line;
use brokkr_runtime::agents::Adapter;
use brokkr_runtime::bundle::{survey_at, survey_with};
use brokkr_runtime::capabilities::{
    restriction_names, Authority, CapabilityContext, Definitions, Disposition, NativeCapability,
    NativeInventory, Outcome, Requests, Strength, ADAPTER_SEAT, UNMAPPED,
};
use brokkr_runtime::realms::{World, WorldError};
use brokkr_runtime::{Adapters, Availability, Presence};

use super::folder::Inspected;
use super::{safe, Report};
use crate::cold_command;
use crate::render::Safe;
use mcp::{report_mcp, report_seats, Minimum};

mod evidence;
mod mcp;

/// An adapter-level plan, submitted under one realm's whole authority: the
/// harness, the office of the seat, and what the seat asks for.
type Plan<'a> = dyn Fn(&Adapter, &str, Requests) -> Result<Outcome, String> + 'a;

/// One realm as its capability lines read it: its name, its grants, how a
/// realm that grants nothing is worded, and the boundary it runs under.
struct Realm {
    name: String,
    grants: BTreeMap<String, CapabilityGrant>,
    nothing: &'static str,
    boundary: Boundary,
}

/// How a realm's grant of one capability was read, each grant validated
/// ALONE (SC5): the realm declares no grant of it, its grant did not
/// validate, or its grant names native bindings by provider.
enum Binding<'a> {
    /// No grant of the capability was read: the realm declares none.
    Unread,
    /// The realm's grant of it did not validate; its failing line is above.
    Failed,
    /// The validated grant and its native adapter keys, if any.
    Read {
        grant: &'a CapabilityGrant,
        native: BTreeMap<String, NativeBinding>,
    },
}

struct NativeBinding {
    key: String,
    dialect: String,
}

/// What one realm's native lines are read under: the realm's line prefix,
/// how each of its grants was read, and its whole authority's plan.
struct Under<'a> {
    what: &'a str,
    read: &'a BTreeMap<&'a str, Binding<'a>>,
    plan: &'a Plan<'a>,
}

/// How one grant's office scope reads. The three are different facts and
/// an empty list must never print as "all".
fn scope_words(grant: &CapabilityGrant) -> String {
    match grant.offices.as_deref() {
        None => "all requesting offices".to_string(),
        Some([]) => "no offices".to_string(),
        Some(offices) => format!("offices [{}] only", offices.join(", ")),
    }
}

/// How one declared native control reads, as the adapter data it is: the
/// argv that switches it, the measured default that needs none, the tool
/// lists it contributes to, or the reason it cannot be or has not been
/// measured. Words for a readout, never a claim that the control held.
fn disposition_words(disposition: &Disposition) -> String {
    match disposition {
        Disposition::Argv(argv) => format!("argv [{}]", argv.join(" ")),
        Disposition::Default(reason) => format!("the harness default ({reason})"),
        Disposition::Selection(lists) => format!(
            "tool lists include [{}] allow [{}] deny [{}]",
            lists.include.join(", "),
            lists.allow.join(", "),
            lists.deny.join(", ")
        ),
        Disposition::Overlay(control) => control.to_string(),
        Disposition::Unsupported(reason) => format!("cannot be switched ({reason})"),
        Disposition::Unmeasured(reason) => format!("unmeasured ({reason})"),
    }
}

/// Design D8's unknown-authority half: a realms map that could not be read
/// names no realm, so nothing here is keyed to one and nothing is said to
/// be granted, not granted or switched off anywhere — an empty grant set
/// invented for the occasion would be a denial doctor never read. What an
/// installed harness HAS is still adapter data, and is still named: its
/// tools, how ON and OFF are declared, the evidence scope and what stays
/// unmeasured, or the reason its inventory is unmeasured at all.
fn report_native_assessments(report: &mut Report, installed: &[&Adapter]) {
    for adapter in installed {
        let provider = &adapter.provider;
        let natives = match &adapter.native {
            NativeInventory::Known { known, .. } => known,
            NativeInventory::Unmeasured(reason) => {
                report.warn(
                    &format!("capabilities native {provider}"),
                    format!(
                        "native inventory unmeasured: {reason}. No native grant or denial is \
                         claimed"
                    ),
                );
                continue;
            }
        };
        for native in natives.values() {
            report.warn(
                &format!("capabilities native {provider} '{}'", native.capability),
                Safe::new(&format!(
                    "declared by the adapter: tools [{}] · ON: {} · OFF: {} · evidence: {} · \
                     still unmeasured: {} · whether any realm grants it is UNKNOWN, so neither \
                     a grant nor a denial is claimed",
                    native.tools.join(", "),
                    disposition_words(&native.on),
                    disposition_words(&native.off),
                    native.evidence.scope,
                    native.evidence.limitations.join("; ")
                ))
                .as_str()
                .to_string(),
            );
        }
    }
}

/// The scope every adapter-level plan line names (design D8): what was
/// submitted, what was not, and where a seat's own plan is judged.
const ADAPTER_SCOPE: &str = "adapter-level scope: the adapter's own template alone, with no \
                             seat's arguments, model pins, typed tools or hands assessed; a \
                             seat's own plan is judged when its bundle compiles";

/// Worktree-record lookup source used by [`report_capabilities_at`].
pub(super) enum SurveyLookup<'a> {
    Local(Option<&'a Path>),
    Postgres(&'a brokkr_store_pg::PgStore, &'a str),
    Unreadable(String),
}

/// Decision 0065 ruling 4: per realm, what it grants — by which dialect,
/// to which offices, with which tools and restrictions — and then every
/// native capability an INSTALLED harness declares that the realm has not
/// granted, so the day a realm loses a power it used without permission is
/// loud rather than discovered later.
///
/// A line reports and never refuses, and independent results survive one
/// another (design D8). Each realm is read under ITS OWN grants, never the
/// current directory's, and each GRANT is validated on its own: one that
/// does not validate — a missing definition, a conflicting dialect, an
/// `mcp` grant slice two has not built — is its own failing line carrying
/// the compiler's refusal, the realm's other grants are still shown, and a
/// native power of the failing grant's name reads UNKNOWN under that realm
/// rather than denied, because doctor could not read what would cover it.
/// Definitions that cannot be read are one failing line of their own. A
/// map that could not be read leaves authority UNKNOWN: no empty grant set
/// is invented, and the installed harnesses are still assessed.
///
/// Nothing is run to say any of this: no model request, search, fetch or
/// capability server. "Installed" is the availability `probe_providers`
/// already recorded; a provider whose binary is absent keeps that line and
/// gets no native one, because nothing was observed about it here. A
/// declared control is adapter data — its evidence scope and its open
/// limitations are printed beside it, and a green argv test upgrades
/// neither. Adapter declarations that cannot be read say so here, so a
/// report with no native line is never read as a harness with no native
/// power.
///
/// What a seat on an installed harness is launched with is never judged
/// one capability at a time (operator ruling 4 of 2026-09-23; design D8).
/// Doctor resolves no seat, so it submits the complete adapter-level plan
/// ([`Authority::assess`]) under the realm's whole authority, loaded as a
/// compile loads it: once for a seat that holds nothing, and once for a
/// seat that wants each granted or restricted capability. Each line
/// reports what that plan's resolution and composition admit or refuse,
/// with the refusal's own cause, and names the scope it was assessed at.
///
/// Slice two's U9a2: the inspected bundle is surveyed as it compiles
/// ([`survey`]), read past the realm-wide refusals a compile meets first
/// and never compiled past them. A valid `mcp` grant's line keeps the
/// compile's realm-wide refusal, which stands until U9b, and is followed
/// by its facts read past that one refusal ([`Authority::survey`]), its
/// egress against the surveyed bundle's binding minimum by the compile's
/// own comparison, its static box eligibility and installation rule, and
/// what stays unmeasured on this host. Then each seat's whole plan as the
/// compile's seat pass judges it, its required and wanted causes and
/// U1g1's verdict included ([`report_seats`]).
///
/// [`Authority::assess`]: brokkr_runtime::capabilities::Authority::assess
#[cfg(test)]
pub(super) fn report_capabilities(
    report: &mut Report,
    world: &Result<Option<World>, WorldError>,
    workspace: &Path,
    adapters_root: &Path,
    given: (&Availability, &Inspected),
) {
    report_capabilities_at(
        report,
        world,
        workspace,
        SurveyLookup::Local(None),
        adapters_root,
        given,
    );
}

pub(super) fn report_capabilities_at(
    report: &mut Report,
    world: &Result<Option<World>, WorldError>,
    workspace: &Path,
    lookup: SurveyLookup<'_>,
    adapters_root: &Path,
    (availability, inspected): (&Availability, &Inspected),
) {
    let adapters = load_adapters(report, adapters_root);
    let installed: Vec<&Adapter> = adapters
        .iter()
        .flat_map(|adapters| adapters.providers())
        .filter(|adapter| availability.presence(&adapter.provider) == Presence::Available)
        .collect();
    // A map that could not be read is unknown authority (design D8): no
    // seat is surveyed under a grant set doctor never read.
    let Ok(mapped) = world else {
        return report_unknown_authority(report, &installed, inspected);
    };
    // Surveyed as `folder::bundle` compiles it: for the workspace, under
    // the map doctor inspected. When the authoritative PostgreSQL store is
    // unreachable, withhold seat verdicts rather than falling back to Open.
    let surveyed = match lookup {
        SurveyLookup::Postgres(pg_store, label) => Ok(survey_with(
            workspace,
            inspected.dir(),
            mapped.as_ref(),
            (workspace, label, None),
            |path| pg_store.worktree_by_path(path),
        )),
        SurveyLookup::Local(journal) => Ok(survey_at(
            workspace,
            inspected.dir(),
            mapped.as_ref(),
            workspace,
            journal,
        )),
        SurveyLookup::Unreadable(reason) => {
            if inspected.dir().is_some() {
                report.warn(
                    "capabilities survey",
                    format!(
                        "no seat of the bundle is surveyed: worktree realm lookup failed \
                         ({reason}), so the operated realm could not be verified"
                    ),
                );
            }
            Err(reason)
        }
    };
    let (root, realms) = mapped_realms(mapped.as_ref(), workspace);
    if let Err(problem) = Definitions::load(&root) {
        report.missing(
            "capabilities definitions",
            format!(
                "{problem}; no grant can be validated and every compile under this \
                 configuration refuses until it is repaired"
            ),
        );
    }
    let (minimum, surveyed_ok) = match &surveyed {
        Ok(res) => (
            Minimum::of(inspected.dir().is_some(), res),
            res.as_ref().ok(),
        ),
        Err(reason) => (Minimum::unread(reason), None),
    };
    for realm in realms {
        let known = (adapters.as_ref(), installed.as_slice());
        report_realm(report, realm, &root, known, &minimum);
    }
    report_seats(report, surveyed_ok);
}

/// Doctor's historical evidence lines (decision 0105 ruling 5), on the
/// host's HOME where one is named: every caller reports, so a host that
/// names none gets the refusal's line rather than silence.
pub(super) fn report_evidence(report: &mut Report) {
    let home = std::env::var_os("HOME");
    evidence::report(report, home.as_deref().map(Path::new));
}

/// The lines of a realms map that could not be read: said once, every
/// installed harness still assessed, and a bundle given or found left
/// unsurveyed, since every seat's plan turns on the grants doctor could
/// not read.
fn report_unknown_authority(report: &mut Report, installed: &[&Adapter], inspected: &Inspected) {
    report.warn(
        "capabilities",
        "the realms map could not be read, so what each realm grants is UNKNOWN; nothing is \
         assumed granted and nothing is assumed denied"
            .into(),
    );
    report_native_assessments(report, installed);
    // Said once for the bundle, given or found: its directory is the
    // folder or bundle line's, which carries the map's refusal.
    if inspected.dir().is_some() {
        report.warn(
            "capabilities survey",
            "no seat of the bundle is surveyed: each seat's plan turns on its realm's grants, \
             which are UNKNOWN while the realms map cannot be read"
                .into(),
        );
    }
}

/// The adapter declarations, or `None` with a warning when they cannot be
/// read.
fn load_adapters(report: &mut Report, adapters_root: &Path) -> Option<Adapters> {
    match Adapters::load(adapters_root) {
        Ok(adapters) => Some(adapters),
        Err(error) => {
            // A warning on `probe_providers`' terms: a tree with no
            // adapters is a normal state there, and stays one here.
            report.warn(
                "capabilities native",
                format!(
                    "the adapter declarations at {} could not be read ({error}), so no \
                     harness's native capabilities are named below; that is NOT a finding that \
                     an installed harness has none",
                    adapters_root.display()
                ),
            );
            None
        }
    }
}

/// The directory the definitions stand in, and every realm the map names
/// with its grants.
fn mapped_realms(world: Option<&World>, workspace: &Path) -> (PathBuf, Vec<Realm>) {
    match world {
        // The definitions stand beside the map, as the engine reads them:
        // the map is a file, so the directory it stands in is always there.
        Some(world) => (
            workspace
                .join(&world.source)
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
            world
                .map
                .realms
                .iter()
                .map(|realm| Realm {
                    name: realm.name.clone(),
                    grants: realm.grants.clone(),
                    nothing: "grants nothing",
                    boundary: realm.boundary(),
                })
                .collect(),
        ),
        None => (
            workspace.to_path_buf(),
            vec![Realm {
                name: UNMAPPED.to_string(),
                grants: BTreeMap::new(),
                nothing: "no realms map, so no capability grants are declared",
                boundary: Boundary::Namespace,
            }],
        ),
    }
}

/// One realm's lines: each grant's own line, then each installed harness
/// under the realm's whole authority.
fn report_realm(
    report: &mut Report,
    Realm {
        name,
        grants,
        nothing,
        boundary,
    }: Realm,
    root: &Path,
    (known, installed): (Option<&Adapters>, &[&Adapter]),
    minimum: &Minimum,
) {
    let what = format!("capabilities {name}");
    if grants.is_empty() {
        report.ok(
            &what,
            format!(
                "{nothing}; every native capability is governed by the no-grant default — \
                 switched off, or the seat is refused"
            ),
        );
    }
    // The realm's whole authority, loaded as a compile under it loads
    // it: a grant that fails refuses every plan in the realm with the
    // compiler's cause, through the one bounded sink (design D6; SC22-1).
    let whole = Authority::load(CapabilityContext {
        realm: name.clone(),
        grants: grants.clone(),
        root: root.to_path_buf(),
    });
    let plan = |adapter: &Adapter, office: &str, asks: Requests| match &whole {
        Ok(authority) => authority.assess(adapter, office, asks, cold_command::check),
        Err(problem) => Err(bounded_line(problem)),
    };
    // Each grant is judged ALONE, by the compiler's own validation: one
    // that fails is its own line, read `Failed`, and takes no neighbour.
    let mut read = BTreeMap::new();
    for (capability, grant) in &grants {
        let context = CapabilityContext {
            realm: name.clone(),
            grants: [(capability.clone(), grant.clone())].into(),
            root: root.to_path_buf(),
        };
        let alone = Authority::load(context.clone());
        let binding = match &grant.dialect {
            GrantDialect::Single(dialect) => {
                match report_grant(report, &what, (capability, grant), &alone, known, &plan) {
                    Some((provider, key)) => Binding::Read {
                        grant,
                        native: [(
                            provider,
                            NativeBinding {
                                key,
                                dialect: dialect.clone(),
                            },
                        )]
                        .into(),
                    },
                    None => Binding::Failed,
                }
            }
            GrantDialect::PerProvider(dialects) => {
                report_provider_grant(report, &what, (capability, grant), dialects, &alone, known)
            }
        };
        read.insert(capability.as_str(), binding);
        let surveyed = Authority::survey(context);
        let grant = (capability.as_str(), grant);
        report_mcp(
            report,
            &what,
            grant,
            surveyed.as_ref().ok(),
            (minimum, boundary),
        );
    }
    let under = Under {
        what: &what,
        read: &read,
        plan: &plan,
    };
    for adapter in installed {
        report_adapter(report, &under, adapter);
    }
}

/// One installed harness under a realm: the plan of a seat that holds none
/// of its native powers, then each power's own line.
fn report_adapter(report: &mut Report, realm: &Under, adapter: &Adapter) {
    let (what, provider) = (realm.what, &adapter.provider);
    let natives = match &adapter.native {
        NativeInventory::Known { known, .. } => known,
        NativeInventory::Unmeasured(reason) => {
            report.warn(
                &format!("{what} native {provider}"),
                format!(
                    "native inventory unmeasured: {reason}. Nothing is granted through \
                     it and no native denial is claimed"
                ),
            );
            return;
        }
    };
    // A seat that holds none of the harness's native powers: every
    // one is switched OFF in ONE plan, and whether that plan is
    // admitted is the answer for all of them together (operator
    // ruling 4 of 2026-09-23). Two OFF controls that each compose
    // alone can refuse together, and a grant, however scoped, leaves
    // such a seat (finding M1).
    let unheld = (realm.plan)(adapter, ADAPTER_SEAT, Default::default());
    let plan_line = format!("{what} plan {provider}");
    match &unheld {
        Ok(_) => report.ok(
            &plan_line,
            format!(
                "{ADAPTER_SCOPE} · a seat on {provider} that holds none of its native \
                 capabilities is admitted, each of them switched off by the composed \
                 command; that is composition, not a live measurement"
            ),
        ),
        Err(cause) => report.warn(
            &plan_line,
            format!(
                "{ADAPTER_SCOPE} · a seat on {provider} that holds none of its native \
                 capabilities is refused, and no denial is claimed: {cause}"
            ),
        ),
    }
    let off = match &unheld {
        Ok(_) => "the adapter-level plan above switches it off",
        Err(_) => "the adapter-level plan above is refused, so no denial is claimed",
    };
    for native in natives {
        report_native(report, realm, adapter, native, (off, unheld.is_ok()));
    }
}

/// One native power of an installed harness under a realm, by how the
/// realm's grant of its name was read; `off` is what the plan of a seat
/// that does not hold it says, and `admitted` whether that plan was.
fn report_native(
    report: &mut Report,
    realm: &Under,
    adapter: &Adapter,
    (key, native): (&String, &NativeCapability),
    (off, admitted): (&str, bool),
) {
    let (what, provider) = (realm.what, &adapter.provider);
    let capability = &native.capability;
    let line = format!("{what} native {provider} '{capability}'");
    let evidence = safe(&format!(
        "evidence: {} · still unmeasured: {}",
        native.evidence.scope,
        native.evidence.limitations.join("; ")
    ));
    let read = realm.read.get(capability.as_str());
    match read.unwrap_or(&Binding::Unread) {
        // A seat that holds it: the plan of a seat the grant
        // reaches that wants it, submitted whole — held with
        // every other power OFF, dropped, or refused.
        Binding::Read { grant, native } => {
            if let Some(bound) = native.get(provider).filter(|bound| bound.key == *key) {
                let office = grant_office(grant);
                let (wanting, on) = wanted(realm.plan, adapter, &office, capability);
                let detail = safe(&format!(
                    "granted to {} through dialect '{}'; the adapter-level plan of a \
                     seat of office '{office}' that wants it {wanting}; for a seat that \
                     does not hold it, {off} · {evidence}",
                    scope_words(grant),
                    bound.dialect,
                ));
                match on && admitted {
                    true => report.ok(&line, detail),
                    false => report.warn(&line, detail),
                }
                return;
            }
        }
        // The realm DECLARES a grant of this name and doctor
        // could not read it: neither half may be asserted.
        Binding::Failed => {
            report.warn(
                &line,
                format!(
                    "UNKNOWN here: this realm's grant of '{capability}' did not \
                     validate (its failing line is above), so neither a grant nor a \
                     denial is claimed, and no seat compiles in this realm until it is \
                     repaired · {evidence}"
                ),
            );
            return;
        }
        Binding::Unread => {}
    }
    report.warn(&line, format!("NOT granted here: {off} · {evidence}"));
}

/// What the adapter-level plan of a seat of `office` that wants
/// `capability` does with it, and whether that seat holds it ON.
fn wanted(plan: &Plan, adapter: &Adapter, office: &str, capability: &str) -> (String, bool) {
    match plan(adapter, office, wants(capability)) {
        Ok(outcome) if outcome.held.contains_key(capability) => {
            ("is admitted with it ON".to_string(), true)
        }
        Ok(outcome) => (
            format!("drops it ({})", outcome.not_held[capability]),
            false,
        ),
        Err(cause) => (format!("is refused ({cause})"), false),
    }
}

/// The adapter-level asks of a seat that wants `capability` and nothing else.
fn wants(capability: &str) -> Requests {
    [(capability.to_string(), Strength::Wants)].into()
}

/// The office a seat holding a grant is assessed in: the first the grant
/// names, else the hypothesis's own label, which an office list that names
/// none does not reach either.
fn grant_office(grant: &CapabilityGrant) -> String {
    let first = grant.offices.as_deref().and_then(<[String]>::first);
    first.map_or(ADAPTER_SEAT, String::as_str).to_string()
}

/// One per-provider grant's line and its native bindings from the same authority.
fn report_provider_grant<'a>(
    report: &mut Report,
    what: &str,
    (capability, grant): (&str, &'a CapabilityGrant),
    dialects: &BTreeMap<String, String>,
    alone: &Result<Authority, String>,
    adapters: Option<&Adapters>,
) -> Binding<'a> {
    let line = format!("{what} '{capability}'");
    let names = dialects
        .iter()
        .map(|(provider, dialect)| format!("provider '{provider}' through dialect '{dialect}'"))
        .collect::<Vec<_>>();
    let mut detail = format!("{} · {}", names.join(", "), scope_words(grant));
    let authority = match alone {
        Ok(authority) => authority,
        Err(problem) => {
            report.missing(
                &line,
                format!("{} · {}", safe(&detail), bounded_line(problem)),
            );
            return Binding::Failed;
        }
    };
    let native = authority
        .provider_native_bindings(capability)
        .map(|bound| {
            let adapter = adapters.and_then(|adapters| adapters.adapter(bound.provider));
            detail.push_str(&unmeasured_grant(adapter));
            (
                bound.provider.into(),
                NativeBinding {
                    key: bound.adapter_key.into(),
                    dialect: bound.dialect.name.clone(),
                },
            )
        })
        .collect();
    report.ok(&line, safe(&detail));
    Binding::Read { grant, native }
}

/// One grant's line, from its authority loaded ALONE and read through its
/// typed binding (SC5): the native `(provider, key)` it binds, or `None`
/// where the line fails, a binding of another kind in the compiler's words.
pub(super) fn report_grant(
    report: &mut Report,
    what: &str,
    (capability, grant): (&String, &CapabilityGrant),
    alone: &Result<Authority, String>,
    adapters: Option<&Adapters>,
    plan: &Plan,
) -> Option<(String, String)> {
    let line = format!("{what} '{capability}'");
    let bound = alone.as_ref().map_err(String::clone).and_then(|authority| {
        let native = authority.binding(capability);
        native.map_err(|unbound| unbound.to_string())
    });
    let (dialect, provider, key) = match bound {
        Ok(native) => (native.dialect, native.provider, native.adapter_key),
        Err(problem) => {
            report.missing(&line, bounded_line(&problem));
            return None;
        }
    };
    let tools = grant.tools.as_ref().unwrap_or(&dialect.tools);
    let restrictions = restriction_words(grant);
    // A declaration is not a claim of usable authority: what the bound provider's adapter says
    // of itself decides whether any seat can hold the capability through this grant.
    let adapter = adapters.and_then(|adapters| adapters.adapter(provider));
    let unusable = match adapter.map(|adapter| (adapter, &adapter.native)) {
        // CQ1 (design D11): no nonempty restriction is expressible in slice one, whatever
        // transport the adapter declares, so a seat that requires the capability is refused and
        // one that wants it drops it. What becomes of the seat that dropped it is its whole
        // plan's to say, never the grant's (finding M1) nor one OFF control's (operator ruling 4).
        Some((adapter, NativeInventory::Known { .. })) if !grant.restrictions.is_empty() => {
            let office = grant_office(grant);
            let wanting = match plan(adapter, &office, wants(capability)) {
                Ok(outcome) => format!("drops it ({})", outcome.not_held[capability]),
                Err(cause) => format!("is refused, and no denial is claimed ({cause})"),
            };
            format!(
                " · restriction '{}' is not usable authority: a seat that requires the capability \
                 is refused, the adapter-level plan of a seat of office '{office}' that wants it \
                 {wanting}, and it never runs unrestricted",
                restriction_names("", &grant.restrictions).join("', '")
            )
        }
        Some(_) | None => unmeasured_grant(adapter),
    };
    let detail = format!(
        "dialect '{}' ({}, provider '{provider}') · tools [{}] · {} · restrictions \
         {restrictions}{unusable}",
        dialect.name,
        dialect.kind.word(),
        tools.join(", "),
        scope_words(grant),
    );
    report.ok(&line, Safe::new(&detail).as_str().to_string());
    Some((provider.to_string(), key.to_string()))
}

/// A native binding's adapter may declare an unmeasured inventory for either grant form.
fn unmeasured_grant(adapter: Option<&Adapter>) -> String {
    let Some(Adapter {
        provider,
        native: NativeInventory::Unmeasured(reason),
        ..
    }) = adapter
    else {
        return String::new();
    };
    format!(
        " · provider '{provider}' declares its native capabilities unmeasured ({reason}): no \
         seat can hold the capability through this grant, and no native denial is claimed"
    )
}

/// A grant's restriction object as written, or `none`.
fn restriction_words(grant: &CapabilityGrant) -> String {
    match grant.restrictions.is_empty() {
        true => "none".to_string(),
        false => serde_json::Value::Object(grant.restrictions.clone()).to_string(),
    }
}
