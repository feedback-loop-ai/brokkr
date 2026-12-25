//! Decision 0109 ruling 9. Derive ancestry from commit bytes even when
//! repository metadata describes a different graph.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::gate_read::is_commit_id;

use super::questions::{read_bounded_output, BoundedReadError, Questions};
use super::{diff_listing_args, git_commit_output, git_stdout, GitTrust};
use crate::snapshot::pin_unanswered;

const MAX_COMMITS: usize = 1_000;
const MAX_OBJECT_BYTES: usize = 16 * 1024 * 1024;

type ObjectBytes = Rc<[u8]>;

pub(super) struct ObjectReader {
    trust: GitTrust,
    pins: Option<brokkr_hands::hands::GitPins>,
    asked: Questions,
    remaining: Option<usize>,
    verified: HashMap<(&'static str, String), ObjectBytes>,
}

impl ObjectReader {
    pub(super) fn new(repo: &Path, trust: GitTrust) -> Self {
        let asked = Questions::default();
        let resolve = || crate::engine::worktree::resolve_pins(repo, trust);
        Self {
            trust,
            pins: asked.ask(resolve, pin_unanswered),
            asked,
            remaining: Some(MAX_OBJECT_BYTES),
            verified: HashMap::new(),
        }
    }

    /// The questions of this reader's observation, for its other readers.
    pub(super) fn questions(&self) -> Questions {
        self.asked.clone()
    }

    pub(super) fn command(&self) -> Option<Command> {
        let pins = self.pins.as_ref()?;
        let mut cmd = crate::engine::worktree::command_from_pins(pins, self.trust);
        cmd.env("GIT_NO_LAZY_FETCH", "1");
        Some(cmd)
    }

    pub(super) fn exceeded(&self) -> bool {
        self.remaining.is_none()
    }

    pub(super) fn commit_blob(&mut self, commit: &str, path: &str) -> Option<ObjectBytes> {
        self.remaining?;
        let spec = format!("{commit}:{path}");
        let id = git_commit_output(
            &|args| self.asked.output(self.command()?.args(args)),
            &["rev-parse", "--verify", "--quiet", &spec],
        )?;
        self.read("blob", &id)
    }

    pub(super) fn read(&mut self, kind: &'static str, id: &str) -> Option<ObjectBytes> {
        let remaining = self.remaining?;
        let key = (kind, id.to_owned());
        if let Some(bytes) = self.verified.get(&key) {
            return Some(Rc::clone(bytes));
        }
        let mut cmd = self.command()?;
        let object = || read_bounded_output(cmd.args(["cat-file", kind, id]), remaining);
        let bytes = self.asked.ask(object, BoundedReadError::unanswered)?;
        self.remaining = bytes.as_ref().map(|bytes| remaining - bytes.len());
        let bytes = bytes?;
        let bytes = Rc::from(verified(bytes, kind, id)?);
        self.verified.insert(key, Rc::clone(&bytes));
        Some(bytes)
    }

    /// Charge each version of a changed path, independent of finding placement.
    pub(super) fn charge_changed_blobs(&mut self, since: &str, head: &str) -> Option<()> {
        let run_git = |args: &[&str]| self.asked.output(self.command()?.args(args));
        let raw = git_stdout(&run_git, &diff_listing_args("--raw", since, head))?;
        for entry in raw_entries(&raw)? {
            for (mode, id) in entry.sides {
                if mode != "000000" {
                    self.read("blob", id)?;
                }
            }
        }
        Some(())
    }
}

pub(super) struct RawEntry<'a> {
    sides: [(&'a str, &'a str); 2],
}

impl RawEntry<'_> {
    pub(super) fn has_gitlink(&self) -> bool {
        self.sides.iter().any(|(mode, _)| *mode == "160000")
    }
}

/// Each NUL-delimited raw entry has a metadata record followed by one path.
pub(super) fn raw_entries(raw: &[u8]) -> Option<Vec<RawEntry<'_>>> {
    let mut records = raw.split(|&byte| byte == 0);
    let mut entries = Vec::new();
    while let Some(header) = records.next() {
        if header.is_empty() {
            continue;
        }
        let header = std::str::from_utf8(header.strip_prefix(b":")?).ok()?;
        let mut fields = header.split(' ');
        let old_mode = fields.next()?;
        let new_mode = fields.next()?;
        let old_id = fields.next()?;
        let new_id = fields.next()?;
        records.next().filter(|path| !path.is_empty())?;
        entries.push(RawEntry {
            sides: [(old_mode, old_id), (new_mode, new_id)],
        });
    }
    Some(entries)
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

pub(super) fn proves_ancestry<T: AsRef<[u8]>>(
    since: &str,
    head: &str,
    mut read_commit: impl FnMut(&str) -> Option<T>,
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
        let Some(parents) = parents(bytes.as_ref(), id.len()) else {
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
