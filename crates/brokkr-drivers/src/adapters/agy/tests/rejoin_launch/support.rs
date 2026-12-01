//! Shared fixtures, fake `agy` harness, and whole-state assertions for the
//! rejoin launch test suite (#1227).

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::{flock, openat, FlockOperation, Mode, OFlags, CWD};
use serde_json::{json, Value};

use super::super::super::rejoin::{REJOIN_BRAIN_DIR, REJOIN_DB_FILE, REJOIN_DIR};
use super::super::super::restore::LOCK_FILE;
use super::super::boxed::boxed_input;
use super::super::*;
use crate::adapter_data::AGY_REJOIN_STANDINGS;
use crate::adapters::{LaunchHold, LaunchPlan, Step};

pub(super) const UNBOXED_SHAPE: &str = AGY_REJOIN_STANDINGS[0].1;
pub(super) const BOXED_SHAPE: &str = AGY_REJOIN_STANDINGS[1].1;

pub(super) const UUID_A: &str = "764607c1-0f06-4973-9fa7-1a1054494a3b";
pub(super) const UUID_B: &str = "e7836a32-679d-4c0a-8a59-5f30096b1719";
pub(super) const UUID_OTHER: &str = "00000000-0000-4000-8000-000000000000";

pub(super) fn conv_dir(operator_home: impl AsRef<Path>, uuid: &str) -> PathBuf {
    operator_home
        .as_ref()
        .join(".local/state/brokkr/agy-conversations")
        .join(uuid)
}

pub(super) fn shape_entry(version: &str, boundary: &str, hands: &str) -> Value {
    json!({
        "status": "supported",
        "identity": { "version": version, "applies_to": version },
        "classes": ["work"],
        "boundaries": [boundary],
        "hands": hands,
        "evidence": {
            "interface": "l2c-01..03",
            "restrictions": "l2c-19..22",
            "root": "l2c-02",
            "accounting": "l2c-01..13"
        }
    })
}

pub(super) fn enabled_assessment_for(
    shape: &str,
    version: &str,
    boundary: &str,
    hands: &str,
) -> Value {
    json!({ shape: shape_entry(version, boundary, hands) })
}

pub(super) fn enabled_assessment(version: &str, boundary: &str, hands: &str) -> Value {
    enabled_assessment_for(UNBOXED_SHAPE, version, boundary, hands)
}

pub(super) fn owned_target_for(operator_home: impl AsRef<Path>, uuid: &str) -> Value {
    let home = operator_home
        .as_ref()
        .join(".local/state/brokkr/agy-conversations");
    json!({
        "provider_id": uuid,
        "persistence_locator": uuid,
        "persistence_home": home,
    })
}

pub(super) fn rejoin_input(world: &World, version: &str, boundary: &str, hands: &str) -> Value {
    rejoin_input_for(world, UUID_A, version, boundary, hands)
}

pub(super) fn rejoin_input_for(
    world: &World,
    offered: &str,
    version: &str,
    boundary: &str,
    hands: &str,
) -> Value {
    let mut input = world.input(None);
    input["boundary"] = json!(boundary);
    input["hands"] = json!(hands);
    input["resume_context"] = json!({
        "assessment": enabled_assessment(version, boundary, hands),
        "declared_transcript_kind": "agy-conversation",
        "declared_root_session_kind": "agy-conversation",
        "originating_harness_version": version,
        "owned_target": owned_target_for(world.operator_home(), offered),
    });
    input
}

pub(super) fn boxed_rejoin_input_for(
    world: &World,
    shape: &str,
    version: &str,
    measured_shape: Option<&str>,
) -> Value {
    let mut input = boxed_input(world);
    input["boundary"] = json!("namespace");
    input["hands"] = json!("boxed");
    input["resume_context"] = json!({
        "assessment": enabled_assessment_for(shape, version, "namespace", "boxed"),
        "declared_transcript_kind": "agy-conversation",
        "declared_root_session_kind": "agy-conversation",
        "originating_harness_version": version,
        "owned_target": owned_target_for(world.operator_home(), UUID_A),
    });
    if let Some(measured) = measured_shape {
        input[crate::native_controls::SERVING_INPUTS]["isolation"]["resume"] =
            json!({ measured: "measured" });
    }
    input
}

pub(super) fn boxed_rejoin_input(world: &World, version: &str, resume_measured: bool) -> Value {
    boxed_rejoin_input_for(
        world,
        BOXED_SHAPE,
        version,
        resume_measured.then_some(BOXED_SHAPE),
    )
}

pub(super) struct FakeAgySpec<'a> {
    pub(super) version: (&'a str, i32),
    pub(super) id: &'a str,
    pub(super) next_db: Option<&'a str>,
    pub(super) next_brain: Option<(&'a str, &'a str)>,
    pub(super) next_transcript: Option<&'a str>,
    pub(super) stdout: &'a str,
    pub(super) raw_stdout: Option<&'a [u8]>,
    pub(super) exit_code: i32,
    pub(super) sleep_after_first: bool,
    pub(super) remove_old_note: bool,
    pub(super) snap_tag: &'a str,
}

impl<'a> FakeAgySpec<'a> {
    pub(super) fn turn(
        id: &'a str,
        stdout: &'a str,
        db: Option<&'a str>,
        brain: (&'a str, &'a str),
    ) -> Self {
        Self {
            version: ("1.5.18", 0),
            id,
            next_db: db,
            next_brain: Some(brain),
            next_transcript: Some("{\"turn\":2}"),
            stdout,
            raw_stdout: None,
            exit_code: 0,
            sleep_after_first: false,
            remove_old_note: false,
            snap_tag: "snap",
        }
    }
}

pub(super) fn fake_agy_actions(
    seat_dir: &Path,
    spec: &FakeAgySpec<'_>,
    stdout_file: &Path,
) -> String {
    let mut out = String::new();
    if spec.remove_old_note {
        out.push_str(&format!(
            "rm -f \"$HOME/.gemini/antigravity-cli/brain/{}/note.txt\"\n",
            spec.id
        ));
    }
    match spec.next_db {
        Some(data) => out.push_str(&format!(
            "mkdir -p \"$HOME/.gemini/antigravity-cli/conversations\"\nprintf '%s' '{data}' > \"$HOME/.gemini/antigravity-cli/conversations/{}.db\"\n",
            spec.id
        )),
        None => out.push_str(&format!(
            "rm -f \"$HOME/.gemini/antigravity-cli/conversations/{}.db\"\n",
            spec.id
        )),
    }
    if let Some((rel, data)) = spec.next_brain {
        out.push_str(&format!(
            "mkdir -p \"$HOME/.gemini/antigravity-cli/brain/{}/$(dirname '{rel}')\"\nprintf '%s' '{data}' > \"$HOME/.gemini/antigravity-cli/brain/{}/{rel}\"\n",
            spec.id, spec.id
        ));
    }
    if let Some(data) = spec.next_transcript {
        out.push_str(&format!(
            "mkdir -p \"$HOME/.gemini/antigravity-cli/brain/{}/.system_generated/logs\"\nprintf '%s\\n' '{data}' > \"$HOME/.gemini/antigravity-cli/brain/{}/.system_generated/logs/transcript.jsonl\"\n",
            spec.id, spec.id
        ));
    }
    if spec.sleep_after_first {
        out.push_str(&format!(
            "cat >/dev/null\nhead -n 1 '{}'\nsleep 5\n: > '{}/after_sleep.marker'\ntail -n +2 '{}'\n",
            stdout_file.display(), seat_dir.display(), stdout_file.display()
        ));
    } else {
        out.push_str(&format!(
            "cat >/dev/null\ncat '{}'\n",
            stdout_file.display()
        ));
    }
    out
}

pub(super) fn write_fake_rejoin_agy(seat_dir: &Path, spec: &FakeAgySpec<'_>) -> PathBuf {
    let stdout_file = seat_dir.join("turn.stdout");
    std::fs::write(
        &stdout_file,
        spec.raw_stdout.unwrap_or(spec.stdout.as_bytes()),
    )
    .unwrap();
    let actions = fake_agy_actions(seat_dir, spec, &stdout_file);
    let (d, id, tag) = (seat_dir.display(), spec.id, spec.snap_tag);
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then printf '%s\\n' '{}'; exit {}; fi\n\
         printf '%s\\n' \"$@\" > '{d}/last.argv'\n\
         for p in \"mcp_config.json:{tag}.mcp\" \"hooks.json:{tag}.hooks\"; do\n\
           s=\"$HOME/.gemini/config/${{p%%:*}}\"; t=\"{d}/${{p##*:}}\"\n\
           if [ -f \"$s\" ]; then cp \"$s\" \"$t\"; else rm -f \"$t\"; fi\n\
         done\n\
         if [ -e \"$HOME/.gemini/antigravity-cli/conversations\" ] || [ -e \"$HOME/.gemini/antigravity-cli/brain\" ]; then : > '{d}/had_restored_dirs.marker'; fi\n\
         for p in \"conversations/{id}.db:restored.db\" \"brain/{id}/note.txt:restored.note\" \"brain/{id}/step2.txt:restored.step2\"; do\n\
           s=\"$HOME/.gemini/antigravity-cli/${{p%%:*}}\"; t=\"{d}/${{p##*:}}\"\n\
           if [ -f \"$s\" ]; then cp \"$s\" \"$t\"; else rm -f \"$t\"; fi\n\
         done\n\
         {actions}exit {}\n",
        spec.version.0, spec.version.1, spec.exit_code
    );
    super::super::super::super::tests::executable(seat_dir, "agy", &script)
}

pub(super) fn read_argv(seat_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(seat_dir.join("last.argv"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

pub(super) fn is_lock_held(conv: &Path) -> bool {
    let fd = openat(
        CWD,
        conv.join(LOCK_FILE),
        OFlags::RDWR | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .expect("lock file must exist");
    match flock(&fd, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {
            let _ = flock(&fd, FlockOperation::Unlock);
            false
        }
        Err(rustix::io::Errno::WOULDBLOCK) => true,
        Err(err) => panic!("unexpected flock errno: {err:?}"),
    }
}

pub(super) fn assert_lock_free(conv: &Path) {
    assert!(!is_lock_held(conv), "conversation lock must be free");
}

pub(super) fn seed_kept(
    operator_home: impl AsRef<Path>,
    uuid: &str,
    db: &[u8],
    files: &[(&str, &[u8])],
) -> PathBuf {
    let conv = conv_dir(operator_home.as_ref(), uuid);
    let brain = conv.join(REJOIN_DIR).join(REJOIN_BRAIN_DIR);
    std::fs::create_dir_all(&brain).unwrap();
    for dir in [
        conv.parent().unwrap(),
        &conv,
        &conv.join(REJOIN_DIR),
        &brain,
    ] {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = conv.join(REJOIN_DIR).join(REJOIN_DB_FILE);
    std::fs::write(&db_path, db).unwrap();
    std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(conv.join("transcript.jsonl"), b"{\"turn\":1}\n").unwrap();
    for (rel, bytes) in files {
        let path = brain.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }
    conv
}

pub(super) fn drive_offer_result(
    world: &mut World,
    spec: &FakeAgySpec<'_>,
    input: &Value,
    session: Option<&str>,
    bindings: &[secret::BoundSecret],
    mut on_emit: impl FnMut(&crate::adapters::Emitted),
) -> (Result<Invocation, Ended>, Vec<(Step, Value)>) {
    let bin = write_fake_rejoin_agy(&world.seat(), spec);
    world.set(&bin);
    let mut emitted = Vec::new();
    let mode = StartMode {
        session,
        probe: false,
    };
    let res = drive_flash_ended(&bin, mode, input, bindings, &mut |e| {
        on_emit(e);
        emitted.push((e.step, e.row.clone()));
    });
    (res, emitted)
}

pub(super) fn drive_offer(
    world: &mut World,
    spec: &FakeAgySpec<'_>,
    input: &Value,
    session: Option<&str>,
    bindings: &[secret::BoundSecret],
) -> (Invocation, Vec<(Step, Value)>) {
    let (res, emitted) = drive_offer_result(world, spec, input, session, bindings, |_| {});
    (res.expect("drive_offer succeeds"), emitted)
}

pub(super) fn seeded_restore_dir(
    db: &[u8],
    note: &[u8],
) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (op, eng) = (dir.path().join("op"), dir.path().join("eng"));
    let conv = seed_kept(&op, UUID_A, db, &[("note.txt", note)]);
    std::fs::create_dir_all(eng.join(".gemini/antigravity-cli")).unwrap();
    (dir, op, eng, conv)
}

pub(super) fn seeded_rejoin_world(db: &[u8], note: &[u8]) -> (World, PathBuf, Value) {
    let world = World::new();
    let conv = seed_kept(world.operator_home(), UUID_A, db, &[("note.txt", note)]);
    let input = rejoin_input(&world, "1.5.18", "not applicable", "none");
    (world, conv, input)
}

pub(super) fn rejoin_hold(offered: &str) -> LaunchHold {
    let mut plan = LaunchPlan::cold(Vec::new(), "agy-conversation", None);
    plan.rejoining = Some(offered.to_string());
    plan.harness_version = Some("1.5.18".to_string());
    LaunchHold::new("agy", plan)
}

pub(super) fn started_row(emitted: &[(Step, Value)]) -> Option<&Value> {
    emitted
        .iter()
        .find_map(|(s, r)| (*s == Step::HarnessStarted).then_some(r))
}

pub(super) fn collect_kept_files(
    root: &Path,
    dir: &Path,
    files: &mut BTreeMap<String, Vec<u8>>,
    empty_dirs: &mut Vec<String>,
) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        .map(|e| e.unwrap())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    if entries.is_empty() && dir != root {
        empty_dirs.push(
            dir.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        return;
    }
    for entry in entries {
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .unwrap_or_else(|e| panic!("symlink_metadata {}: {e}", path.display()));
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if meta.is_dir() {
            collect_kept_files(root, &path, files, empty_dirs);
        } else if meta.is_file() {
            files.insert(
                rel,
                std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display())),
            );
        } else {
            panic!(
                "unexpected non-regular entry at {rel} ({:?})",
                meta.file_type()
            );
        }
    }
}

pub(super) fn assert_kept_state(root: &Path, expected: &[(&str, &[u8])], label: &str) {
    assert!(
        root.is_dir(),
        "{label}: expected kept state directory at {}",
        root.display()
    );
    let mut actual = BTreeMap::new();
    let mut empty_dirs = Vec::new();
    collect_kept_files(root, root, &mut actual, &mut empty_dirs);
    assert!(
        empty_dirs.is_empty(),
        "{label}: unexpected empty directories in {}: {empty_dirs:?}",
        root.display()
    );
    let expected_map: BTreeMap<String, Vec<u8>> = expected
        .iter()
        .map(|(rel, bytes)| ((*rel).to_string(), bytes.to_vec()))
        .collect();
    assert_eq!(
        expected_map.len(),
        expected.len(),
        "{label}: duplicate expected relative path"
    );
    assert_eq!(
        actual,
        expected_map,
        "{label}: kept state mismatch at {}",
        root.display()
    );
}

pub(super) fn assert_no_rejoin_siblings(conv: &Path, prefix: &str, label: &str) {
    let left: Vec<_> = std::fs::read_dir(conv)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(prefix))
        .collect();
    assert!(
        left.is_empty(),
        "{label}: unexpected {prefix}* entries in {}: {left:?}",
        conv.display()
    );
}

pub(super) fn assert_stderr_notice_line(stderr: &str, expected: &str, label: &str) {
    assert!(
        stderr.lines().any(|line| line == expected),
        "{label}: expected stderr notice line {expected:?}, got {stderr:?}"
    );
}
