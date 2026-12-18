//! Shared setup and outcome checks for driver attempt-tree tests.

pub(super) const DETACHED_TOOL: &str = r#"if [ -f fork ]; then
    setsid sh -c 'echo $$ > child.pid; exec sleep 20' </dev/null >/dev/null 2>&1 &
    while [ ! -s child.pid ]; do sleep 0.02; done
fi
if [ -f wait ]; then
    head -1 stream.ndjson
    exec sleep 20
fi
"#;

#[cfg(target_os = "linux")]
mod linux {
    use std::{fs, path::Path};

    use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
    use rustix::process::{test_kill_process, Pid};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum End {
        Complete,
        Kill,
        Deadline,
    }

    impl End {
        pub(crate) fn stage(self, root: &Path) -> u64 {
            fs::write(root.join("fork"), "").unwrap();
            if self != Self::Complete {
                fs::write(root.join("wait"), "").unwrap();
            }
            if self == Self::Deadline {
                2
            } else {
                8
            }
        }

        pub(crate) fn assert_cleanup(self, root: &Path, report: &AttemptReport) {
            let child = fs::read_to_string(root.join("child.pid")).unwrap();
            let child = Pid::from_raw(child.trim().parse().unwrap()).unwrap();
            assert_eq!(report.cleanup, Cleanup::Settled, "{self:?}: {report:?}");
            assert_eq!(
                report.deadline_killed,
                self == Self::Deadline,
                "{self:?}: {report:?}"
            );
            assert_eq!(
                matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
                self == Self::Complete,
                "{self:?}: {report:?}"
            );
            assert_eq!(
                test_kill_process(child),
                Err(rustix::io::Errno::SRCH),
                "{self:?}: {child:?}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) use linux::End;
