//! The two ways a workspace box runs, each in a session's held tree
//! (#1091 ar7, B1): a bounded call ([`super::execute`]) and a pass-through
//! command ([`super::run_boxed`]). Moved here from `hands.rs`, which stands
//! over its ceiling and may not grow (decision 0071 ruling 4), when both
//! came to take the session by its descriptor rather than its name.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::cpu::CpuBudget;
use super::sealed::{Masks, SealedExt};
use super::{
    drain_bounded, io_context, rendered, Anchor, Bind, BindMode, Executed, HandsSpec,
    OverlayWrites, Sealed, Workspace,
};

/// One bash command run in a box over `workdir`, its scratch held as
/// `scratch`, bounded in time and output, its overlay binds writing in the
/// held session `writes`: the body [`super::execute`] and
/// [`super::execute_in`] share. A box call's `scratch` is made in its
/// session's one held tree, `writes` (#1091 ar10, P3).
pub(super) struct Bounded<'a> {
    pub(super) spec: &'a HandsSpec,
    pub(super) workdir: &'a Path,
    pub(super) artifacts: &'a Path,
    pub(super) sealed: &'a Sealed,
    pub(super) scratch: &'a Anchor,
    pub(super) writes: &'a Anchor,
    pub(super) identity: &'a [(String, String)],
    pub(super) masks: Masks<'a>,
}

impl Bounded<'_> {
    /// Run `bash -lc <command>` under `bwrap`, killed at `timeout`.
    pub(super) fn run(
        &self,
        bwrap: &Path,
        command: &str,
        timeout: Duration,
    ) -> Result<Executed, String> {
        let inner = vec![
            "/bin/bash".to_string(),
            "-lc".to_string(),
            command.to_string(),
        ];
        let workspace = Workspace {
            spec: self.spec,
            workdir: self.workdir,
            artifacts: self.artifacts,
            sealed: self.sealed,
            scratch: self.scratch,
            writes: OverlayWrites::Session(self.writes),
            identity: self.identity,
            bundle_root: None,
            masks: self.masks,
        };
        let boxed = io_context(workspace.boxed(&inner), "namespace")?;
        let budget = CpuBudget::detect(self.spec.max_cpus);
        let spawned = budget.with_affinity(|| {
            boxed.launch(bwrap, |bwrap| {
                let bwrap = bwrap
                    .current_dir("/")
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin");
                let bwrap = bwrap.stdin(Stdio::null()).stdout(Stdio::piped());
                crate::process::spawned::spawn(bwrap.stderr(Stdio::piped()))
            })
        });
        let mut child = io_context(spawned, "could not spawn bwrap")?;
        let stdout_pipe = child.stdout.take().expect("piped");
        let stderr_pipe = child.stderr.take().expect("piped");
        let stdout_thread = std::thread::spawn(move || drain_bounded(stdout_pipe));
        let stderr_thread = std::thread::spawn(move || drain_bounded(stderr_pipe));
        let started = Instant::now();
        let mut timed_out = false;
        let status = loop {
            let waited = io_context(child.try_wait(), "wait")?;
            if let Some(status) = waited {
                break status;
            }
            if started.elapsed() >= timeout {
                timed_out = true;
                let _ = child.kill();
                let reaped = io_context(child.wait(), "wait after kill");
                break reaped?;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let (stdout, stdout_cut) = stdout_thread.join().unwrap_or_default();
        let (stderr, stderr_cut) = stderr_thread.join().unwrap_or_default();
        Ok(Executed {
            stdout: rendered(&stdout, stdout_cut),
            stderr: rendered(&stderr, stderr_cut),
            exit_code: status.code().unwrap_or(if timed_out { 124 } else { -1 }),
            timed_out,
        })
    }
}

/// One whole command run in a box over `workdir` with its stdio passed
/// through, in the held `session`: the body [`super::run_boxed`] and
/// [`super::run_boxed_in`] share.
pub(super) struct Passed<'a> {
    pub(super) spec: &'a HandsSpec,
    pub(super) workdir: &'a Path,
    pub(super) artifacts: &'a Path,
    pub(super) sealed: &'a Sealed,
    pub(super) session: &'a Anchor,
    pub(super) identity: &'a [(String, String)],
    pub(super) bundle_root: Option<&'a Path>,
    pub(super) masks: Masks<'a>,
}

impl Passed<'_> {
    /// Run `command` under `bwrap`, its scratch `call` made and held in the
    /// held session.
    /// The engine's own executable is sealed beside the writer's reach as
    /// the box is built, for it is no writer's reach ([`Sealed::beside`]).
    pub(super) fn run(&self, bwrap: &Path, command: &[String]) -> Result<i32, String> {
        let exe = std::env::current_exe().ok();
        let sealed = exe
            .iter()
            .fold(self.sealed.clone(), |at, exe| at.beside(exe));
        let mut with_self = self.spec.clone();
        with_self.binds.extend(exe.iter().map(|exe| Bind {
            path: exe.to_string_lossy().into_owned(),
            mode: BindMode::Ro,
            mask: Vec::new(),
        }));
        // The scratch is made in the held session and held itself, so all
        // the box makes there is made relative to it (#1091 ar10, P3).
        let scratch = self.session.below(Path::new("call"));
        let workspace = Workspace {
            spec: &with_self,
            workdir: self.workdir,
            artifacts: self.artifacts,
            sealed: &sealed,
            scratch: &io_context(scratch, "namespace")?,
            writes: OverlayWrites::Ram,
            identity: self.identity,
            bundle_root: self.bundle_root,
            masks: self.masks,
        };
        let boxed = io_context(workspace.boxed(command), "namespace")?;
        let budget = CpuBudget::detect(self.spec.max_cpus);
        let spawned = budget.with_affinity(|| {
            boxed.launch(bwrap, |bwrap| {
                let bwrap = bwrap.current_dir("/").env_clear();
                crate::process::spawned::spawn(bwrap.env("PATH", "/usr/bin:/bin"))
            })
        });
        let mut child = io_context(spawned, "could not spawn bwrap")?;
        let status = io_context(child.wait(), "wait")?;
        Ok(status.code().unwrap_or(-1))
    }
}
