//! Observe finding locators against the three-context commit-range patch
//! and verified Git blobs (decision 0109 ruling 5).

use std::num::NonZeroU64;
use std::path::Path;
use std::process::Command;

use brokkr_core::findings::Finding;
use brokkr_core::gate_read::{FindingPlacement, GateReadPlan, WholeReadTrigger};
use brokkr_core::policy::Severity;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{diff_patch_args, git_cmd, objects::ObjectReader, read_bounded_patch};

pub(super) fn place(
    plan: GateReadPlan,
    changed: &[String],
    threshold: Option<Severity>,
    objects: &mut ObjectReader<'_>,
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
    let placed = plan.place_findings(threshold, |finding| {
        locate(objects, &since, &head, changed, finding).unwrap_or(FindingPlacement::Unplaceable)
    });
    if objects.exceeded() {
        return GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaBytesGt,
            since_head: Some(since),
            current_head: Some(head),
            worktree_dirty: false,
        };
    }
    placed
}

fn locate(
    objects: &mut ObjectReader<'_>,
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
    let old_len = blob_lines(objects, since, path)?;
    let line = finding.line();
    if line.is_some_and(|line| line > old_len) {
        return None;
    }
    let touched = changed
        .binary_search_by(|name| name.as_str().cmp(path))
        .is_ok();
    let mut translation = line;
    if touched {
        let patch = path_patch(&mut objects.command(), since, head, path)?;
        match hunk_placement(patch.as_bytes(), line)? {
            HunkPlacement::Inside => return Some(FindingPlacement::Inside),
            HunkPlacement::Outside(translated_line) => translation = Some(translated_line.get()),
        }
    }
    let translated_line = translation?;
    let new_len = blob_lines(objects, head, path)?;
    if translated_line > new_len {
        return None;
    }
    located_line(translated_line)
        .map(|translated_line| FindingPlacement::Outside { translated_line })
}

fn blob_lines(objects: &mut ObjectReader<'_>, commit: &str, path: &str) -> Option<u64> {
    let blob = objects.commit_blob(commit, path)?;
    let lines = blob.iter().filter(|&&byte| byte == b'\n').count();
    let partial = blob.last().is_some_and(|&last| last != b'\n');
    Some((lines + usize::from(partial)) as u64)
}

/// Check the exact bytes that will be published. Require each standing
/// locator to fall inside its path's patch and that patch to occur in the
/// complete rendering, including its Git file header. A config change
/// between Git reads can only refuse this delta.
pub(super) fn covers_standing(
    repo: &Path,
    safe_directory: bool,
    since: &str,
    head: &str,
    patch: &str,
    standing: &[Finding],
) -> bool {
    standing.iter().all(|finding| {
        let path = finding.file().to_string();
        let Some(file_patch) = path_patch(&mut git_cmd(repo, safe_directory), since, head, &path)
        else {
            return false;
        };
        matches!(
            hunk_placement(file_patch.as_bytes(), finding.line()),
            Some(HunkPlacement::Inside)
        ) && patch.contains(&file_patch)
    })
}

fn path_patch(cmd: &mut Command, since: &str, head: &str, path: &str) -> Option<String> {
    let bytes = read_bounded_patch(cmd.args(diff_patch_args(since, head)).arg(path)).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let start = text.find("\ndiff --git ")?;
    Some(text[start..].to_owned())
}

enum HunkPlacement {
    Inside,
    Outside(NonZeroU64),
}

fn hunk_placement(patch: &[u8], line: Option<u64>) -> Option<HunkPlacement> {
    let mut translated = line;
    for row in patch.split(|&byte| byte == b'\n') {
        if row.starts_with(b"deleted file mode ") {
            return Some(HunkPlacement::Inside);
        }
        let Some(header) = row.strip_prefix(b"@@ ") else {
            continue;
        };
        let line = line?;
        let mut ranges = std::str::from_utf8(header).ok()?.split(' ');
        let old = parse_range(ranges.next()?.strip_prefix('-')?)?;
        let new = parse_range(ranges.next()?.strip_prefix('+')?)?;
        if old.contains(&line) {
            return Some(HunkPlacement::Inside);
        }
        if old.end <= line {
            translated = new.end.checked_add(line - old.end);
        }
    }
    translated
        .and_then(located_line)
        .map(HunkPlacement::Outside)
}

fn located_line(line: u64) -> Option<NonZeroU64> {
    NonZeroU64::new(line)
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
