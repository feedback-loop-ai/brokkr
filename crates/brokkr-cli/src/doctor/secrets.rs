//! Doctor's secrets-store and per-route credential reporting (decisions 0012,
//! 0036 ruling 5, 0040 ruling 4 and its 2026-11-30 addendum, and
//! #1461 rulings A–C and R7).
//!
//! Doctor first names the one secrets store a run here would use and why
//! (`flag`, `workspace`, `host`, or `default`). Then, for each route declared
//! in the adapters tree, it reports whether the credential is delivered from
//! the store to a dsh hands candidate, bound by a declaring seat, or ambient,
//! and names any dsh candidate left undelivered and why. A candidate is
//! delivered only where the driver's delivery rule says so, run would take
//! this world ([`run_refusal`]), launch would start the bundle on this host
//! ([`launch_refusal`]) and the driver's binder takes the stored value. The
//! ambient variable is warned wherever any candidate of the route is not
//! delivered it. Where the realms map cannot be read, no boundary is known,
//! and where run refuses it, no driver starts: every route credential is then
//! declared, not proven delivered. Names only, never a value.

use std::ffi::OsStr;
use std::path::Path;

use brokkr_hands::secret::BindError;
use brokkr_protocol::adapter_data::{NotDeliveredReason, RouteCredentialDelivery};
use brokkr_runtime::boundary::refuse_unboxable;
use brokkr_runtime::bundle::RouteCredentialSite;
use brokkr_runtime::places::{SecretsStore, SecretsStoreError};
use brokkr_runtime::realms::{World, WorldError};
use brokkr_runtime::{Adapters, Bundle};

use super::{BundleCredentials, Report, Seats};
use ambient::{ambient_checked, ambient_line, undelivered_note, warn_ambient, RouteAmbient};

mod ambient;

/// One name the resolved store holds, with the driver's binder's answer for
/// its value, as the store reader gives it: never the value.
type Held = (String, Result<(), BindError>);

/// Why `brokkr run` would refuse the world `doctor` inspected before any
/// driver starts, or `None` where it would not: the refusal
/// [`World::discover`], the call run's invocation makes, gives over that very
/// read (it is [`World::inspect`] plus [`World::crossing_failure`]), such as a
/// published crossing that has moved. The answer follows the world the report
/// is compiled and printed from, never a second look at the disk, so a map
/// replaced in between cannot make the two disagree (#1461).
pub(super) fn run_refusal(world: &Result<Option<World>, WorldError>) -> Option<String> {
    match world {
        Ok(Some(mapped)) => mapped.crossing_failure().map(|refusal| refusal.to_string()),
        Ok(None) => None,
        Err(refusal) => Some(refusal.to_string()),
    }
}

/// Report the resolved secrets store and every route's credential status.
/// Where no store can be placed, or run refuses the world (`run_refused`,
/// [`run_refusal`]), no route is proven delivered, and each keeps its line,
/// which names every one of those that holds.
pub(super) fn report(
    report: &mut Report,
    adapters_root: &Path,
    secrets_store: &Result<SecretsStore, SecretsStoreError>,
    (seats, run_refused): (Seats<'_>, Option<&str>),
    ambient: fn(&str) -> bool,
) {
    let placed = match secrets_store {
        Ok(store) => Ok((store, report_store(report, store))),
        Err(error) => {
            report.missing("secrets store", error.to_string());
            Err(error.to_string())
        }
    };
    let Ok(adapters) = Adapters::load(adapters_root) else {
        return;
    };
    for adapter in adapters.providers() {
        for (route, variable) in &adapter.credentials {
            let declared = (route.as_str(), variable.as_str());
            let asked = (seats, run_refused);
            match &placed {
                Ok((store, held)) => {
                    report_placed(report, declared, (store, held), asked, ambient);
                }
                Err(unplaced) => report_unplaced(report, declared, unplaced, asked, ambient),
            }
        }
    }
}

/// The run refusal a route's lines name: run's own words where it refuses
/// the world, except over a map that cannot be read at all, which keeps its
/// own line.
fn named_refusal<'r>(seats: Seats<'_>, run_refused: Option<&'r str>) -> Option<&'r str> {
    match seats {
        Seats::MapUnread(_) | Seats::LookupUnread(_) => None,
        Seats::Declared(_) | Seats::NoBundleGiven | Seats::BundleDidNotCompile => run_refused,
    }
}

/// Report one route against a placed store. Where run refuses the world it
/// starts no driver, so no seat is asked what it is handed.
fn report_placed(
    report: &mut Report,
    declared: (&str, &str),
    (secrets_store, held): (&SecretsStore, &[Held]),
    (seats, run_refused): (Seats<'_>, Option<&str>),
    ambient: fn(&str) -> bool,
) {
    match named_refusal(seats, run_refused) {
        None => report_route(report, declared, secrets_store, held, seats, ambient),
        Some(refused) => {
            let held = holding(secrets_store, Stored::of(held, declared.1));
            report_run_refused(report, declared, &held, (seats, refused), ambient);
        }
    }
}

/// One route no delivery was proven for: it is declared, not proven
/// delivered, `because` of this, and its ambient variable is warned with what
/// was `checked`.
fn report_unproven(
    report: &mut Report,
    (route, variable): (&str, &str),
    because: &str,
    checked: &str,
    ambient: fn(&str) -> bool,
) {
    report.warn(
        &format!("credential {route}"),
        format!(
            "'{variable}' is declared, not proven delivered, because {because} \
             (decision 0040 ruling 4)"
        ),
    );
    if ambient(variable) {
        ambient_line(report, (route, variable), checked);
    }
}

/// A placed store as an unproven route's line names it, with what it holds of
/// the variable.
fn holding(secrets_store: &SecretsStore, stored: Stored<'_>) -> String {
    format!("store {} {}", describe(secrets_store), stored.words())
}

/// Report one route where `brokkr run` refuses the world, in `refused`'s
/// words, with what is known of the secrets store (#1461).
fn report_run_refused(
    report: &mut Report,
    declared: (&str, &str),
    of_the_store: &str,
    (seats, refused): (Seats<'_>, &str),
    ambient: fn(&str) -> bool,
) {
    let withheld = refused_candidates(seats, declared, refused);
    let named = refused_note(seats, declared, &withheld)
        .map(|note| format!("; {note}"))
        .unwrap_or_default();
    // Where no bundle was checked the credential warning says so itself: the
    // ambient line that also carries it is emitted only where the variable
    // is set.
    let unchecked = unchecked_candidates(seats)
        .map(|note| format!("; {note}"))
        .unwrap_or_default();
    let because =
        format!("`brokkr run` refuses this realms map: {refused}; {of_the_store}{unchecked}");
    let checked = format!(
        "`brokkr run` refuses this realms map ({refused}), so no delivery was proven (decision \
         0040 ruling 4){named}"
    );
    report_unproven(report, declared, &because, &checked, ambient);
    warn_undelivered(report, declared.0, declared.1, &withheld);
}

/// Each dsh candidate of `(route, variable)` that the inspected bundle
/// declares, withheld for run's `refused`: none where no bundle was
/// inspected (#1461).
fn refused_candidates<'r>(
    seats: Seats<'_>,
    (route, variable): (&str, &str),
    refused: &'r str,
) -> Vec<(String, Withheld<'r>)> {
    let Seats::Declared(bundle) = seats else {
        return Vec::new();
    };
    route_sites(bundle, route, variable)
        .filter(|site| site.delivery != RouteCredentialDelivery::NotDsh)
        .map(|site| (format_site(site), Withheld::Refusing(Refusal::Run(refused))))
        .collect()
}

/// What a run-refused route's ambient line says of its candidates: those
/// `withheld`, in [`undelivered_note`]'s words, or that none is named where no
/// bundle was inspected. Nothing where the bundle declares none, or where the
/// map cannot be read, which keeps its own line and no refusal of run's.
fn refused_note(
    seats: Seats<'_>,
    (route, variable): (&str, &str),
    withheld: &[(String, Withheld<'_>)],
) -> Option<String> {
    match seats {
        Seats::Declared(_) => undelivered_note(route, variable, withheld),
        Seats::NoBundleGiven | Seats::BundleDidNotCompile => unchecked_candidates(seats),
        Seats::MapUnread(_) | Seats::LookupUnread(_) => None,
    }
}

/// That no candidate is named, and why, where no bundle was checked.
fn unchecked_candidates(seats: Seats<'_>) -> Option<String> {
    matches!(seats, Seats::NoBundleGiven | Seats::BundleDidNotCompile)
        .then(|| format!("no candidate is named: {}", unchecked_note(seats)))
}

/// The resolved store's own line, and what it holds: a warning, and nothing
/// held, where it cannot be read.
fn report_store(report: &mut Report, store: &SecretsStore) -> Vec<Held> {
    match brokkr_hands::secret::store_bindability(&store.path) {
        Ok(held) => {
            report.ok("secrets store", describe(store));
            held
        }
        Err(error) => {
            report.warn("secrets store", format!("{}: {error}", describe(store)));
            Vec::new()
        }
    }
}

/// Why no store can be placed, `unplaced`, as a route's lines say it: where
/// the realms map cannot be read either, the unread map's words follow, as a
/// placed store's lines carry them ([`report_map_unread`]).
fn unplaced_cause(unplaced: &str, seats: Seats<'_>) -> String {
    match seats.unread() {
        Some((label, unread)) => format!("{unplaced}; {label}: {unread}"),
        None => unplaced.to_string(),
    }
}

/// Report one route where no store can be placed, for this reason: whatever
/// binds it, the credential is declared and not proven delivered, and its
/// ambient variable is warned. Where run refuses the world too, the lines say
/// so first (#1461).
fn report_unplaced(
    report: &mut Report,
    declared: (&str, &str),
    unplaced: &str,
    (seats, run_refused): (Seats<'_>, Option<&str>),
    ambient: fn(&str) -> bool,
) {
    let unplaced = unplaced_cause(unplaced, seats);
    let because = format!("no secrets store can be placed: {unplaced}");
    if let Some(refused) = named_refusal(seats, run_refused) {
        report_run_refused(report, declared, &because, (seats, refused), ambient);
    } else {
        let checked = format!(
            "no secrets store can be placed ({unplaced}), so no delivery was proven (decision \
             0040 ruling 4)"
        );
        report_unproven(report, declared, &because, &checked, ambient);
    }
}

/// Why launch would refuse `bundle` on this host, looking for a boundary's
/// tool on `search_path`: the answer of the very function launch calls
/// before any driver starts, or `None` where it passes (#1461).
pub(super) fn launch_refusal(bundle: &Bundle, search_path: &OsStr) -> Option<String> {
    refuse_unboxable(bundle, search_path)
        .err()
        .map(|refusal| refusal.to_string())
}

/// What the resolved store holds of a route credential's variable: whether
/// the driver's binder takes the value, and why it does not, never the value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stored<'a> {
    /// The store holds no such name.
    #[default]
    Nothing,
    /// It holds a value the binder takes.
    Bindable,
    /// It holds a value the binder refuses, for this cause, so nothing is
    /// handed it.
    Refused(&'a BindError),
}

impl<'a> Stored<'a> {
    /// `variable` as `held`, the store reader's answer per name, has it.
    fn of(held: &'a [Held], variable: &str) -> Stored<'a> {
        match held.iter().find(|(name, _)| name == variable) {
            Some((_, Ok(()))) => Stored::Bindable,
            Some((_, Err(cause))) => Stored::Refused(cause),
            None => Stored::Nothing,
        }
    }

    /// Why the binder refuses the value held, where it does.
    fn refusal(self) -> Option<&'a BindError> {
        match self {
            Stored::Refused(cause) => Some(cause),
            Stored::Nothing | Stored::Bindable => None,
        }
    }

    /// What an unproven route's line says the store holds.
    fn words(self) -> String {
        match self {
            Stored::Nothing => "does not hold it".to_string(),
            Stored::Bindable => "holds it".to_string(),
            Stored::Refused(cause) => {
                format!("holds a value the driver's binder refuses for it: {cause}")
            }
        }
    }
}

/// Report one route's credential status against `secrets_store`, `seats` and
/// `ambient`.
fn report_route(
    report: &mut Report,
    (route, variable): (&str, &str),
    secrets_store: &SecretsStore,
    held: &[Held],
    seats: Seats<'_>,
    ambient: fn(&str) -> bool,
) {
    let stored = Stored::of(held, variable);
    let label = format!("credential {route}");
    match seats {
        Seats::Declared(bundle) => {
            report_with_bundle(
                report,
                (&label, route, variable),
                secrets_store,
                stored,
                bundle,
                ambient,
            );
        }
        Seats::NoBundleGiven | Seats::BundleDidNotCompile => report_without_bundle(
            report,
            (&label, route, variable),
            secrets_store,
            stored,
            seats,
            unchecked_note(seats),
            ambient,
        ),
        Seats::MapUnread(unread) => report_map_unread(
            report,
            (route, variable),
            secrets_store,
            stored,
            (seats, "the realms map cannot be read", unread),
            ambient,
        ),
        Seats::LookupUnread(unread) => report_map_unread(
            report,
            (route, variable),
            secrets_store,
            stored,
            (seats, "worktree realm lookup failed", unread),
            ambient,
        ),
    }
}

/// Why a report with no bundle to ask checked no seat's declarations.
fn unchecked_note(seats: Seats<'_>) -> &'static str {
    if matches!(seats, Seats::NoBundleGiven) {
        "no bundle given to check seat declarations"
    } else {
        "bundle did not compile; seat declarations unchecked"
    }
}

/// Report one route where the realms map cannot be read: no boundary is
/// known, so whatever the store holds, the credential is declared and not
/// proven delivered, and its ambient variable is warned (#1461).
fn report_map_unread(
    report: &mut Report,
    (route, variable): (&str, &str),
    secrets_store: &SecretsStore,
    stored: Stored<'_>,
    (seats, label, unread): (Seats<'_>, &str, &str),
    ambient: fn(&str) -> bool,
) {
    let held = holding(secrets_store, stored);
    let because = format!("{label}: {unread}; {held}");
    let checked = ambient_checked(
        route,
        variable,
        &secrets_store.path,
        seats,
        RouteAmbient::default(),
    );
    report_unproven(report, (route, variable), &because, &checked, ambient);
}

/// Format a site candidate for doctor output (names only).
fn format_site(site: &RouteCredentialSite) -> String {
    match &site.candidate {
        Some(candidate) => format!("{} ({candidate})", site.site),
        None => site.site.clone(),
    }
}

/// Why a candidate is not proven to be handed its route credential here: the
/// driver's delivery rule withholds it, or this host would refuse the launch,
/// or the driver's binder refuses the stored value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Withheld<'a> {
    /// The delivery rule's own reason.
    Rule(NotDeliveredReason),
    /// Launch or `brokkr run` refuses before any driver starts, so no
    /// candidate is handed anything.
    Refusing(Refusal<'a>),
    /// The driver's binder refuses the value the store holds, for this cause.
    Refused(&'a BindError),
}

/// What refuses before any driver starts, in its own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal<'a> {
    /// Launch refuses the bundle on this host.
    Launch(&'a str),
    /// `brokkr run` refuses the realms map.
    Run(&'a str),
}

impl Refusal<'_> {
    /// The refusal as a candidate's reason reads it.
    fn phrase(self) -> String {
        match self {
            Refusal::Launch(refusal) => {
                format!("launch refuses this bundle on this host: {refusal}")
            }
            Refusal::Run(refusal) => format!("`brokkr run` refuses this realms map: {refusal}"),
        }
    }
}

/// A candidate's route credential on this host.
#[derive(Debug, PartialEq, Eq)]
enum Answer<'a> {
    NotDsh,
    Delivered,
    Withheld(Withheld<'a>),
}

/// What this host makes of a candidate the delivery rule answered
/// `delivery`. A candidate with dsh's own tools keeps the rule's reason;
/// every one on a hands site is withheld where launch refuses the bundle
/// ([`launch_refusal`]); and one the rule delivers is withheld where the
/// binder refuses the value (#1461).
fn host_answer<'a>(
    delivery: RouteCredentialDelivery,
    unlaunchable: Option<&'a str>,
    stored: Stored<'a>,
) -> Answer<'a> {
    use NotDeliveredReason::{NoHands, UnboxedBoundary, UnsealedLaunch};
    use RouteCredentialDelivery::{DeclaredNotDelivered, Delivered, NotDsh};
    match (delivery, unlaunchable) {
        (NotDsh, _) => Answer::NotDsh,
        (DeclaredNotDelivered(NoHands), _) => Answer::Withheld(Withheld::Rule(NoHands)),
        (Delivered | DeclaredNotDelivered(UnboxedBoundary(_) | UnsealedLaunch), Some(refusal)) => {
            Answer::Withheld(Withheld::Refusing(Refusal::Launch(refusal)))
        }
        (DeclaredNotDelivered(reason), None) => Answer::Withheld(Withheld::Rule(reason)),
        (Delivered, None) => stored.refusal().map_or(Answer::Delivered, |cause| {
            Answer::Withheld(Withheld::Refused(cause))
        }),
    }
}

/// The compiled bundle's site candidates carrying `(route, variable)`.
fn route_sites<'b>(
    bundle: BundleCredentials<'b>,
    route: &'b str,
    variable: &'b str,
) -> impl Iterator<Item = &'b RouteCredentialSite> {
    bundle
        .routes
        .iter()
        .filter(move |site| site.route == route && site.variable == variable)
}

/// Partition the dsh site candidates of `(route, variable)` into those
/// delivered here and those withheld, each with why ([`host_answer`]).
fn partition_dsh_sites<'a>(
    bundle: BundleCredentials<'a>,
    route: &str,
    variable: &str,
    stored: Stored<'a>,
) -> (Vec<String>, Vec<(String, Withheld<'a>)>) {
    let mut delivered = Vec::new();
    let mut undelivered = Vec::new();
    for site in route_sites(bundle, route, variable) {
        match host_answer(site.delivery, bundle.unlaunchable, stored) {
            Answer::Delivered => delivered.push(format_site(site)),
            Answer::Withheld(why) => undelivered.push((format_site(site), why)),
            Answer::NotDsh => {}
        }
    }
    (delivered, undelivered)
}

/// Emit one warning per distinct undelivered reason for `(route, variable)`,
/// naming the affected candidates and the reason (boundary, live dsh tools,
/// unproven seal, a refused launch or a refused value).
fn warn_undelivered(
    report: &mut Report,
    route: &str,
    variable: &str,
    undelivered: &[(String, Withheld<'_>)],
) {
    for (reason, sites) in by_reason(undelivered) {
        let sites = sites.join(", ");
        let why = reason_phrase(reason);
        let detail = match reason {
            Withheld::Rule(NotDeliveredReason::NoHands) => format!(
                "'{variable}' is undelivered for {sites} because {why} (only dsh hands seats \
                 receive route credentials from the store)"
            ),
            Withheld::Rule(NotDeliveredReason::UnboxedBoundary(_)) => format!(
                "'{variable}' is undelivered for {sites} because {why} (only dsh launches with \
                 sealed boxed hands receive route credentials from the store)"
            ),
            Withheld::Rule(NotDeliveredReason::UnsealedLaunch)
            | Withheld::Refusing(_)
            | Withheld::Refused(_) => {
                format!("'{variable}' is declared, not proven delivered for {sites} because {why}")
            }
        };
        report.warn(&format!("route {route} undelivered"), detail);
    }
}

/// Shared human phrase for each [`Withheld`] reason (decision 0071 ruling 5).
fn reason_phrase(why: Withheld<'_>) -> String {
    match why {
        Withheld::Rule(reason) => rule_phrase(reason),
        Withheld::Refusing(refusal) => refusal.phrase(),
        Withheld::Refused(cause) => {
            format!("the driver's binder refuses the value the store holds: {cause}")
        }
    }
}

/// The delivery rule's own reasons, in words.
fn rule_phrase(reason: NotDeliveredReason) -> String {
    match reason {
        NotDeliveredReason::NoHands => "dsh's own tools are live".to_string(),
        NotDeliveredReason::UnboxedBoundary(boundary) => {
            format!("boundary '{}' builds no Brokkr box", boundary.word())
        }
        NotDeliveredReason::UnsealedLaunch => {
            "this host cannot prove the launch carries Brokkr's sealed boxed hands".to_string()
        }
    }
}

/// The undelivered candidates grouped by their reason, in first-seen order.
fn by_reason<'s, 'a>(
    undelivered: &'s [(String, Withheld<'a>)],
) -> Vec<(Withheld<'a>, Vec<&'s str>)> {
    let mut grouped: Vec<(Withheld<'a>, Vec<&str>)> = Vec::new();
    for (site, reason) in undelivered {
        if let Some((_, sites)) = grouped.iter_mut().find(|(r, _)| r == reason) {
            sites.push(site);
        } else {
            grouped.push((*reason, vec![site]));
        }
    }
    grouped
}

/// Report one route against a compiled bundle (R7): delivered to dsh hands
/// candidate(s), bound by a declaring seat, ambient, missing from store, or
/// unbound, plus each dsh candidate left undelivered and why. The ambient
/// variable is warned wherever any candidate of the route is not delivered
/// it, whatever else binds it (#1461).
fn report_with_bundle(
    report: &mut Report,
    (label, route, variable): (&str, &str, &str),
    secrets_store: &SecretsStore,
    stored: Stored<'_>,
    bundle: BundleCredentials<'_>,
    ambient: fn(&str) -> bool,
) {
    let (delivered, undelivered) = partition_dsh_sites(bundle, route, variable, stored);
    let is_declared = bundle.declared.contains(variable);
    let satisfied = stored == Stored::Bindable && (!delivered.is_empty() || is_declared);
    let warned = ambient(variable) && (!satisfied || !undelivered.is_empty());
    let holding = (delivered.as_slice(), is_declared, stored);
    let store_desc = describe(secrets_store);
    report_label(report, (label, variable), &store_desc, holding, warned);
    if warned {
        let facts = RouteAmbient {
            stored,
            delivered: !delivered.is_empty(),
            undelivered: &undelivered,
        };
        let seats = Seats::Declared(bundle);
        warn_ambient(report, route, variable, &secrets_store.path, seats, facts);
    }
    warn_undelivered(report, route, variable, &undelivered);
}

/// A store as a report line names it: its path and why it was chosen.
fn describe(store: &SecretsStore) -> String {
    format!("{} ({})", store.path.display(), store.source)
}

/// The route's own line against a compiled bundle: that the binder refuses
/// the stored value, that the store satisfies the route, or, where no
/// ambient warning answers for it, what the store lacks.
fn report_label(
    report: &mut Report,
    names: (&str, &str),
    store_desc: &str,
    (delivered, is_declared, stored): (&[String], bool, Stored<'_>),
    warned: bool,
) {
    match stored {
        Stored::Refused(cause) => report_refused(report, names, store_desc, cause),
        Stored::Bindable if !delivered.is_empty() || is_declared => {
            report_satisfied(report, names, store_desc, delivered)
        }
        Stored::Bindable | Stored::Nothing if !warned => {
            let holding = (delivered, is_declared, stored == Stored::Bindable);
            report_unsatisfied(report, names, store_desc, holding)
        }
        Stored::Bindable | Stored::Nothing => {}
    }
}

/// The line of a route the store satisfies: delivered to its dsh hands
/// candidates, or bound by a declaring seat.
fn report_satisfied(
    report: &mut Report,
    (label, variable): (&str, &str),
    store_desc: &str,
    delivered: &[String],
) {
    let how = if delivered.is_empty() {
        format!("bound by store {store_desc} and a declaring seat")
    } else {
        format!(
            "delivered from store {store_desc} to dsh hands candidate(s) {}",
            delivered.join(", ")
        )
    };
    report.ok(label, format!("'{variable}' is {how}"));
}

/// The line of a route whose stored value the driver's binder refuses, for
/// `cause`.
fn report_refused(
    report: &mut Report,
    (label, variable): (&str, &str),
    store_desc: &str,
    cause: &BindError,
) {
    report.warn(
        label,
        format!(
            "'{variable}' is declared, not proven delivered, because the driver's binder \
             refuses the value held in store {store_desc}: {cause} (decision 0040 ruling 4)"
        ),
    );
}

/// The line of a route the store satisfies nothing of and no ambient value
/// answers.
fn report_unsatisfied(
    report: &mut Report,
    (label, variable): (&str, &str),
    store_desc: &str,
    (delivered, is_declared, in_store): (&[String], bool, bool),
) {
    if !delivered.is_empty() {
        report.warn(
            label,
            format!(
                "'{variable}' is needed by dsh hands candidate(s) {}, but the store at \
                 {store_desc} does not hold it (decision 0040 ruling 4)",
                delivered.join(", ")
            ),
        );
    } else if is_declared {
        report.warn(
            label,
            format!(
                "'{variable}' is declared by a seat, but the store at {store_desc} does not \
                 hold it (decision 0040 ruling 4)"
            ),
        );
    } else if in_store {
        report.ok(
            label,
            format!(
                "'{variable}' is held in store {store_desc}, but no seat of the inspected \
                 bundle declares it (decision 0040 ruling 4)"
            ),
        );
    } else {
        report.ok(
            label,
            format!(
                "'{variable}' is unbound (not in store {store_desc}, not declared by any \
                 seat, and not set in the environment)"
            ),
        );
    }
}

/// Report one route when seat declarations are unavailable (either no bundle
/// was given or the bundle did not compile). The ambient variable is warned
/// where the store holds no value the binder takes.
fn report_without_bundle(
    report: &mut Report,
    (label, route, variable): (&str, &str, &str),
    secrets_store: &SecretsStore,
    stored: Stored<'_>,
    seats: Seats<'_>,
    note: &str,
    ambient: fn(&str) -> bool,
) {
    let warned = stored != Stored::Bindable && ambient(variable);
    let store_desc = describe(secrets_store);
    let holding = (stored, warned);
    report_membership(report, (label, variable), &store_desc, holding, note);
    if warned {
        let facts = RouteAmbient::default();
        warn_ambient(report, route, variable, &secrets_store.path, seats, facts);
    }
}

/// The route's line where no bundle can be asked: what the store holds of
/// it, and, where no ambient warning answers, that nothing holds it.
fn report_membership(
    report: &mut Report,
    (label, variable): (&str, &str),
    store_desc: &str,
    (stored, warned): (Stored<'_>, bool),
    note: &str,
) {
    match stored {
        Stored::Bindable => report.ok(
            label,
            format!("'{variable}' is held in store {store_desc} ({note}; decision 0040 ruling 4)"),
        ),
        Stored::Refused(cause) => report_refused(report, (label, variable), store_desc, cause),
        Stored::Nothing if warned => {}
        Stored::Nothing => report.ok(
            label,
            format!(
                "'{variable}' is unbound (not in store {store_desc} and not set in the \
                 environment; {note})"
            ),
        ),
    }
}

#[cfg(test)]
mod tests;
