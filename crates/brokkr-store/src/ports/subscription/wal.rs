//! Watch SQLite's WAL across processes without installing a callback on
//! the writer or replacing SQLite's automatic checkpoint hook.

use crate::ports::sqlite_sidecar_path;
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::io::Errno;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The wake half of a SQLite subscription. Arm before reading the head.
/// An unavailable watcher falls back to the caller's reconciliation timer.
pub struct WalWake {
    path: PathBuf,
    signal: Option<Signal>,
}

impl WalWake {
    pub fn arm(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            signal: signal(path).ok(),
        }
    }

    /// Re-arm before returning to the reader. Coalescing and kernel queue
    /// overflow are harmless because the next read uses the durable cursor.
    pub fn wait(&mut self, timeout: Duration) -> bool {
        let Some(watcher) = &self.signal else {
            return self.wait_for_wal(timeout);
        };
        let mut fds = [PollFd::new(&watcher.fd, PollFlags::IN)];
        let result = poll_until(timeout, |left| {
            let limit = Timespec::try_from(left).map_err(|_| Errno::INVAL)?;
            poll(&mut fds, Some(&limit)).map(|_| fds[0].revents().contains(PollFlags::IN))
        });
        if result != Some(false) {
            self.signal = signal(&self.path).ok();
        }
        result == Some(true)
    }

    // The WAL may not exist at startup or just after a checkpoint.
    // Its appearance is itself a hint: the first commit can already
    // precede registration. Retry arming without querying the journal.
    fn wait_for_wal(&mut self, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            self.signal = signal(&self.path).ok();
            if self.signal.is_some() {
                return true;
            }
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                return false;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }
}

fn poll_until(
    timeout: Duration,
    mut poll_once: impl FnMut(Duration) -> rustix::io::Result<bool>,
) -> Option<bool> {
    let start = Instant::now();
    loop {
        match poll_once(timeout.saturating_sub(start.elapsed())) {
            Err(Errno::INTR) => {
                if start.elapsed() >= timeout {
                    // A timeout leaves the watch and any queued event intact.
                    return Some(false);
                }
            }
            Ok(woke) => return Some(woke),
            Err(_) => {
                std::thread::sleep(timeout.saturating_sub(start.elapsed()));
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests;

struct Signal {
    fd: OwnedFd,
    #[cfg(target_os = "macos")]
    _wal: std::fs::File,
}

fn signal(path: &Path) -> std::io::Result<Signal> {
    let wal = sqlite_sidecar_path(&path.canonicalize()?, "-wal");
    listen(&wal)
}

#[cfg(target_os = "linux")]
fn listen(wal: &Path) -> std::io::Result<Signal> {
    use rustix::fs::inotify::{add_watch, init, CreateFlags, WatchFlags};
    let fd = init(CreateFlags::CLOEXEC)?;
    add_watch(
        &fd,
        wal,
        WatchFlags::MODIFY | WatchFlags::MOVE_SELF | WatchFlags::DELETE_SELF,
    )?;
    Ok(Signal { fd })
}

#[cfg(target_os = "macos")]
fn listen(wal: &Path) -> std::io::Result<Signal> {
    use rustix::event::kqueue::{kevent, kqueue, Event, EventFilter, EventFlags, VnodeEvents};
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(wal)?;
    let fd = kqueue()?;
    let filter = EventFilter::Vnode {
        vnode: file.as_raw_fd(),
        flags: VnodeEvents::WRITE | VnodeEvents::DELETE | VnodeEvents::RENAME,
    };
    let change = Event::new(filter, EventFlags::ADD, std::ptr::null_mut());
    // SAFETY: Signal drops its queue before the file registered with it.
    unsafe {
        kevent(&fd, &[change], &mut [] as &mut [Event], None)?;
    }
    Ok(Signal { fd, _wal: file })
}
