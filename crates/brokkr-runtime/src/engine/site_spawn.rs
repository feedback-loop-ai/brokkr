//! Composed site spawns, launch-record sealing and verification, and
//! boundary-aware argv composition extracted from `engine.rs` (`#288`,
//! decision 0135).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::realms::Boundary;
use brokkr_hands::hands::{HandsSpec, Sealed};
use brokkr_protocol::native_controls::{
    flatten, pin_fault, reassemble, AllowIntent, Application, Expected, HandsIntent, LaunchRecord,
    LocalExpectation, Origin, SandboxIntent, SealedServing, Segment, TemplateExpectation,
    SERVING_INPUTS,
};
use brokkr_protocol::process::SpawnEnv;
use serde_json::{json, Value};

use super::boxed::{self, boxed_spawn};
use super::error::BuiltBoundary;
use super::launch_refusal::{
    ExpectedStateRefusal, InlineCodexDoorRefusal, SealRefusal, SuppliedRefusal,
    VerifyRecordRefusal, VerifyServingRefusal,
};
use crate::agents::{Candidate, Lowering, ResultDoor};
use crate::argv::Executable;
use crate::bundle::{CharterPin, HandsState, SeatClass, SiteFacts};

/// One composed invocation (decision 0046 ruling 4; design DD18): the
/// argv, the environment it starts in, and — for an exec dispatch, boxed
/// or not (#832) — the script directory the engine re-walks before the spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteSpawn {
    pub argv: Vec<String>,
    pub env: SpawnEnv,
    pub(crate) egress: Option<super::egress::Launch>,
    pub rewalk: Option<PathBuf>,
    pub refusal: Option<String>,
    /// Who supplied each token of `argv`, in order (decision 0065 slice
    /// one, design D5.7): the selected candidate's own segments, or an
    /// inline site's authored command, and what the engine composed for the
    /// boundary as `hands`. Carried from where each contribution is made,
    /// because the flattened argv has lost the difference and an author can
    /// spell whatever the engine can. Its concatenation is `argv`.
    pub segments: Vec<Segment>,
    /// The private launch record sealed for this spawn — its driver
    /// extras' segments beside the serving candidate's expected state —
    /// or `None` where no capability outcome serves the site. The dispatch
    /// door admits exactly this record and nothing else.
    pub record: Option<LaunchRecord>,
    /// The typed serving inputs sealed beside `record` (rebuild unit
    /// 14a2): what the final check rebuilds the command from, carried from
    /// the selected candidate's composition or the inline site's facts.
    /// `Some` exactly where `record` is, and the dispatch door admits
    /// exactly these inputs and nothing else.
    pub serving: Option<SealedServing>,
    /// The seat class this spawn was composed for, which selects the
    /// boundary fragment appended behind hands and so the one the serving
    /// inputs seal (rebuild unit 14a2); `None` for a spawn no composition
    /// classed.
    pub class: Option<SeatClass>,
    /// Rebuild unit 18 (design D7): the charter the compile bound to the
    /// site this spawn was composed for — its owner, reference, target and
    /// digest — carried from that site's facts so the dispatch door checks
    /// this site's own binding and no other. `None` for a spawn no compiled
    /// site owns, or a site without a charter.
    pub charter: Option<CharterPin>,
}

/// The engine-private input key the sealed launch record rides under,
/// written after every merge of seat, context and member input.
pub const LAUNCH_RECORD: &str = "launch_record";

impl SiteSpawn {
    /// The author's argv in the engine's own environment, no re-walk: what a site that
    /// is no exec dispatch spawns as, boxed (#832) or without hands (#823).
    pub fn inherit(argv: Vec<String>) -> SiteSpawn {
        SiteSpawn::of(vec![Segment::new(Origin::Authored, &argv)])
    }

    /// A spawn of exactly these segments, their concatenation its argv.
    pub(crate) fn of(segments: Vec<Segment>) -> SiteSpawn {
        SiteSpawn {
            argv: flatten(&segments),
            env: SpawnEnv::Inherit,
            egress: None,
            rewalk: None,
            refusal: None,
            segments,
            record: None,
            serving: None,
            class: None,
            charter: None,
        }
    }

    /// The driver's launch slice of `argv`, starting behind whatever the engine
    /// put in front of it for the boundary — the box's exec prefix, the network
    /// prefix — which composition carries as the leading `hands` segments,
    /// never found by searching the flattened argv. Returns an empty slice when
    /// `argv` is shorter than the leading `hands` segments.
    pub(super) fn driver_launch(&self) -> &[String] {
        let launch: usize = self
            .segments
            .iter()
            .take_while(|segment| segment.origin == Origin::Hands)
            .map(|segment| segment.argv.len())
            .sum();
        self.argv.get(launch..).unwrap_or_default()
    }

    /// Where the driver's extras begin, exactly as the driver will read
    /// them: behind [`Self::driver_launch`]'s three-token `<engine> driver <kind>`
    /// verb, less an escape `--` directly behind the verb, which the driver's
    /// trailing-argument parser drops; any later `--` is an argument. An argv
    /// that ends at the verb has none.
    fn extras_start(&self) -> usize {
        let tail = self.driver_launch();
        let launch = self.argv.len() - tail.len();
        match tail.get(3) {
            None => self.argv.len(),
            Some(escape) if escape == "--" => launch + 4,
            Some(_) => launch + 3,
        }
    }

    /// The segments of the driver's extras, cut at [`Self::extras_start`]
    /// by position: a segment that ends at or before the cut supplied only
    /// the verb and is dropped, one that straddles it keeps its tail, and
    /// every later one — an empty one included — is kept whole.
    pub fn extras(&self) -> Vec<Segment> {
        let cut = self.extras_start();
        let mut start = 0;
        let mut extras = Vec::new();
        for segment in &self.segments {
            let end = start + segment.argv.len();
            if start >= cut {
                extras.push(segment.clone());
            } else if end > cut {
                extras.push(Segment::new(segment.origin, &segment.argv[cut - start..]));
            }
            start = end;
        }
        extras
    }

    /// The driver's private `launch_arguments`: the extras in their two
    /// legacy parts, the trailing run of `hands` segments the engine
    /// composed for the boundary and everything before it. A projection of
    /// the segments, never a count recovered from the flattened argv. The
    /// driver refuses a launch whose parts do not reassemble what it was
    /// handed.
    pub fn launch_arguments(&self) -> Value {
        let extras = self.extras();
        let managed_from = extras
            .iter()
            .rposition(|segment| segment.origin != Origin::Hands)
            .map_or(0, |last| last + 1);
        json!({
            "authored": flatten(&extras[..managed_from]),
            "managed": flatten(&extras[managed_from..]),
        })
    }

    /// Seal this spawn's private launch record: its extras' segments
    /// beside the expected state the serving outcome was resolved to.
    ///
    /// Rebuild unit 5c-fix (operator ruling of 2026-09-24, item 2): the
    /// permission template the spawn emits must be exactly the one the
    /// expected state records, or nothing is sealed. A template omitted,
    /// altered, added or relabelled on its way into the command is refused
    /// here, not copied into the record as if it were the engine's.
    pub fn seal(&mut self, expected: Expected) -> Result<(), SealRefusal> {
        let recorded: &[String] = match &expected.template {
            TemplateExpectation::None => &[],
            TemplateExpectation::Declared(argv) => argv,
        };
        if self.emitted_template() != recorded {
            self.record = None;
            return Err(SealRefusal::TemplateMismatch);
        }
        if let Err(reason) = self.local_sandbox_agrees(&expected) {
            self.record = None;
            return Err(reason);
        }
        self.record = Some(LaunchRecord {
            segments: self.extras(),
            expected,
        });
        Ok(())
    }

    /// Rebuild unit 5d (operator ruling 2 of 2026-09-23; ruling of
    /// 2026-09-25): the engine's own `local` segments are parsed back under
    /// the harness's grammar, and the sandbox class they express must be
    /// exactly the one the expected state records for a local emission —
    /// the site's typed class where no hands carry it, and none where hands
    /// do, because an agent's class rides its hands fragment (design D5.3)
    /// and a site with hands and an inline class is refused at compile. A
    /// harness whose grammar models no `--sandbox` option — or that has no
    /// modelled grammar — has no option to express a class, so it expresses
    /// none, and a recorded class there is refused.
    fn local_sandbox_agrees(&self, expected: &Expected) -> Result<(), SealRefusal> {
        let recorded = local_class(expected);
        let local = self.extras_of(Origin::Local);
        let grammar = brokkr_protocol::native_controls::grammar::grammar(
            &expected.identity.harness,
        )
        .filter(|grammar| {
            grammar
                .options
                .iter()
                .any(|spec| spec.canonical == "--sandbox")
        });
        let emitted = match grammar.map(|grammar| (grammar, grammar.parse(&local))) {
            None => Some(SandboxIntent::Unspecified),
            // The grammar admits `--sandbox` once, with one value: a second
            // is a parse problem, refused below, never a class to pick from.
            Some((_, Ok(command))) => match command
                .nodes
                .iter()
                .find(|node| node.name() == "--sandbox")
                .and_then(|node| node.values.first())
            {
                None => Some(SandboxIntent::Unspecified),
                Some(class) => {
                    crate::agents::Sandbox::parse(class).map(crate::agents::Sandbox::intent)
                }
            },
            Some((_, Err(problem))) => {
                return Err(SealRefusal::UnreadableLocalSegments {
                    harness: problem.harness,
                    at: problem.at,
                    cause: problem.cause,
                });
            }
        };
        // The whole launch, the native plan the input hands the driver
        // included, is judged at the dispatch door (`verify_record`;
        // rebuild unit 5d-fix-b).
        match emitted == Some(recorded) {
            true => Ok(()),
            false => Err(SealRefusal::SandboxMismatch),
        }
    }

    /// The permission template this spawn emits behind its driver verb, by
    /// carried origin and never by its bytes. Where an agent's driver
    /// template supplies the verb — the first segment behind the engine's
    /// boundary prefix — it is that segment's tail behind the verb, followed
    /// by every later `template` segment that is not a model or effort pin
    /// ([`pin_fault`]; rebuild unit 5c-fix-b): a pin is template-origin but
    /// is not the permission template, and anything else of that origin is
    /// emitted as one. Where the author supplies the verb — an inline site —
    /// every `template` segment of the extras is the engine's permission
    /// template, in order.
    fn emitted_template(&self) -> Vec<String> {
        let verb = self
            .segments
            .iter()
            .position(|segment| segment.origin != Origin::Hands);
        match verb.map(|at| (&self.segments[at], &self.segments[at + 1..])) {
            Some((driver, later)) if driver.origin == Origin::Template => {
                crate::agents::permission_template(&driver.argv)
                    .iter()
                    .chain(
                        later
                            .iter()
                            .filter(|segment| {
                                segment.origin == Origin::Template
                                    && !crate::agents::is_patch_pair(&segment.argv)
                                    && pin_fault(&driver.argv, &segment.argv).is_some()
                            })
                            .flat_map(|segment| segment.argv.iter()),
                    )
                    .cloned()
                    .collect()
            }
            _ => self.extras_of(Origin::Template),
        }
    }

    /// The arguments of every segment of the driver's extras `origin`
    /// supplied, in order.
    fn extras_of(&self, origin: Origin) -> Vec<String> {
        let extras = self.extras().into_iter();
        let extras: Vec<_> = extras.filter(|segment| segment.origin == origin).collect();
        flatten(&extras)
    }

    /// The sealed record as the driver input carries it, `null` where none.
    pub fn launch_record(&self) -> Value {
        self.record
            .as_ref()
            .map_or(Value::Null, LaunchRecord::value)
    }
}

/// The dispatch door's judgment of the launch record an input carries
/// (decision 0065 slice one, design D5.7): exactly the record sealed for
/// this spawn, decoded strictly and reassembling the extras the driver is
/// about to be handed. A record where none was sealed, a missing or
/// malformed one, one whose segments were reordered or relabelled, and one
/// whose argv no longer reassembles each refuse before any provider work.
/// Equal bytes prove nothing here: the record is compared with the one the
/// engine sealed, not recognised by its contents.
pub fn verify_record(spawn: &SiteSpawn, input: &Value) -> Result<(), VerifyRecordRefusal> {
    let handed = input.get(LAUNCH_RECORD);
    let Some(sealed) = &spawn.record else {
        return match handed {
            None => verify_serving(spawn, input).map_err(VerifyRecordRefusal::Serving),
            Some(_) => Err(VerifyRecordRefusal::UnexpectedRecord),
        };
    };
    let record = LaunchRecord::decode(handed).map_err(VerifyRecordRefusal::Decode)?;
    if &record != sealed {
        return Err(VerifyRecordRefusal::RecordMismatch);
    }
    reassemble(&record.segments, &spawn.argv[spawn.extras_start()..])
        .map_err(VerifyRecordRefusal::Reassemble)?;
    verify_serving(spawn, input).map_err(VerifyRecordRefusal::Serving)?;
    inline_codex_door(&record, input).map_err(VerifyRecordRefusal::InlineCodexDoor)
}

/// The dispatch door's judgment of the serving inputs an input carries
/// (rebuild unit 14a2): exactly the inputs sealed beside this spawn's
/// record, decoded strictly — or none, where none were sealed. Inputs
/// handed where none were sealed, missing or malformed ones, and ones that
/// decode but differ from the sealed each refuse before any provider work.
fn verify_serving(spawn: &SiteSpawn, input: &Value) -> Result<(), VerifyServingRefusal> {
    let handed = input.get(SERVING_INPUTS);
    let Some(sealed) = &spawn.serving else {
        return match handed {
            None => Ok(()),
            Some(_) => Err(VerifyServingRefusal::UnexpectedInputs),
        };
    };
    if &SealedServing::decode(handed).map_err(VerifyServingRefusal::Decode)? != sealed {
        return Err(VerifyServingRefusal::Mismatch);
    }
    Ok(())
}

/// The composition a candidate carries, or none for one that never
/// composed: read once, for the expected state, the serving inputs and the
/// compile's pin check alike (unit 26c).
pub(crate) fn composed(link: &Candidate) -> Option<&crate::agents::Composition> {
    match &link.lowering {
        Lowering::Composed(composition) => Some(composition),
        Lowering::Unavailable | Lowering::Refused(_) => None,
    }
}

/// Rebuild unit 5d-fix-b (chief F1, F2, F4 and F5; decision 0046 ruling 4;
/// operator ruling 2 of 2026-09-23 and the ruling of 2026-09-25): where the
/// sealed class is the engine's own `local` emission, the whole launch the
/// driver is handed — the sealed extras and, last, the native plan the
/// input carries, as composition appends it — is judged by the same
/// [`judge_inline_codex_launch`] admission ran (rebuild unit 5d-fix-c1). The
/// door and the capture follow the admitted class, never the recorded door
/// alone: a `read-only` class is a gate's, so the input must name the
/// last-message door and the launch must capture into exactly the result
/// path the input hands over, and a `workspace-write` class is a work
/// seat's, which names no such door and captures nothing.
///
/// Rebuild unit 5d-fix-c1 (chief F1, F3 and F4 of run
/// `0065-rebuild-unit-5d-fix-b-see-t-8067eebc`): where the sealed
/// expectation denies a native power, the engine's plan is required — a
/// missing `native_controls` key or a plan with no argv refuses — and the
/// delivered launch must itself express each sealed denial, read by the
/// grammar ([`inline_codex_denials`]), never taken from the plan's own
/// claim. An unreadable plan refuses with a fixed cause: the decoder's text
/// can carry the plan's own strings and is never echoed. The seat is named
/// in the one bounded representation admission uses.
///
/// [`judge_inline_codex_launch`]: brokkr_protocol::native_controls::grammar::judge_inline_codex_launch
/// [`inline_codex_denials`]: brokkr_protocol::native_controls::grammar::inline_codex_denials
fn inline_codex_door(record: &LaunchRecord, input: &Value) -> Result<(), InlineCodexDoorRefusal> {
    use crate::agents::Sandbox;
    use brokkr_protocol::native_controls::{grammar, NativeExpectation};
    let intent = local_class(&record.expected);
    let Some(class) = [
        Sandbox::ReadOnly,
        Sandbox::WorkspaceWrite,
        Sandbox::DangerFullAccess,
    ]
    .into_iter()
    .find(|class| class.intent() == intent) else {
        return Ok(());
    };
    // Engine-written, but read from an input, so it is named bounded.
    let seat = input["seat"].as_str().unwrap_or_default();
    let named = crate::bundle::bounded_site(seat);
    let gate = class == Sandbox::ReadOnly;
    let door = input.get("result_delivery") == Some(&json!(ResultDoor::LastMessage.word()));
    if door != gate {
        return Err(InlineCodexDoorRefusal::ResultDoorMismatch { seat: named, class });
    }
    let plan = brokkr_protocol::native_controls::managed(input).map_err(|_| {
        InlineCodexDoorRefusal::UnreadableNativePlan {
            seat: named.clone(),
        }
    })?;
    let denied: &[String] = match &record.expected.native {
        NativeExpectation::Known { denied, .. } => denied,
        NativeExpectation::Unmeasured(_) => &[],
    };
    if !denied.is_empty() {
        match &plan {
            None => {
                return Err(InlineCodexDoorRefusal::MissingNativePlan {
                    seat: named,
                    denied: denied.len(),
                });
            }
            Some(plan) if plan.argv.is_empty() => {
                return Err(InlineCodexDoorRefusal::EmptyNativePlan {
                    seat: named,
                    denied: denied.len(),
                });
            }
            Some(_) => {}
        }
    }
    let native = plan.map(|plan| Segment::new(Origin::Native, &plan.argv));
    let segments: Vec<Segment> = record.segments.iter().cloned().chain(native).collect();
    let capture = gate.then(|| input["result_path"].as_str().unwrap_or_default());
    // Bound to the seat's workspace root and the store's path the input hands
    // it, as the driver's final judgment is (U9c2).
    let (workdir, store) = (input["workdir"].as_str(), input["secrets_file"].as_str());
    let paths = workdir.map(|workdir| grammar::Bound { workdir, store });
    grammar::judge_inline_codex_launch(class.intent(), &segments, capture, paths).map_err(
        |cause| InlineCodexDoorRefusal::LaunchJudgment {
            seat: named.clone(),
            cause,
        },
    )?;
    let expressed = grammar::inline_codex_denials(&flatten(&segments));
    match denied
        .iter()
        .find(|power| !expressed.contains(&power.as_str()))
    {
        Some(power) => Err(InlineCodexDoorRefusal::UnexpressedDenial {
            seat: named,
            power: crate::bundle::bounded_site(power),
        }),
        None => Ok(()),
    }
}

/// The sandbox class an expected state records for the engine's own
/// `local` emission (rebuild unit 5d): the site's typed class where no
/// hands carry it, and none where hands do, because an agent's class rides
/// its hands fragment (design D5.3).
fn local_class(expected: &Expected) -> SandboxIntent {
    match expected.hands {
        HandsIntent::Required => SandboxIntent::Unspecified,
        HandsIntent::None => expected.local.sandbox,
    }
}

/// The expected state of the site a spawn serves (design D5.7), sealed from
/// typed facts alone and never read back from any argv: the serving
/// outcome's identity and native expectation, and the local and hands
/// halves of the selected candidate's own composition — or, at an inline
/// site, of the site's judged local declaration and hands. A candidate that
/// never composed, and an inline site whose local declaration was never
/// judged or declares what no inline command lowers, has no expected state.
pub fn expected_state(
    outcome: &crate::capabilities::Outcome,
    link: Option<&Candidate>,
    facts: Option<&SiteFacts>,
) -> Result<Expected, ExpectedStateRefusal> {
    let (local, hands, template) = match link {
        Some(link) => {
            let composition = composed(link).ok_or(ExpectedStateRefusal::CandidateNoComposition)?;
            // Rebuild unit 5c-fix2: the adapter's declared template, the
            // composition's typed fact, and never the segment it emitted,
            // which the seal checks against it.
            (
                composition.local(),
                composition.intent.hands,
                composition.template.clone(),
            )
        }
        None => {
            let local = facts
                .and_then(|facts| facts.local.as_ref())
                .ok_or(ExpectedStateRefusal::LocalDeclarationUnjudged)?;
            // Rebuild unit 5b: an allow the compiler lowered is expected
            // as its declared names and the limits kept before they were
            // joined — never read back from the segment it produced.
            let lowered = facts.and_then(|facts| facts.inline_local.as_ref());
            // Rebuild unit 5d: a sandbox class the compiler lowered is
            // expected as the class the site declared — and only where the
            // lowering recorded that same class.
            let sandboxed = facts.and_then(|facts| facts.inline_sandbox.as_ref());
            // A lowered class beside no declared one is no arm's, and falls
            // to the refusal with every other mismatch (unit 26c).
            let declared = (&local.allow, lowered, local.sandbox, sandboxed);
            let (allow, application, sandbox) = match declared {
                (None, None, None, None) => (
                    AllowIntent::Unspecified,
                    Application::Unrestricted,
                    SandboxIntent::Unspecified,
                ),
                (Some(names), Some(lowered), None, None) => (
                    AllowIntent::Listed(names.clone()),
                    Application::Direct(lowered.limits.clone()),
                    SandboxIntent::Unspecified,
                ),
                (None, None, Some(class), _)
                    if sandboxed.is_some_and(|sandboxed| sandboxed.class == class) =>
                {
                    (
                        AllowIntent::Unspecified,
                        Application::Unrestricted,
                        class.intent(),
                    )
                }
                _ => return Err(ExpectedStateRefusal::InlineRestrictionNotLowered),
            };
            let lowers = lowered.is_some() || sandboxed.is_some();
            let template = inline_template(lowers, facts)?;
            let hands = match facts.map(|facts| &facts.hands) {
                Some(HandsState::Hands(_)) => HandsIntent::Required,
                _ => HandsIntent::None,
            };
            let local = LocalExpectation {
                allow,
                sandbox,
                application,
            };
            (local, hands, template)
        }
    };
    Ok(Expected {
        identity: outcome.identity(),
        native: outcome.native.expected(),
        local,
        hands,
        template,
    })
}

/// The template an inline site is expected to emit (rebuild unit 5c-fix):
/// where its allow or (rebuild unit 5d) its sandbox lowers, the adapter's
/// declaration the compiler recorded beside the lowering — never the
/// segment emitted, which the seal checks against it; where nothing lowers,
/// none, as nothing is emitted.
fn inline_template(
    lowered: bool,
    facts: Option<&SiteFacts>,
) -> Result<TemplateExpectation, ExpectedStateRefusal> {
    match (
        lowered,
        facts.and_then(|facts| facts.declared_template.as_ref()),
    ) {
        (false, _) => Ok(TemplateExpectation::None),
        (true, Some(declared)) => Ok(declared.clone()),
        (true, None) => Err(ExpectedStateRefusal::MissingDeclaredTemplate),
    }
}

/// The judge's door at one site (decision 0046 ruling 4; design D23): the
/// harness's capture of the final message, `last-message`, or the file the
/// seat writes. A gate takes the capture where the selected link declares
/// `hands.harness.result` as `last-message` under `harness` with hands, or
/// — rebuild unit 5d, operator ruling of 2026-09-25 — where it is an inline
/// Codex gate whose read-only class the engine lowered onto the adapter's
/// gate fragment, which opens the door that fragment's adapter declares.
/// Every other site writes its file.
pub fn result_door(
    boundary: Boundary,
    gate: bool,
    facts: Option<&SiteFacts>,
    link: Option<&Candidate>,
) -> ResultDoor {
    let hands = matches!(facts.map(|facts| &facts.hands), Some(HandsState::Hands(_)));
    let harness = boundary == Boundary::Harness
        && hands
        && link.map(|link| link.harness.result) == Some(ResultDoor::LastMessage);
    let inline = link.is_none()
        && facts
            .and_then(|facts| facts.inline_sandbox.as_ref())
            .map(|sandboxed| sandboxed.door)
            == Some(ResultDoor::LastMessage);
    match gate && (harness || inline) {
        true => ResultDoor::LastMessage,
        false => ResultDoor::File,
    }
}

/// What the engine prepares for an unboxed exec dispatch and hands the
/// pure composition: the fixed environment and the network prefix when
/// the probe passed (empty otherwise).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Unboxed {
    pub env: BTreeMap<String, String>,
    pub prefix: Vec<String>,
}

/// The prefix when the probe passed, nothing when it did not — one pure
/// function of the answer and the ids, which the argv tests read.
pub(crate) fn network_prefix_if(passes: bool, uid: u32, gid: u32) -> Vec<String> {
    match passes {
        true => brokkr_hands::hands::network_prefix(uid, gid),
        false => Vec::new(),
    }
}

/// Is this argv a `<engine> driver exec -- …` dispatch? The engine token
/// itself is not matched on, as the compiler never matches on it.
pub(crate) fn is_exec_dispatch(command: &[String]) -> bool {
    crate::argv::Dispatch::of(command).is_exec()
}

/// The directory of the first script compile expanded from `./` in an exec
/// dispatch's tail, `--` or not (#823); later tokens, even roots, are arguments.
pub(super) fn script_directory(command: &[String], roots: &[PathBuf]) -> Option<PathBuf> {
    let tail = crate::argv::Dispatch::of(command).exec_tail()?;
    tail.iter().find_map(|part| {
        roots
            .iter()
            .find(|root| Path::new(part).strip_prefix(root).is_ok())
            .and_then(|_| Path::new(part).parent().map(Path::to_path_buf))
    })
}

/// The pin and the interpreter argument have different jobs (0048): the
/// canonical script directory is what the spawn re-walks, and the argv
/// stays exactly as compile spelled it, each segment keeping its origin.
/// Later arguments are not judged paths, and filename bytes, backslashes
/// included, stay exact. A site with no hands is unboxed, so it re-walks
/// too, under any word (#823); any argv but an exec dispatch carries none.
pub(super) fn exec_segments(segments: Vec<Segment>, roots: &[PathBuf]) -> SiteSpawn {
    let mut spawn = SiteSpawn::of(segments);
    spawn.rewalk = script_directory(&spawn.argv, roots);
    spawn
}

/// Who supplied each token of the command a site is composed from: the
/// selected candidate's own segments, carried from the resolver — which
/// must be exactly the command handed over, or the spawn is refused — or,
/// at an inline site, the author, token for token. Bytes that equal an
/// engine composition stay authored: origin is carried, never recognised.
pub(super) fn supplied(
    command: &[String],
    candidate: Option<&Candidate>,
) -> Result<Vec<Segment>, SuppliedRefusal> {
    let Some(candidate) = candidate else {
        return Ok(vec![Segment::new(Origin::Authored, command)]);
    };
    match &candidate.lowering {
        Lowering::Composed(composition) if flatten(&composition.segments) == command => {
            boxed::admit_composed_dispatch(&composition.segments, command)
                .map_err(SuppliedRefusal::ComposedDispatch)
        }
        Lowering::Composed(_) => Err(SuppliedRefusal::CommandMismatch),
        Lowering::Unavailable | Lowering::Refused(_) => Err(SuppliedRefusal::NoComposition),
    }
}

/// `mapped`, whose trailing tokens map `segments` token for token behind
/// an engine-built prefix, as segments: the prefix `hands`, where there is
/// one, then each supplied segment over its own mapped tokens, by the
/// lengths it was supplied with.
pub(super) fn behind(mapped: Vec<String>, segments: &[Segment]) -> Vec<Segment> {
    let prefix = mapped.len() - flatten(segments).len();
    let mut out = engine_hands(&mapped[..prefix]);
    let mut start = prefix;
    for segment in segments {
        let end = start + segment.argv.len();
        out.push(Segment::new(segment.origin, &mapped[start..end]));
        start = end;
    }
    out
}

/// What the engine composed for the boundary, as a `hands` segment — none
/// where it composed nothing.
fn engine_hands(tokens: &[String]) -> Vec<Segment> {
    match tokens.is_empty() {
        true => Vec::new(),
        false => vec![Segment::new(Origin::Hands, tokens)],
    }
}

/// Compose one site's argv and environment from the boundary the run
/// stands under (decision 0046 ruling 4; design DD18) — a pure function
/// the argv tests read directly:
///
/// - a site without hands: its command in the engine's environment, an
///   exec dispatch's script directory marked for the re-walk (#823);
/// - under a boundary Brokkr builds: today's path token for token —
///   `hands_command`'s box — in the engine's environment;
/// - under `harness` and `open`, an exec dispatch: the compiled command
///   behind the network prefix when the probe passed, in the fixed
///   environment, with the canonical script directory marked for the
///   spawn re-walk;
///   work or gate, the class unread (proposal D32);
/// - under `harness`, a model site: the adapter's `gate` or `work`
///   fragment by class appended to the unboxed resolution's argv with
///   `{result_path}` and `{brokkr}` expanded, no workspace tool served,
///   the engine's environment kept because the harness needs the
///   operator's keys;
/// - under `open`, a model site: the base driver argv and nothing of
///   Brokkr's.
///
/// `boxed` is what a box is handed: the engine executable, which also fills
/// a harness fragment's `{brokkr}` (#349), the run's artifact root (U8a)
/// and the reach admission sealed for these hands (U8a2c).
#[expect(clippy::too_many_arguments, reason = "baseline 2026-09, #288")]
pub fn compose_site(
    boundary: BuiltBoundary,
    class: SeatClass,
    command: Vec<String>,
    hands: Option<&HandsSpec>,
    candidate: Option<&Candidate>,
    workdir: &Path,
    boxed: (&Executable, &Path, Option<&Sealed>),
    roots: &[PathBuf],
    result_path: &str,
    unboxed: Option<&Unboxed>,
) -> SiteSpawn {
    compose_site_at(
        None,
        boundary,
        class,
        command,
        hands,
        candidate,
        workdir,
        boxed,
        roots,
        result_path,
        unboxed,
    )
}

/// [`compose_site`] at a compiled site, with its facts: an inline site
/// whose typed allow the compiler lowered (rebuild unit 5b; design D5.3,
/// D5.7) is composed from its authored command and, behind it, the
/// adapter's declared permission template as the engine's own `template`
/// segment where the adapter declares one (rebuild unit 5c), then the
/// engine's own `local` segment — the order an agent's composition gives
/// them — each carried as the compiler recorded it and never recognised in
/// the argv. Rebuild unit 5d: an inline Codex seat's lowered sandbox class
/// is the engine's own `local` segment in the same place, the result path
/// filled into it as it is into a harness fragment. Rebuild unit 14a4a
/// (operator ruling (B) of 2026-09-27): an inline site with hands is served
/// like an agent — its recorded `hands.workspace` fragment follows every
/// other segment as the engine's own `hands` segment, as `agents::compose`
/// appends an agent's last, and [`boxed::hands_command`] expands its tokens.
/// Every other site is composed from its supplied segments alone.
#[expect(clippy::too_many_arguments, reason = "decision 0065 slice one, #288")]
pub fn compose_site_at(
    facts: Option<&SiteFacts>,
    boundary: BuiltBoundary,
    class: SeatClass,
    command: Vec<String>,
    hands: Option<&HandsSpec>,
    candidate: Option<&Candidate>,
    workdir: &Path,
    (engine, artifacts, sealed): (&Executable, &Path, Option<&Sealed>),
    roots: &[PathBuf],
    result_path: &str,
    unboxed: Option<&Unboxed>,
) -> SiteSpawn {
    boxed::compose_site_with(boxed::ComposeSiteInput {
        facts,
        boundary,
        class,
        command,
        hands,
        candidate,
        workdir,
        boxed: (engine, artifacts, sealed),
        roots,
        result_path,
        unboxed,
        container: &Default::default(),
    })
}

/// What [`compose_segments`] composes a site's segments under: the inputs
/// [`compose_site_at`] was handed beside its command, carried as one value
/// so the private composer restates neither public signature.
pub(super) struct Composing<'a> {
    pub(super) boundary: BuiltBoundary,
    pub(super) class: SeatClass,
    pub(super) hands: Option<&'a HandsSpec>,
    pub(super) candidate: Option<&'a Candidate>,
    pub(super) workdir: &'a Path,
    pub(super) boxed: (&'a Executable, &'a Path, Option<&'a Sealed>),
    pub(super) roots: &'a [PathBuf],
    pub(super) result_path: &'a str,
    pub(super) unboxed: Option<&'a Unboxed>,
    pub(super) container: &'a crate::container::ContainerState,
}

pub(super) fn compose_segments(site: &Composing<'_>, segments: Vec<Segment>) -> SiteSpawn {
    let Composing {
        boundary,
        class,
        hands,
        candidate,
        workdir: _,
        boxed,
        roots,
        result_path,
        unboxed,
        container: _,
    } = *site;
    let Some(spec) = hands else {
        return exec_segments(segments, roots);
    };
    let command = flatten(&segments);
    let is_boxed = matches!(
        boundary,
        BuiltBoundary::Namespace | BuiltBoundary::Container
    );
    if !is_boxed && is_exec_dispatch(&command) {
        let unboxed = unboxed.cloned().unwrap_or_default();
        let mut spawn = exec_segments(segments, roots);
        // The network prefix is the engine's, composed for the boundary.
        let mut prefixed = engine_hands(&unboxed.prefix);
        prefixed.append(&mut spawn.segments);
        spawn.segments = prefixed;
        spawn.argv.splice(..0, unboxed.prefix);
        spawn.env = SpawnEnv::Exactly(unboxed.env);
        return spawn;
    }
    match boundary {
        // A model seat's workspace fragment is already in its segments —
        // `agents::compose` appended it last, as `hands` — and
        // `hands_command` expands every token in place, behind the box's
        // own prefix for an exec dispatch, so each segment maps onto its
        // own tokens. An inline site — an exec dispatch included — has no
        // candidate: its argv is the author's, and a model site's hands are
        // the recorded fragment `compose_site_at` appended last (rebuild
        // unit 14a4a). An exec dispatch is re-walked as an unboxed one (#832).
        BuiltBoundary::Namespace | BuiltBoundary::Container => {
            boxed_spawn(site, spec, command, segments)
        }
        BuiltBoundary::Harness => {
            let brokkr = boxed.0.lossy();
            let fragment = candidate.and_then(|candidate| match class {
                SeatClass::Gate => candidate.harness.gate.as_deref(),
                SeatClass::Work => candidate.harness.work.as_deref(),
            });
            let fragment: Vec<String> = fragment
                .unwrap_or(&[])
                .iter()
                .map(|token| {
                    token
                        .replace("{result_path}", result_path)
                        .replace("{brokkr}", &brokkr)
                })
                .collect();
            let mut segments = segments;
            segments.extend(engine_hands(&fragment));
            SiteSpawn::of(segments)
        }
        BuiltBoundary::Open => SiteSpawn::of(segments),
    }
}

/// The stamp (decision 0046 ruling 3; design DD19): a record that names
/// a `model` carries `boundary` beside it — the site's word, or the
/// sentinel for a site without hands — replacing any value a driver
/// wrote; a record that names none carries no `boundary`, and a driver's
/// word on such a record is dropped. The trigger is the record's own key,
/// never a step name, because the engine is the only party that knows
/// which boundary it built.
pub(crate) fn stamp_boundary(record: Value, boundary: Option<Boundary>) -> Value {
    match record {
        Value::Object(mut object) => {
            if object.contains_key("model") {
                object.insert(
                    "boundary".into(),
                    Value::String(Boundary::recorded(boundary).to_string()),
                );
            } else {
                object.remove("boundary");
            }
            Value::Object(object)
        }
        other => other,
    }
}
