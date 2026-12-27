//! Observe finding locators against the three-context commit-range patch
//! and verified Git blobs (decision 0109 ruling 5).

use std::collections::HashSet;
use std::num::NonZeroU64;
use std::path::Path;
use std::process::Command;

use brokkr_core::findings::Finding;
use brokkr_core::gate_read::{FindingPlacement, GateReadPlan, WholeReadTrigger};
use brokkr_core::policy::Severity;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{diff_patch_args, git_cmd, objects::ObjectReader, read_bounded_patch, GitTrust};

pub(super) fn place(
    plan: GateReadPlan,
    changed: &[String],
    threshold: Option<Severity>,
    objects: &mut ObjectReader,
) -> GateReadPlan {
    let GateReadPlan::Delta {
        since_head,
        current_head,
        changed_files_total,
        ..
    } = &plan
    else {
        return plan;
    };
    let (since, head) = (since_head.clone(), current_head.clone());
    if *changed_files_total != 0 && objects.charge_changed_blobs(&since, &head).is_none() {
        return object_read_refusal(since, head, objects);
    }
    let placed = plan.place_findings(threshold, |finding| {
        locate(objects, &since, &head, changed, finding).unwrap_or(FindingPlacement::Unplaceable)
    });
    if objects.exceeded() {
        return object_read_refusal(since, head, objects);
    }
    placed
}

fn object_read_refusal(since: String, head: String, objects: &ObjectReader) -> GateReadPlan {
    let trigger = if objects.exceeded() {
        WholeReadTrigger::DeltaBytesGt
    } else {
        WholeReadTrigger::UnreadableGit
    };
    GateReadPlan::Full {
        trigger,
        since_head: Some(since),
        current_head: Some(head),
        worktree_dirty: false,
    }
}

fn locate(
    objects: &mut ObjectReader,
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
        let mut command = objects.command()?;
        let patch = path_patch(&mut command, since, head, path)?;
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

fn blob_lines(objects: &mut ObjectReader, commit: &str, path: &str) -> Option<u64> {
    let blob = objects.commit_blob(commit, path)?;
    let lines = blob.iter().filter(|&&byte| byte == b'\n').count();
    let partial = blob.last().is_some_and(|&last| last != b'\n');
    Some((lines + usize::from(partial)) as u64)
}

/// Check per-path hunks against the exact file sections that will be published.
pub(super) struct PatchCoverage<'a> {
    repo: &'a Path,
    trust: GitTrust,
    since: &'a str,
    head: &'a str,
    sections: HashSet<&'a str>,
}

impl<'a> PatchCoverage<'a> {
    pub(super) fn new(
        repo: &'a Path,
        trust: GitTrust,
        since: &'a str,
        head: &'a str,
        patch: &'a str,
    ) -> Self {
        Self {
            repo,
            trust,
            since,
            head,
            sections: patch_sections(patch).collect(),
        }
    }

    fn placement(&self, finding: &Finding) -> Option<HunkPlacement> {
        let path = finding.file().to_string();
        let mut command = git_cmd(self.repo, self.trust).ok()?;
        let file_patch = path_patch(&mut command, self.since, self.head, &path)?;
        // A literal pathspec can select a removed file and its replacement
        // directory's descendants, interleaved in the full patch.
        if !patch_sections(&file_patch).all(|section| self.sections.contains(section)) {
            return None;
        }
        hunk_placement(file_patch.as_bytes(), finding.line())
    }
}

pub(super) fn covers_standing(coverage: &PatchCoverage<'_>, standing: &[Finding]) -> bool {
    standing
        .iter()
        .all(|finding| matches!(coverage.placement(finding), Some(HunkPlacement::Inside)))
}

/// A located carry must still be outside the published hunks and translate
/// to the journaled line. Check the original locator on the old side.
pub(super) fn preserves_carried(
    coverage: &PatchCoverage<'_>,
    carried: &[Finding],
    prior: &[Finding],
) -> bool {
    carried.iter().all(|finding| {
        let Some(line) = finding.line() else {
            return true;
        };
        let old = prior.iter().find(|old| old.key() == finding.key());
        matches!(
            old.and_then(|old| coverage.placement(old)),
            Some(HunkPlacement::Outside(translated)) if translated.get() == line
        )
    })
}

const PATCH_SECTION_START: &str = "\ndiff --git ";

fn patch_sections(patch: &str) -> impl Iterator<Item = &str> {
    let mut starts = patch
        .match_indices(PATCH_SECTION_START)
        .map(|(start, _)| start + 1)
        .peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        let end = starts.peek().copied().unwrap_or(patch.len());
        Some(&patch[start..end])
    })
}

fn path_patch(cmd: &mut Command, since: &str, head: &str, path: &str) -> Option<String> {
    let pathspec = format!(":(top,literal){path}");
    let bytes = read_bounded_patch(cmd.args(diff_patch_args(since, head)).arg(pathspec)).ok()??;
    let text = std::str::from_utf8(&bytes).ok()?;
    if text.is_empty() {
        return Some(String::new());
    }
    let start = text.find(PATCH_SECTION_START)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::process::Command;

    fn stamped(id: &str, file: &str, line: u64) -> Finding {
        serde_json::from_value(json!({
            "id": id,
            "file": file,
            "line": line,
            "summary": "s",
            "severity": "low",
            "security": false,
            "site": "a".repeat(64)
        }))
        .unwrap()
    }

    #[test]
    fn stamp_follow_ups_filters_out_already_reported_findings() {
        let f1 = stamped("f1", "src/a.rs", 1);
        let f2 = stamped("f2", "src/b.rs", 2);
        let mut result = Map::new();
        result.insert("findings".into(), serde_json::to_value([&f1]).unwrap());
        stamp_follow_ups(&mut result, vec![f1, f2.clone()]);
        assert_eq!(
            result.get("follow_ups"),
            Some(&serde_json::to_value([f2.clone()]).unwrap())
        );

        let mut without_findings = Map::new();
        stamp_follow_ups(&mut without_findings, vec![f2.clone()]);
        assert_eq!(
            without_findings.get("follow_ups"),
            Some(&serde_json::to_value([f2]).unwrap())
        );
    }

    #[test]
    fn locate_rejects_dot_path_segments_and_lines_past_new_file_length() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(repo)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        run(&["init", "-q"]);
        run(&["config", "user.name", "t"]);
        run(&["config", "user.email", "t@example.invalid"]);
        let rev_head = || {
            let out = Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(repo)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        std::fs::write(repo.join("a.rs"), "1\n2\n3\n4\n5\n").unwrap();
        run(&["add", "a.rs"]);
        run(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", "one"]);
        let since = rev_head();

        std::fs::write(repo.join("a.rs"), "1\n2\n").unwrap();
        run(&["add", "a.rs"]);
        run(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", "two"]);
        let head = rev_head();

        let mut objects = ObjectReader::new(repo, GitTrust::Ownership);
        let bad_path = stamped("dot", "./a.rs", 1);
        assert!(locate(&mut objects, &since, &head, &[], &bad_path).is_none());

        let past_end = stamped("past", "a.rs", 4);
        assert!(locate(&mut objects, &since, &head, &[], &past_end).is_none());
    }
}
