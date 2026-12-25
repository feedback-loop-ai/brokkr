//! What dispatch observes of the host once for each attempt (decision 0065
//! slice two, U8a2a; decision 0071 ruling 10): observed here, before
//! admission and provisioning decide on it, and handed to each through its
//! seam. Moved out of `broker.rs`, which this would take past its 800
//! lines (operator ruling of 2026-10-11).

use std::path::{Path, PathBuf};

use super::root::Root;
use super::{surveyed, Host, Surveyor, Unprovisioned};

/// The host provisioning reads and the survey it runs, and the HOME
/// admission opens its coordination root under, by `open`, only once its
/// claim is made.
pub(in crate::engine) struct Observed {
    pub(in crate::engine) host: Result<Host, Unprovisioned>,
    pub(in crate::engine) survey: Surveyor<'static>,
    pub(in crate::engine) home: Option<PathBuf>,
    pub(in crate::engine) open: fn(&Path) -> Option<Root>,
}

/// The host as dispatch observes it ([`Observed`]): the one a unit test
/// stood in, as `fence::tests::peer_between` reaches between a fold and an
/// append; the host's otherwise, its root judged from `/` ([`Root::of`]).
pub(in crate::engine) fn observed() -> Observed {
    #[cfg(test)]
    if let Some(observed) = super::admission::tests::observed() {
        return observed;
    }
    observed_under(
        Host::home(std::env::vars_os()),
        std::env::current_exe(),
        &mut super::terminal::legacy_tiocsti,
    )
}

/// [`observed`] from the resolved `home`, `this` binary and the host's legacy
/// TIOCSTI `setting`: an attempt's provisioning is handed a host only where
/// `home`, `this` bootstrap binary and `setting` all succeed, while admission
/// keeps `home` independently of `this` and `setting` (#1771).
pub(super) fn observed_under(
    home: Option<PathBuf>,
    this: std::io::Result<PathBuf>,
    setting: &mut dyn FnMut() -> std::io::Result<Vec<u8>>,
) -> Observed {
    let host = Host::of(home.clone(), this).and_then(|host| host.served(setting()));
    let open = Root::of;
    Observed {
        host,
        survey: &surveyed,
        home,
        open,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    /// Ruling 4's production wiring: whatever this host's own setting reads,
    /// dispatch hands provisioning a host only where the setting reads
    /// switched off; absent, unreadable or on, the terminal's cause, and
    /// admission keeps its HOME in every case.
    #[test]
    fn dispatch_hands_provisioning_a_host_only_where_the_setting_reads_off() {
        let observed = |setting: std::io::Result<Vec<u8>>| {
            let mut slot = Some(setting);
            let mut read = || slot.take().expect("read once");
            let observed = observed_under(
                Host::home(std::env::vars_os()),
                std::env::current_exe(),
                &mut read,
            );
            let host = observed.host.map(|host| host.home);
            let home = observed.home.expect("this process names a HOME");
            assert_eq!(host.as_ref().ok().map_or(&home, |host| host), &home);
            host.err()
        };
        assert_eq!(observed(Ok(b"0\n".to_vec())), None);
        for setting in [
            Ok(b"1\n".to_vec()),
            Err(std::io::ErrorKind::NotFound.into()),
            Err(std::io::ErrorKind::PermissionDenied.into()),
        ] {
            assert_eq!(observed(setting), Some(Unprovisioned::Terminal));
        }
    }

    /// Regression for #1771: if the running binary cannot be canonicalized
    /// (e.g. replaced on disk during a run so `/proc/self/exe` resolves to
    /// `<path> (deleted)`), provisioning still gets `Unprovisioned::Bootstrap`
    /// while admission keeps the resolved HOME.
    #[test]
    fn admission_keeps_home_when_bootstrap_binary_cannot_be_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let home_dir = dir.path().join("home");
        std::fs::create_dir(&home_dir).unwrap();
        let canonical = std::fs::canonicalize(&home_dir).unwrap();
        let env = vec![
            (OsString::from("HOME"), home_dir.as_os_str().to_os_string()),
            (OsString::from_vec(vec![0xff]), OsString::from("bad-key")),
            (OsString::from("BAD_VAL"), OsString::from_vec(vec![0xff])),
        ];
        let deleted = dir.path().join("brokkr (deleted)");
        for this in [Ok(deleted), Err(std::io::Error::other("exe unreadable"))] {
            let obs = observed_under(
                Host::home(env.clone()),
                this,
                &mut super::super::terminal::legacy_tiocsti,
            );
            assert_eq!(obs.home, Some(canonical.clone()));
            assert_eq!(obs.host, Err(Unprovisioned::Bootstrap));
        }
        let obs = observed_under(
            Host::home(Vec::new()),
            std::env::current_exe(),
            &mut super::super::terminal::legacy_tiocsti,
        );
        assert_eq!(obs.home, None);
        assert_eq!(obs.host, Err(Unprovisioned::Root));
    }
}
