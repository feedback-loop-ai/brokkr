//! Decision 0109 ruling 9. Derive ancestry from commit bytes even when
//! repository metadata describes a different graph.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;
use std::process::Command;

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::gate_read::is_commit_id;

use super::{git_cmd, git_commit_output, read_bounded_output};

const MAX_COMMITS: usize = 1_000;
const MAX_OBJECT_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct ObjectReader<'a> {
    repo: &'a Path,
    safe_directory: bool,
    remaining: Option<usize>,
}

impl<'a> ObjectReader<'a> {
    pub(super) fn new(repo: &'a Path, safe_directory: bool) -> Self {
        Self {
            repo,
            safe_directory,
            remaining: Some(MAX_OBJECT_BYTES),
        }
    }

    pub(super) fn command(&self) -> Command {
        git_cmd(self.repo, self.safe_directory)
    }

    pub(super) fn exceeded(&self) -> bool {
        self.remaining.is_none()
    }

    pub(super) fn commit_blob(&mut self, commit: &str, path: &str) -> Option<Vec<u8>> {
        self.remaining?;
        let spec = format!("{commit}:{path}");
        let id = git_commit_output(
            &|args| self.command().args(args).output().ok(),
            &["rev-parse", "--verify", "--quiet", &spec],
        )?;
        self.read("blob", &id)
    }

    pub(super) fn read(&mut self, kind: &str, id: &str) -> Option<Vec<u8>> {
        let remaining = self.remaining?;
        let bytes =
            read_bounded_output(self.command().args(["cat-file", kind, id]), remaining).ok()?;
        self.remaining = remaining.checked_sub(bytes.len());
        self.remaining?;
        verified(bytes, kind, id)
    }
}

fn verified(bytes: Vec<u8>, kind: &str, id: &str) -> Option<Vec<u8>> {
    has_identity(kind, id, &bytes).then_some(bytes)
}

fn has_identity(kind: &str, id: &str, bytes: &[u8]) -> bool {
    let header = format!("{kind} {}\0", bytes.len());
    if id.len() == 40 {
        let mut hasher = sha1dc::Hasher::new();
        hasher.update(header.as_bytes());
        hasher.update(bytes);
        return hasher.finalize().is_ok_and(|hash| hash.to_string() == id);
    }
    let framed = [header.as_bytes(), bytes].concat();
    sha256_bytes(&framed) == id
}

pub(super) fn proves_ancestry(
    since: &str,
    head: &str,
    mut read_commit: impl FnMut(&str) -> Option<Vec<u8>>,
) -> bool {
    let mut pending = VecDeque::from([head.to_owned()]);
    let mut seen = BTreeSet::from([head.to_owned()]);
    for _ in 0..MAX_COMMITS {
        let Some(id) = pending.pop_front() else {
            return false;
        };
        let Some(bytes) = read_commit(&id) else {
            return false;
        };
        let Some(parents) = parents(&bytes, id.len()) else {
            return false;
        };
        if id == since {
            return true;
        }
        for parent in parents {
            if seen.insert(parent.to_owned()) {
                pending.push_back(parent.to_owned());
            }
        }
    }
    false
}

fn parents(bytes: &[u8], width: usize) -> Option<Vec<&str>> {
    let mut headers = bytes.split(|&byte| byte == b'\n');
    object_id(headers.next()?.strip_prefix(b"tree ")?, width)?;
    headers
        .map_while(|line| line.strip_prefix(b"parent "))
        .map(|parent| object_id(parent, width))
        .collect()
}

fn object_id(bytes: &[u8], width: usize) -> Option<&str> {
    let id = std::str::from_utf8(bytes).ok()?;
    (id.len() == width && is_commit_id(id)).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_object_formats_verify_type_and_payload() {
        let empty = [
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
            "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813",
        ];
        for id in empty {
            assert_eq!(verified(Vec::new(), "blob", id), Some(Vec::new()));
            assert_eq!(verified(b"x".to_vec(), "blob", id), None);
            assert_eq!(verified(Vec::new(), "commit", id), None);
        }
    }

    fn commit(parents: &[String]) -> Vec<u8> {
        let mut bytes = format!("tree {}\n", "a".repeat(40)).into_bytes();
        for parent in parents {
            bytes.extend_from_slice(format!("parent {parent}\n").as_bytes());
        }
        bytes
    }

    #[test]
    fn ancestry_verifies_at_most_one_thousand_commits_including_the_base() {
        let head = format!("{:040x}", 0);
        let reads = std::cell::Cell::new(0);
        let walk = |id: &str| {
            reads.set(reads.get() + 1);
            let next = u64::from_str_radix(id, 16).unwrap() + 1;
            Some(commit(&[format!("{next:040x}")]))
        };
        assert!(proves_ancestry(&format!("{:040x}", 999), &head, walk));
        assert_eq!(reads.get(), 1_000);
        reads.set(0);
        assert!(!proves_ancestry(&format!("{:040x}", 1_000), &head, walk));
        assert_eq!(reads.get(), 1_000);
    }

    #[test]
    fn ancestry_checks_merge_parents_once_and_refuses_a_missing_or_malformed_commit() {
        let ids = (0..5).map(|id| format!("{id:040x}")).collect::<Vec<_>>();
        let [head, _, _, base, absent] = ids.as_slice() else {
            unreachable!();
        };
        let read = |id: &str| {
            let at = ids.iter().position(|name| name == id)?;
            match at {
                0 => Some(commit(&ids[1..3])),
                1 => Some(commit(&[])),
                2 => Some(commit(&ids[3..4])),
                3 => Some(commit(&[])),
                _ => None,
            }
        };
        assert!(proves_ancestry(base, head, read));
        assert!(!proves_ancestry(absent, head, read));
        assert!(!proves_ancestry(base, head, |id| (id != base)
            .then(|| read(id))
            .flatten()));
        for invalid in [
            Vec::new(),
            b"tree invalid\n".to_vec(),
            commit(&["unknown".into()]),
        ] {
            assert!(!proves_ancestry(head, head, |_| Some(invalid.clone())));
        }
    }
}
