//! Observe finding locators against the three-context commit-range patch
//! and verified Git blobs (decision 0109 ruling 5).

use std::num::NonZeroU64;
use std::process::Output;

use brokkr_core::findings::Finding;
use brokkr_core::gate_read::{FindingPlacement, GateReadPlan};
use brokkr_core::policy::Severity;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{diff_patch_args, git_commit_output, git_stdout, objects};

pub(super) fn place(
    plan: GateReadPlan,
    changed: &[String],
    threshold: Option<Severity>,
    run_git: impl Fn(&[&str]) -> Option<Output>,
) -> GateReadPlan {
    let GateReadPlan::Delta {
        since_head,
        current_head,
        ..
    } = &plan
    else {
        return plan;
    };
    let (since, head) = (since_head.clone(), current_head.clone());
    plan.place_findings(threshold, |finding| {
        locate(&run_git, &since, &head, changed, finding).unwrap_or(FindingPlacement::Unplaceable)
    })
}

fn locate(
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    since: &str,
    head: &str,
    changed: &[String],
    finding: &Finding,
) -> Option<FindingPlacement> {
    let path = finding.file().to_string();
    let path = path.as_str();
    if path.split('/').any(|part| matches!(part, "" | ".")) {
        return None;
    }
    let old_len = blob_lines(run_git, since, path)?;
    let line = finding.line();
    if line.is_some_and(|line| line > old_len) {
        return None;
    }
    let touched = changed
        .binary_search_by(|name| name.as_str().cmp(path))
        .is_ok();
    let mut translation = line;
    if touched {
        let args = diff_patch_args(since, head);
        let patch = git_stdout(run_git, &[args.as_slice(), &[path]].concat())?;
        let locator = hunk_placement(&patch, line)?;
        match locator {
            FindingPlacement::Inside => return Some(locator),
            FindingPlacement::Outside { translated_line } => {
                translation = Some(translated_line.get())
            }
            FindingPlacement::Unplaceable => return None,
        }
    }
    let translated_line = translation?;
    let new_len = blob_lines(run_git, head, path)?;
    if translated_line > new_len {
        return None;
    }
    located_line(translated_line)
}

fn blob_lines(
    run_git: &impl Fn(&[&str]) -> Option<Output>,
    commit: &str,
    path: &str,
) -> Option<u64> {
    let spec = format!("{commit}:{path}");
    let id = git_commit_output(run_git, &["rev-parse", "--verify", "--quiet", &spec])?;
    let blob = objects::verified(run_git, "blob", &id)?;
    let lines = blob.iter().filter(|&&byte| byte == b'\n').count();
    let partial = blob.last().is_some_and(|&last| last != b'\n');
    Some((lines + usize::from(partial)) as u64)
}

fn hunk_placement(patch: &[u8], line: Option<u64>) -> Option<FindingPlacement> {
    let mut translated = line;
    for row in patch.split(|&byte| byte == b'\n') {
        if row.starts_with(b"deleted file mode ") {
            return Some(FindingPlacement::Inside);
        }
        let Some(header) = row.strip_prefix(b"@@ ") else {
            continue;
        };
        let line = line?;
        let mut ranges = std::str::from_utf8(header).ok()?.split(' ');
        let old = parse_range(ranges.next()?.strip_prefix('-')?)?;
        let new = parse_range(ranges.next()?.strip_prefix('+')?)?;
        if old.contains(&line) {
            return Some(FindingPlacement::Inside);
        }
        if old.end <= line {
            translated = new.end.checked_add(line - old.end);
        }
    }
    translated.and_then(located_line)
}

fn located_line(line: u64) -> Option<FindingPlacement> {
    NonZeroU64::new(line).map(|translated_line| FindingPlacement::Outside { translated_line })
}

fn parse_range(text: &str) -> Option<std::ops::Range<u64>> {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    let start: u64 = start.parse().ok()?;
    let count: u64 = count.parse().ok()?;
    let start = start.checked_add(u64::from(count == 0))?;
    Some(start..start.checked_add(count)?)
}

pub(in crate::engine) fn stamp_follow_ups(
    result: &mut Map<String, Value>,
    mut carried: Vec<Finding>,
) {
    if carried.is_empty() {
        return;
    }
    if let Some(reported) = result
        .get("findings")
        .and_then(|value| Vec::<Finding>::deserialize(value).ok())
    {
        carried.retain(|finding| !reported.iter().any(|answer| answer.key() == finding.key()));
    }
    if !carried.is_empty() {
        result.insert(
            "follow_ups".into(),
            serde_json::to_value(carried).expect("findings serialize"),
        );
    }
}
