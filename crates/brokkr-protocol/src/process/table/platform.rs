//! Platform process table helpers: non-blocking child reaping on Unix and
//! in-process macOS process table reads via `libproc` (`proc_listpids` and
//! `proc_pidinfo`), avoiding two `/bin/ps` forks per Git question (#1088).

#[cfg(target_os = "macos")]
use std::mem::{size_of, MaybeUninit};
#[cfg(target_os = "macos")]
use std::time::Duration;

#[cfg(target_os = "macos")]
use super::{Entry, Identity, Sample, TableError};

/// Reap one exited child without blocking.
#[cfg(target_os = "linux")]
pub(in crate::process) fn reap(pid: i32) {
    use rustix::process::{waitpid, Pid, WaitOptions};
    let _ = Pid::from_raw(pid).map(|pid| waitpid(Some(pid), WaitOptions::NOHANG));
}

/// `PROC_ALL_PIDS` from `<libproc.h>`.
#[cfg(target_os = "macos")]
const PROC_ALL_PIDS: u32 = 1;
/// `PROC_FLAG_INEXIT` from `<sys/proc_info.h>`: process is in `exit()`.
#[cfg(target_os = "macos")]
const PROC_FLAG_INEXIT: u32 = 4;

#[cfg(target_os = "macos")]
#[repr(C)]
struct TimebaseInfo {
    num: u32,
    den: u32,
}

#[cfg(target_os = "macos")]
extern "C" {
    fn mach_timebase_info(info: *mut TimebaseInfo) -> libc::c_int;
}

#[cfg(target_os = "macos")]
fn mach_timebase() -> (u64, u64) {
    let mut info = MaybeUninit::<TimebaseInfo>::zeroed();
    // SAFETY: `info` is a valid out-pointer for `mach_timebase_info`.
    let rc = unsafe { mach_timebase_info(info.as_mut_ptr()) };
    if rc == 0 {
        // SAFETY: `mach_timebase_info` initialized `info` on success (0).
        let info = unsafe { info.assume_init() };
        if info.den != 0 {
            return (u64::from(info.num), u64::from(info.den));
        }
    }
    (1, 1)
}

#[cfg(target_os = "macos")]
fn entry_from_bsd(bsd: &libc::proc_bsdinfo, usage: Option<Sample>) -> Entry {
    Entry {
        id: Identity {
            pid: bsd.pbi_pid as i32,
            start: format!("{}.{:06}", bsd.pbi_start_tvsec, bsd.pbi_start_tvusec),
        },
        ppid: bsd.pbi_ppid as i32,
        pgid: bsd.pbi_pgid as i32,
        zombie: bsd.pbi_status == libc::SZOMB,
        exiting: (bsd.pbi_flags & PROC_FLAG_INEXIT) != 0,
        usage,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn read_pid(pid: i32, timebase: (u64, u64)) -> Option<Entry> {
    let all_size = size_of::<libc::proc_taskallinfo>() as libc::c_int;
    let mut all = MaybeUninit::<libc::proc_taskallinfo>::zeroed();
    // SAFETY: `all` has size `all_size` matching `PROC_PIDTASKALLINFO`.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKALLINFO,
            0,
            all.as_mut_ptr().cast(),
            all_size,
        )
    };
    if got == all_size {
        // SAFETY: kernel wrote `all_size` bytes for `PROC_PIDTASKALLINFO`.
        let all = unsafe { all.assume_init() };
        let ticks = u128::from(all.ptinfo.pti_total_user) + u128::from(all.ptinfo.pti_total_system);
        let nanos = (ticks * u128::from(timebase.0) / u128::from(timebase.1)) as u64;
        let usage = Some(Sample {
            rss: all.ptinfo.pti_resident_size,
            cpu: Duration::from_nanos(nanos),
        });
        return Some(entry_from_bsd(&all.pbsd, usage));
    }

    let bsd_size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let mut bsd = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    // SAFETY: `bsd` has size `bsd_size` matching `PROC_PIDTBSDINFO`; arg=1
    // enables XNU's `proc_find_zombref` fallback so zombies are still read.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            1,
            bsd.as_mut_ptr().cast(),
            bsd_size,
        )
    };
    if got == bsd_size {
        // SAFETY: kernel wrote `bsd_size` bytes for `PROC_PIDTBSDINFO`.
        let bsd = unsafe { bsd.assume_init() };
        return Some(entry_from_bsd(&bsd, None));
    }
    None
}

#[cfg(target_os = "macos")]
pub(super) fn snapshot() -> Result<Vec<Entry>, TableError> {
    // SAFETY: passing null buffer and 0 size queries the required byte size.
    let needed = unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return Err(TableError::Ps(std::io::Error::last_os_error()));
    }
    let pid_size = size_of::<libc::pid_t>();
    let capacity = (needed as usize / pid_size) + 128;
    let mut pids: Vec<libc::pid_t> = vec![0; capacity];
    let buf_bytes = (pids.len() * pid_size) as libc::c_int;
    // SAFETY: `pids` is writable for `buf_bytes` bytes.
    let written =
        unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, pids.as_mut_ptr().cast(), buf_bytes) };
    if written < 0 {
        return Err(TableError::Ps(std::io::Error::last_os_error()));
    }
    let count = (written as usize) / pid_size;
    let timebase = mach_timebase();
    let mut entries = Vec::with_capacity(count);
    for &pid in &pids[..count] {
        if pid > 0 {
            if let Some(entry) = read_pid(pid, timebase) {
                entries.push(entry);
            }
        }
    }
    let me = rustix::process::getpid().as_raw_nonzero().get();
    if !entries.iter().any(|entry| entry.id.pid == me) {
        return Err(TableError::NoSelf { pid: me });
    }
    Ok(entries)
}
