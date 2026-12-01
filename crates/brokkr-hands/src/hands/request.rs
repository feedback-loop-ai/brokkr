//! One boxed call as a parameter object (decision 0129 ruling 6; decision
//! 0071 ruling 10): the bubblewrap that runs it, the reach it is built from,
//! the host paths it works in and the identity it commits under. The two
//! public entry points that took nine and ten arguments build one and
//! delegate, so the way a box is spawned, bounded and reaped is written
//! once, here.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::namespace::workspace::Workspace;
use super::sealed::beside;
use super::{drain_bounded, io_context, rendered, Bind, BindMode, Executed, HandsSpec};
use super::{OverlayWrites, Sealed};

/// What one boxed call is built from. `session` is the caller's; `bwrap`
/// is the binary [`super::require_bwrap_for`] found for `spec`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BoxRequest<'a> {
    pub(crate) bwrap: &'a Path,
    pub(crate) spec: &'a HandsSpec,
    pub(crate) workdir: &'a Path,
    pub(crate) artifacts: &'a Path,
    pub(crate) sealed: &'a Sealed,
    pub(crate) session: &'a Path,
    pub(crate) identity: &'a [(String, String)],
}

impl BoxRequest<'_> {
    /// Run one `bash -lc <command>` inside the box, bounded in time and
    /// output, with `scratch` as this call's scratch directory.
    pub(crate) fn execute(
        &self,
        scratch: &Path,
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
            scratch,
            writes: OverlayWrites::Session(self.session),
            identity: self.identity,
            bundle_root: None,
        };
        let boxed = io_context(workspace.boxed(&inner), "namespace")?;
        let spawned = boxed.launch(self.bwrap, |bwrap| {
            let bwrap = bwrap
                .current_dir("/")
                .env_clear()
                .env("PATH", "/usr/bin:/bin");
            let bwrap = bwrap.stdin(Stdio::null()).stdout(Stdio::piped());
            crate::process::spawned::spawn(bwrap.stderr(Stdio::piped()))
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

    /// Run a whole command inside the box with its stdio passed through.
    /// The engine's own executable is sealed beside the writer's reach as
    /// the box is built, for it is no writer's reach ([`beside`]).
    /// The box is single-shot, so its overlay binds write to RAM.
    pub(crate) fn run(
        &self,
        bundle_root: Option<&Path>,
        command: &[String],
    ) -> Result<i32, String> {
        let exe = std::env::current_exe().ok();
        let sealed = exe
            .iter()
            .fold(self.sealed.clone(), |at, exe| beside(&at, exe));
        let mut with_self = self.spec.clone();
        with_self.binds.extend(exe.iter().map(|exe| Bind {
            path: exe.to_string_lossy().into_owned(),
            mode: BindMode::Ro,
            mask: Vec::new(),
        }));
        let scratch = self.session.join("call");
        let workspace = Workspace {
            spec: &with_self,
            workdir: self.workdir,
            artifacts: self.artifacts,
            sealed: &sealed,
            scratch: &scratch,
            writes: OverlayWrites::Ram,
            identity: self.identity,
            bundle_root,
        };
        let boxed = io_context(workspace.boxed(command), "namespace")?;
        let ran = boxed.launch(self.bwrap, |bwrap| {
            let bwrap = bwrap.current_dir("/").env_clear();
            crate::process::spawned::status(bwrap.env("PATH", "/usr/bin:/bin"))
        });
        let status = io_context(ran, "could not spawn bwrap")?;
        Ok(status.code().unwrap_or(-1))
    }
}
