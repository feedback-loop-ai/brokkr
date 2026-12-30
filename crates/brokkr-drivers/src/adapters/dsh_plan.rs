use super::*;

/// The address this launch will RECORD, bounded before anything is
/// staged (task 8.8(d); design D6).
///
/// Held apart from the planner on purpose. In the planner the two paths
/// that reach it cannot breach the bound — an offered root was already
/// bounded by `resolve_dsh_root`, and a fresh root is short and
/// separator-free by construction — so the refusal is a restatement
/// there and no commission could exercise it. The rule is still a rule:
/// what `Transcript::record` will clamp is the RESOLVED root's address,
/// not the offered string, and those are the same only while every
/// producer of a root keeps them so. Stating it once, here, keeps the
/// requirement enforced at the one place the planner reads a locator and
/// leaves it answerable to a test.
pub(super) fn planned_dsh_locator(
    transcript: &Transcript,
    root: &std::path::Path,
) -> Result<String, String> {
    let locator = transcript.locator_under_home(root)?;
    if locator.is_empty() || locator.chars().count() > DSH_LOCATOR_LIMIT {
        return Err(
            "dsh driver: the planned dsh locator is outside the admitted bound".to_string(),
        );
    }
    Ok(locator)
}

/// One DSH invocation's settled plan: the argv (minus the prompt), the
/// root it intends to rejoin, the bounded reason an offer was declined,
/// the version and composite OBSERVED on the enabled path, and the staged
/// seat overlay that must outlive the child.
pub(crate) struct DshLaunch {
    pub(super) git_config: Option<String>,
    pub(crate) command: Vec<String>,
    pub(crate) rejoining: Option<String>,
    pub(super) refusal: Option<&'static str>,
    pub(super) observed: Option<String>,
    pub(super) wrapper_digest: Option<String>,
    /// The qualified stream mode (`LegacyPlugin` or `NativeJson`), or
    /// `None` on the shipped cold route.
    pub(crate) stream_mode: Option<crate::adapter_data::DshStreamMode>,
    /// Fold only transcript events past this sequence: the owned root's
    /// stored boundary when rejoining, and `None` on a fresh root, whose
    /// file is this invocation's from its first event.
    pub(super) first_seq: Option<u64>,
    /// Native admission pins the retained transcript before the launch is staged.
    pub(super) engine_file: Option<dsh_native::FileIdentity>,
    pub(super) locator: String,
    /// The absolute retained root the transcript fold follows.
    pub(super) root: std::path::PathBuf,
    /// The persistence home `root` lives beneath (staged home on cold
    /// launches, or validated originating engine home on a native rejoin).
    pub(super) persistence_home: std::path::PathBuf,
    /// The working directory the child runs in, kept with the plan so the
    /// invocation that serves it need not restate it.
    pub(crate) workdir: String,
    /// Held for the child's lifetime; dropping it removes the staged file.
    /// Its path is the overlay the final check serves
    /// (`dsh_launch_command`).
    pub(crate) overlay: DshSeatOverlay,
    /// True when the seat pinned no `--effort`, so the absence is the
    /// standing and every row reads `not applicable` (decision 0035
    /// addendum 2026-09-11).
    pub(super) effortless: bool,
    /// The host's git identity and directories, resolved before the seat
    /// can edit anything (decision 0054).
    pub(super) facts: GitFacts,
    /// The private git store a linked-worktree seat commits into, held
    /// for the seat's whole life and handed to the promotion afterwards.
    pub(super) staged: Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>,
    /// The one home the plan read and the child is served from (U1c2).
    pub(super) home: crate::transcript::DshHome,
    /// The dsh sandbox mode a seat whose office declares boxed hands runs
    /// under and the release its one `--version` read named, and `None` for
    /// a seat with no hands. It is the ONE carrier of "this seat has
    /// hands": a scoped runner's overlay row is not a hands selection
    /// (#896 round 3). The release rides beside the mode so the
    /// composed-tree gate never probes the binary a second time (F4).
    pub(super) hands: Option<dsh_hands::Hands>,
}

impl DshLaunch {
    pub(super) fn plan(&self) -> LaunchPlan {
        LaunchPlan {
            command: self.command.clone(),
            rejoining: self.rejoining.clone(),
            refusal: self.refusal,
            sandbox: None,
            // The row predates any header echo, so a pinned seat reads
            // `not reported` here and the echo lands on the rows that
            // follow. A seat on an effortless route has no level to
            // echo at all, and says so from this first row.
            effort: Some(if self.effortless {
                EFFORT_NOT_APPLICABLE.to_string()
            } else {
                EFFORT_NOT_REPORTED.to_string()
            }),
            kind: TranscriptKind::DshSession.label(),
            harness_version: self.observed.clone(),
            wrapper_digest: self.wrapper_digest.clone(),
            persistent: true,
            // Confirmation is the stream-json init event, never the
            // retained locator: a directory is not a provider handle
            // (proposed decision 0056 ruling 3). The invocation drives
            // `LaunchHold::confirm` itself on that event.
            confirms_from_locator: false,
            unmeasured: None,
        }
    }
}

/// How a DSH seat is launched for this attempt (task 8.8(d)).
///
/// The gate closes before any probe: while the shape is `unmeasured` (or
/// otherwise disabled) the seat runs the shipped cold invocation unchanged,
/// with no version probe, no composite recompute and no `--new`/`--session`.
/// Where the gate is open the driver probes the core version, recomputes
/// the canonical composite through the one Rust producer, and compares both
/// against the declared identity and — on an offer — against the
/// originating root's recorded values. Any mismatch, a `supported` shape
/// without the member, or an originating root with no recorded digest
/// declines as `unverified-harness`, ships the cold route and records no
/// offerable root.
pub(crate) fn dsh_launch_for_driver(
    ctx: &crate::drivers::LaunchContext<'_>,
    probe: bool,
) -> Result<DshLaunch, crate::drivers::DriverError> {
    let bindings = ctx.secrets.current();
    let input = dsh_launch::DshLaunchInput {
        input: ctx.input,
        bindings: &bindings,
        probe,
    };
    dsh_launch_resolving(
        ctx.bin,
        ctx.seat.raw(),
        ctx.workdir,
        ctx.session,
        input,
        |home| DshSeams::resolve_declared(ctx.bin, home),
    )
    .map_err(|error| error.driver_error(&bindings))
}

#[cfg(test)]
pub(crate) fn dsh_launch(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
) -> Result<DshLaunch, String> {
    dsh_launch_resolving(bin, extra, workdir, session, input, |home| {
        DshSeams::resolve_declared(bin, home)
    })
    .map_err(|error| error.to_string())
}

/// `dsh_launch` over an injected seam resolver handed the launch's one home,
/// so the unreadable-seams refusal is a plain test without a DSH home. The
/// real resolver stays production's only path into a launch.
pub(super) fn dsh_launch_resolving<'a>(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: impl Into<dsh_launch::DshLaunchInput<'a>>,
    resolve: impl FnOnce(&Path) -> Result<DshSeams, CompositeError>,
) -> Result<DshLaunch, DshPlanRefusal> {
    dsh_launch_with_gate(
        bin,
        extra,
        workdir,
        session,
        input,
        |home| {
            let seams = resolve(home)
                .map_err(|error| format!("dsh driver: the dsh seams are unreadable: {error}"))?;
            dsh_composite(&seams).map_err(|error| {
                format!("dsh driver: the composite identity is unreadable: {error}")
            })
        },
        dsh_native::host_resume_gate,
    )
}

/// What a DSH launch reads from the seat's argv once it is judged: the
/// engine's own model, effort and single route overlay, and the serving
/// the engine's isolation intent admits (U1c2).
pub(crate) struct DshArgv {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) route: Option<String>,
    pub(crate) isolation: mcp::DshIsolation,
    pub(crate) web: crate::native_controls::dsh::Web,
}

/// `dsh_launch` over an injected composite producer, so every drift and
/// mismatch case is a plain test over synthetic homes.
#[cfg(test)]
pub(super) fn dsh_launch_with(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
    composite: impl FnOnce(&Path) -> Result<DshComposite, String>,
) -> Result<DshLaunch, String> {
    dsh_launch_with_gate(
        bin,
        extra,
        workdir,
        session,
        input,
        composite,
        dsh_native::host_resume_gate,
    )
    .map_err(|error| error.to_string())
}

#[derive(Debug, thiserror::Error)]
pub(super) enum DshPlanRefusal {
    #[error("{0}")]
    Argv(String),
    #[error(transparent)]
    Route(#[from] route_overlay::Refused),
    #[error(transparent)]
    Home(#[from] crate::transcript::DshHomeError),
    #[error(transparent)]
    Hands(#[from] dsh_hands::Refusal),
    /// Git gave no answer of the seat's worktree.
    #[error("dsh driver: {0}")]
    Git(#[from] GitPinError),
    #[error(transparent)]
    Version(crate::drivers::DriverError),
    #[error(transparent)]
    Overlay(#[from] dsh_overlay::StageRefusal),
    #[error("{0}")]
    Transcript(String),
}

impl DshPlanRefusal {
    fn driver_error(self, bindings: &[secret::BoundSecret]) -> crate::drivers::DriverError {
        use crate::drivers::DriverError;
        match self {
            Self::Version(error) => error,
            error @ (Self::Argv(_)
            | Self::Route(_)
            | Self::Home(_)
            | Self::Hands(_)
            | Self::Git(_)
            | Self::Overlay(_)
            | Self::Transcript(_)) => DriverError::LaunchComposition(secret::mask_text(
                error.to_string().as_bytes(),
                bindings,
            )),
        }
    }
}

pub(super) fn dsh_launch_with_gate<'a>(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: impl Into<dsh_launch::DshLaunchInput<'a>>,
    composite: impl FnOnce(&Path) -> Result<DshComposite, String>,
    resume_gate: impl FnOnce(
        &Value,
        mcp::DshIsolation,
        bool,
    ) -> (
        Option<crate::adapter_data::DshRejoinStanding>,
        resume_gate::ResumeGate,
    ),
) -> Result<DshLaunch, DshPlanRefusal> {
    let ctx = input.into();
    let input = ctx.input;
    let argv = dsh_argv(extra, input, session.is_some()).map_err(DshPlanRefusal::Argv)?;
    let route = route_overlay::claim(input, workdir, argv.model.as_deref(), argv.route.as_deref())?;
    let served = argv.isolation.home(workdir)?;
    let home = served.path().to_path_buf();
    let (facts, git_config) = dsh_launch::git_context(workdir, input)?;
    let hands_server = dsh_hands::resolve_hands_server(workdir, input)?;
    let (standing, gate) = resume_gate(input, argv.isolation, hands_server.is_some());
    let env = dsh_launch::dsh_child_env_for(&served, &facts, git_config.as_deref());
    served.serve(
        &env,
        ctx.bindings.iter().map(secret::BoundSecret::name),
        false,
    )?;
    let version = crate::drivers::VersionProbeTarget::Inherited {
        bin,
        workdir: spawn::planning_probe_workdir(bin, workdir),
        env,
        args: &[],
    };
    let selection = dsh_hands::sandbox_with_hands(workdir, &facts, input, hands_server, || {
        crate::drivers::version_check::check_launch_version(
            "dsh",
            Some(&version),
            input,
            ctx.probe,
            ctx.bindings,
            false,
        )
        .map_err(DshPlanRefusal::Version)?;
        Ok(version.observed(ctx.bindings))
    })?;
    let qualify_ctx = dsh_native::QualifyContext {
        home: &home,
        session,
        input,
        isolation: argv.isolation,
        version: &version,
        bindings: ctx.bindings,
        selection: &selection,
        model: argv.model.as_deref(),
        route_overlay: route.as_deref(),
    };
    let mut qualified = dsh_native::qualify_launch(&qualify_ctx, standing, &gate, composite);
    let PreparedDshTarget {
        rejoining,
        first_seq,
        engine_file,
        persistence_home,
        root,
    } = prepared_dsh_target(&home, input, session, &mut qualified)?;
    let dsh_native::QualifiedLaunch {
        mode: stream_mode,
        observed,
        wrapper_digest,
        refusal,
    } = qualified;
    let transcript = Transcript::dsh_at(persistence_home.clone());
    let locator = planned_dsh_locator(&transcript, &root).map_err(DshPlanRefusal::Transcript)?;
    let overlay =
        dsh_overlay::stage_launch(&argv, &root, route.as_deref(), &selection, (workdir, input))?;
    let overlay_path = overlay.path().to_string_lossy();
    let command = dsh_command(bin, &overlay_path, stream_mode, rejoining.as_deref());
    let (staged, hands) = selection.into_launch_parts();
    Ok(DshLaunch {
        git_config,
        command,
        rejoining,
        refusal,
        observed,
        wrapper_digest,
        stream_mode,
        first_seq,
        engine_file,
        locator,
        root,
        persistence_home,
        workdir: workdir.to_string(),
        overlay,
        effortless: argv.effort.is_none(),
        facts,
        staged,
        home: served,
        hands,
    })
}

/// The one address a DSH launch stages and serves, with its warm boundary.
struct PreparedDshTarget {
    rejoining: Option<String>,
    pub(super) first_seq: Option<u64>,
    pub(super) engine_file: Option<dsh_native::FileIdentity>,
    pub(super) persistence_home: PathBuf,
    pub(super) root: PathBuf,
}

fn prepared_dsh_target(
    home: &Path,
    input: &Value,
    session: Option<&str>,
    qualification: &mut dsh_native::QualifiedLaunch,
) -> Result<PreparedDshTarget, DshPlanRefusal> {
    use crate::adapter_data::DshStreamMode::{LegacyPlugin, NativeJson};
    let warm = match (qualification.mode, session) {
        (Some(LegacyPlugin), Some(id)) => {
            dsh_native::owned_dsh_root(home, input, id, &dsh_session_file).map(|(root, seq)| {
                PreparedDshTarget {
                    rejoining: Some(id.to_string()),
                    first_seq: Some(seq),
                    engine_file: None,
                    persistence_home: std::fs::canonicalize(home).unwrap_or(home.to_path_buf()),
                    root,
                }
            })
        }
        (Some(NativeJson(_)), Some(id)) => {
            dsh_native::owned_dsh_root_engine(input, id, &dsh_native::dsh_session_file_v4).map(
                |target| PreparedDshTarget {
                    rejoining: Some(id.to_string()),
                    first_seq: Some(target.first_seq),
                    engine_file: Some(target.file),
                    persistence_home: target.recorded_home,
                    root: target.root,
                },
            )
        }
        (None, _) | (_, None) => return fresh_dsh_target(home),
    };
    match warm {
        Ok(target) => Ok(target),
        Err(error) => {
            qualification.refusal = Some(error.refusal());
            qualification.mode = None;
            fresh_dsh_target(home)
        }
    }
}

fn fresh_dsh_target(home: &Path) -> Result<PreparedDshTarget, DshPlanRefusal> {
    let root = dsh_transcript_root_in(|| dsh_transcript_root_under(Some(home.to_path_buf())))
        .map_err(DshPlanRefusal::Transcript)?;
    Ok(PreparedDshTarget {
        rejoining: None,
        first_seq: None,
        engine_file: None,
        persistence_home: home.to_path_buf(),
        root,
    })
}
