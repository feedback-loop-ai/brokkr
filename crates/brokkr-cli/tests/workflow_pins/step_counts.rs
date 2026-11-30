//! The setup, protect, shard and audit steps the workflows hold, counted in
//! the parsed documents rather than in their text (#1413). They sit beside
//! workflow_pins.rs, whose 2,000-line test ceiling they would pass there.

use super::{
    assert_fetched_by_digest, read, workflows, BUBBLEWRAP_ACTION, CARGO_AUDIT, CARGO_AUDIT_ACTION,
};
use crate::workflow;

/// The one action every workflow builds bubblewrap with.
const BUBBLEWRAP: &str = "./.github/actions/setup-bubblewrap";

/// The one `if:` a counted bubblewrap step may carry: the hands jobs'
/// self-hosted runners bring their own.
const NOT_SELF_HOSTED: &str = "runner.environment != 'self-hosted'";

/// Every parsed workflow step `pick` names, with its file and job id, in
/// order; one skipped by an `if:` other than `allowed` fails here.
fn picked_steps(
    pick: impl Fn(&workflow::Step) -> bool,
    allowed: Option<&str>,
) -> Vec<(String, String, workflow::Step)> {
    let mut picked = Vec::new();
    for file in workflows() {
        let parsed = workflow::Workflow::parse(&read(&file));
        for job in parsed.unwrap_or_else(|e| panic!("{file}: {e}")).jobs {
            for step in job.steps.into_iter().filter(|s| pick(s)) {
                if let Some(cond) = step.if_cond.as_deref() {
                    assert!(
                        allowed == Some(cond),
                        "{file}'s {} skips a counted step by if: {cond}",
                        job.id
                    );
                }
                picked.push((file.clone(), job.id.clone(), step));
            }
        }
    }
    picked
}

/// How many of `steps` each workflow holds, in file order.
fn per_file(steps: &[(String, String, workflow::Step)]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (file, ..) in steps {
        match counts.last_mut() {
            Some((last, count)) if last == file => *count += 1,
            _ => counts.push((file.clone(), 1)),
        }
    }
    counts
}

/// The file and job of each of `steps`.
fn jobs_of(steps: &[(String, String, workflow::Step)]) -> Vec<(&str, &str)> {
    steps
        .iter()
        .map(|(file, job, _)| (file.as_str(), job.as_str()))
        .collect()
}

/// What the parsed job `id` of `file` carries that could skip its steps,
/// let them fail, or hold them behind another job.
fn job_holds(file: &str, id: &str) -> Vec<String> {
    let parsed = workflow::Workflow::parse(&read(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let job = parsed.jobs.into_iter().find(|j| j.id == id);
    let job = job.unwrap_or_else(|| panic!("{file} has no job {id}"));
    let cond = job.if_raw.map(|_| job.if_cond.unwrap_or_default());
    let needs = Some(job.needs).filter(|needs| !needs.is_empty());
    [
        cond.map(|cond| format!("skips its audit by if: {cond}")),
        job.continue_on_error
            .map(|_| "lets its audit fail".to_string()),
        needs.map(|needs| format!("waits on {needs:?} before its audit")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Bubblewrap decides every boxed verdict, so it is built from one place,
/// and only from a tarball whose digest matched before it was unpacked.
/// The parsed workflows' setup steps are counted, and none is skipped.
#[test]
fn bubblewrap_is_built_once_from_a_tarball_verified_by_digest() {
    let setups = picked_steps(
        |s| s.uses.as_deref() == Some(BUBBLEWRAP),
        Some(NOT_SELF_HOSTED),
    );
    assert_eq!(
        per_file(&setups),
        [
            (".github/workflows/ci.yml".to_string(), 4),
            (".github/workflows/mutants.yml".to_string(), 2),
            (".github/workflows/release.yml".to_string(), 2),
            (".github/workflows/research-weekly.yml".to_string(), 1),
        ]
    );
    assert_fetched_by_digest(
        BUBBLEWRAP_ACTION,
        "BWRAP_SHA256",
        "bubblewrap/releases/download",
        r#"tar xJf "$tarball""#,
    );
}

/// The two jobs whose next step runs the shards.
const SHARDED: [(&str, &str); 2] = [
    (".github/workflows/ci.yml", "engine-machines"),
    (".github/workflows/ci.yml", "coverage-machines"),
];

/// A system set prepared in the background is protected only once
/// scripts/test-shards.sh has waited on it (#647), so only the two jobs
/// whose next step runs the shards, `engine-machines` and `coverage-machines`, which
/// contributing.rs holds line for line, prepare it so; a job that runs
/// anything else protects its set in the foreground. Read from the parsed
/// `protect-system-tree` inputs, by file and job.
#[test]
fn only_the_sharded_jobs_prepare_the_system_set_in_the_background() {
    let background = |s: &workflow::Step| s.with_str("protect-system-tree") == Some("background");
    let protects = picked_steps(background, Some(NOT_SELF_HOSTED));
    assert_eq!(jobs_of(&protects), SHARDED);
}

/// The output setup-bubblewrap names the background preparation's
/// directory by (#647): a rename on one side alone leaves ci.yml's
/// BROKKR_SYSTEM_SET empty, and the shards would never wait.
const SYSTEM_SET: &str = "system-set";

/// The protected system set's directory reaches the shards by one output,
/// [`SYSTEM_SET`], held word for word on every side (#647): the protect
/// step writes it, the action's outputs block passes it on, and ci.yml's
/// two shard steps read it by their parsed `env`, in the jobs
/// contributing.rs holds. The status record the preparation writes is held
/// beside the pattern scripts/test-shards.sh reads it by, so the writer's
/// format and the reader's grammar move only together; the action and the
/// script are held as text.
#[test]
fn the_system_set_output_and_its_record_are_held_on_both_sides() {
    let action = read(BUBBLEWRAP_ACTION);
    let protect = "\n    - name: a protected system set for the broker's boundary proofs\n      \
                   id: protect\n";
    let writer = format!("\n        echo \"{SYSTEM_SET}=$set_dir\" >> \"$GITHUB_OUTPUT\"\n");
    let outputs = format!(
        "\noutputs:
  {SYSTEM_SET}:
    description: >-
      The directory the background preparation writes its log and exit
      status to, which scripts/test-shards.sh waits on before its first
      shard (#647). Empty unless protect-system-tree is 'background'.
    value: ${{{{ steps.protect.outputs.{SYSTEM_SET} }}}}
runs:\n"
    );
    let record = "\n          printf \"%s %s\\n\" \"$status\" \"$((SECONDS - start))\" \
                  >\"$1/status.new\"\n";
    for held in [protect, &writer, &outputs, record] {
        let count = action.matches(held).count();
        assert_eq!(count, 1, "{BUBBLEWRAP_ACTION} does not hold, once:{held}");
    }
    // The output is written by the step the outputs block reads, the last.
    let step = action.find(protect).expect("the protect step");
    let written = action.find(&writer).expect("the write");
    assert!(
        step < written && !action[step + 1..written].contains("\n    - "),
        "{BUBBLEWRAP_ACTION} writes {SYSTEM_SET} outside its protect step"
    );
    let read_by = format!("${{{{ steps.bubblewrap.outputs.{SYSTEM_SET} }}}}");
    let shards = picked_steps(
        |s| s.env_value("BROKKR_SYSTEM_SET") == Some(read_by.as_str()),
        None,
    );
    assert_eq!(
        jobs_of(&shards),
        SHARDED,
        "the shard steps do not read {read_by}"
    );
    let grammar = "\nexit_status_re='^(0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5]) [0-9]+$'\n";
    assert_eq!(
        read("scripts/test-shards.sh").matches(grammar).count(),
        1,
        "scripts/test-shards.sh does not read the record by, once:{grammar}"
    );
}

/// cargo-audit is installed from one place, from a release verified by
/// digest; the one plain audit step in each workflow follows it in its job,
/// which the pin scan holds as [`super::Unpinned::CargoAuditMissing`], and
/// no workflow runs `rustsec/audit-check` (#1113). The parsed audit steps
/// are counted, and none may be skipped or let fail; nor may its job be
/// skipped, let fail, or wait on another job.
#[test]
fn cargo_audit_is_installed_once_from_a_release_verified_by_digest() {
    let audit = |s: &workflow::Step| {
        s.name.as_deref() == Some("RustSec advisory audit")
            && s.run.as_deref().map(str::trim) == Some(CARGO_AUDIT)
    };
    let audits = picked_steps(audit, None);
    for (file, job, step) in &audits {
        assert_eq!(
            step.continue_on_error, None,
            "{file}'s {job} lets its audit fail"
        );
        let holds = job_holds(file, job);
        assert!(holds.is_empty(), "{file}'s {job} {}", holds.join(", "));
    }
    let check = |s: &workflow::Step| {
        let uses = s.uses.as_deref().unwrap_or_default().to_ascii_lowercase();
        uses.starts_with("rustsec/audit-check@")
    };
    assert_eq!(
        jobs_of(&picked_steps(check, None)),
        Vec::<(&str, &str)>::new()
    );
    assert_eq!(
        per_file(&audits),
        [
            (".github/workflows/ci.yml".to_string(), 1),
            (".github/workflows/release.yml".to_string(), 1),
        ]
    );
    assert_fetched_by_digest(
        CARGO_AUDIT_ACTION,
        "CARGO_AUDIT_SHA256",
        "rustsec/rustsec/releases/download",
        r#"tar xzf "$tarball""#,
    );
}
