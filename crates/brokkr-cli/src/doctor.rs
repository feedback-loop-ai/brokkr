//! `brokkr doctor` — verify tools, drivers, the workspace database, and
//! (optionally) a bundle, without executing any agent. Required tools
//! fail the check; optional ones warn. Acceptance criterion: a user can
//! see what is missing before a run wastes a model session on it.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use brokkr_core::realms::Boundary;
use brokkr_drivers::adapters::{
    dsh_composite_prepared, DshComposite, DshInvocation, DshPrepared, DshSeams, DshSelection,
    DshUnprepared, DshUnselected,
};
use brokkr_hands::hands::{execute, git_facts, seal, HandsSpec};
use brokkr_runtime::agents::{Adapter, ResumeIdentity, ResumeStatus};
#[cfg(test)]
use brokkr_runtime::Presence;
use brokkr_runtime::{resolve_agent, Adapters, Availability, Library};

use crate::boundary;
use crate::render::Safe;
use paths::Paths;
use version::{invocation_version, tool_probed, tool_version, Probe, VersionAnswer};

mod capabilities;
mod floors;
mod folder;
mod paths;
mod providers;
mod provisional;
mod secrets;
mod version;
mod worktrees;

pub(crate) struct Report {
    pub healthy: bool,
    lines: Vec<String>,
}

impl Report {
    pub(crate) fn ok(&mut self, what: &str, detail: String) {
        self.lines.push(format!("ok       {what}: {detail}"));
    }
    pub(crate) fn warn(&mut self, what: &str, detail: String) {
        self.lines.push(format!("warn     {what}: {detail}"));
    }
    /// Information only: it leaves `healthy` as it is (#1204).
    fn info(&mut self, what: &str, detail: String) {
        self.lines.push(format!("info     {what}: {detail}"));
    }
    pub(crate) fn missing(&mut self, what: &str, detail: String) {
        self.healthy = false;
        self.lines.push(format!("MISSING  {what}: {detail}"));
    }
    pub(crate) fn render(&self) -> String {
        self.lines.join("\n")
    }
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self {
            healthy: true,
            lines: Vec::new(),
        }
    }
}

/// The first line of a probe's output, escaped for a terminal: a version
/// banner, or the reason a box gave for not running one. Both are output
/// doctor did not author, so both go through `Safe`.
fn safe_line(output: &[u8]) -> String {
    let line = String::from_utf8_lossy(output);
    Safe::new(line.lines().next().unwrap_or_default().trim())
        .as_str()
        .to_string()
}

/// Adapter or realm data doctor did not author — evidence, an office, a
/// scope, a drop reason — escaped for a native capability line, so no
/// control character in it splits or forges a line (review return A22-1
/// of rebuild unit 22).
fn safe(text: &str) -> String {
    Safe::new(text).as_str().to_string()
}

/// Quote one word for the `bash -lc` string `hands::execute` runs. The
/// dialect's binary is a bare filename (`Dialect::check` refuses a
/// slash), but a dialect file is realm data: a name may still carry a
/// shell metacharacter, and the probe must run the tool, never the
/// metacharacter.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// How long doctor waits for a probe inside the box. A version banner is
/// milliseconds' work; anything near this bound is a box that is not
/// running, not a slow tool.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// The exit `bash -lc` reports for a command it cannot find. It is the
/// one non-zero code that answers doctor's question about the TOOL;
/// every other one is a fact about the box.
const NOT_ON_PATH: i32 = 127;

/// Probe a dialect tool where its gate will run (issue #218): run the
/// binary's own `--version` inside a box built from the very spec the
/// compiler builds for a dialect `validate`/`check` step. `Ok(None)`
/// means the box was built and the tool was not on its PATH; `Err` means
/// no answer came from a box at all — a different fact, said differently.
fn probe_in_box(spec: &HandsSpec, workdir: &Path, program: &str) -> Result<Option<String>, String> {
    let command = if program == "sh" {
        "sh -c \"printf 'POSIX shell'\"".to_string()
    } else {
        format!("{} --version", shell_quote(program))
    };
    // Placed and handed its artifact root as exec and serve are (#1091 ar10,
    // M1), its reach sealed as it starts (U8a2c), under the person's HOME,
    // which its run state's root stands under (#1091 ar14, W2).
    let home = crate::hands::home();
    let placed = crate::hands::placed("doctor", workdir, &home);
    let (session, artifacts) = placed.map_err(unbuilt_err)?;
    let git = git_facts(workdir).map_err(unbuilt_err)?;
    let reach = seal(spec, &home, workdir, &git, None);
    let (root, at) = (&artifacts, &session);
    match execute(spec, workdir, root, &reach, at, &command, PROBE_TIMEOUT) {
        Ok(executed) => box_answer(&executed),
        Err(error) => Err(unbuilt(error)),
    }
}

/// The reason a box never stood, in the words the report prints.
fn unbuilt(error: String) -> String {
    format!("the box could not be built: {error}")
}

fn unbuilt_err(error: impl std::fmt::Display) -> String {
    unbuilt(error.to_string())
}

/// Read one probe run inside the box. Only two outcomes say anything
/// about the tool: exit 0 carries its version, and 127 means the box was
/// built and the name is not on its PATH. Everything else — a bubblewrap
/// that a kernel or container policy refuses a namespace to, a probe that
/// never returned — is a fact about the box, and reporting it as a fact
/// about the tool is the same defect issue #218 exists to close: doctor
/// would tell an operator to install a tool that is already installed.
fn box_answer(executed: &brokkr_hands::hands::Executed) -> Result<Option<String>, String> {
    if executed.timed_out {
        return Err(format!(
            "the probe was still running in the box after {} seconds",
            PROBE_TIMEOUT.as_secs()
        ));
    }
    match executed.exit_code {
        0 => Ok(Some(safe_line(executed.stdout.as_bytes()))),
        NOT_ON_PATH => Ok(None),
        code => {
            let said = safe_line(executed.stderr.as_bytes());
            match said.is_empty() {
                true => Err(format!("the probe did not run in the box: exit {code}")),
                false => Err(format!(
                    "the probe did not run in the box: exit {code}, {said}"
                )),
            }
        }
    }
}

/// Which surface answered for a dialect's tool. The words are the fix as
/// much as the probe is: doctor must never answer for the host PATH
/// while the gate runs in a box that cannot see it (issue #218).
enum Surface {
    /// Inside the box the dialect's `validate`/`check` step runs in.
    Box,
    /// On the host PATH because the boundary builds no box of Brokkr's
    /// (`harness`, `open`), which doctor says rather than implying a box.
    Host,
    /// The boundary is boxed but no answer came from a box on this
    /// machine; the answer came from the host PATH, and the reason it
    /// had to rides along.
    NoBox(String),
}

impl Surface {
    fn probed(&self, boundary: Boundary) -> String {
        match self {
            Surface::Box => "probed inside the box".to_string(),
            Surface::Host => {
                format!("probed on the host PATH (boundary `{boundary}` builds no box of Brokkr's)")
            }
            Surface::NoBox(reason) => format!("probed on the host PATH ({reason})"),
        }
    }
}

/// What doctor observed of one provider's binary: the executable it
/// actually looked for, the version that executable answered with, and
/// the provider-specific suffix its line carries.
struct Observed {
    /// The executable probed. For every provider but DSH this is the
    /// declared `adapter.binary`; for DSH it is what the adapter's own
    /// seam selected, which is the whole of the 8.8(c) correction.
    binary: String,
    version: Option<VersionAnswer>,
    warning: bool,
    suffix: String,
    /// Why no executable was selected, when selection itself failed:
    /// the cause rides beside the declared spelling into the
    /// unavailable line, so an absent `PATH` is reported as an absent
    /// `PATH` rather than as a binary nobody looked for (security hold
    /// 2026-09-20, S1). `None` for every probe that had an executable.
    cause: Option<String>,
}

#[cfg(test)]
impl Observed {
    fn display_version(&self) -> Option<&str> {
        self.version.as_ref().map(|answer| answer.display.as_str())
    }
}

/// How doctor reads the DSH provider line: one seam resolution, the
/// version of THAT executable, and the composite over the same seams.
/// Injected so the shipped tests build synthetic homes instead of
/// resolving the operator's real one.
type CompositeProbe = fn(&Adapter, fn(&str) -> Probe) -> Observed;

/// The composite's canonical digest and plugin component, as the detail
/// line and the qualification record both need them. Named rather than
/// inline so a unit test can read the mapping without a DSH install; the
/// real `dsh_provider_line` reaches it only through the real seams.
fn composite_identity(composite: DshComposite) -> (String, String) {
    (
        composite.canonical().to_string(),
        composite.plugin().to_string(),
    )
}

/// The DSH provider line (task 8.8(c)).
///
/// The version and the composite must describe ONE installation. Before
/// this correction doctor probed the bare declared `adapter.binary` on
/// PATH while the composite followed the adapter's seam, so a
/// `BROKKR_DSH_BIN` override produced a version from the PATH install
/// beside a digest from the overridden one (measured both ways,
/// 2026-09-19). Both halves now come from one `DshSeams::selected`, and
/// nothing is probed unless that selection SUCCEEDED: the first routing
/// through the seam probed the declared spelling after a failed lookup,
/// which under an absent `PATH` executed a `dsh` sitting in the working
/// directory (security hold 2026-09-20, S1).
///
/// The report's ordinary probe runs a NAME, and is not used here: DSH is
/// probed as the INVOCATION its selection carries (`invocation_version`).
fn dsh_provider_line(adapter: &Adapter, _: fn(&str) -> Probe) -> Observed {
    dsh_provider_line_probing(adapter, invocation_version)
}

/// `dsh_provider_line` over an injected version probe and the real seams.
fn dsh_provider_line_probing(
    adapter: &Adapter,
    probe: fn(&DshInvocation) -> Option<VersionAnswer>,
) -> Observed {
    dsh_provider_line_with(adapter, probe, DshSeams::selected, |prepared| {
        dsh_composite_prepared(prepared)
            .map(composite_identity)
            .map_err(|error| error.to_string())
    })
}

/// `dsh_provider_line` over an injected seam resolver and composite
/// producer, so every disposition is a plain test without a real DSH
/// install and its node probe. Production reaches it only through the
/// real seams.
fn dsh_provider_line_with(
    adapter: &Adapter,
    probe: impl Fn(&DshInvocation) -> Option<VersionAnswer>,
    selected: impl FnOnce() -> Result<DshSelection, DshUnselected>,
    composite: impl FnOnce(&DshPrepared) -> Result<(String, String), String>,
) -> Observed {
    // The DSH work shape's name, one spelling in Rust so the guide
    // sample and this line cannot drift apart silently.
    const DSH_SHAPE: &str = brokkr_protocol::adapter_data::DshRejoinStanding::HeadlessWork.shape();
    let shape = adapter.resume.shape(DSH_SHAPE);
    let declared = shape.and_then(|shape| match &shape.identity {
        ResumeIdentity::Measured { wrapper_digest, .. } => wrapper_digest.clone(),
        ResumeIdentity::Unknown { .. } => None,
    });
    let supported = shape.is_some_and(|shape| shape.status == ResumeStatus::Supported);
    // One resolution of both seams, matched BEFORE anything is probed.
    // A failed selection has no executable: the declared spelling and
    // the cause go to the report, and neither DSH nor Node is spawned.
    // A failed home leaves a successful selection intact: it is a named
    // composite failure, not evidence that the binary is missing.
    let DshSelection {
        executable: binary,
        admission,
    } = match selected() {
        Ok(selection) => selection,
        Err(DshUnselected { declared, cause }) => {
            return Observed {
                binary: declared,
                version: None,
                warning: false,
                suffix: String::new(),
                cause: Some(cause.to_string()),
            };
        }
    };
    // The home's profile and pnpm lock were admitted with the selection,
    // BEFORE this point, and the admission is what holds the invocation.
    // A located lock that failed it leaves nothing to probe: the refusal
    // is reported beside the declaration, with no version, and neither
    // DSH nor Node runs for a lock YAML refuses (R1, R3). A home that was
    // never located is a different fact — the executable's availability
    // does not depend on it — so its invocation is still asked.
    let (invocation, prepared) = match admission {
        Ok(prepared) => (prepared.invocation().clone(), Ok(prepared)),
        Err(DshUnprepared::Unlocated { invocation, cause }) => (invocation, Err(cause.to_string())),
        Err(DshUnprepared::Refused { cause }) => {
            let cause = cause.to_string();
            let (warning, suffix) = composite_detail(declared.as_deref(), supported, Err(&cause));
            return Observed {
                binary,
                version: None,
                warning,
                suffix,
                cause: None,
            };
        }
    };
    let version = probe(&invocation);
    if version.is_none() {
        // The executable doctor selected did not answer. Nothing the
        // composite could say describes an installation this report
        // reached, and a PATH decoy is never tried in its place.
        return Observed {
            binary,
            version,
            warning: false,
            suffix: String::new(),
            cause: None,
        };
    }
    let identity = prepared.and_then(|prepared| composite(&prepared));
    let (warning, suffix) = match &identity {
        Ok((digest, plugin)) => {
            composite_detail(declared.as_deref(), supported, Ok((digest, plugin)))
        }
        Err(error) => composite_detail(declared.as_deref(), supported, Err(error)),
    };
    Observed {
        binary,
        version,
        warning,
        suffix,
        cause: None,
    }
}

/// The pure classifier behind `dsh_provider_line`, so every disposition
/// is a plain test: informational while no `supported` shape declares a
/// digest; a warning flag only when one does and the composite differs
/// or is unreadable. The `Ok` pair carries the canonical composite and
/// the plugin component, both of which the qualification record needs.
///
/// An unreadable composite has no equality result, so it reports neither
/// `matches` nor `differs`. It keeps the declaration context all the
/// same: whether a digest was declared is a fact doctor knows even when
/// it could not read the installation to compare against (design D10's
/// doctor state decision).
fn composite_detail(
    declared: Option<&str>,
    supported: bool,
    composite: Result<(&str, &str), &str>,
) -> (bool, String) {
    match composite {
        Ok((digest, plugin)) => {
            let detail = match declared {
                Some(declared) if declared == digest => {
                    "matches the declared wrapper_digest".to_string()
                }
                Some(declared) => format!("differs from the declared wrapper_digest {declared}"),
                None => "no declared wrapper_digest".to_string(),
            };
            let warning = supported && declared.is_some() && declared != Some(digest);
            (
                warning,
                format!("composite {digest} plugin {plugin} ({detail})"),
            )
        }
        Err(error) => {
            let detail = match declared {
                Some(declared) => {
                    format!("declared wrapper_digest {declared}; comparison unavailable")
                }
                None => "no declared wrapper_digest".to_string(),
            };
            // The reason came from a filesystem, a lock file or a child
            // process, so it is output doctor did not author.
            let reason = Safe::new(error).as_str().to_string();
            (
                supported && declared.is_some(),
                format!("composite unreadable: {reason} ({detail})"),
            )
        }
    }
}

/// Probe every provider an adapter file declares, reporting its binary,
/// the probe result and the abstract models it serves — and collecting
/// the availability facts the resolver's non-`Unknown` arms exist for.
/// A missing provider is a warning: the fleet must work on machines
/// without every tool.
fn probe_providers(
    report: &mut Report,
    adapters_root: &Path,
    probe: fn(&str) -> Probe,
    composite: CompositeProbe,
) -> Availability {
    let mut availability = Availability::unspecified();
    let adapters = match Adapters::load(adapters_root) {
        Ok(adapters) => adapters,
        Err(error) => {
            report.warn("adapters", format!("{}: {error}", adapters_root.display()));
            return availability;
        }
    };
    for adapter in adapters.providers() {
        providers::probe_provider(report, &mut availability, adapter, probe, composite);
        providers::report_scaffold_drift(report, adapter);
    }
    availability
}

/// What this report was able to learn about the seats that would bind a
/// credential — ruling 4's question when a bundle could answer it, and,
/// when none could, WHICH of the two ways that happened. The distinction
/// is only wording, but the wording is the whole of the second half of
/// ruling 4: doctor says what it checked, so it must not tell an
/// operator holding a broken bundle that they passed none.
#[derive(Clone, Copy)]
struct BundleCredentials<'a> {
    declared: &'a BTreeSet<String>,
    routes: &'a [brokkr_runtime::bundle::RouteCredentialSite],
    /// Why launch would refuse the bundle on this host, if it would.
    unlaunchable: Option<&'a str>,
}

#[derive(Clone, Copy)]
enum Seats<'a> {
    /// Every name declared in some seat's `secrets`, plus every compiled site
    /// candidate carrying an adapter-declared route credential (R7).
    Declared(BundleCredentials<'a>),
    NoBundleGiven,
    BundleDidNotCompile,
    /// The realms map cannot be read, for this reason: no boundary is known,
    /// so no route credential's delivery is answered (#1461).
    MapUnread(&'a str),
    /// A hearth journal or PostgreSQL store worktree lookup failed, so no
    /// boundary is known for route credential delivery (decision 0138 ruling 4).
    LookupUnread(&'a str),
}

impl<'a> Seats<'a> {
    pub(super) fn unread(self) -> Option<(&'static str, &'a str)> {
        match self {
            Self::MapUnread(detail) => Some(("the realms map cannot be read", detail)),
            Self::LookupUnread(detail) => Some(("worktree realm lookup failed", detail)),
            Self::Declared(_) | Self::NoBundleGiven | Self::BundleDidNotCompile => None,
        }
    }
}

/// Why `brokkr doctor` could not determine the workspace's realm boundary.
pub(super) enum BoundaryUnread {
    Map(String),
    Lookup(String),
}

/// Per agent, which model would be chosen HERE — by calling the same
/// pure `resolve` the compiler calls, with this machine's probed facts.
/// This is the real consumer of availability's non-`Unknown` arms, and
/// it is the surface that catches a mapped-but-uninstalled chain before
/// a run pays for it.
fn report_agents(
    report: &mut Report,
    library_root: &Path,
    adapters_root: &Path,
    availability: &Availability,
) {
    let loaded = Library::load(library_root)
        .and_then(|library| Adapters::load(adapters_root).map(|adapters| (library, adapters)));
    let (library, adapters) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            // No library is a normal state: a tree whose bundles all
            // inline needs none, so this is information, not a failure.
            report.warn("agents", format!("{}: {error}", library_root.display()));
            return;
        }
    };
    for agent in library.agents() {
        match resolve_agent(&library, &adapters, availability, &agent.name) {
            Ok(resolution) => {
                let chosen = &resolution.candidates[0];
                // The id is the chosen provider's adapter-file text (#1204).
                // Resolution picks a provider only where its adapter maps
                // the model (`Adapters::serving`), so the lookup holds.
                let id = adapters
                    .adapter(&chosen.provider)
                    .and_then(|adapter| adapter.models.get(&chosen.model))
                    .map(|id| safe(id))
                    .expect("resolution chose an adapter that maps the model");
                report.ok(
                    &format!("agent {}", agent.name),
                    format!(
                        "would run {} ({id}) via {} here (chain {})",
                        chosen.model,
                        chosen.provider,
                        agent.models.join(" → ")
                    ),
                );
            }
            Err(error) => report.warn(&format!("agent {}", agent.name), error.to_string()),
        }
    }
}

/// Is this variable set in the process environment? A boolean, never the
/// value: decision 0012's rule holds for a variable doctor only reports
/// the EXISTENCE of.
fn ambient_variable(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

pub(crate) fn doctor(
    bundle: Option<&Path>,
    (db, store): (Option<&Path>, Option<&str>),
    defaults: &crate::folder::DoctorDefaults,
    realms: Option<&Path>,
) -> Report {
    let workspace = defaults.workspace.clone();
    // The world is read once, before the bundle compiles: a bundle
    // doctor is asked about compiles in the discovered realm, under its
    // boundary (decision 0046 ruling 2), and the realm's own lines follow
    // the machine's. `inspect`, not `discover`: a doctor line reports and
    // never refuses (decision 0046's Addendum), so a crossing that has
    // moved is one realm's line here rather than the `Err` that would
    // replace every house, dialect and boundary line in this report with
    // a single "realms map" one (decision 0057).
    let world = brokkr_runtime::realms::World::inspect(&workspace, realms);
    let resolved = paths::resolve_store(db, store, realms.is_some(), &world, defaults);
    let pg_lookup = match &resolved {
        paths::ResolvedStore::Postgres(cfg) => Some((
            crate::store_target::pg_label(cfg),
            crate::store_target::connect_pg(cfg, brokkr_store_pg::PgStore::connect_read_only),
        )),
        _ => None,
    };
    let resolved_journal = match &resolved {
        paths::ResolvedStore::Sqlite(Ok(path)) | paths::ResolvedStore::SqliteReadOnly(path) => {
            Some(path.as_path())
        }
        _ => db,
    };
    let boundary =
        resolve_doctor_boundary(&world, &workspace, resolved_journal, pg_lookup.as_ref());
    let mapped = world.as_ref().ok().and_then(Option::as_ref);
    let inspected = folder::bundle(bundle, defaults, realms, &world);
    // The search path a launch from this shell looks for its boundary's
    // tool on, read as the run verbs read it.
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    let (mut report, availability) = doctor_observed(
        &inspected,
        Paths {
            db: resolved.as_probe(),
            library_root: &defaults.agents,
            adapters_root: &defaults.adapters,
            secrets_store: &defaults.secrets,
            search_path: &search_path,
        },
        tool_probed,
        ambient_variable,
        &boundary,
        secrets::run_refusal(&world).as_deref(),
        dsh_provider_line,
    );
    if let Err(BoundaryUnread::Lookup(err)) = &boundary {
        report.missing("worktree lookup", err.clone());
    }
    floors::report(&mut report, &defaults.adapters);
    worktrees::report(&mut report, mapped);
    let survey_lookup = match &pg_lookup {
        Some((label, Ok(pg))) => capabilities::SurveyLookup::Postgres(pg, label.as_str()),
        Some((_, Err(err))) => capabilities::SurveyLookup::Unreadable(err.to_string()),
        None => capabilities::SurveyLookup::Local(resolved_journal),
    };
    capabilities::report_capabilities_at(
        &mut report,
        &world,
        &workspace,
        survey_lookup,
        &defaults.adapters,
        (&availability, &inspected),
    );
    capabilities::report_evidence(&mut report);
    folder::report_folder(&mut report, defaults, realms, inspected.folder());
    provisional::report_provisional(&mut report, &defaults.adapters, mapped);
    report_realm_world(&mut report, world, &workspace, tool_version, probe_in_box);
    version::restored(report)
}
fn report_realm_world(
    report: &mut Report,
    world: Result<Option<brokkr_runtime::realms::World>, brokkr_runtime::realms::WorldError>,
    workdir: &Path,
    probe: fn(&str) -> Option<String>,
    inside: fn(&HandsSpec, &Path, &str) -> Result<Option<String>, String>,
) {
    match world {
        Ok(Some(world)) => {
            report_realm_house_for_world(report, &world);
            report_realm_crossings(report, &world);
            report_realm_dialects(report, &world, workdir, probe, inside);
        }
        Ok(None) => {
            report.ok("house rules", "no realms map; none declared".into());
            report.ok("dialect", "no realms map; none declared".into());
        }
        Err(error) => report.missing("realms map", error.to_string()),
    }
}

#[cfg(test)]
fn report_realm_house(report: &mut Report, workspace: &Path, named: Option<&Path>) {
    match brokkr_runtime::realms::World::discover(workspace, named) {
        Ok(Some(world)) => report_realm_house_for_world(report, &world),
        Ok(None) => report.ok("house rules", "no realms map; none declared".into()),
        Err(error) => report.missing("realms map", error.to_string()),
    }
}

fn report_realm_house_for_world(report: &mut Report, world: &brokkr_runtime::realms::World) {
    let mut houses = 0;
    let mut failures = Vec::new();
    for realm in world
        .map
        .realms
        .iter()
        .filter(|realm| realm.house.is_some())
    {
        match world.house_for_realm(realm) {
            Ok(_) => houses += 1,
            Err(error) => failures.push(error),
        }
    }
    if failures.is_empty() {
        report.ok(
            "house rules",
            format!("{houses} realm declaration(s) readable"),
        );
    } else {
        for error in failures {
            report.missing("house rules", error.to_string());
        }
    }
}

/// Decision 0057's crossings, per realm, on decision 0046's Addendum's
/// terms: doctor REPORTS what `run` refuses, and refuses nothing itself.
///
/// One line per realm that draws a crossing at all — a world that never
/// drew one gets none, exactly as it writes no manifest key and prints
/// none at compile. A published file that is gone, or a pin that no
/// longer matches, is its OWN line, keyed to the failing realm and the
/// failing crossing rather than collapsing the world; the detail is the
/// refusal `run` would have given, read out of the error itself so the
/// two surfaces cannot word one fact twice.
///
/// A pin whose publisher could not publish is neither: it is its own
/// `warn`, naming the realm that owes the bytes. The realm consuming it is
/// not at fault and is not marked unhealthy for it — the publisher's line
/// already is — but it does not get the sound realm's line either, because
/// "n pin(s) matching" would claim a contract was verified against bytes
/// nobody could read.
fn report_realm_crossings(report: &mut Report, world: &brokkr_runtime::realms::World) {
    for crossings in world.crossings_report() {
        let what = format!("crossings {}", crossings.realm);
        if crossings.failures.is_empty() && crossings.unchecked.is_empty() {
            report.ok(
                &what,
                format!(
                    "{} published file(s) present, {} pin(s) matching",
                    crossings.published, crossings.consumed
                ),
            );
            continue;
        }
        for failure in &crossings.failures {
            report.missing(
                &format!("{what} '{}'", failure.crossing()),
                failure.error().to_string(),
            );
        }
        for pin in &crossings.unchecked {
            report.warn(
                &format!("{what} '{}'", pin.crossing),
                format!("pin not checked: {pin}"),
            );
        }
    }
}

/// Decision 0042 ruling 8's dialect line, with issue #218's correction:
/// the tool is probed where its `validate`/`check` step will actually
/// run. Under a boxed boundary that is a box built from the compiler's
/// own gate spec; under `harness` or `open` no box of Brokkr's stands,
/// so the host PATH is the honest surface and doctor names it. A host
/// that has the tool while the box does not is its own line, because
/// that is exactly the green check that lost a run two chief passes.
///
/// Each realm is judged under ITS OWN boundary (decision 0046 ruling 1),
/// never under the boundary of whichever realm holds the current
/// directory: a map may put an `open` realm beside a `namespace` one, and
/// answering for the reader's realm would put #218's defect back on the
/// realm axis — doctor building a box for a realm whose dialect gate is
/// refused at compile, or reading the host for a realm that will run
/// boxed.
fn report_realm_dialects(
    report: &mut Report,
    world: &brokkr_runtime::realms::World,
    workdir: &Path,
    host: fn(&str) -> Option<String>,
    inside: fn(&HandsSpec, &Path, &str) -> Result<Option<String>, String>,
) {
    let gate = brokkr_runtime::bundle::dialect_gate_hands();
    for realm in &world.map.realms {
        let boundary = realm.boundary();
        let what = format!("dialect {}", realm.name);
        let dialect = match world.dialect_for_realm(realm) {
            Ok(Some(dialect)) => dialect,
            Ok(None) => {
                report.ok(&what, "none declared".into());
                continue;
            }
            Err(error) => {
                report.missing(&what, error.to_string());
                continue;
            }
        };
        let name = &dialect.name;
        if boundary == Boundary::MicroVm {
            report.missing(
                &what,
                format!("{name} · microvm does not support dialect gates"),
            );
            report_required(report, &what, &world.path_of(realm), &dialect.requires);
            continue;
        }
        let binary = &dialect.tool.binary;
        let pinned = &dialect.tool.version;
        // The host answer is taken once whether or not it is the surface:
        // it is what tells "not found anywhere" from "found on the host,
        // unreachable in the box", the distinction this fix exists for.
        let on_host = host(binary);
        let (found, surface) = if boundary.is_boxed() {
            match inside(&gate, workdir, binary) {
                Ok(found) => (found, Surface::Box),
                Err(reason) => (on_host.clone(), Surface::NoBox(reason)),
            }
        } else {
            (on_host.clone(), Surface::Host)
        };
        let probed = surface.probed(boundary);
        match &found {
            Some(version) => {
                let tool = format!("{name} · tool '{binary}' {version} · pinned {pinned}");
                if version.contains(pinned) {
                    report.ok(&what, format!("{tool} · {probed}"));
                } else {
                    report.warn(&what, format!("{tool} (version differs) · {probed}"));
                }
            }
            None => match (&surface, &on_host) {
                (Surface::Box, Some(_)) => report.warn(
                    &what,
                    format!(
                        "{name} · tool '{binary}' present on PATH, not reachable inside the box; \
                         install under /usr/local or declare a bind · pinned {pinned}"
                    ),
                ),
                // Not found anywhere doctor could look — and the line
                // says where that was, because under a boxed boundary
                // whose box did not stand this is the host's answer to a
                // question the gate will ask of a box.
                _ => report.warn(
                    &what,
                    format!(
                        "{name} · tool binary '{binary}' not found · pinned {pinned} — the design route will refuse to run · {probed}"
                    ),
                ),
            },
        }

        report_required(report, &what, &world.path_of(realm), &dialect.requires);
    }
}

fn report_required(report: &mut Report, what: &str, realm_root: &Path, requires: &[String]) {
    for required in requires {
        let path = realm_root.join(required);
        let required_what = format!("{what} requires {required}");
        if path.is_file() {
            report.ok(&required_what, format!("present at {}", path.display()));
        } else {
            report.missing(&required_what, format!("missing at {}", path.display()));
        }
    }
}

/// A composite producer that has nothing to say: the unit tests' stand-in
/// for the DSH composite reader, so a report is assembled without a
/// provider home on disk.
#[cfg(test)]
fn no_composite(adapter: &Adapter, probe: fn(&str) -> Probe) -> Observed {
    Observed {
        binary: adapter.binary.clone(),
        version: probe(&adapter.binary).probed.answer(),
        warning: false,
        suffix: String::new(),
        cause: None,
    }
}

/// The machine's report in no realm: what every unit test asks, and
/// what `doctor` asks under the boundary the discovered realm declares.
#[cfg(test)]
fn doctor_with_probe(
    bundle: Option<&Path>,
    db: &Path,
    library_root: &Path,
    adapters_root: &Path,
    secrets_store: &Path,
    probe: fn(&str) -> Probe,
    ambient: fn(&str) -> bool,
) -> Report {
    doctor_in(
        bundle,
        db,
        library_root,
        adapters_root,
        secrets_store,
        probe,
        ambient,
        Boundary::Namespace,
        None,
        no_composite,
    )
}

/// The machine's report alone, which is what every unit test of it reads.
#[cfg(test)]
#[expect(clippy::too_many_arguments, reason = "baseline 2026-09, #288")]
fn doctor_in(
    bundle: Option<&Path>,
    db: &Path,
    library_root: &Path,
    adapters_root: &Path,
    secrets_store: &Path,
    probe: fn(&str) -> Probe,
    ambient: fn(&str) -> bool,
    boundary: Boundary,
    compiled: Option<anyhow::Result<brokkr_runtime::Bundle>>,
    composite: CompositeProbe,
) -> Report {
    // A bundle given is compiled against the roots doctor was asked about.
    let inspected = bundle.map_or(folder::Inspected::Neither, |dir| {
        let compiled = compiled.unwrap_or_else(|| {
            brokkr_runtime::Bundle::compile_under(dir, library_root, adapters_root, boundary)
                .map_err(Into::into)
        });
        folder::Inspected::Given(dir.to_path_buf(), compiled)
    });
    let secrets_store = Ok(brokkr_runtime::places::SecretsStore {
        path: secrets_store.to_path_buf(),
        source: brokkr_runtime::places::SecretsStoreSource::Flag,
    });
    doctor_observed(
        &inspected,
        Paths {
            db: paths::StoreProbe::Sqlite(Ok(db)),
            library_root,
            adapters_root,
            secrets_store: &secrets_store,
            // No boundary tool: a test of delivery names its own path.
            search_path: std::ffi::OsStr::new(""),
        },
        probe,
        ambient,
        &Ok(boundary),
        None,
        composite,
    )
    .0
}

type PgLookup = (
    String,
    Result<brokkr_store_pg::PgStore, crate::store_target::read::PortReadError>,
);

fn resolve_doctor_boundary(
    world: &Result<Option<brokkr_runtime::realms::World>, brokkr_runtime::realms::WorldError>,
    workspace: &Path,
    journal: Option<&Path>,
    pg: Option<&PgLookup>,
) -> Result<Boundary, BoundaryUnread> {
    let mapped = world
        .as_ref()
        .map_err(|err| BoundaryUnread::Map(err.to_string()))?;
    let Some(world) = mapped.as_ref() else {
        return Ok(Boundary::Namespace);
    };
    let lookup = match pg {
        Some((label, Ok(store))) => {
            world.try_realm_for_with(workspace, label, None, |path| store.worktree_by_path(path))
        }
        Some((_, Err(err))) => return Err(BoundaryUnread::Lookup(err.to_string())),
        None => world.try_realm_for_at(workspace, journal),
    };
    let realm = lookup.map_err(|err| BoundaryUnread::Lookup(err.to_string()))?;
    Ok(realm.map_or(Boundary::Namespace, |r| r.boundary()))
}

/// The seats the credential lines read: with the realms map unread, no
/// boundary is known, so no launch's delivery is asked of any (#1461).
fn credential_seats<'a>(
    boundary: &'a Result<Boundary, BoundaryUnread>,
    bundle: &folder::Inspected,
    creds: Option<BundleCredentials<'a>>,
) -> Seats<'a> {
    match boundary {
        Ok(_) => bundle.seats(creds),
        Err(BoundaryUnread::Map(unread)) => Seats::MapUnread(unread),
        Err(BoundaryUnread::Lookup(unread)) => Seats::LookupUnread(unread),
    }
}

fn doctor_observed(
    bundle: &folder::Inspected,
    paths: Paths<'_>,
    probe: fn(&str) -> Probe,
    ambient: fn(&str) -> bool,
    boundary: &Result<Boundary, BoundaryUnread>,
    run_refused: Option<&str>,
    composite: CompositeProbe,
) -> (Report, Availability) {
    let Paths {
        db,
        library_root,
        adapters_root,
        secrets_store,
        search_path,
    } = paths;
    let mut report = Report {
        healthy: true,
        lines: Vec::new(),
    };

    // The pinned contract versions this binary was built against.
    report.ok(
        "contracts",
        format!(
            "engine {}, event_schema {}, database_schema {}, driver_protocol {}",
            brokkr_runtime::ENGINE_VERSION,
            brokkr_core::envelope::EVENT_SCHEMA_VERSION,
            brokkr_store::DATABASE_SCHEMA,
            brokkr_runtime::bundle::DRIVER_PROTOCOL,
        ),
    );

    // Required: the engine's own effects use git (drift/dirty gates).
    match probe("git").version() {
        Some(v) => report.ok("git", v),
        None => report.missing(
            "git",
            "required for worktree, drift, and dirty gates".into(),
        ),
    }
    // Compiled already, so the hands probe can name the exact boxed sites
    // in the bundle the operator asked doctor to inspect. The bundle result
    // is still rendered at the end, after the other diagnostics.
    let unboxed = std::collections::BTreeMap::new();
    let hands = bundle.compiled().map_or(&unboxed, |bundle| &bundle.hands);
    // Decision 0046 ruling 2: one line naming the boundaries a run can
    // start under here, and the `hands` line judged against the realm's
    // boundary rather than against bubblewrap alone (decision 0043's
    // consequence, generalised). The boundary is never simulated.
    let offers = boundary::offered(&|tool| probe(tool).version());
    report.ok("boundaries", boundary::doctor_line(&offers));
    // With the realms map unread, the `hands` line is judged as `namespace`,
    // as it always has been. That answer judges this line alone and decides
    // no delivery: the credential lines below read the unread map itself
    // ([`credential_seats`]).
    let judged = boundary.as_ref().map_or(Boundary::Namespace, |read| *read);
    match boundary::hands_line(judged, &offers[&judged], hands) {
        (true, line) => report.ok("hands", line),
        (false, line) if judged == Boundary::MicroVm => report.missing("hands", line),
        (false, line) => report.warn("hands", line),
    }
    // Optional: each agent CLI matters only to bundles whose seats use
    // its driver. The five-tuple that used to live here is now READ FROM
    // THE ADAPTER FILES (decision 0016), so a sixth provider shows up in
    // doctor without a rebuild — the same property that makes "adding a
    // provider is not a release" true.
    let availability = probe_providers(&mut report, adapters_root, probe, composite);
    // Python is not a provider; it is what the `exec` driver's script
    // templates usually invoke, so it stays a named warning of its own.
    match probe("python3").version() {
        Some(v) => report.ok("python3", v),
        None => report.warn(
            "python3",
            "not found — seats using the exec driver's script templates will \
             fail to spawn"
                .into(),
        ),
    }
    report_agents(&mut report, library_root, adapters_root, &availability);

    // Compiled before the ambient report and reported after it: decision
    // 0040 ruling 4 asks whether any SEAT binds a variable, which is a
    // fact only the composed bundle holds, while the bundle line belongs
    // at the end of the report where an operator has been reading it.
    //
    // Against the roots doctor was ASKED about, not the process's own: a
    // bundle's compile now reads the adapter data for decision 0021's
    // refusals as well as for agent resolution, and doctor reporting on
    // one tree while compiling against another would be the machine
    // diagnosing itself wrong.
    // A bundle that does not compile declares nothing this report can
    // trust, so it is no bundle to inspect — and it says which of the
    // two silences it is, rather than reading an empty set as "no seat
    // binds anything" or telling the operator they passed no bundle.
    let declared: Option<BTreeSet<String>> = bundle.compiled().map(|bundle| {
        bundle
            .seats
            .values()
            .flat_map(|seat| seat.secrets.iter().cloned())
            .collect()
    });
    let route_sites = bundle
        .compiled()
        .map(brokkr_runtime::Bundle::route_credential_sites)
        .unwrap_or_default();
    // Asked of the very function launch calls, so no credential is reported
    // delivered where launch would refuse the bundle (#1461).
    let unlaunchable = bundle
        .compiled()
        .and_then(|bundle| secrets::launch_refusal(bundle, search_path));
    let creds = declared.as_ref().map(|declared| BundleCredentials {
        declared,
        routes: &route_sites,
        unlaunchable: unlaunchable.as_deref(),
    });
    let seats = (credential_seats(boundary, bundle, creds), run_refused);
    secrets::report(&mut report, adapters_root, secrets_store, seats, ambient);
    paths::report_store(&mut report, db, secrets_store);

    if let Some((dir, result)) = bundle.line() {
        match result {
            Ok(bundle) => report.ok(
                "bundle",
                format!(
                    "'{}' compiles, digest {}",
                    bundle.name,
                    bundle.manifest_digest()
                ),
            ),
            Err(e) => report.missing("bundle", format!("{}: {e}", dir.display())),
        }
    }

    // The availability rides out beside the report: the capability lines
    // (decision 0065 ruling 4) name the native powers of the harnesses
    // that were actually found, and probing each binary a second time to
    // learn that would be a second, possibly different, answer.
    (report, availability)
}

#[cfg(test)]
mod capability_tests;
#[cfg(test)]
mod hermetic_tests;
#[cfg(test)]
mod model_id_tests;
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod tests;
