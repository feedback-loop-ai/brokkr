//! Pure configuration judgements (design DD9, DD22).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::super::answers::{ConfigSource, ConfigValue};

/// The pure template-content decision (design DD9, DD22): the first, by
/// canonical path, of a symlink beneath the template root, or any record at
/// the fixed next-step names a new repository would read from the copy.
pub(in crate::hands) fn decide_template(
    root: &Path,
    records: &BTreeMap<PathBuf, super::super::direction::record::ArmedEntry>,
) -> Option<(PathBuf, super::super::refusal::TemplateEntry)> {
    use super::super::refusal::TemplateEntry;
    let mut best: Option<(PathBuf, TemplateEntry)> = None;
    for (path, entry) in records {
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        if path == root {
            continue;
        }
        let kind = match relative.to_str() {
            Some("commondir") => Some(TemplateEntry::Commondir),
            Some("objects/info/alternates") => Some(TemplateEntry::Alternates),
            Some("modules") => Some(TemplateEntry::Modules),
            Some("worktrees") => Some(TemplateEntry::Worktrees),
            _ => None,
        }
        .or_else(|| {
            if entry.is_symlink() {
                Some(TemplateEntry::Symlink)
            } else {
                None
            }
        });
        let Some(kind) = kind else {
            continue;
        };
        let candidate = (path.clone(), kind);
        if best
            .as_ref()
            .map(|current| candidate.0 < current.0)
            .unwrap_or(true)
        {
            best = Some(candidate);
        }
    }
    best
}

pub(in crate::hands) fn extension_enabled(
    entries: &[(Vec<u8>, ConfigValue, ConfigSource)],
) -> bool {
    entries
        .iter()
        .rev()
        .find(|(key, _, _)| key.eq_ignore_ascii_case(b"extensions.worktreeconfig"))
        .is_some_and(|(_, value, _)| value.is_git_bool_enabled())
}
