//! `brokkr hands`: the box's server and its one-shot runner (decision
//! 0043). Its clap definition moved here from `lib.rs`, frozen at its
//! baseline, when both verbs gained the reach sealed at admission
//! (decision 0065 slice two, U8a2c).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use brokkr_protocol::broker::Refusal;
use brokkr_protocol::hands::{self, Placement, Sealed, Session, SessionError};
use brokkr_runtime::places::SkipError;
use clap::Subcommand;

use crate::Exit;

#[derive(Subcommand, Debug)]
pub enum HandsCommand {
    /// Serve the one `workspace` tool over MCP (newline-delimited JSON-RPC
    /// on stdio); every call runs `bash -lc <command>` inside the box.
    Serve {
        /// The worktree, bound read-write at its own path.
        #[arg(long)]
        workdir: PathBuf,
        /// The engine's artifact root, which the box never writes (U8a).
        #[arg(long)]
        artifacts: PathBuf,
        /// The reach sealed at admission as JSON, which every box is built
        /// from (U8a2c).
        #[arg(long)]
        reach: String,
        /// The box spec as JSON: {"kind":"workspace","network":…,"binds":[…]}.
        #[arg(long, default_value = "\"workspace\"")]
        spec: String,
    },
    /// Run one command whole inside the box with stdio passed through —
    /// how a deterministic `exec` seat holds a gate. Exits with the
    /// command's own code.
    Exec {
        /// The worktree, bound read-write at its own path.
        #[arg(long)]
        workdir: PathBuf,
        /// The engine's artifact root, as `serve` takes it.
        #[arg(long)]
        artifacts: PathBuf,
        /// The reach sealed at admission, as `serve` takes it.
        #[arg(long)]
        reach: String,
        /// Strategy root, bound read-only at /runtime/bundle.
        #[arg(long)]
        bundle_root: Option<PathBuf>,
        /// The box spec as JSON, as `serve` takes it.
        #[arg(long, default_value = "\"workspace\"")]
        spec: String,
        /// The command and its arguments, run inside the box.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
}

pub(crate) fn run(command: HandsCommand) -> anyhow::Result<ExitCode> {
    run_with(command, Session::placed)
}

/// The run state `state` placed for a box over `workdir` by the one
/// placement check, before any session entry is made (#1091 ar3): every
/// session tree stands in its session root, never under the engine's
/// `TMPDIR` (#1091 ar8, P1); the proof is against the Git worktree that
/// contains the workdir, as Git itself names it from the workdir, never a
/// caller's walk (#1091 ar7, B2), and Git is asked through places.rs's
/// asker, in its own words where it cannot answer. Serve, exec and
/// doctor's probe each place their session here. Then the dead owners'
/// trees in that root are reaped, only once the run state's chain is
/// admitted by the descriptors the placement holds (#1091 ar11, R2), so a
/// chain the session made next refuses is never cleaned, and said on
/// stderr through the safe
/// renderer, as a run's start says its own (#468): with no session under
/// `TMPDIR`, the next hands start in the run state is the next start.
pub(crate) fn placement(workdir: &Path, state: &Path) -> anyhow::Result<Placement> {
    let ignored = |dir: &Path, rel: &str| {
        brokkr_runtime::places::git_ignored(dir, rel)
            .map_err(|SkipError::Git { detail, .. }| detail)
    };
    let placement = Placement::of(state, workdir, ignored)?;
    let reaped = placement.reap();
    eprint!(
        "{}",
        reaped.lines_with(|tree| crate::render::Safe::new(tree).as_str().to_owned())
    );
    Ok(placement)
}

/// A run's start reaping the trees of hands sessions whose owners died,
/// each said on stderr through the safe renderer (#468): in the engine's
/// temporary directory, and in the run state `state`'s session root once
/// its chain is admitted, where every box's session stands (#1091 ar8, P1;
/// ar11, R3), so a run, resume or rerun collects a killed server's tree
/// with no hands start between. The temporary directory is admitted by
/// its descriptors too, and one that is the run state's own root is left
/// to the run state's admission (#1091 ar12, H3).
pub(crate) fn reap_at_start(state: &Path) {
    let ambient = hands::reap_dead_sessions(Some(state));
    let reaped = [ambient, hands::reap_run_state(state)];
    for reaped in reaped {
        let safe = |tree: &str| crate::render::Safe::new(tree).as_str().to_owned();
        eprint!("{}", reaped.lines_with(safe));
    }
}

/// The run state a box handed the artifact root `artifacts` anchors its
/// session in: the engine's, whose `artifacts` it is (#1091 ar8, P1).
fn anchored(workdir: &Path, artifacts: &Path) -> anyhow::Result<Placement> {
    placement(workdir, hands::run_state(artifacts)?)
}

/// A session `label` placed for a box over `workdir` in the run state a
/// launch from it writes ([`placement`]; brokkr-runtime's `places`), or
/// why none is: doctor's dialect probe takes its session here (#1091 ar4,
/// ar8). With it comes that run state's artifact root, made if absent, the
/// one its box is handed, as exec's and serve's are the engine's (#1091
/// ar10, M1): the box's masks are its session's run state's, and the
/// evidence it protects stands beside them.
pub(crate) fn placed(label: &str, workdir: &Path) -> anyhow::Result<(Session, PathBuf)> {
    let state = brokkr_runtime::places::state_of(workdir)?;
    let state = brokkr_runtime::places::run_local(state.as_deref(), workdir);
    let session = Session::placed(label, &placement(workdir, &state)?)?;
    let artifacts = std::path::absolute(state.join("artifacts"))?;
    std::fs::create_dir_all(&artifacts)?;
    Ok((session, artifacts))
}

/// The reach `--reach` carries, read as the type it is: one that does not
/// read refuses with MB3's identity cause, and no box is built.
fn parse_reach(reach: &str) -> anyhow::Result<Sealed> {
    let read = serde_json::from_str(reach);
    read.map_err(|problem| anyhow::anyhow!("--reach: {}: {problem}", Refusal::Identity))
}

/// `run`, with the server's session made by `session`: the seam a test
/// fails to pin what a refused session prints.
fn run_with(
    command: HandsCommand,
    session: impl FnOnce(&str, &Placement) -> Result<Session, SessionError>,
) -> anyhow::Result<ExitCode> {
    let parse_spec = |spec: &str| -> anyhow::Result<hands::HandsSpec> {
        let raw: serde_json::Value = serde_json::from_str(spec)?;
        hands::HandsSpec::parse(&raw).map_err(|problem| anyhow::anyhow!("--spec: {problem}"))
    };
    match command {
        HandsCommand::Serve {
            workdir,
            artifacts,
            reach,
            spec,
        } => {
            let (spec, sealed) = (parse_spec(&spec)?, parse_reach(&reach)?);
            // The session outlives every call: overlay upper layers live
            // here until the harness closes the server's stdin, or a
            // termination signal ends the server (#415). Its place is
            // proved first, so a refused one leaves nothing (#1091 ar3).
            let session = session("serve", &anchored(&workdir, &artifacts)?)?;
            session.remove_on_termination(Exit::of_signal)?;
            let stdin = std::io::stdin();
            let (input, output) = (stdin.lock(), std::io::stdout());
            let path = session.path().to_path_buf();
            let (work, root) = (&workdir, &artifacts);
            // Every call's box is built from the one reach it was served, in
            // the one session placed for its workdir, which it holds until
            // the server ends (#1091 ar4).
            let run: &hands::Executor = &move |spec, work, root, _, command, timeout| {
                hands::execute(spec, work, root, &sealed, &session, command, timeout)
            };
            hands::serve(input, output, work, root, &path, &spec, run)?;
            Ok(Exit::Completed.into())
        }
        HandsCommand::Exec {
            workdir,
            artifacts,
            reach,
            bundle_root,
            spec,
            command,
        } => {
            let (spec, sealed) = (parse_spec(&spec)?, parse_reach(&reach)?);
            // Only the leading separator is ours; a command may carry
            // its own `--`.
            let command: Vec<String> = match command.first().map(String::as_str) {
                Some("--") => command[1..].to_vec(),
                _ => command,
            };
            let (bundle_root, placed) = (bundle_root.as_deref(), anchored(&workdir, &artifacts)?);
            let ran = hands::run_boxed(
                &spec,
                &workdir,
                &placed,
                &artifacts,
                &sealed,
                bundle_root,
                &command,
            );
            let code = ran.map_err(anyhow::Error::msg)?;
            Ok(Exit::of_box(code).into())
        }
    }
}

#[cfg(test)]
mod tests;
