//! The two ways a workspace box runs, each in a session's held tree
//! (#1091 ar7, B1): a bounded call ([`super::execute`]) and a pass-through
//! command ([`super::run_boxed`]). Moved here from `hands.rs`, which stands
//! over its ceiling and may not grow (decision 0071 ruling 4), when both
//! came to take the session by its descriptor rather than its name.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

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
    pub(super) identity: Option<&'a [(String, String)]>,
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
        io_context(
            crate::hands::namespace::workspace::refuse_git_at_build(self.sealed),
            "namespace",
        )?;
        let computed;
        let identity = match self.identity {
            Some(identity) => identity,
            None => {
                computed = super::git_identity(self.workdir)
                    .map_err(|error| format!("namespace: {error}"))?;
                &computed
            }
        };
        let workspace = Workspace {
            spec: self.spec,
            workdir: self.workdir,
            artifacts: self.artifacts,
            sealed: self.sealed,
            scratch: self.scratch,
            writes: OverlayWrites::Session(self.writes),
            identity,
            bundle_root: None,
            masks: self.masks,
        };
        let boxed = io_context(workspace.boxed_preflighted(&inner), "namespace")?;
        let spawned = boxed.launch_io(bwrap, |bwrap| {
            let bwrap = bwrap
                .current_dir("/")
                .env_clear()
                .env("PATH", "/usr/bin:/bin");
            let bwrap = bwrap.stdin(Stdio::null()).stdout(Stdio::piped());
            crate::process::spawned::spawn(bwrap.stderr(Stdio::piped()))
        });
        let child = io_context(spawned, "could not spawn bwrap")?;
        wait_bounded(child, timeout)
    }
}

/// Drain stdout/stderr up to `OUTPUT_BYTES` and wait on `child`, killing and
/// reaping it if `timeout` elapses. Shared by bubblewrap and container-mode
/// bounded calls (decision 0071 ruling 5).
pub(super) fn wait_bounded(
    child: crate::process::spawned::Spawned,
    timeout: Duration,
) -> Result<Executed, String> {
    wait_bounded_with(child, timeout, false)
}

/// [`wait_bounded`] killing `child`'s entire process group on timeout so
/// grandchildren spawned under `boundary: container` cannot hold stdout/stderr
/// pipes open and hang pipe draining (#1570).
pub(super) fn wait_bounded_group(
    child: crate::process::spawned::Spawned,
    timeout: Duration,
) -> Result<Executed, String> {
    wait_bounded_with(child, timeout, true)
}

fn kill_process_group_if(pgid: Option<rustix::process::Pid>) {
    if let Some(pgid) = pgid {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
}

/// Bounded grace after killing and reaping a timed-out child so already-buffered
/// stdout/stderr bytes finish flushing on loaded hosts without adding a grace
/// floor past `deadline` when the child exited before `deadline` (#1570).
const TIMEOUT_KILL_FLUSH_GRACE: Duration = Duration::from_millis(100);

pub(super) fn drain_deadline_for(timed_out: bool, deadline: Instant, now: Instant) -> Instant {
    if timed_out {
        now + TIMEOUT_KILL_FLUSH_GRACE
    } else {
        deadline
    }
}

/// Wait for a pipe reader thread strictly up to `deadline` with no extra grace
/// floor past the caller's timeout (#1570).
pub(super) fn recv_before(
    rx: std::sync::mpsc::Receiver<(Vec<u8>, bool)>,
    deadline: Instant,
) -> ((Vec<u8>, bool), bool) {
    let wait = deadline.saturating_duration_since(Instant::now());
    match rx.recv_timeout(wait) {
        Ok(output) => (output, false),
        Err(_) => (Default::default(), true),
    }
}

fn wait_bounded_with(
    mut child: crate::process::spawned::Spawned,
    timeout: Duration,
    kill_group: bool,
) -> Result<Executed, String> {
    let pgid = if kill_group {
        rustix::process::Pid::from_raw(child.id() as i32)
    } else {
        None
    };
    let stdout_pipe = child.stdout.take().expect("piped");
    let stderr_pipe = child.stderr.take().expect("piped");
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = stdout_tx.send(drain_bounded(stdout_pipe));
    });
    std::thread::spawn(move || {
        let _ = stderr_tx.send(drain_bounded(stderr_pipe));
    });
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        let waited = io_context(child.try_wait(), "wait")?;
        if let Some(status) = waited {
            // Kill any backgrounded grandchildren still in the child's process
            // group so inherited stdout/stderr pipes close immediately (#1570).
            kill_process_group_if(pgid);
            break status;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            kill_process_group_if(pgid);
            let _ = child.kill();
            let reaped = io_context(child.wait(), "wait after kill");
            break reaped?;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // When the child exited before `deadline`, clamp pipe draining strictly to
    // `deadline` so an escaped process holding a pipe open cannot extend past
    // the caller's timeout. On the timeout-kill path, grant a short bounded
    // flush grace after killing and reaping the child group so buffered partial
    // stdout/stderr bytes are still collected reliably on loaded hosts (#1570).
    let drain_deadline = drain_deadline_for(timed_out, deadline, Instant::now());
    let ((stdout, stdout_cut), stdout_timed_out) = recv_before(stdout_rx, drain_deadline);
    let ((stderr, stderr_cut), stderr_timed_out) = recv_before(stderr_rx, drain_deadline);
    timed_out |= stdout_timed_out | stderr_timed_out;
    Ok(Executed {
        stdout: rendered(&stdout, stdout_cut),
        stderr: rendered(&stderr, stderr_cut),
        exit_code: if timed_out {
            124
        } else {
            status.code().unwrap_or(-1)
        },
        timed_out,
    })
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
    pub(super) identity: Option<&'a [(String, String)]>,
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
        crate::hands::namespace::workspace::refuse_git_at_build(&sealed)
            .map_err(|error| format!("namespace: {error}"))?;
        let computed;
        let identity = match self.identity {
            Some(identity) => identity,
            None => {
                computed = super::git_identity(self.workdir)
                    .map_err(|error| format!("namespace: {error}"))?;
                &computed
            }
        };
        let scratch = self.session.below(Path::new("call"));
        let workspace = Workspace {
            spec: &with_self,
            workdir: self.workdir,
            artifacts: self.artifacts,
            sealed: &sealed,
            scratch: &io_context(scratch, "namespace")?,
            writes: OverlayWrites::Ram,
            identity,
            bundle_root: self.bundle_root,
            masks: self.masks,
        };
        let boxed = io_context(workspace.boxed_preflighted(command), "namespace")?;
        let spawned = boxed.launch_io(bwrap, |bwrap| {
            let bwrap = bwrap.current_dir("/").env_clear();
            crate::process::spawned::spawn(bwrap.env("PATH", "/usr/bin:/bin"))
        });
        let mut child = io_context(spawned, "could not spawn bwrap")?;
        let status = io_context(child.wait(), "wait")?;
        Ok(status.code().unwrap_or(-1))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod coverage_c_tests {
    use super::*;

    #[test]
    fn passed_run_refuses_primary_commondir_before_spawning() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let workdir = dir.path().join("work");
        let artifacts = dir.path().join("artifacts");
        let session_dir = dir.path().join("session");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(workdir.join(".git")).unwrap();
        std::fs::write(workdir.join(".git/commondir"), "..\n").unwrap();
        std::fs::create_dir_all(&artifacts).unwrap();
        std::fs::create_dir_all(&session_dir).unwrap();
        let spec = HandsSpec::default();
        let facts = crate::hands::GitFacts {
            git_dir: None,
            common_dir: None,
            identity: Vec::new(),
        };
        let sealed = crate::hands::seal(&spec, &home, &workdir, &facts, None);
        let session = Anchor::open(&session_dir).unwrap();
        let passed = Passed {
            spec: &spec,
            workdir: &workdir,
            artifacts: &artifacts,
            sealed: &sealed,
            session: &session,
            identity: Some(&[]),
            bundle_root: None,
            masks: Masks::Placed(None),
        };
        let err = passed
            .run(Path::new("/nonexistent-bwrap"), &["true".into()])
            .unwrap_err();
        assert!(err.starts_with("namespace: "), "unexpected error: {err}");
    }
}
