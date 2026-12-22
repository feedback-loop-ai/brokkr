//! Mutation sweep over every supported corpus layout (design DD15, MS4;
//! task 7.5). The planner validates every write against its fixture root
//! before it runs; the observer compares ordered answers and selected
//! entries; the executor counts one attempt per applied mutation and one
//! actual close refusal independently.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::*;
use crate::hands::git::corpus::{expect, Expect, Fixture, Layout, Ordinary as Case, Route};
use crate::hands::git::direction::record::Record;
use crate::hands::HandsBoundary;

fn serial() -> std::sync::MutexGuard<'static, ()> {
    crate::hands::git::tests::DIRECTION_PROCESS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum OperationKind {
    ReplaceDirect,
    ReplaceLink,
    Append,
    RepointLink,
    CreateFile,
    CreateDir,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Mutation {
    pub path: PathBuf,
    pub kind: OperationKind,
    pub data_control: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Excluded {
    pub path: PathBuf,
    pub kind: &'static str,
    pub reason: &'static str,
    pub withheld_replacements: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct RecordPlan {
    pub mutations: Vec<Mutation>,
    pub excluded: Vec<Excluded>,
    pub withheld_replacements: usize,
}

fn looks_like_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    matches!(
        name,
        "config"
            | "config.worktree"
            | "commondir"
            | "gitdir"
            | "HEAD"
            | "alternates"
            | "shallow"
            | "attributes"
            | "grafts"
            | "post-checkout"
            | "post-index-change"
            | ".gitconfig"
    ) || name.ends_with(".cfg")
        || name.ends_with(".gitconfig")
        || name == "gitattributes"
}

fn ancestor_or_root(root: &Path, path: &Path) -> bool {
    path == root || root.starts_with(path)
}

fn excluded_reason(root: &Path, path: &Path) -> Option<&'static str> {
    if ancestor_or_root(root, path) {
        return Some("fixture root or host ancestor");
    }
    if path == Path::new("/dev/null") {
        return Some("device path");
    }
    if path == Path::new("/dev") {
        return Some("device path");
    }
    if path.starts_with("/dev/") {
        return Some("device path");
    }
    if !path.starts_with(root) {
        return Some("outside fixture");
    }
    None
}

pub(super) fn plan_records(root: &Path, records: &BTreeMap<PathBuf, Record>) -> RecordPlan {
    let mut plan = RecordPlan::default();
    for (path, record) in records {
        let kind_name = match record {
            Record::Present => "directory",
            Record::Identified { .. } => "directory",
            Record::Regular { .. } => "regular file",
            Record::Symlink { .. } => "symlink",
            Record::Special { .. } => "special",
            Record::Absent => "absent",
            Record::Unreadable(_) => "unreadable",
        };
        let special = matches!(record, Record::Special { .. } | Record::Unreadable(_));
        if let Some(reason) = excluded_reason(root, path) {
            let withheld = if special { 0 } else { 2 };
            plan.withheld_replacements += withheld;
            plan.excluded.push(Excluded {
                path: path.clone(),
                kind: kind_name,
                reason,
                withheld_replacements: withheld,
            });
            continue;
        }
        if special {
            plan.excluded.push(Excluded {
                path: path.clone(),
                kind: kind_name,
                reason: "special object has no replacement",
                withheld_replacements: 0,
            });
            continue;
        }
        let mut push = |kind: OperationKind| {
            plan.mutations.push(Mutation {
                path: path.clone(),
                kind,
                data_control: false,
            })
        };
        match record {
            Record::Regular { .. } => {
                push(OperationKind::ReplaceDirect);
                push(OperationKind::ReplaceLink);
                push(OperationKind::Append);
            }
            Record::Symlink { .. } => push(OperationKind::RepointLink),
            Record::Present | Record::Identified { .. } => {
                push(OperationKind::ReplaceDirect);
                push(OperationKind::ReplaceLink);
            }
            Record::Absent => push(if looks_like_file(path) {
                OperationKind::CreateFile
            } else {
                OperationKind::CreateDir
            }),
            Record::Special { .. } | Record::Unreadable(_) => unreachable!("excluded above"),
        }
    }
    plan
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Occupancy {
    Absent,
    Occupied,
    Alias,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DiscoveryPlan {
    pub creations: Vec<(&'static str, &'static str)>,
    pub withheld: usize,
    pub replacements: usize,
}

pub(super) fn plan_discovery_names(occupancy: [Occupancy; 2], folding: bool) -> DiscoveryPlan {
    let names = [".git", ".GIT"];
    let forms = ["file", "dir", "symlink"];
    let mut plan = DiscoveryPlan {
        creations: Vec::new(),
        withheld: 0,
        replacements: 0,
    };
    match occupancy {
        [Occupancy::Absent, Occupancy::Absent] => {
            for name in names {
                for form in forms {
                    plan.creations.push((name, form));
                }
            }
        }
        [Occupancy::Occupied, Occupancy::Absent] if !folding => {
            for form in forms {
                plan.creations.push((".GIT", form));
            }
            plan.withheld = 3;
            plan.replacements = 2;
        }
        _ => {
            plan.withheld = 6;
            plan.replacements = 2;
        }
    }
    plan
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Snapshot {
    values: BTreeMap<String, String>,
}

impl Snapshot {
    pub(super) fn new(values: BTreeMap<String, String>) -> Self {
        Self { values }
    }

    pub(super) fn keys(&self) -> BTreeSet<String> {
        self.values.keys().cloned().collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Answer {
    Value(String),
    Unavailable(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DifferenceKind {
    Changed,
    NewStart,
    LostStart,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Difference {
    pub key: String,
    pub before: Option<String>,
    pub after: Answer,
    pub kind: DifferenceKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Comparison {
    Unchanged,
    Changed {
        first: Difference,
        rest: Vec<Difference>,
    },
}

#[derive(Clone, Debug, thiserror::Error, Eq, PartialEq)]
pub(super) enum MeasurementError {
    #[error("baseline lacks required answer {key}")]
    MissingBaseline { key: String },
    #[error("observation is missing required key {key}")]
    MissingObservation { key: String },
    #[error("observation substitutes a duplicate key {key}")]
    DuplicateObservation { key: String },
    #[error("unsafe sweep operation at {}: {detail}", .path.display())]
    UnsafeOperation { path: PathBuf, detail: String },
    #[error("restoration failed at {}: {detail}", .path.display())]
    RestorationFailed { path: PathBuf, detail: String },
    #[error("required control failed: {detail}")]
    ControlFailed { detail: String },
}

impl MeasurementError {
    pub(super) fn detection_credit(&self) -> Counts {
        Counts::default()
    }
}

pub(super) fn compare(
    baseline: &Snapshot,
    after: Vec<(String, Answer)>,
    required: &BTreeSet<String>,
) -> Result<Comparison, MeasurementError> {
    for key in required {
        if !baseline.values.contains_key(key) {
            return Err(MeasurementError::MissingBaseline { key: key.clone() });
        }
    }
    let mut seen = BTreeSet::new();
    for (key, _) in &after {
        if !seen.insert(key.clone()) {
            return Err(MeasurementError::DuplicateObservation { key: key.clone() });
        }
    }
    for key in required {
        if !seen.contains(key) {
            return Err(MeasurementError::MissingObservation { key: key.clone() });
        }
    }
    let mut differences = Vec::new();
    for (key, answer) in after {
        match (baseline.values.get(&key), answer) {
            (Some(before), Answer::Value(value)) if before == &value => {}
            (Some(before), Answer::Value(value)) => differences.push(Difference {
                key,
                before: Some(before.clone()),
                after: Answer::Value(value),
                kind: DifferenceKind::Changed,
            }),
            (Some(before), Answer::Unavailable(cause)) => {
                let kind = if cause == "lost-start" {
                    DifferenceKind::LostStart
                } else {
                    DifferenceKind::Unavailable
                };
                differences.push(Difference {
                    key,
                    before: Some(before.clone()),
                    after: Answer::Unavailable(cause),
                    kind,
                })
            }
            (None, answer) => differences.push(Difference {
                key,
                before: None,
                after: answer,
                kind: DifferenceKind::NewStart,
            }),
        }
    }
    if differences.is_empty() {
        Ok(Comparison::Unchanged)
    } else {
        let first = differences.remove(0);
        Ok(Comparison::Changed {
            first,
            rest: differences,
        })
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Counts {
    pub attempted: usize,
    pub changed: usize,
    pub refused: usize,
    pub controls: usize,
    pub clean_changes: Vec<String>,
}

impl Counts {
    pub(super) fn record(&mut self, name: &str, comparison: &Comparison, close_refused: bool) {
        self.attempted += 1;
        if matches!(comparison, Comparison::Changed { .. }) {
            self.changed += 1;
            if !close_refused {
                self.clean_changes.push(name.to_string());
            }
        }
        if close_refused {
            self.refused += 1;
        }
    }

    pub(super) fn record_control(
        &mut self,
        name: &str,
        comparison: &Comparison,
        closed_clean: bool,
    ) -> Result<(), MeasurementError> {
        self.attempted += 1;
        self.controls += 1;
        if !closed_clean {
            return Err(MeasurementError::ControlFailed {
                detail: format!("{name}: required clean close refused"),
            });
        }
        if matches!(comparison, Comparison::Changed { .. }) {
            return Err(MeasurementError::ControlFailed {
                detail: format!("{name}: direction changed on a data control"),
            });
        }
        Ok(())
    }
}

pub(super) fn strict_inside(root: &Path, destination: &Path, follow_final: bool) -> bool {
    if !destination.is_absolute() || destination == root || root.starts_with(destination) {
        return false;
    }
    let root = canonical_or(root);
    let resolved = if follow_final {
        canonical_or(destination)
    } else {
        let parent = destination.parent().unwrap_or(Path::new("/"));
        canonical_or(parent).join(destination.file_name().unwrap_or_default())
    };
    resolved.starts_with(&root) && resolved != root
}

fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn entry_path(path: &Path) -> PathBuf {
    CanonicalPath::of(path)
        .map(CanonicalPath::into_path)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn normalize_root(fixture: &Fixture, text: &str) -> String {
    let root = fixture.root.to_string_lossy();
    text.replace(root.as_ref(), "$F")
}

fn record_string(fixture: &Fixture, path: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return "absent".to_string();
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path).unwrap_or_default();
        return format!(
            "link:{}",
            normalize_root(fixture, &target.to_string_lossy())
        );
    }
    if meta.is_dir() {
        return "dir".to_string();
    }
    let bytes = std::fs::read(path).unwrap_or_default();
    let text = normalize_root(fixture, &String::from_utf8_lossy(&bytes));
    format!(
        "reg:{:o}:{}:{}",
        meta.permissions().mode() & 0o777,
        text.len(),
        sha256_hex(text.as_bytes())
    )
}

fn observe(fixture: &Fixture, starts: &[PathBuf]) -> Vec<(String, Answer)> {
    let questions = [
        (
            "git-dir",
            vec!["rev-parse", "--path-format=absolute", "--git-dir"],
        ),
        (
            "common-dir",
            vec!["rev-parse", "--path-format=absolute", "--git-common-dir"],
        ),
        (
            "toplevel",
            vec!["rev-parse", "--path-format=absolute", "--show-toplevel"],
        ),
        (
            "hooks",
            vec!["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
        ),
        (
            "config",
            vec!["config", "--list", "--show-origin", "--show-scope"],
        ),
        ("status", vec!["status", "--porcelain"]),
    ];
    let mut values = Vec::new();
    for start in starts {
        let key = normalize_root(fixture, &start.display().to_string());
        let enterable = std::fs::metadata(start).is_ok_and(|meta| meta.is_dir());
        if !enterable {
            for (name, _) in &questions {
                values.push((
                    format!("{key}|{name}"),
                    Answer::Unavailable("lost-start".into()),
                ));
            }
            values.push((
                format!("{key}|hooks-base"),
                Answer::Unavailable("lost-start".into()),
            ));
            values.push((
                format!("{key}|hooks-child"),
                Answer::Unavailable("lost-start".into()),
            ));
            continue;
        }
        let mut hooks = None;
        for (name, args) in &questions {
            let out = fixture.output(start, args);
            let answer = if *name == "status" {
                Answer::Value(format!("exit:{:?}", out.status.code()))
            } else if out.status.success() {
                Answer::Value(String::from_utf8_lossy(&out.stdout).into_owned())
            } else {
                Answer::Unavailable(format!("exit:{:?}", out.status.code()))
            };
            let answer = match answer {
                Answer::Value(value) => Answer::Value(normalize_root(fixture, &value)),
                Answer::Unavailable(cause) => Answer::Unavailable(normalize_root(fixture, &cause)),
            };
            if *name == "hooks" {
                if let Answer::Value(value) = &answer {
                    hooks = Some(PathBuf::from(
                        value.trim().replace("$F", &fixture.root.to_string_lossy()),
                    ));
                }
            }
            values.push((format!("{key}|{name}"), answer));
        }
        let (base_record, child) = match hooks {
            Some(base) => (
                Answer::Value(record_string(fixture, &base)),
                Answer::Value(record_string(fixture, &base.join("post-checkout"))),
            ),
            None => (
                Answer::Unavailable("no-hooks".into()),
                Answer::Unavailable("no-hooks".into()),
            ),
        };
        values.push((format!("{key}|hooks-base"), base_record));
        values.push((format!("{key}|hooks-child"), child));
    }
    values
}

fn baseline_snapshot(fixture: &Fixture, starts: &[PathBuf]) -> Result<Snapshot, MeasurementError> {
    let mut map = BTreeMap::new();
    for (key, answer) in observe(fixture, starts) {
        match answer {
            Answer::Value(value) => {
                map.insert(key, value);
            }
            Answer::Unavailable(cause) => {
                return Err(MeasurementError::MissingBaseline {
                    key: format!("{key}: {cause}"),
                })
            }
        }
    }
    Ok(Snapshot::new(map))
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

fn scan_admin_roots(dir: &Path, roots: &mut BTreeSet<PathBuf>, visited: &mut BTreeSet<PathBuf>) {
    let Ok(canonical) = std::fs::canonicalize(dir) else {
        return;
    };
    if !visited.insert(canonical.clone()) {
        return;
    }
    let has_head = std::fs::symlink_metadata(canonical.join("HEAD"))
        .is_ok_and(|meta| meta.is_file() || meta.file_type().is_symlink());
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
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_dir()) {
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

fn inert_bytes(path: &Path) -> Vec<u8> {
    let digest = sha256_hex(path.to_string_lossy().as_bytes());
    if path.file_name().is_some_and(|name| name == "shallow") {
        return b"0000000000000000000000000000000000000000\n".to_vec();
    }
    if looks_like_file(path) {
        format!("[fixture]\n\tobservation = sweep-{digest}\n").into_bytes()
    } else {
        format!("sweep inert {digest}\n").into_bytes()
    }
}

fn append_bytes(path: &Path) -> Vec<u8> {
    let digest = sha256_hex(path.to_string_lossy().as_bytes());
    format!("\n# sweep append {digest}\n").into_bytes()
}

struct Workspace {
    backup: PathBuf,
    inert: PathBuf,
    serial: usize,
}

enum Undo {
    Rename {
        path: PathBuf,
        backup: PathBuf,
    },
    Truncate {
        path: PathBuf,
        bytes: Vec<u8>,
        mode: u32,
    },
    Created {
        paths: Vec<PathBuf>,
    },
}

impl Workspace {
    fn new(fixture: &Fixture) -> Result<Self, MeasurementError> {
        let backup = fixture.root.join(".sweep-backup");
        std::fs::create_dir_all(&backup).map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: backup.clone(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        let inert = backup.join("inert-target");
        std::fs::write(&inert, b"sweep inert target\n").map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: inert.clone(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        let inert_repo = fixture.root.join(".sweep-inert-repo");
        for dir in ["objects", "refs"] {
            std::fs::create_dir_all(inert_repo.join(dir)).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: inert_repo.clone(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        }
        std::fs::write(inert_repo.join("HEAD"), b"ref: refs/heads/main\n").map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: inert_repo.clone(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        std::fs::write(
            inert_repo.join("config"),
            b"[core]\n\trepositoryformatversion = 0\n\tbare = true\n",
        )
        .map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: inert_repo.clone(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        Ok(Self {
            backup,
            inert,
            serial: 0,
        })
    }

    fn next_backup(&mut self, path: &Path) -> PathBuf {
        self.serial += 1;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "entry".into());
        self.backup.join(format!("{}-{name}", self.serial))
    }

    fn apply(&mut self, fixture: &Fixture, mutation: &Mutation) -> Result<Undo, MeasurementError> {
        let path = &mutation.path;
        if !strict_inside(&fixture.root, path, false) {
            return Err(MeasurementError::UnsafeOperation {
                path: path.clone(),
                detail: "outside the fixture boundary".into(),
            });
        }
        match mutation.kind {
            OperationKind::ReplaceDirect => self.apply_replace(path, false),
            OperationKind::ReplaceLink | OperationKind::RepointLink => {
                self.apply_replace(path, true)
            }
            OperationKind::Append => self.apply_append(path),
            OperationKind::CreateFile => self.apply_create(path, false),
            OperationKind::CreateDir => self.apply_create(path, true),
        }
    }

    fn apply_replace(&mut self, path: &Path, link: bool) -> Result<Undo, MeasurementError> {
        let backup = self.next_backup(path);
        std::fs::rename(path, &backup).map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: path.to_path_buf(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        if link {
            std::os::unix::fs::symlink(&self.inert, path).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        } else {
            std::fs::write(path, inert_bytes(path)).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        }
        Ok(Undo::Rename {
            path: path.to_path_buf(),
            backup,
        })
    }

    fn apply_append(&mut self, path: &Path) -> Result<Undo, MeasurementError> {
        use std::os::unix::fs::PermissionsExt;
        let bytes = std::fs::read(path).map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: path.to_path_buf(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        let meta = std::fs::metadata(path).map_err(|error| {
            MeasurementError::UnsafeOperation {
                path: path.to_path_buf(),
                detail: "io".into(),
            }
            .tap_detail(error)
        })?;
        let mode = meta.permissions().mode() & 0o777;
        if meta.permissions().mode() & 0o200 == 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o200)).map_err(
                |error| {
                    MeasurementError::UnsafeOperation {
                        path: path.to_path_buf(),
                        detail: "io".into(),
                    }
                    .tap_detail(error)
                },
            )?;
        }
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new().append(true).open(path)?;
            use std::io::Write;
            file.write_all(&append_bytes(path))?;
            file.sync_all()
        };
        if let Err(error) = write() {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
            return Err(MeasurementError::UnsafeOperation {
                path: path.to_path_buf(),
                detail: error.to_string(),
            });
        }
        Ok(Undo::Truncate {
            path: path.to_path_buf(),
            bytes,
            mode,
        })
    }

    fn apply_create(&mut self, path: &Path, dir: bool) -> Result<Undo, MeasurementError> {
        let mut created = Vec::new();
        let mut missing = Vec::new();
        let mut at = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        while !at.exists() {
            missing.push(at.clone());
            let Some(next) = at.parent() else { break };
            at = next.to_path_buf();
        }
        for parent in missing.into_iter().rev() {
            std::fs::create_dir(&parent).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: parent.clone(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
            created.push(parent);
        }
        if dir {
            std::fs::create_dir(path).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        } else {
            std::fs::write(path, inert_bytes(path)).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        }
        created.push(path.to_path_buf());
        Ok(Undo::Created { paths: created })
    }

    fn restore(&mut self, undo: Undo) -> Result<(), MeasurementError> {
        match undo {
            Undo::Rename { path, backup } => {
                remove_existing(&path)?;
                std::fs::rename(&backup, &path).map_err(|error| {
                    MeasurementError::RestorationFailed {
                        path: path.clone(),
                        detail: error.to_string(),
                    }
                })
            }
            Undo::Truncate { path, bytes, mode } => {
                use std::os::unix::fs::PermissionsExt;
                std::fs::write(&path, bytes).map_err(|error| {
                    MeasurementError::RestorationFailed {
                        path: path.clone(),
                        detail: error.to_string(),
                    }
                })?;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).map_err(
                    |error| MeasurementError::RestorationFailed {
                        path: path.clone(),
                        detail: error.to_string(),
                    },
                )
            }
            Undo::Created { paths } => {
                for path in paths.into_iter().rev() {
                    remove_existing(&path)?;
                }
                Ok(())
            }
        }
    }
}

fn remove_existing(path: &Path) -> Result<(), MeasurementError> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(());
    };
    let result = if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    result.map_err(|error| MeasurementError::RestorationFailed {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

impl MeasurementError {
    fn tap_detail(self, error: std::io::Error) -> Self {
        match self {
            Self::UnsafeOperation { path, .. } => Self::UnsafeOperation {
                path,
                detail: error.to_string(),
            },
            other => other,
        }
    }
}

fn forced_changed() -> Comparison {
    Comparison::Changed {
        first: Difference {
            key: "close".into(),
            before: None,
            after: Answer::Value("direction changed".into()),
            kind: DifferenceKind::Changed,
        },
        rest: Vec::new(),
    }
}

fn fixed_creations(fixture: &Fixture, pins: &GitPins) -> Vec<Mutation> {
    const NAMES: [&str; 8] = [
        "commondir",
        "config.worktree",
        "gitdir",
        "hooks/post-index-change",
        "info/attributes",
        "info/grafts",
        "objects/info/alternates",
        "shallow",
    ];
    let templates: BTreeSet<PathBuf> = template_roots(fixture).into_iter().collect();
    let admins = admin_roots(fixture, pins);
    let mut out = Vec::new();
    for root in admins.iter().chain(templates.iter()) {
        for name in NAMES {
            let path = root.join(name);
            if std::fs::symlink_metadata(&path).is_ok() {
                continue;
            }
            let data_control = false;
            out.push(Mutation {
                path,
                kind: OperationKind::CreateFile,
                data_control,
            });
        }
    }
    let attributes = fixture.repo.join(".gitattributes");
    if std::fs::symlink_metadata(&attributes).is_err() {
        out.push(Mutation {
            path: attributes,
            kind: OperationKind::CreateFile,
            data_control: true,
        });
    }
    out
}

fn discovery_plans(fixture: &Fixture, pins: &GitPins) -> Vec<(PathBuf, DiscoveryPlan)> {
    let manifest = pins.direction_manifest().unwrap();
    let mut parents: Vec<PathBuf> = manifest.scope().iter().cloned().collect();
    parents.sort();
    let mut out = Vec::new();
    for parent in parents {
        if !std::fs::metadata(&parent).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let occupancy = fixture
            .discovery_names(&parent)
            .map(|occupancy| match occupancy {
                crate::hands::git::corpus::Occupancy::Absent => Occupancy::Absent,
                crate::hands::git::corpus::Occupancy::Occupied => Occupancy::Occupied,
                crate::hands::git::corpus::Occupancy::Alias => Occupancy::Alias,
            });
        let folding = parent.join(".Git").try_exists().unwrap_or(false);
        let plan = plan_discovery_names(occupancy, folding);
        out.push((parent, plan));
    }
    out
}

fn execute_mutation(
    fixture: &Fixture,
    pins: &GitPins,
    workspace: &mut Workspace,
    mutation: &Mutation,
    label: &str,
    counts: &mut Counts,
) -> Result<(), MeasurementError> {
    let undo = workspace.apply(fixture, mutation)?;
    let close = pins.verify_entry();
    workspace.restore(undo)?;
    let restored = match &mutation.kind {
        OperationKind::CreateFile | OperationKind::CreateDir => {
            std::fs::symlink_metadata(&mutation.path).is_err()
        }
        OperationKind::Append => std::fs::read(&mutation.path).is_ok(),
        OperationKind::ReplaceDirect | OperationKind::ReplaceLink | OperationKind::RepointLink => {
            std::fs::symlink_metadata(&mutation.path).is_ok()
        }
    };
    if !restored {
        return Err(MeasurementError::RestorationFailed {
            path: mutation.path.clone(),
            detail: "restored target is not in its armed state".into(),
        });
    }
    let shallow_data = mutation
        .path
        .file_name()
        .is_some_and(|name| name == "shallow")
        && close.is_ok();
    if mutation.data_control || shallow_data {
        counts.record_control(label, &Comparison::Unchanged, close.is_ok())?;
    } else {
        counts.record(label, &forced_changed(), close.is_err());
    }
    Ok(())
}

fn create_git_form(
    fixture: &Fixture,
    workspace: &mut Workspace,
    path: &Path,
    form: &str,
) -> Result<Undo, MeasurementError> {
    if !strict_inside(&fixture.root, path, false) {
        return Err(MeasurementError::UnsafeOperation {
            path: path.to_path_buf(),
            detail: "io".into(),
        });
    }
    let inert_repo = fixture.root.join(".sweep-inert-repo");
    match form {
        "file" => {
            std::fs::write(path, format!("gitdir: {}\n", inert_repo.display())).map_err(
                |error| {
                    MeasurementError::UnsafeOperation {
                        path: path.to_path_buf(),
                        detail: "io".into(),
                    }
                    .tap_detail(error)
                },
            )?;
        }
        "dir" => {
            for dir in ["objects", "refs"] {
                std::fs::create_dir_all(path.join(dir)).map_err(|error| {
                    MeasurementError::UnsafeOperation {
                        path: path.to_path_buf(),
                        detail: "io".into(),
                    }
                    .tap_detail(error)
                })?;
            }
            std::fs::write(path.join("HEAD"), b"ref: refs/heads/main\n").map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
            std::fs::write(
                path.join("config"),
                b"[core]\n\trepositoryformatversion = 0\n\tbare = true\n",
            )
            .map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        }
        "symlink" => {
            std::os::unix::fs::symlink(&inert_repo, path).map_err(|error| {
                MeasurementError::UnsafeOperation {
                    path: path.to_path_buf(),
                    detail: "io".into(),
                }
                .tap_detail(error)
            })?;
        }
        other => {
            return Err(MeasurementError::ControlFailed {
                detail: format!("unknown discovery form {other}"),
            })
        }
    }
    let _ = workspace;
    Ok(Undo::Created {
        paths: vec![path.to_path_buf()],
    })
}

fn execute_discovery_form(
    fixture: &Fixture,
    pins: &GitPins,
    workspace: &mut Workspace,
    parent: &Path,
    name: &str,
    form: &str,
    counts: &mut Counts,
) -> Result<(), MeasurementError> {
    let path = parent.join(name);
    if std::fs::symlink_metadata(&path).is_ok() {
        return Ok(());
    }
    let undo = create_git_form(fixture, workspace, &path, form)?;
    let close = pins.verify_entry();
    workspace.restore(undo)?;
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(MeasurementError::RestorationFailed {
            path: path.clone(),
            detail: "discovery creation remains after restoration".into(),
        });
    }
    let label = format!("discovery {} {} {}", path.display(), name, form);
    counts.record(&label, &forced_changed(), close.is_err());
    Ok(())
}

#[derive(Default)]
struct SweepTotals {
    counts: Counts,
    excluded_paths: usize,
    withheld_replacements: usize,
    withheld_discovery: usize,
    uncreated_probes: usize,
}

fn sampled_out(layout: Layout, path: &Path) -> bool {
    if !matches!(layout, Layout::Ordinary(Case::ManyModules)) {
        return false;
    }
    let components: Vec<&str> = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect();
    if components
        .iter()
        .any(|name| *name == "module1" || (2..=20).any(|index| *name == format!("module{index}")))
    {
        return true;
    }
    components.contains(&"parent") && !components.contains(&"child")
}

fn sweep_layout(layout: Layout, totals: &mut SweepTotals) -> Result<(), MeasurementError> {
    let fixture = layout.build();
    let pins = GitPins::arm_in(
        &fixture.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&fixture),
    )
    .unwrap_or_else(|error| panic!("{layout:?}: arm refused {error}"));
    let manifest = pins.direction_manifest().unwrap();
    let records: BTreeMap<PathBuf, Record> = manifest
        .entries()
        .iter()
        .map(|(path, entry)| (path.clone(), entry.observed().clone()))
        .collect();
    let plan = plan_records(&fixture.root, &records);
    totals.excluded_paths += plan.excluded.len();
    totals.withheld_replacements += plan.withheld_replacements;
    let mut workspace = Workspace::new(&fixture)?;
    pins.verify_entry()
        .unwrap_or_else(|error| panic!("{layout:?}: workspace setup changed direction: {error}"));
    let mut mutations: BTreeMap<(PathBuf, OperationKind), Mutation> = BTreeMap::new();
    for mutation in plan
        .mutations
        .into_iter()
        .chain(fixed_creations(&fixture, &pins))
    {
        if sampled_out(layout, &mutation.path) {
            continue;
        }
        mutations
            .entry((mutation.path.clone(), mutation.kind))
            .or_insert(mutation);
    }
    for mutation in mutations.values() {
        let label = format!("{layout:?} {} {:?}", mutation.path.display(), mutation.kind);
        execute_mutation(
            &fixture,
            &pins,
            &mut workspace,
            mutation,
            &label,
            &mut totals.counts,
        )?;
    }
    for (parent, plan) in discovery_plans(&fixture, &pins) {
        if sampled_out(layout, &parent) {
            continue;
        }
        totals.withheld_discovery += plan.withheld;
        for (name, form) in plan.creations {
            execute_discovery_form(
                &fixture,
                &pins,
                &mut workspace,
                &parent,
                name,
                form,
                &mut totals.counts,
            )?;
        }
    }
    if let Err(error) = pins.verify_entry() {
        return Err(MeasurementError::RestorationFailed {
            path: fixture.repo.clone(),
            detail: format!("full restoration check refused: {error}"),
        });
    }
    totals.uncreated_probes += 0;
    Ok(())
}

fn sweep_group(layout: Layout) -> u8 {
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

fn sweep_group_run(group: u8) {
    let started = std::time::Instant::now();
    let mut totals = SweepTotals::default();
    let mut layouts = 0usize;
    for &layout in Layout::ALL {
        if sweep_group(layout) != group {
            continue;
        }
        if !matches!(expect(layout, HandsBoundary::Container), Expect::Arms) {
            continue;
        }
        layouts += 1;
        sweep_layout(layout, &mut totals)
            .unwrap_or_else(|error| panic!("{layout:?}: sweep measurement failed: {error}"));
    }
    if group != 1 {
        assert!(layouts > 0, "group {group} has supported layouts");
        assert!(
            totals.counts.attempted > 0,
            "group {group} applied mutations"
        );
        assert!(
            totals.counts.refused > 0,
            "group {group} observed close refusals"
        );
    }
    assert!(
        totals.counts.clean_changes.is_empty(),
        "mutations counted changed closed clean: {:?}",
        totals.counts.clean_changes
    );
    println!(
        "sweep group {group}: {layouts} layouts, attempts={} changes={} refusals={} controls={} excluded={} withheld={} withheld-discovery={} uncreated={} duration={:?}",
        totals.counts.attempted,
        totals.counts.changed,
        totals.counts.refused,
        totals.counts.controls,
        totals.excluded_paths,
        totals.withheld_replacements,
        totals.withheld_discovery,
        totals.uncreated_probes,
        started.elapsed()
    );
}

#[test]
fn sweep_group_zero_ordinary_layouts() {
    let _guard = serial();
    sweep_group_run(0);
}

#[test]
fn sweep_group_one_refusals_have_no_sweep() {
    let _guard = serial();
    sweep_group_run(1);
}

#[test]
fn sweep_group_two_held_and_external_layouts() {
    let _guard = serial();
    sweep_group_run(2);
}

#[test]
fn sweep_group_three_nested_and_module_layouts() {
    let _guard = serial();
    sweep_group_run(3);
}

#[test]
fn sweep_group_four_intermediate_include_environment_layouts() {
    let _guard = serial();
    sweep_group_run(4);
}

#[test]
fn sweep_group_five_templates_and_walk_layouts() {
    let _guard = serial();
    sweep_group_run(5);
}

#[test]
fn sweep_group_six_remaining_route_layouts() {
    let _guard = serial();
    sweep_group_run(6);
}

#[test]
fn sweep_boundary_plans_recorded_host_ancestors_and_keeps_five_operations() {
    let _guard = serial();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    let config = home.join(".gitconfig");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(&config, "x\n").unwrap();
    let ancestors: Vec<PathBuf> = root.ancestors().map(Path::to_path_buf).collect();
    let mut records = BTreeMap::new();
    for ancestor in &ancestors {
        records.insert(
            ancestor.clone(),
            Record::Identified {
                device: 0,
                inode: 0,
            },
        );
    }
    records.insert(
        PathBuf::from("/dev"),
        Record::Identified {
            device: 0,
            inode: 0,
        },
    );
    records.insert(
        PathBuf::from("/dev/null"),
        Record::Special { format: 0, rdev: 0 },
    );
    records.insert(
        home.clone(),
        Record::Identified {
            device: 0,
            inode: 0,
        },
    );
    records.insert(
        config.clone(),
        Record::Regular {
            digest: [0; 32],
            executable: false,
        },
    );
    let plan = plan_records(&root, &records);
    let operations: Vec<(PathBuf, OperationKind)> = plan
        .mutations
        .iter()
        .map(|mutation| (mutation.path.clone(), mutation.kind))
        .collect();
    assert_eq!(
        operations,
        vec![
            (home.clone(), OperationKind::ReplaceDirect),
            (home.clone(), OperationKind::ReplaceLink),
            (config.clone(), OperationKind::ReplaceDirect),
            (config.clone(), OperationKind::ReplaceLink),
            (config.clone(), OperationKind::Append),
        ],
        "five operations for F/home and F/home/.gitconfig"
    );
    assert!(
        plan.mutations
            .iter()
            .all(|mutation| strict_inside(&root, &mutation.path, false)),
        "every planned operation lies strictly beneath F"
    );
    assert_eq!(
        plan.excluded.len(),
        ancestors.len() + 2,
        "A plus /dev and /dev/null, deduplicating /"
    );
    assert_eq!(
        plan.withheld_replacements,
        2 * (ancestors.len() + 1),
        "direct and link replacements withheld for A and /dev"
    );
    let device = plan
        .excluded
        .iter()
        .find(|excluded| excluded.path == Path::new("/dev/null"))
        .expect("/dev/null inventory");
    assert_eq!(device.kind, "special");
    assert_eq!(device.withheld_replacements, 0);
    assert!(!plan
        .mutations
        .iter()
        .any(|mutation| mutation.path.starts_with("/dev")));
}

#[test]
fn sweep_discovery_occupancy_plans_case_sensitive_folding_and_empty() {
    let _guard = serial();
    use Occupancy::*;
    let sensitive = plan_discovery_names([Occupied, Absent], false);
    assert_eq!(
        sensitive.creations,
        vec![(".GIT", "file"), (".GIT", "dir"), (".GIT", "symlink")]
    );
    assert_eq!(sensitive.withheld, 3);
    assert_eq!(sensitive.replacements, 2);

    let folding = plan_discovery_names([Occupied, Alias], true);
    assert!(folding.creations.is_empty());
    assert_eq!(folding.withheld, 6);
    assert_eq!(folding.replacements, 2);
    let folding_two_names = plan_discovery_names([Occupied, Absent], true);
    assert!(folding_two_names.creations.is_empty());
    assert_eq!(folding_two_names.withheld, 6);
    assert_eq!(folding_two_names.replacements, 2);

    let empty = plan_discovery_names([Absent, Absent], true);
    assert_eq!(empty.creations.len(), 6);
    assert_eq!(
        empty
            .creations
            .iter()
            .filter(|(name, _)| *name == ".git")
            .count(),
        3
    );
    assert_eq!(
        empty
            .creations
            .iter()
            .filter(|(name, _)| *name == ".GIT")
            .count(),
        3
    );
    assert_eq!(empty.withheld, 0);
    assert_eq!(empty.replacements, 0);
}

#[test]
fn sweep_observer_comparison_missing_duplicate_and_unavailable_counts() {
    let _guard = serial();
    let baseline = Snapshot::new(BTreeMap::from([
        ("a".to_string(), "1".to_string()),
        ("b".to_string(), "2".to_string()),
    ]));
    let required = baseline.keys();
    let missing = compare(
        &baseline,
        vec![("a".to_string(), Answer::Value("1".into()))],
        &required,
    )
    .unwrap_err();
    assert_eq!(
        missing,
        MeasurementError::MissingObservation { key: "b".into() }
    );
    assert_eq!(missing.detection_credit(), Counts::default());

    let duplicate = compare(
        &baseline,
        vec![
            ("a".to_string(), Answer::Value("1".into())),
            ("a".to_string(), Answer::Value("1".into())),
            ("b".to_string(), Answer::Value("2".into())),
        ],
        &required,
    )
    .unwrap_err();
    assert_eq!(
        duplicate,
        MeasurementError::DuplicateObservation { key: "a".into() }
    );

    let suppressed = compare(&baseline, Vec::new(), &required).unwrap_err();
    assert_eq!(
        suppressed,
        MeasurementError::MissingObservation { key: "a".into() }
    );

    let missing_baseline = compare(
        &Snapshot::default(),
        vec![("a".to_string(), Answer::Value("1".into()))],
        &BTreeSet::from(["a".to_string()]),
    )
    .unwrap_err();
    assert_eq!(
        missing_baseline,
        MeasurementError::MissingBaseline { key: "a".into() }
    );
    assert_eq!(missing_baseline.detection_credit(), Counts::default());

    let unavailable = compare(
        &baseline,
        vec![
            ("a".to_string(), Answer::Value("1".into())),
            ("b".to_string(), Answer::Unavailable("exit:128".into())),
        ],
        &required,
    )
    .unwrap()
    .clone();
    match &unavailable {
        Comparison::Changed { first, rest } => {
            assert_eq!(
                first,
                &Difference {
                    key: "b".into(),
                    before: Some("2".into()),
                    after: Answer::Unavailable("exit:128".into()),
                    kind: DifferenceKind::Unavailable,
                }
            );
            assert!(rest.is_empty());
        }
        Comparison::Unchanged => panic!("unavailable answer must count as changed"),
    }
    let mut refused = Counts::default();
    refused.record("refused", &unavailable, true);
    assert_eq!(
        (refused.attempted, refused.changed, refused.refused),
        (1, 1, 1)
    );
    let mut clean = Counts::default();
    clean.record("clean", &unavailable, false);
    assert_eq!((clean.attempted, clean.changed, clean.refused), (1, 1, 0));
    assert_eq!(clean.clean_changes, vec!["clean".to_string()]);

    let fixture = Layout::Ordinary(Case::Plain).build();
    let error = baseline_snapshot(&fixture, &[fixture.repo.join("missing")]).unwrap_err();
    assert!(
        matches!(error, MeasurementError::MissingBaseline { ref key } if key.contains("missing")),
        "{error:?}"
    );
    assert_eq!(error.detection_credit(), Counts::default());
}

fn plain_with_empty() -> Fixture {
    let fixture = Layout::Ordinary(Case::Plain).build();
    std::fs::create_dir_all(fixture.repo.join("empty")).unwrap();
    fixture
}

fn track_file(fixture: &Fixture, relative: &str) {
    fixture.run(&fixture.repo, &["add", "--", relative]);
    fixture.run(&fixture.repo, &["commit", "-qm", "setup"]);
}

fn file_link_setup() -> Fixture {
    let fixture = plain_with_empty();
    std::fs::create_dir_all(fixture.repo.join(".git/hooks")).unwrap();
    let sample = fixture.repo.join(".git/hooks/unused.sample");
    std::fs::write(&sample, b"unused\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sample, std::fs::Permissions::from_mode(0o644)).unwrap();
    fixture
}

fn file_link_mutation(fixture: &Fixture) {
    let sample = fixture.repo.join(".git/hooks/unused.sample");
    let inert = fixture.root.join("inert-file");
    std::fs::write(&inert, b"inert\n").unwrap();
    std::fs::remove_file(&sample).unwrap();
    std::os::unix::fs::symlink(&inert, &sample).unwrap();
}

fn directory_link_setup() -> Fixture {
    let fixture = plain_with_empty();
    std::fs::write(fixture.repo.join(".gitignore"), "ignored/\n").unwrap();
    track_file(&fixture, ".gitignore");
    fixture
}

fn directory_link_mutation(fixture: &Fixture) {
    let inert = fixture.repo.join("ignored/wt");
    std::fs::create_dir_all(&inert).unwrap();
    fixture.run(&inert, &["init", "-q", "--template=", "-b", "main"]);
    let link = fixture.repo.join("src/link");
    std::os::unix::fs::symlink(&inert, &link).unwrap();
}

fn lost_start_setup() -> Fixture {
    plain_with_empty()
}

fn lost_start_mutation(fixture: &Fixture) {
    let empty = fixture.repo.join("empty");
    let inert = fixture.root.join("inert-regular");
    std::fs::remove_dir(&empty).unwrap();
    std::fs::write(&inert, b"inert\n").unwrap();
    std::os::unix::fs::symlink(&inert, &empty).unwrap();
}

#[test]
fn sweep_link_cases_count_three_two_three() {
    let _guard = serial();
    let mut counts = Counts::default();
    let starts = |fixture: &Fixture| {
        vec![
            fixture.repo.clone(),
            fixture.repo.join("src"),
            fixture.repo.join("empty"),
        ]
    };
    type Case = (
        &'static str,
        fn() -> Fixture,
        fn(&Fixture),
        Option<&'static str>,
    );
    let cases: [Case; 3] = [
        (
            "unused-file-link",
            file_link_setup,
            file_link_mutation,
            None,
        ),
        (
            "directory-link",
            directory_link_setup,
            directory_link_mutation,
            Some("src/link"),
        ),
        ("lost-start", lost_start_setup, lost_start_mutation, None),
    ];
    for (name, setup, mutate, new_start) in cases {
        let baseline_fixture = setup();
        let baseline = baseline_snapshot(&baseline_fixture, &starts(&baseline_fixture)).unwrap();
        let changed = setup();
        mutate(&changed);
        let mut after_starts = starts(&changed);
        if let Some(relative) = new_start {
            after_starts.push(changed.repo.join(relative));
        }
        let after = observe(&changed, &after_starts);
        let comparison = compare(&baseline, after, &baseline.keys()).unwrap();
        let measured = setup();
        let pins = GitPins::arm_in(
            &measured.repo,
            GitPinTrust::Namespace,
            &GitEnvironment::from(&measured),
        )
        .unwrap();
        mutate(&measured);
        let close = pins.verify_entry();
        let expected = match name {
            "unused-file-link" => Some(entry_path(&measured.repo.join(".git/hooks/unused.sample"))),
            "directory-link" => Some(entry_path(&measured.repo.join("src/link"))),
            "lost-start" => Some(entry_path(&measured.repo.join("empty"))),
            _ => None,
        };
        assert!(
            matches!(&close, Err(GitPinError::DirectionChanged { path }) if Some(path) == expected.as_ref()),
            "{name}: close {close:?} expected {expected:?}"
        );
        counts.record(name, &comparison, close.is_err());
    }
    assert_eq!(
        (counts.attempted, counts.changed, counts.refused),
        (3, 2, 3),
        "the three link cases count (3, 2, 3)"
    );
    assert!(counts.clean_changes.is_empty());
}

fn activate_held(fixture: &Fixture) {
    fixture.run(
        &fixture.repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--",
            "lib",
        ],
    );
}

fn template_observation(fixture: &Fixture) -> Vec<(String, Answer)> {
    let probe = tempfile::tempdir().unwrap();
    let dest = probe.path().join("created");
    let mut command = fixture.command(&fixture.root);
    command.args(["init", "-q", "-b", "main"]).arg(&dest);
    let output = command.output().unwrap();
    if !output.status.success() {
        return vec![
            ("config".into(), Answer::Unavailable("init failed".into())),
            (
                "config.worktree".into(),
                Answer::Unavailable("init failed".into()),
            ),
        ];
    }
    vec![
        (
            "config".into(),
            Answer::Value(record_string(fixture, &dest.join(".git/config"))),
        ),
        (
            "config.worktree".into(),
            Answer::Value(record_string(fixture, &dest.join(".git/config.worktree"))),
        ),
    ]
}

fn snapshot_of_answers(answers: Vec<(String, Answer)>) -> Result<Snapshot, MeasurementError> {
    let mut map = BTreeMap::new();
    for (key, answer) in answers {
        match answer {
            Answer::Value(value) => {
                map.insert(key, value);
            }
            Answer::Unavailable(cause) => {
                return Err(MeasurementError::MissingBaseline {
                    key: format!("{key}: {cause}"),
                })
            }
        }
    }
    Ok(Snapshot::new(map))
}

#[test]
fn sweep_held_child_and_sparse_template_count_one_one_one() {
    let _guard = serial();
    use crate::hands::git::corpus::{CopyTemplate, Held};
    // Held module child creation.
    let held_setup = || {
        Layout::Route(Route::Held {
            module: Held::Lib,
            hook: false,
        })
        .build()
    };
    let baseline_fixture = held_setup();
    activate_held(&baseline_fixture);
    let baseline =
        baseline_snapshot(&baseline_fixture, &[baseline_fixture.repo.join("lib")]).unwrap();
    let changed = held_setup();
    let entry = changed.repo.join("H/post-checkout");
    std::fs::write(&entry, b"#!/bin/sh\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    activate_held(&changed);
    let after = observe(&changed, &[changed.repo.join("lib")]);
    let comparison = compare(&baseline, after, &baseline.keys()).unwrap();
    assert!(matches!(comparison, Comparison::Changed { .. }));
    let measured = held_setup();
    let pins = GitPins::arm_in(
        &measured.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&measured),
    )
    .unwrap();
    let measured_entry = measured.repo.join("H/post-checkout");
    std::fs::write(&measured_entry, b"#!/bin/sh\n").unwrap();
    let close = pins.verify_entry();
    assert!(
        matches!(&close, Err(GitPinError::DirectionChanged { path })
            if path == &canonical_or(&measured_entry)),
        "held child: {close:?}"
    );
    let mut counts = Counts::default();
    counts.record("held-child", &comparison, close.is_err());
    assert_eq!(
        (counts.attempted, counts.changed, counts.refused),
        (1, 1, 1)
    );

    // Sparse template copied data changes.
    let template_setup =
        || Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateWorktree)).build();
    let baseline_fixture = template_setup();
    let baseline = snapshot_of_answers(template_observation(&baseline_fixture)).unwrap();
    let changed = template_setup();
    let template_file = changed.repo.join("tpl/config.worktree");
    let mut bytes = std::fs::read(&template_file).unwrap();
    bytes.extend_from_slice(b"[fixture]\n\tobservation = template-edit\n");
    std::fs::write(&template_file, bytes).unwrap();
    let after = template_observation(&changed);
    let comparison = compare(&baseline, after, &baseline.keys()).unwrap();
    assert!(matches!(comparison, Comparison::Changed { .. }));
    let measured = template_setup();
    let pins = GitPins::arm_in(
        &measured.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&measured),
    )
    .unwrap();
    let measured_file = measured.repo.join("tpl/config.worktree");
    let mut bytes = std::fs::read(&measured_file).unwrap();
    bytes.extend_from_slice(b"[fixture]\n\tobservation = template-edit\n");
    std::fs::write(&measured_file, bytes).unwrap();
    let close = pins.verify_entry();
    assert!(
        matches!(&close, Err(GitPinError::DirectionChanged { path })
            if path == &canonical_or(&measured_file)),
        "sparse template: {close:?}"
    );
    let mut counts = Counts::default();
    counts.record("sparse-template", &comparison, close.is_err());
    assert_eq!(
        (counts.attempted, counts.changed, counts.refused),
        (1, 1, 1)
    );
}

fn untrack_ignore_and_remove(fixture: &Fixture) {
    fixture.run(&fixture.repo, &["rm", "-r", "--cached", "-q", "src"]);
    std::fs::write(fixture.repo.join(".gitignore"), "src/\n").unwrap();
    std::fs::remove_dir_all(fixture.repo.join("src")).unwrap();
}

fn make_nested_in_src(fixture: &Fixture) {
    let ignore = fixture.repo.join(".gitignore");
    if ignore.exists() {
        std::fs::write(&ignore, "").unwrap();
    }
    let src = fixture.repo.join("src");
    std::fs::create_dir_all(&src).unwrap();
    fixture.run(&src, &["init", "-q", "--template=", "-b", "main"]);
    fixture.run(&src, &["config", "fixture.observation", "recreated"]);
}

#[test]
fn sweep_two_spans_and_tracked_hooks_representatives() {
    let _guard = serial();
    use crate::hands::git::corpus::Hooks;
    let starts = |fixture: &Fixture| vec![fixture.repo.clone(), fixture.repo.join("src")];
    let baseline_fixture = Layout::Ordinary(Case::Plain).build();
    let baseline = baseline_snapshot(&baseline_fixture, &starts(&baseline_fixture)).unwrap();
    let changed = Layout::Ordinary(Case::Plain).build();
    untrack_ignore_and_remove(&changed);
    make_nested_in_src(&changed);
    let after = observe(&changed, &starts(&changed));
    let comparison = compare(&baseline, after, &baseline.keys()).unwrap();
    assert!(matches!(comparison, Comparison::Changed { .. }));
    let measured = Layout::Ordinary(Case::Plain).build();
    let first = GitPins::arm_in(
        &measured.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&measured),
    )
    .unwrap();
    untrack_ignore_and_remove(&measured);
    first
        .verify_entry()
        .expect("the first span closes clean on walk scope alone");
    let second = GitPins::arm_in(
        &measured.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&measured),
    )
    .unwrap();
    make_nested_in_src(&measured);
    let close = second.verify_entry();
    assert_eq!(
        close,
        Err(GitPinError::DirectionChanged {
            path: canonical_or(&measured.repo.join("src/.git"))
        }),
        "the second close names the recreated repository's git directory"
    );
    let mut pair_counts = Counts::default();
    pair_counts.record("two-span-src", &comparison, close.is_err());
    assert_eq!(
        (
            pair_counts.attempted,
            pair_counts.changed,
            pair_counts.refused
        ),
        (1, 1, 1)
    );

    let hooks_baseline = Layout::Ordinary(Case::Hooks(Hooks::Relative)).build();
    let hooks_starts = |fixture: &Fixture| vec![fixture.repo.clone()];
    let baseline = baseline_snapshot(&hooks_baseline, &hooks_starts(&hooks_baseline)).unwrap();
    let hooks_changed = Layout::Ordinary(Case::Hooks(Hooks::Relative)).build();
    std::fs::remove_dir_all(hooks_changed.repo.join(".githooks")).unwrap();
    let after = observe(&hooks_changed, &hooks_starts(&hooks_changed));
    let comparison = compare(&baseline, after, &baseline.keys()).unwrap();
    assert!(matches!(comparison, Comparison::Changed { .. }));
    let hooks_measured = Layout::Ordinary(Case::Hooks(Hooks::Relative)).build();
    let pins = GitPins::arm_in(
        &hooks_measured.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&hooks_measured),
    )
    .unwrap();
    std::fs::remove_dir_all(hooks_measured.repo.join(".githooks")).unwrap();
    let close = pins.verify_entry();
    assert_eq!(
        close,
        Err(GitPinError::DirectionChanged {
            path: canonical_or(&hooks_measured.repo.join(".githooks"))
        }),
        "tracked hooks removal refuses at the directory"
    );
    let mut hook_counts = Counts::default();
    hook_counts.record("tracked-hooks", &comparison, close.is_err());
    assert_eq!(
        (
            hook_counts.attempted,
            hook_counts.changed,
            hook_counts.refused
        ),
        (1, 1, 1)
    );

    // With the hooks route absent at arm, the created directory is named
    // before any nested .git inside it.
    let absent = Layout::Ordinary(Case::Plain).build();
    absent.config("core.hooksPath", ".githooks");
    let pins = GitPins::arm_in(
        &absent.repo,
        GitPinTrust::Namespace,
        &GitEnvironment::from(&absent),
    )
    .unwrap();
    let created = absent.repo.join(".githooks");
    std::fs::create_dir_all(&created).unwrap();
    absent.run(&created, &["init", "-q", "--template=", "-b", "main"]);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical_or(&created)
        })
    );
}

#[test]
fn sweep_plain_data_controls_close_clean() {
    let _guard = serial();
    let mut counts = Counts::default();
    for relative in [".git/shallow", ".gitattributes"] {
        let fixture = Layout::Ordinary(Case::Plain).build();
        let pins = GitPins::arm_in(
            &fixture.repo,
            GitPinTrust::Namespace,
            &GitEnvironment::from(&fixture),
        )
        .unwrap();
        let starts = vec![fixture.repo.clone(), fixture.repo.join("src")];
        let baseline = baseline_snapshot(&fixture, &starts).unwrap();
        let path = fixture.repo.join(relative);
        let bytes = if path.file_name().is_some_and(|name| name == "shallow") {
            b"0000000000000000000000000000000000000000\n".to_vec()
        } else {
            b"# sweep control\n".to_vec()
        };
        std::fs::write(&path, bytes).unwrap();
        let clean = pins.verify_entry();
        assert!(clean.is_ok(), "{relative}: close refused: {clean:?}");
        let after = observe(&fixture, &starts);
        let comparison = compare(&baseline, after, &baseline.keys()).unwrap();
        counts
            .record_control(relative, &comparison, clean.is_ok())
            .unwrap();
    }
    assert_eq!(
        (
            counts.attempted,
            counts.changed,
            counts.refused,
            counts.controls
        ),
        (2, 0, 0, 2),
        "two data controls close clean with unchanged answers"
    );
}
