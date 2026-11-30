//! Stood-box refusal harness and its unit tests (#1187), split from
//! `evidence.rs` to stay within the 2,000-line test file ceiling
//! (decision 0071 ruling 4).

use std::path::Path;
use std::time::Duration;

use super::{artifact_root, execute_in, fixture, sealed, Executed, HandsSpec, SANDBOX_HOME};

/// What a refused command prints first: the box's own HOME, no host's.
const STOOD: &str = "printf '%s\\n' \"$HOME\"";

/// The refusal a tamper expects: the exit codes its command may finish
/// with and the words the box's file system may refuse it in, one of each
/// for every system set that words the same refusal its own way (uutils,
/// GNU coreutils, BusyBox).
#[derive(Clone, Copy, Debug)]
pub(super) struct Refusal {
    pub(super) codes: &'static [i32],
    pub(super) words: &'static [&'static str],
}

impl Refusal {
    /// A refusal exactly one code and one wording name.
    pub(super) const fn one(code: &'static [i32; 1], words: &'static [&'static str; 1]) -> Self {
        Self { codes: code, words }
    }

    /// Whether `ran` finished uncut with one of this refusal's codes, in one
    /// of its words as the final reason its whole stderr ends with, never a
    /// line's, which an operand or a later line can end (#1187).
    fn met_by(&self, ran: &Executed) -> bool {
        let diagnostic = ran.stderr.strip_suffix('\n').unwrap_or(&ran.stderr);
        !ran.timed_out && self.codes.contains(&ran.exit_code) && self.gives(diagnostic)
    }

    /// Whether `diagnostic` ends in one of the words as its reason, after the
    /// `: ` every system set puts before it, before the ` (os error N)`, N
    /// only digits, uutils puts after it, each measured (#1187).
    fn gives(&self, diagnostic: &str) -> bool {
        let numbered = |code: &str| !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit());
        let reason = diagnostic
            .rsplit_once(" (os error ")
            .filter(|(_, code)| code.strip_suffix(')').is_some_and(numbered))
            .map_or(diagnostic, |(reason, _)| reason);
        self.words.iter().any(|words| {
            reason
                .strip_suffix(words)
                .is_some_and(|head| head.ends_with(": "))
        })
    }
}

/// A write through a symlink the tamper first makes, which must stand: a
/// link refused alone exits 3, which no refusal expects (#1187).
pub(super) fn through_a_link(target: &str) -> String {
    format!("ln -s {target} through || exit 3; echo forged > through")
}

/// A write, removal or permission change the read-only artifact bind
/// refuses.
pub(super) const READ_ONLY: Refusal = Refusal::one(&[1], &["Read-only file system"]);

/// A path no bind brings into the box.
pub(super) const ABSENT: Refusal = Refusal::one(&[1], &["No such file or directory"]);

/// That `tamper`, run by `launch` after [`STOOD`] in one launch, finished
/// in a box that stood with exactly the `refusal` it expects. A launch
/// that errs, a stand-in bubblewrap or a box that failed to stand prints
/// no box HOME and fails as not established (#1187). After it, a tamper
/// cut off at its deadline, or whose exit code is none of the refusal's,
/// or whose whole stderr's final reason is none of its words, fails as one
/// that did not finish refused.
pub(super) fn refused_in_a_stood_box<E: std::fmt::Display>(
    launch: impl Fn(&str) -> Result<Executed, E>,
    tamper: &str,
    refusal: Refusal,
) {
    let ran = launch(&format!("{STOOD}; {tamper}")).unwrap_or_else(|error| {
        panic!("the box was not established, so no refusal can be read in it: {tamper}: {error}")
    });
    let home = format!("{SANDBOX_HOME}\n");
    assert!(
        ran.stdout.starts_with(&home),
        "the box was not established, so no refusal can be read in it: {tamper}: {}",
        ran.render()
    );
    assert!(
        refusal.met_by(&ran),
        "the tamper did not finish refused in the box as {refusal:?}: {tamper}: {}",
        ran.render()
    );
}

/// A launch whose box stood, printing its HOME, then whose tamper ended so.
fn stood_then(
    exit_code: i32,
    stderr: &str,
    timed_out: bool,
) -> impl Fn(&str) -> Result<Executed, std::convert::Infallible> {
    let stderr = stderr.to_string();
    move |_| {
        Ok(Executed {
            stdout: format!("{SANDBOX_HOME}\n"),
            stderr: stderr.clone(),
            exit_code,
            timed_out,
        })
    }
}

/// What a tamper refused by the read-only bind prints before it goes on.
const REFUSED_FIRST: &str = "/bin/sh: 1: cannot create a: Read-only file system\n";

/// A tamper killed at its deadline after the box stood is no refusal,
/// though it exits with the refusal's code in its words (#1187).
#[test]
#[should_panic(expected = "the tamper did not finish refused in the box")]
fn a_tamper_cut_off_at_its_deadline_is_no_refusal() {
    refused_in_a_stood_box(stood_then(1, REFUSED_FIRST, true), "sleep 600", READ_ONLY);
}

/// A tamper whose command never ran, exit 127 as a missing tool gives,
/// is no refusal, though its stderr ends in the refusal's words (#1187).
#[test]
#[should_panic(expected = "the tamper did not finish refused in the box")]
fn a_tamper_that_never_ran_is_no_refusal() {
    refused_in_a_stood_box(stood_then(127, REFUSED_FIRST, false), "chmod a", READ_ONLY);
}

/// A tamper killed by a signal, 128 plus SIGKILL as bubblewrap reports
/// it, with no deadline passed, is no refusal, though its stderr ends in
/// the refusal's words (#1187).
#[test]
#[should_panic(expected = "the tamper did not finish refused in the box")]
fn a_tamper_killed_by_a_signal_is_no_refusal() {
    refused_in_a_stood_box(stood_then(137, REFUSED_FIRST, false), "sleep 9", READ_ONLY);
}

/// A refusal's words and OS error a later line follows are no refusal (#1187).
#[test]
#[should_panic(expected = "the tamper did not finish refused in the box")]
fn a_refusal_a_later_line_follows_is_not_its_refusal() {
    let later = "t: a: Read-only file system (os error 30)\nt: later failure (unrelated)\n";
    refused_in_a_stood_box(stood_then(1, later, false), "echo forged > a", READ_ONLY);
}

/// A tamper that exits with the expected code in words other than its
/// refusal's was refused by something else, and fails naming the refusal
/// it expected (#1187).
#[test]
#[should_panic(
    expected = "the tamper did not finish refused in the box as Refusal { codes: [1], \
                           words: [\"Read-only file system\"] }"
)]
fn a_tamper_refused_in_other_words_is_not_its_refusal() {
    let other = "/bin/bash: line 1: a: Permission denied\n";
    refused_in_a_stood_box(stood_then(1, other, false), "echo forged > a", READ_ONLY);
}

/// A tamper refused in another reason, its words only in its operand, in
/// a path and ending a line through a newline, is not its refusal (#1187).
#[test]
#[should_panic(expected = "the tamper did not finish refused in the box")]
fn a_tamper_whose_operand_holds_the_words_is_not_its_refusal() {
    let operand = "/x/No such file or directory/a: No such file or directory\nb";
    let other = format!("/bin/bash: line 1: {operand}: Not a directory\n");
    let tamper = format!("echo forged > '{operand}'");
    refused_in_a_stood_box(stood_then(1, &other, false), &tamper, ABSENT);
}

/// A write through a link whose `ln` alone was refused, in the read-only
/// words and code, is no refusal: the write was never tried (#1187).
#[test]
#[should_panic(expected = "the tamper did not finish refused in the box")]
fn a_write_through_a_link_never_made_is_no_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let refused_link = "ln() { echo \"ln: failed to create symbolic link 'through': \
                        Read-only file system\" >&2; return 1; }";
    let launch = |command: &str| {
        let ran = std::process::Command::new("/bin/sh")
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", SANDBOX_HOME)
            .arg("-c")
            .arg(format!("{refused_link}; {command}"))
            .output()?;
        Ok::<_, std::io::Error>(Executed {
            stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
            exit_code: ran.status.code().unwrap_or(-1),
            timed_out: false,
        })
    };
    refused_in_a_stood_box(launch, &through_a_link("a"), READ_ONLY);
}

/// A launch that errs before any box is built, here a bubblewrap that
/// cannot be spawned, fails as not established (#1187).
#[test]
#[should_panic(expected = "the box was not established")]
fn a_launch_that_errs_before_the_box_fails_as_not_established() {
    refused_through("/nonexistent/bwrap");
}

/// A box no bubblewrap built, the stand-in `/bin/true` a concurrent test
/// once put first on the shared `PATH`, fails as not established, not as a
/// command that succeeded (#1187).
#[test]
#[should_panic(expected = "the box was not established")]
fn a_box_that_never_stood_fails_as_not_established() {
    refused_through("/bin/true");
}

/// A bubblewrap that exits non-zero without building the box, as one
/// refused a namespace under load does, is no refusal (#1187).
#[test]
#[should_panic(expected = "the box was not established")]
fn a_box_that_failed_to_stand_is_no_refusal() {
    refused_through("/bin/false");
}

/// A refusal read through the stand-in bubblewrap `bwrap`, which builds no
/// box.
fn refused_through(bwrap: &str) {
    let (_dir, root, work) = fixture();
    let spec = HandsSpec::default();
    let (artifacts, reach) = (
        artifact_root(&root),
        sealed(&spec, &work, &root.join("home")),
    );
    let (scratch, session) = (root.join("scratch"), root.join("session"));
    let launch = |command: &str| {
        execute_in(
            Path::new(bwrap),
            &spec,
            &work,
            &artifacts,
            &reach,
            &scratch,
            &session,
            &[],
            command,
            Duration::from_secs(30),
        )
    };
    refused_in_a_stood_box(launch, "false", READ_ONLY);
}
