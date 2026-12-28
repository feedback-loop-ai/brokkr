//! Linux census: every path Git touches on a supported layout's routes is
//! traced with `strace -f` between an arm and a clean close (design DD15,
//! MS3; task 7.4). The trace is parsed once, every path classified by the
//! first matching class, and every program classified by its image and
//! ancestry.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::hands::git::corpus::{Discovery, DiscoveryStart, Fixture, Include, Layout, Route};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum ProgramClass {
    Git,
    GitScript,
    Utility(String),
    Shell,
}

#[derive(Clone, Debug)]
pub(super) struct ParsedTrace {
    pids: BTreeSet<i32>,
    pub(super) paths: Vec<RecordedPath>,
    pub(super) execs: Vec<ClassifiedExec>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RecordedPath {
    pub(super) syscall: String,
    pub(super) path: String,
    pub(super) resolved: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ClassifiedExec {
    pub(super) pid: i32,
    pub(super) image: String,
    pub(super) class: ProgramClass,
    pub(super) parent: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(super) enum TraceError {
    #[error("malformed trace line {line:?}: {detail}")]
    Malformed { line: String, detail: String },
    #[error("incomplete trace: process {pid} {detail}")]
    Incomplete { pid: i32, detail: String },
    #[error("foreign program {path} with parent {parent}")]
    ForeignProgram { path: String, parent: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LogicalCall {
    pid: i32,
    syscall: String,
    args: String,
    result: String,
}

fn split_pid(line: &str) -> Option<(i32, &str)> {
    let (pid, rest) = line.split_once(' ')?;
    Some((pid.parse().ok()?, rest.trim_start()))
}

fn logical_calls(text: &str) -> Result<Vec<LogicalCall>, TraceError> {
    let mut pending: BTreeMap<i32, String> = BTreeMap::new();
    let mut calls = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.is_empty() || line.starts_with("strace:") {
            continue;
        }
        let Some((pid, rest)) = split_pid(line) else {
            return Err(TraceError::Malformed {
                line: line.to_string(),
                detail: "no process id".into(),
            });
        };
        if rest.starts_with("+++ ") || rest.starts_with("--- ") {
            if rest.starts_with("+++ ") && pending.contains_key(&pid) {
                return Err(TraceError::Incomplete {
                    pid,
                    detail: "exited during a syscall".into(),
                });
            }
            continue;
        }
        let rest = if let Some(before) = rest.strip_suffix("<unfinished ...>") {
            pending.insert(pid, before.trim_end().to_string());
            continue;
        } else if let Some(rest) = rest.strip_prefix("<... ") {
            let Some((syscall, tail)) = rest.split_once(" resumed>") else {
                return Err(TraceError::Malformed {
                    line: line.to_string(),
                    detail: "resumed call without syscall".into(),
                });
            };
            let Some(prefix) = pending.remove(&pid) else {
                return Err(TraceError::Malformed {
                    line: line.to_string(),
                    detail: "resumed call without a pending call".into(),
                });
            };
            if !prefix.starts_with(&format!("{syscall}(")) {
                return Err(TraceError::Malformed {
                    line: line.to_string(),
                    detail: format!("resumed {syscall} does not match {prefix:?}"),
                });
            }
            format!("{prefix}{tail}")
        } else {
            rest.to_string()
        };
        let Some(open) = rest.find('(') else {
            continue;
        };
        let Some(eq) = rest.rfind('=') else {
            return Err(TraceError::Malformed {
                line: line.to_string(),
                detail: "completed call without a result".into(),
            });
        };
        let before = rest[..eq].trim_end();
        if !before.ends_with(')') || before.len() <= open + 1 {
            return Err(TraceError::Malformed {
                line: line.to_string(),
                detail: "result precedes arguments".into(),
            });
        }
        let close = before.len() - 1;
        calls.push(LogicalCall {
            pid,
            syscall: rest[..open].trim().to_string(),
            args: rest[open + 1..close].to_string(),
            result: rest[eq + 1..].trim().to_string(),
        });
    }
    if let Some((pid, _)) = pending.into_iter().next() {
        return Err(TraceError::Incomplete {
            pid,
            detail: "unfinished syscall at trace end".into(),
        });
    }
    Ok(calls)
}

fn quoted_strings(args: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut chars = args.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut value = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        value.push(next);
                    }
                }
                '"' => break,
                other => value.push(other),
            }
        }
        values.push(value);
    }
    values
}

fn clean_absolute(base: &Path, raw: &str) -> PathBuf {
    let joined = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        base.join(raw)
    };
    let mut clean = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::ParentDir => {
                clean.pop();
            }
            std::path::Component::CurDir => {}
            other => clean.push(other.as_os_str()),
        }
    }
    clean
}

fn path_syscall(syscall: &str) -> bool {
    matches!(
        syscall,
        "open"
            | "openat"
            | "openat2"
            | "creat"
            | "stat"
            | "lstat"
            | "newfstatat"
            | "statx"
            | "access"
            | "faccessat"
            | "faccessat2"
            | "readlink"
            | "readlinkat"
            | "chdir"
            | "mkdir"
            | "mkdirat"
            | "rmdir"
            | "unlink"
            | "unlinkat"
            | "rename"
            | "renameat"
            | "renameat2"
            | "execve"
    )
}

fn at_syscall(syscall: &str) -> bool {
    matches!(
        syscall,
        "openat"
            | "openat2"
            | "newfstatat"
            | "statx"
            | "faccessat"
            | "faccessat2"
            | "readlinkat"
            | "mkdirat"
            | "unlinkat"
            | "renameat"
            | "renameat2"
    )
}

fn requested_fd(args: &str) -> Option<i32> {
    let first = args.split(',').next()?.trim();
    first.parse().ok()
}

fn resolve_path_for(
    pid: i32,
    syscall: &str,
    args: &str,
    cwd: &BTreeMap<i32, PathBuf>,
    fds: &BTreeMap<i32, BTreeMap<i32, PathBuf>>,
    initial: &Path,
) -> PathBuf {
    let base = if at_syscall(syscall) {
        requested_fd(args)
            .and_then(|fd| fds.get(&pid).and_then(|table| table.get(&fd)).cloned())
            .or_else(|| cwd.get(&pid).cloned())
            .unwrap_or_else(|| initial.to_path_buf())
    } else {
        cwd.get(&pid)
            .cloned()
            .unwrap_or_else(|| initial.to_path_buf())
    };
    base
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ProgramKind {
    GitBinary,
    GitScript,
    Utility(String),
    Shell,
    Foreign,
}

#[derive(Clone, Debug)]
pub(super) struct ProgramClassifier {
    git_binary: PathBuf,
    git_exec_path: PathBuf,
    utilities: BTreeMap<PathBuf, String>,
    shells: BTreeSet<PathBuf>,
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_script_file(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    bytes.starts_with(b"#!")
}

impl ProgramClassifier {
    fn host() -> Result<Self, String> {
        let git = find_on_path("git").ok_or_else(|| "git is not on PATH".to_string())?;
        let output = Command::new(&git)
            .args(["--exec-path"])
            .output()
            .map_err(|error| format!("git --exec-path: {error}"))?;
        if !output.status.success() {
            return Err("git --exec-path failed".into());
        }
        let exec_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let mut utilities = BTreeMap::new();
        for name in ["basename", "sed", "gettext", "envsubst", "uname"] {
            if let Some(found) = find_on_path(name) {
                utilities.insert(canonical_or(&found), name.to_string());
            } else {
                return Err(format!("reviewed script utility {name} is missing"));
            }
        }
        let mut shells = BTreeSet::new();
        for name in ["sh", "dash", "bash"] {
            if let Some(found) = find_on_path(name) {
                shells.insert(canonical_or(&found));
            }
        }
        Ok(Self {
            git_binary: canonical_or(&git),
            git_exec_path: canonical_or(Path::new(&exec_path)),
            utilities,
            shells,
        })
    }

    fn classify(&self, path: &Path) -> ProgramKind {
        let canonical = canonical_or(path);
        if canonical == self.git_binary || canonical.starts_with(&self.git_exec_path) {
            if is_script_file(&canonical) {
                ProgramKind::GitScript
            } else {
                ProgramKind::GitBinary
            }
        } else if let Some(name) = self.utilities.get(&canonical) {
            ProgramKind::Utility(name.clone())
        } else if self.shells.contains(&canonical) {
            ProgramKind::Shell
        } else {
            ProgramKind::Foreign
        }
    }
}

fn ensure_inherited<T: Clone>(
    pid: i32,
    states: &mut BTreeMap<i32, T>,
    parent_of: &BTreeMap<i32, i32>,
    default: &T,
) {
    if states.contains_key(&pid) {
        return;
    }
    if let Some(parent) = parent_of.get(&pid).copied() {
        ensure_inherited(parent, states, parent_of, default);
        if let Some(value) = states.get(&parent).cloned() {
            states.insert(pid, value);
            return;
        }
    }
    states.insert(pid, default.clone());
}

fn fd_result(result: &str) -> Option<i32> {
    result
        .split_whitespace()
        .next()?
        .parse::<i32>()
        .ok()
        .filter(|fd| *fd >= 0)
}

fn int_result(result: &str) -> Option<i32> {
    result.split_whitespace().next()?.parse::<i32>().ok()
}

struct TraceState<'a> {
    classifier: &'a ProgramClassifier,
    initial_cwd: PathBuf,
    cwd: BTreeMap<i32, PathBuf>,
    fds: BTreeMap<i32, BTreeMap<i32, PathBuf>>,
    image: BTreeMap<i32, Option<String>>,
    lineage: BTreeMap<i32, bool>,
    parent_of: BTreeMap<i32, i32>,
    paths: Vec<RecordedPath>,
    execs: Vec<ClassifiedExec>,
    counts: BTreeMap<ProgramClass, usize>,
}

impl<'a> TraceState<'a> {
    fn new(
        classifier: &'a ProgramClassifier,
        initial_cwd: &Path,
        parent_of: BTreeMap<i32, i32>,
    ) -> Self {
        Self {
            classifier,
            initial_cwd: initial_cwd.to_path_buf(),
            cwd: BTreeMap::new(),
            fds: BTreeMap::new(),
            image: BTreeMap::new(),
            lineage: BTreeMap::new(),
            parent_of,
            paths: Vec::new(),
            execs: Vec::new(),
            counts: BTreeMap::new(),
        }
    }

    fn prepare(&mut self, pid: i32) {
        ensure_inherited(
            pid,
            &mut self.cwd,
            &self.parent_of,
            &self.initial_cwd.clone(),
        );
        ensure_inherited(pid, &mut self.fds, &self.parent_of, &BTreeMap::new());
        ensure_inherited(pid, &mut self.image, &self.parent_of, &None);
        ensure_inherited(pid, &mut self.lineage, &self.parent_of, &false);
    }

    fn close(&mut self, pid: i32, args: &str) {
        if let (Some(fd), Some(table)) = (requested_fd(args), self.fds.get_mut(&pid)) {
            table.remove(&fd);
        }
    }

    fn dup(&mut self, pid: i32, args: &str, result: &str) {
        let Some(new_fd) = fd_result(result) else {
            return;
        };
        let Some(old_fd) = requested_fd(args) else {
            return;
        };
        let path = self
            .fds
            .get(&pid)
            .and_then(|table| table.get(&old_fd))
            .cloned();
        if let Some(path) = path {
            self.fds.entry(pid).or_default().insert(new_fd, path);
        }
    }

    fn fchdir(&mut self, pid: i32, args: &str, result: &str) {
        let Some(fd) = requested_fd(args) else {
            return;
        };
        let path = self.fds.get(&pid).and_then(|table| table.get(&fd)).cloned();
        if result == "0" {
            if let Some(path) = path {
                self.cwd.insert(pid, path);
            }
        }
    }

    fn exec(&mut self, call: &LogicalCall) -> Result<(), TraceError> {
        let strings = quoted_strings(&call.args);
        let Some(path) = strings.first() else {
            return Ok(());
        };
        let resolved = clean_absolute(&self.cwd[&call.pid], path);
        self.paths.push(RecordedPath {
            syscall: call.syscall.clone(),
            path: path.clone(),
            resolved,
        });
        if call.result != "0" {
            return Ok(());
        }
        let parent = self.image.get(&call.pid).cloned().flatten();
        let inherited = *self.lineage.get(&call.pid).unwrap_or(&false);
        let (class, next_lineage) = self.classify(path, inherited, &parent)?;
        *self.counts.entry(class.clone()).or_default() += 1;
        self.execs.push(ClassifiedExec {
            pid: call.pid,
            image: path.clone(),
            class,
            parent,
        });
        self.image.insert(call.pid, Some(path.clone()));
        self.lineage.insert(call.pid, next_lineage);
        Ok(())
    }

    fn classify(
        &self,
        path: &str,
        inherited: bool,
        parent: &Option<String>,
    ) -> Result<(ProgramClass, bool), TraceError> {
        let kind = self.classifier.classify(Path::new(path));
        let class = match kind {
            ProgramKind::GitBinary => (ProgramClass::Git, false),
            ProgramKind::GitScript => (ProgramClass::GitScript, true),
            ProgramKind::Utility(name) if inherited => (ProgramClass::Utility(name), false),
            ProgramKind::Shell if inherited => (ProgramClass::Shell, true),
            _ => {
                return Err(TraceError::ForeignProgram {
                    path: path.to_string(),
                    parent: parent.clone().unwrap_or_else(|| "root".into()),
                })
            }
        };
        Ok(class)
    }

    fn record_paths(&mut self, call: &LogicalCall) {
        let strings = quoted_strings(&call.args);
        if strings.is_empty() {
            return;
        }
        let base = resolve_path_for(
            call.pid,
            &call.syscall,
            &call.args,
            &self.cwd,
            &self.fds,
            &self.initial_cwd,
        );
        let chosen: Vec<String> =
            if matches!(call.syscall.as_str(), "rename" | "renameat" | "renameat2") {
                strings
            } else {
                vec![strings[0].clone()]
            };
        for raw in chosen {
            let resolved = clean_absolute(&base, &raw);
            if call.syscall == "chdir" && call.result == "0" {
                self.cwd.insert(call.pid, resolved.clone());
            }
            if matches!(
                call.syscall.as_str(),
                "open" | "openat" | "openat2" | "creat"
            ) {
                if let Some(fd) = fd_result(&call.result) {
                    self.fds
                        .entry(call.pid)
                        .or_default()
                        .insert(fd, resolved.clone());
                }
            }
            self.paths.push(RecordedPath {
                syscall: call.syscall.clone(),
                path: raw,
                resolved,
            });
        }
    }

    fn feed(&mut self, call: LogicalCall) -> Result<(), TraceError> {
        self.prepare(call.pid);
        match call.syscall.as_str() {
            "close" => self.close(call.pid, &call.args),
            "dup" | "dup2" | "dup3" => self.dup(call.pid, &call.args, &call.result),
            "fchdir" => self.fchdir(call.pid, &call.args, &call.result),
            "execve" => self.exec(&call)?,
            syscall if path_syscall(syscall) => self.record_paths(&call),
            _ => {}
        }
        Ok(())
    }
}

fn parse_trace(
    text: &str,
    initial_cwd: &Path,
    classifier: &ProgramClassifier,
) -> Result<(ParsedTrace, BTreeMap<ProgramClass, usize>), TraceError> {
    let calls = logical_calls(text)?;
    let mut pids = BTreeSet::new();
    let mut terminals = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.is_empty() || line.starts_with("strace:") {
            continue;
        }
        let Some((pid, rest)) = split_pid(line) else {
            continue;
        };
        pids.insert(pid);
        if let Some(status) = rest.strip_prefix("+++ ") {
            terminals.insert(pid, status.to_string());
        }
    }
    let mut parent_of = BTreeMap::new();
    for call in &calls {
        if matches!(call.syscall.as_str(), "clone" | "clone3" | "fork" | "vfork") {
            if let Some(child) = int_result(&call.result).filter(|child| *child > 0) {
                parent_of.insert(child, call.pid);
                pids.insert(child);
            }
        }
    }
    if let Some(pid) = pids.iter().find(|pid| !terminals.contains_key(pid)) {
        return Err(TraceError::Incomplete {
            pid: *pid,
            detail: "has no terminal record".into(),
        });
    }
    let mut state = TraceState::new(classifier, initial_cwd, parent_of);
    for call in calls {
        state.feed(call)?;
    }
    let counts = state.counts.clone();
    Ok((
        ParsedTrace {
            pids,
            paths: state.paths,
            execs: state.execs,
        },
        counts,
    ))
}

fn find_strace() -> Option<PathBuf> {
    let found = find_on_path("strace").filter(|strace| {
        Command::new(strace)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    });
    if found.is_none() {
        crate::hands::skip_boundary_proof(
            crate::hands::boundary_evidence_required(),
            "strace is not installed",
        );
    }
    found
}

fn scan_admin_roots(dir: &Path, roots: &mut BTreeSet<PathBuf>, visited: &mut BTreeSet<PathBuf>) {
    let Ok(canonical) = std::fs::canonicalize(dir) else {
        return;
    };
    if !visited.insert(canonical.clone()) {
        return;
    }
    let has_head = std::fs::symlink_metadata(canonical.join("HEAD"))
        .is_ok_and(|meta| meta.file_type().is_file() || meta.file_type().is_symlink());
    let has_marker = canonical.join("config").is_file()
        || canonical.join("commondir").is_file()
        || canonical.join("objects").exists();
    if has_head && has_marker {
        roots.insert(canonical.clone());
    }
    let Ok(read) = std::fs::read_dir(&canonical) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_dir() {
            scan_admin_roots(&path, roots, visited);
        }
    }
}

fn admin_roots(fixture: &Fixture, pins: &GitPins) -> BTreeSet<PathBuf> {
    let mut roots: BTreeSet<PathBuf> = [pins.git_dir(), pins.common_dir()]
        .into_iter()
        .flatten()
        .map(canonical_or)
        .collect();
    let mut visited = BTreeSet::new();
    scan_admin_roots(&fixture.repo, &mut roots, &mut visited);
    roots
}

fn template_roots(fixture: &Fixture) -> Vec<PathBuf> {
    let output = fixture.output(&fixture.root, &["config", "--get-all", "init.templateDir"]);
    if output.status.code() != Some(0) {
        return Vec::new();
    }
    let home = fixture
        .env
        .get(std::ffi::OsStr::new("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("~/") {
                home.join(rest)
            } else {
                PathBuf::from(line)
            }
        })
        .filter(|path| path.is_absolute())
        .map(|path| canonical_or(&path))
        .collect()
}

fn is_data_admin(path: &Path, root: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let text = relative.to_string_lossy();
    if text.split('/').any(|component| {
        [
            "objects",
            "refs",
            "logs",
            "rr-cache",
            "sequencer",
            "rebase-merge",
            "rebase-apply",
            "lfs",
            "fsmonitor--daemon",
        ]
        .contains(&component)
    }) {
        return true;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if [
        "packed-refs",
        "index",
        "HEAD",
        "ORIG_HEAD",
        "COMMIT_EDITMSG",
        "AUTO_MERGE",
        "FETCH_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "SQUASH_MSG",
        "shallow",
        "gc.pid",
        "gc.log",
        "fsmonitor--daemon.ipc",
    ]
    .contains(&name)
    {
        return true;
    }
    text == "info/refs"
        || name.ends_with(".lock")
        || name.starts_with("sharedindex.")
        || name.starts_with("MERGE_")
        || name.starts_with("REBASE_")
        || name.starts_with("BISECT_")
}

fn discovery_name(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    matches!(name, "HEAD" | "objects" | "refs" | "commondir" | "gitdir")
        || name.eq_ignore_ascii_case(".git")
}

fn run_traced(
    strace: &Path,
    fixture: &Fixture,
    git: &Path,
    cwd: &Path,
    args: &[&str],
    trace_file: &Path,
    classifier: &ProgramClassifier,
) -> (
    std::process::Output,
    ParsedTrace,
    BTreeMap<ProgramClass, usize>,
) {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(strace);
    // SAFETY: the child calls only the async-signal-safe umask.
    unsafe {
        command.pre_exec(|| {
            libc::umask(0o022);
            Ok(())
        });
    }
    command
        .current_dir(cwd)
        .env_clear()
        .envs(&fixture.env)
        .arg("-f")
        .arg("-q")
        .arg("-s")
        .arg("4096")
        .arg("-e")
        .arg("trace=%file,%process")
        .arg("-o")
        .arg(trace_file)
        .arg("--")
        .arg(git)
        .args(args);
    let output = command.output().unwrap();
    let text = std::fs::read_to_string(trace_file).unwrap_or_default();
    let (parsed, counts) = parse_trace(&text, cwd, classifier).unwrap_or_else(|error| {
        panic!(
            "trace parse failed for {args:?} at {}: {error}\n{trace_text}",
            cwd.display(),
            trace_text = text
        )
    });
    (output, parsed, counts)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum PathClass {
    Route,
    Admin,
    Discovery,
    Worktree,
    Outside,
}

#[derive(Clone, Debug, Default)]
pub(super) struct CensusResult {
    pub(super) counts: BTreeMap<PathClass, usize>,
    pub(super) violations: Vec<(PathClass, PathBuf)>,
    pub(super) touched: BTreeSet<PathBuf>,
    pub(super) final_destinations: Vec<PathBuf>,
    pub(super) program_counts: BTreeMap<ProgramClass, usize>,
    pub(super) root: PathBuf,
    raw_paths: Vec<PathBuf>,
}

fn entry_path(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn resolved_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| entry_path(path))
}

struct Judge<'a> {
    root: &'a Path,
    toplevel: PathBuf,
    old_entries: &'a BTreeSet<PathBuf>,
    scope: &'a BTreeSet<PathBuf>,
    destinations: &'a BTreeSet<PathBuf>,
    hooks: &'a BTreeSet<PathBuf>,
    admin: &'a BTreeSet<PathBuf>,
    templates: &'a [PathBuf],
    planned_dirs: &'a BTreeSet<PathBuf>,
}

impl Judge<'_> {
    fn note_violation(result: &mut CensusResult, class: PathClass, path: PathBuf) {
        if !result
            .violations
            .iter()
            .any(|(other, existing)| *other == class && existing == &path)
        {
            result.violations.push((class, path));
        }
    }

    fn check_prefixes(
        &self,
        lexical: &Path,
        result: &mut CensusResult,
        entry: &Path,
        target: &Path,
    ) {
        let mut prefix = PathBuf::new();
        for component in lexical.components() {
            prefix.push(component.as_os_str());
            if prefix == Path::new("/") {
                result.touched.insert(prefix.clone());
                continue;
            }
            let canonical = entry_path(&prefix);
            result.touched.insert(canonical.clone());
            if !self.old_entries.contains(&canonical) {
                Self::note_violation(result, PathClass::Route, canonical);
            }
        }
        if !self.old_entries.contains(entry) {
            Self::note_violation(result, PathClass::Route, entry.to_path_buf());
        }
        if !self.old_entries.contains(target) {
            Self::note_violation(result, PathClass::Route, target.to_path_buf());
        }
    }

    fn judge_route(
        &self,
        lexical: &Path,
        entry: &Path,
        target: &Path,
        result: &mut CensusResult,
    ) -> bool {
        let exists =
            std::fs::symlink_metadata(lexical).is_ok() || std::fs::symlink_metadata(target).is_ok();
        let under_template =
            (exists || self.old_entries.contains(entry) || self.old_entries.contains(target))
                && self
                    .templates
                    .iter()
                    .any(|root| entry.starts_with(root) || target.starts_with(root));
        let is_destination =
            self.destinations.contains(entry) || self.destinations.contains(target);
        let ancestor = self
            .destinations
            .iter()
            .any(|destination| destination.starts_with(target) && destination != target);
        if !(under_template || is_destination || ancestor) {
            return false;
        }
        *result.counts.entry(PathClass::Route).or_default() += 1;
        result.touched.insert(entry.to_path_buf());
        result.touched.insert(target.to_path_buf());
        self.check_prefixes(lexical, result, entry, target);
        true
    }

    fn admin_covered(&self, entry: &Path, target: &Path, root: &Path) -> bool {
        self.old_entries.contains(entry)
            || self.old_entries.contains(target)
            || entry
                .parent()
                .is_some_and(|parent| self.old_entries.contains(&entry_path(parent)))
            || is_data_admin(entry, root)
            || is_data_admin(target, root)
    }

    fn judge_admin(&self, entry: &Path, target: &Path, result: &mut CensusResult) -> bool {
        if let Some(root) = self
            .admin
            .iter()
            .filter(|root| entry.starts_with(root) || target.starts_with(root))
            .max_by_key(|root| root.as_os_str().len())
        {
            *result.counts.entry(PathClass::Admin).or_default() += 1;
            if !self.admin_covered(entry, target, root) {
                Self::note_violation(result, PathClass::Admin, entry.to_path_buf());
            }
            return true;
        }
        if let Some(hook) = self
            .hooks
            .iter()
            .find(|hook| entry.starts_with(hook) || target.starts_with(hook))
        {
            *result.counts.entry(PathClass::Admin).or_default() += 1;
            if !self.admin_covered(entry, target, hook) {
                Self::note_violation(result, PathClass::Admin, entry.to_path_buf());
            }
            return true;
        }
        false
    }

    fn discovery_missing(&self, entry: &Path, is_dir: bool) -> bool {
        if is_dir
            && self.planned_dirs.contains(entry)
            && !self.scope.contains(entry)
            && !self.old_entries.contains(entry)
        {
            return true;
        }
        entry.parent().is_some_and(|parent| {
            self.planned_dirs.contains(parent)
                && !self.scope.contains(parent)
                && !self.old_entries.contains(parent)
        })
    }

    fn judge_worktree(
        &self,
        lexical: &Path,
        entry: &Path,
        target: &Path,
        result: &mut CensusResult,
    ) -> bool {
        if !(entry.starts_with(&self.toplevel) || lexical.starts_with(&self.toplevel)) {
            return false;
        }
        let is_dir = std::fs::symlink_metadata(lexical).is_ok_and(|meta| meta.is_dir())
            || std::fs::symlink_metadata(target).is_ok_and(|meta| meta.is_dir());
        if !(is_dir || discovery_name(entry) || discovery_name(lexical)) {
            *result.counts.entry(PathClass::Worktree).or_default() += 1;
            return true;
        }
        *result.counts.entry(PathClass::Discovery).or_default() += 1;
        if self.discovery_missing(entry, is_dir) {
            Self::note_violation(result, PathClass::Discovery, entry.to_path_buf());
        }
        true
    }

    fn judge(&self, lexical: &Path, result: &mut CensusResult) {
        if !lexical.starts_with(self.root) {
            *result.counts.entry(PathClass::Outside).or_default() += 1;
            return;
        }
        let entry = entry_path(lexical);
        let target = resolved_path(lexical);
        if self.judge_route(lexical, &entry, &target, result) {
            return;
        }
        if self.judge_admin(&entry, &target, result) {
            return;
        }
        if self.judge_worktree(lexical, &entry, &target, result) {
            return;
        }
        *result.counts.entry(PathClass::Outside).or_default() += 1;
    }
}

struct CensusView<'a> {
    fixture: &'a Fixture,
    strace: &'a Path,
    git: &'a Path,
    probe: &'a Path,
    classifier: &'a ProgramClassifier,
    serial: usize,
}

impl CensusView<'_> {
    fn traced(
        &mut self,
        cwd: &Path,
        args: &[&str],
    ) -> (
        std::process::Output,
        ParsedTrace,
        BTreeMap<ProgramClass, usize>,
    ) {
        self.serial += 1;
        let trace_file = self.probe.join(format!("trace-{}", self.serial));
        run_traced(
            self.strace,
            self.fixture,
            self.git,
            cwd,
            args,
            &trace_file,
            self.classifier,
        )
    }

    fn absorb(
        result: &mut CensusResult,
        parsed: ParsedTrace,
        counts: BTreeMap<ProgramClass, usize>,
    ) {
        result.paths_extend(parsed.paths);
        for (class, count) in counts {
            *result.program_counts.entry(class).or_default() += count;
        }
    }

    fn toplevel(&mut self, layout: Layout, result: &mut CensusResult) {
        for args in [
            vec!["status"],
            vec!["diff"],
            vec!["log", "-1", "-p"],
            vec!["commit", "--allow-empty", "-m", "census"],
            vec!["switch", "-c", "census"],
            vec!["submodule", "status", "--recursive"],
            vec!["worktree", "list"],
            vec!["gc", "--auto"],
        ] {
            let (output, parsed, counts) = self.traced(&self.fixture.repo, &args);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{layout:?} git {args:?}: {}\n{}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
            Self::absorb(result, parsed, counts);
        }
    }

    fn discovery(&mut self, layout: Layout, starts: &[DiscoveryStart], result: &mut CensusResult) {
        for start in starts {
            let (output, parsed, counts) =
                self.traced(&start.spelling, &["rev-parse", "--absolute-git-dir"]);
            match &start.expected {
                Discovery::Repository { git: expected, .. } => {
                    assert_eq!(
                        output.status.code(),
                        Some(0),
                        "{layout:?} discovery at {}: {}",
                        start.spelling.display(),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    assert_eq!(
                        String::from_utf8_lossy(&output.stdout).trim_end(),
                        expected.display().to_string(),
                        "{layout:?} discovery at {}",
                        start.spelling.display()
                    );
                }
                Discovery::Outside { .. } => {
                    assert_eq!(
                        output.status.code(),
                        Some(128),
                        "{layout:?} at {}",
                        start.spelling.display()
                    );
                    assert!(
                        output.stdout.is_empty(),
                        "{layout:?} at {}",
                        start.spelling.display()
                    );
                }
            }
            Self::absorb(result, parsed, counts);
        }
    }

    fn external_init(&mut self, layout: Layout, templates: &[PathBuf], result: &mut CensusResult) {
        let init_dir = self.fixture.root.join("census-init");
        assert!(!init_dir.exists(), "{layout:?}: init destination exists");
        let init_arg = init_dir.display().to_string();
        let (output, parsed, counts) =
            self.traced(&self.fixture.root, &["init", "-q", "-b", "main", &init_arg]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{layout:?} git init: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(init_dir.join(".git").is_dir(), "{layout:?}: init git dir");
        for template in templates {
            if template.join("config").is_file() {
                assert!(
                    init_dir.join(".git/config").is_file(),
                    "{layout:?}: copied config"
                );
            }
            if template.join("hooks/post-checkout").is_file() {
                assert!(
                    init_dir.join(".git/hooks/post-checkout").is_file(),
                    "{layout:?}: copied hook"
                );
            }
        }
        Self::absorb(result, parsed, counts);
    }
}

fn planned_dirs(starts: &[DiscoveryStart], toplevel: &Path) -> BTreeSet<PathBuf> {
    starts
        .iter()
        .filter_map(|start| {
            let meta = std::fs::symlink_metadata(&start.spelling).ok()?;
            if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
                return None;
            }
            let canonical = start.spelling.canonicalize().ok()?;
            canonical.starts_with(toplevel).then_some(canonical)
        })
        .collect()
}

fn judge_destinations(
    destinations: &BTreeSet<PathBuf>,
    templates: &[PathBuf],
    old_entries: &BTreeSet<PathBuf>,
    result: &mut CensusResult,
) {
    for destination in destinations {
        if !old_entries.contains(destination) {
            Judge::note_violation(result, PathClass::Route, destination.clone());
        }
    }
    for template in templates {
        if !old_entries.contains(template) {
            Judge::note_violation(result, PathClass::Route, template.clone());
        }
    }
}

/// Git's own file monitor, started untraced for a layout that configures
/// it. A `git status` that finds none starts it as a daemon where the host's
/// Git supports it, and `strace -f` then waits for the daemon, which never
/// ends. A Git without a monitor for this host refuses the start.
struct Monitor<'a> {
    fixture: &'a Fixture,
    git: &'a Path,
}

impl<'a> Monitor<'a> {
    fn of(layout: Layout, fixture: &'a Fixture, git: &'a Path) -> Option<Self> {
        (layout == Layout::Route(Route::FsMonitor)).then(|| {
            let monitor = Self { fixture, git };
            monitor.ask("start");
            monitor
        })
    }

    /// Asked of the Git the census traces, whichever the fixture's own is.
    fn ask(&self, verb: &str) {
        let mut command = Command::new(self.git);
        command
            .current_dir(&self.fixture.repo)
            .env_clear()
            .envs(&self.fixture.env);
        Fixture::output_command(command, &["fsmonitor--daemon", verb]);
    }
}

impl Drop for Monitor<'_> {
    fn drop(&mut self) {
        self.ask("stop");
    }
}

fn census_layout(layout: Layout, strace: &Path, classifier: &ProgramClassifier) -> CensusResult {
    let _guard = crate::hands::git::tests::DIRECTION_PROCESS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    use crate::hands::git::direction::report::DestinationKind;
    let fixture = layout.build();
    let root = fixture.root.clone();
    let git = find_on_path("git").expect("git on PATH");
    let starts = DiscoveryStart::plan(&fixture);
    let templates = template_roots(&fixture);
    let pins = GitPins::arm_in(
        &fixture.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&fixture),
    )
    .unwrap_or_else(|error| panic!("{layout:?}: arm refused {error}"));
    let _monitor = Monitor::of(layout, &fixture, &git);
    let manifest = pins.direction_manifest().unwrap();
    let old_entries: BTreeSet<PathBuf> = manifest.entries().keys().cloned().collect();
    let scope: BTreeSet<PathBuf> = manifest.scope().clone();
    let old_report = manifest.git_report().reported_kinds();
    let toplevel = canonical_or(pins.toplevel().unwrap_or(&fixture.repo));
    let admin = admin_roots(&fixture, &pins);
    let probe = tempfile::tempdir().unwrap();
    let mut result = CensusResult {
        root: root.clone(),
        ..CensusResult::default()
    };
    let mut view = CensusView {
        fixture: &fixture,
        strace,
        git: &git,
        probe: probe.path(),
        classifier,
        serial: 0,
    };
    view.toplevel(layout, &mut result);
    view.discovery(layout, &starts, &mut result);
    view.external_init(layout, &templates, &mut result);
    let fresh = GitPins::arm_in(
        &fixture.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&fixture),
    )
    .unwrap_or_else(|error| panic!("{layout:?}: final report refused {error}"));
    let fresh_report = fresh
        .direction_manifest()
        .unwrap()
        .git_report()
        .reported_kinds();
    let mut destinations = BTreeSet::new();
    let mut hooks = BTreeSet::new();
    for (path, kind) in old_report.iter().chain(fresh_report.iter()) {
        destinations.insert(path.clone());
        if *kind == DestinationKind::Hooks {
            hooks.insert(path.clone());
        }
    }
    result.final_destinations = fresh_report.iter().map(|(path, _)| path.clone()).collect();
    result.final_destinations.sort();
    pins.verify_entry()
        .unwrap_or_else(|error| panic!("{layout:?}: close refused {error}"));
    let planned_dirs = planned_dirs(&starts, &toplevel);
    judge_destinations(&destinations, &templates, &old_entries, &mut result);
    let judge = Judge {
        root: &fixture.root,
        toplevel,
        old_entries: &old_entries,
        scope: &scope,
        destinations: &destinations,
        hooks: &hooks,
        admin: &admin,
        templates: &templates,
        planned_dirs: &planned_dirs,
    };
    let raw = result.raw_paths.clone();
    for path in &raw {
        judge.judge(path, &mut result);
    }
    result
}
impl CensusResult {
    fn paths_extend(&mut self, paths: Vec<RecordedPath>) {
        for record in paths {
            self.raw_paths.push(record.resolved);
        }
    }
}

fn synthetic_trace(
    classifier: &ProgramClassifier,
    utility: Option<&Path>,
    direct_utility: bool,
) -> String {
    let git = classifier.git_binary.display();
    let script = classifier.git_exec_path.join("git-submodule");
    let helper = classifier.git_exec_path.join("git");
    let sed = utility.map(Path::to_path_buf).unwrap_or_else(|| {
        classifier
            .utilities
            .iter()
            .find(|(_, name)| name.as_str() == "sed")
            .map(|(path, _)| path.clone())
            .expect("sed is a reviewed utility")
    });
    let mut lines = Vec::new();
    lines.push(format!(
        "10 execve(\"{}\", [\"git\", \"submodule\", \"status\", \"--recursive\"], 0x0) = 0",
        git
    ));
    if direct_utility {
        lines.push("10 clone(child_stack=NULL, flags=CLONE) = 13".to_string());
        lines.push(format!(
            "13 execve(\"{}\", [\"{}\", \"-e\", \"s/-/ /\"], 0x0) = 0",
            sed.display(),
            sed.file_name().unwrap().to_string_lossy()
        ));
        lines.push("10 +++ exited with 0 +++".to_string());
        lines.push("13 +++ exited with 0 +++".to_string());
        return lines.join("\n") + "\n";
    }
    lines.push("10 clone(child_stack=NULL, flags=CLONE) = 11".to_string());
    lines.push(format!(
        "11 execve(\"{}\", [\"git-submodule\", \"status\"], 0x0 <unfinished ...>",
        script.display()
    ));
    lines.push("11 <... execve resumed>) = 0".to_string());
    lines.push("11 clone(child_stack=NULL, flags=CLONE) = 12".to_string());
    lines.push("12 clone(child_stack=NULL, flags=CLONE) = 13".to_string());
    lines.push(format!(
        "13 execve(\"{}\", [\"sed\", \"-e\", \"s/-/ /\"], 0x0 <unfinished ...>",
        sed.display()
    ));
    lines.push("13 <... execve resumed>) = 0".to_string());
    lines.push("11 clone(child_stack=NULL, flags=CLONE) = 14".to_string());
    lines.push(format!(
        "14 execve(\"{}\", [\"git\", \"--exec-path\"], 0x0) = 0",
        helper.display()
    ));
    for pid in [10, 11, 12, 13, 14] {
        lines.push(format!("{pid} +++ exited with 0 +++", pid = pid));
    }
    lines.join("\n") + "\n"
}

#[test]
fn census_parser_classifies_installed_script_lineage_and_rejects_foreign_execs() {
    let classifier = ProgramClassifier::host().unwrap();
    let script = classifier.git_exec_path.join("git-submodule");
    if !is_script_file(&script) {
        eprintln!("skipped: this Git installation's git-submodule is not an installed script");
        return;
    }
    let trace = synthetic_trace(&classifier, None, false);
    let (parsed, counts) = parse_trace(&trace, Path::new("/tmp"), &classifier).unwrap();
    assert_eq!(parsed.pids.len(), 5);
    assert_eq!(counts.get(&ProgramClass::Git), Some(&2));
    assert_eq!(counts.get(&ProgramClass::GitScript), Some(&1));
    assert!(
        counts
            .values()
            .chain(std::iter::once(&1usize))
            .sum::<usize>()
            > 0
    );
    let utility_classes: Vec<_> = parsed
        .execs
        .iter()
        .filter(|exec| matches!(exec.class, ProgramClass::Utility(_)))
        .collect();
    assert_eq!(utility_classes.len(), 1, "{:?}", parsed.execs);
    assert!(
        parsed
            .execs
            .iter()
            .any(|exec| exec.image.ends_with("git-submodule")
                && exec.class == ProgramClass::GitScript)
    );
    assert!(parsed
        .execs
        .iter()
        .any(|exec| exec.image.ends_with("/git") && exec.class == ProgramClass::Git));

    let unrelated = find_on_path("true").unwrap_or_else(|| PathBuf::from("/usr/bin/true"));
    let foreign = synthetic_trace(&classifier, Some(&unrelated), false);
    let error = parse_trace(&foreign, Path::new("/tmp"), &classifier).unwrap_err();
    assert!(
        matches!(error, TraceError::ForeignProgram { ref path, ref parent }
            if path == &unrelated.display().to_string()
                && parent.ends_with("git-submodule")),
        "{error:?}"
    );

    let fixture_sed = PathBuf::from("/tmp/census-tools/sed");
    let foreign = synthetic_trace(&classifier, Some(&fixture_sed), false);
    let error = parse_trace(&foreign, Path::new("/tmp"), &classifier).unwrap_err();
    assert!(
        matches!(error, TraceError::ForeignProgram { ref path, .. }
            if path == &fixture_sed.display().to_string()),
        "{error:?}"
    );

    let sed = classifier
        .utilities
        .iter()
        .find(|(_, name)| name.as_str() == "sed")
        .unwrap()
        .0
        .clone();
    let foreign = synthetic_trace(&classifier, Some(&sed), true);
    let error = parse_trace(&foreign, Path::new("/tmp"), &classifier).unwrap_err();
    assert!(
        matches!(error, TraceError::ForeignProgram { ref path, ref parent }
            if path == &sed.display().to_string()
                && parent == &classifier.git_binary.display().to_string()),
        "{error:?}"
    );
}

#[test]
fn census_parser_keeps_failed_exec_probes_and_rejects_incomplete_traces() {
    let classifier = ProgramClassifier::host().unwrap();
    let probe = synthetic_trace(&classifier, None, false);
    let with_failed = format!(
        "10 execve(\"/nonexistent/census-probe\", [\"probe\"], 0x0) = -1 ENOENT (No such file or directory)\n{probe}"
    );
    let (parsed, counts) = parse_trace(&with_failed, Path::new("/tmp"), &classifier).unwrap();
    assert!(
        parsed
            .paths
            .iter()
            .any(|path| path.path == "/nonexistent/census-probe"),
        "{:?}",
        parsed.paths
    );
    assert!(counts.values().sum::<usize>() > 0);

    let truncated = {
        let mut lines: Vec<&str> = probe.lines().collect();
        lines.retain(|line| !line.starts_with("10 +++"));
        lines.join("\n") + "\n"
    };
    let error = parse_trace(&truncated, Path::new("/tmp"), &classifier).unwrap_err();
    assert!(
        matches!(error, TraceError::Incomplete { pid: 10, ref detail } if detail == "has no terminal record"),
        "{error:?}"
    );
    let cut = {
        let mut lines: Vec<&str> = probe.lines().collect();
        lines.retain(|line| !line.contains("<... execve resumed>"));
        lines.join("\n") + "\n"
    };
    let error = parse_trace(&cut, Path::new("/tmp"), &classifier).unwrap_err();
    assert!(
        matches!(error, TraceError::Incomplete { pid: 11, ref detail } if detail == "exited during a syscall"),
        "{error:?}"
    );
}

#[test]
fn census_include_link_covers_conf_and_the_included_file() {
    let Some(strace) = find_strace() else {
        return;
    };
    let classifier = ProgramClassifier::host().unwrap();
    let layout = Layout::Route(Route::Include(Include::IncludeLink));
    let result = census_layout(layout, &strace, &classifier);
    assert!(
        result.violations.is_empty(),
        "{layout:?}: {:#?}",
        result.violations
    );
    let conf = entry_path(&result.root.join("R/conf"));
    let file = entry_path(&result.root.join("R/shared/conf/x.cfg"));
    assert!(
        result.touched.contains(&conf),
        "the trace names the conf link: {conf:?} missing in {:?}",
        result.touched
    );
    assert!(
        result.touched.contains(&file),
        "the trace names the included file: {file:?}"
    );
    println!(
        "{layout:?}: classes={:?} programs={:?}",
        result.counts, result.program_counts
    );
}

#[test]
fn census_conditional_include_names_the_active_hooks_destination() {
    let Some(strace) = find_strace() else {
        return;
    };
    let classifier = ProgramClassifier::host().unwrap();
    let layout = Layout::Route(Route::Include(Include::Conditional));
    let result = census_layout(layout, &strace, &classifier);
    assert!(
        result.violations.is_empty(),
        "{layout:?}: {:#?}",
        result.violations
    );
    let hooks = result.root.join("R/future");
    assert!(
        result.final_destinations.contains(&hooks),
        "the final route answers name the active hooks directory {hooks:?}: {:?}",
        result.final_destinations
    );
    println!(
        "{layout:?}: classes={:?} programs={:?}",
        result.counts, result.program_counts
    );
}

fn census_group(layout: Layout) -> u8 {
    match layout {
        Layout::Ordinary(_) => 0,
        Layout::Refusal(_) => 1,
        Layout::Route(Route::Held { .. } | Route::ExternalMods) => 2,
        Layout::Route(
            Route::NestedKind(_)
            | Route::Separate
            | Route::BareLinked
            | Route::ModuleRoute(_)
            | Route::InfoLink,
        ) => 3,
        Layout::Route(
            Route::Intermediate(_)
            | Route::Include(_)
            | Route::Reference
            | Route::SplitIndex
            | Route::Environment(_),
        ) => 4,
        Layout::Route(
            Route::BareTemplate
            | Route::EmptyTemplate
            | Route::CopyTemplate(_)
            | Route::SparseRestored { .. }
            | Route::IncludedExtension
            | Route::Stale { .. }
            | Route::Absolute { .. }
            | Route::Relative { .. }
            | Route::DirectoryLinks
            | Route::Component { .. }
            | Route::NestedClone
            | Route::ModuleEmptyTemplate
            | Route::PrimaryStoreLink
            | Route::MissingGlobal
            | Route::InsideHooks
            | Route::Ipc(_)
            | Route::RelativeFile(_)
            | Route::Registered { .. },
        ) => 5,
        Layout::Route(_) => 6,
    }
}

fn census_group_run(group: u8) {
    use crate::hands::git::corpus::{expect, Expect};
    use crate::hands::HandsBoundary;
    let Some(strace) = find_strace() else {
        return;
    };
    let classifier = ProgramClassifier::host().unwrap();
    let mut layouts = 0usize;
    let mut counts: BTreeMap<PathClass, usize> = BTreeMap::new();
    let mut programs: BTreeMap<ProgramClass, usize> = BTreeMap::new();
    for &layout in Layout::ALL {
        if census_group(layout) != group {
            continue;
        }
        if !matches!(expect(layout, HandsBoundary::Container), Expect::Arms) {
            continue;
        }
        layouts += 1;
        let result = census_layout(layout, &strace, &classifier);
        assert!(
            result.violations.is_empty(),
            "{layout:?}: census violations {:#?}",
            result.violations
        );
        for (class, count) in result.counts {
            *counts.entry(class).or_default() += count;
        }
        for (class, count) in result.program_counts {
            *programs.entry(class).or_default() += count;
        }
    }
    if group != 1 {
        assert!(layouts > 0, "census group {group} has supported layouts");
        assert!(
            counts.get(&PathClass::Route).copied().unwrap_or(0) > 0,
            "census group {group} classified route paths"
        );
    }
    println!("census group {group}: {layouts} layouts, classes={counts:?}, programs={programs:?}");
}

#[test]
fn census_supported_group_zero_ordinary_layouts() {
    census_group_run(0);
}

#[test]
fn census_supported_group_one_refusals_have_no_census() {
    census_group_run(1);
}

#[test]
fn census_supported_group_two_held_and_external_layouts() {
    census_group_run(2);
}

#[test]
fn census_supported_group_three_nested_and_module_layouts() {
    census_group_run(3);
}

#[test]
fn census_supported_group_four_intermediate_include_environment_layouts() {
    census_group_run(4);
}

#[test]
fn census_supported_group_five_templates_and_walk_layouts() {
    census_group_run(5);
}

#[test]
fn census_supported_group_six_remaining_route_layouts() {
    census_group_run(6);
}
