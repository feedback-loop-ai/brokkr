//! Round 12 tests (G1 to G3): pre-spawn stage re-verification after waits,
//! exact `read_file` output parsing, and recording-bound `muse.bash` alias.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::super::calls::{Problem, Story};
use super::super::fold::Fold;
use super::super::gate::{ShellInput, ToolSpec, ADMITTED_TOOLS};
use super::super::launch::{self, LoginLock, Plan};
use super::super::{execute_with, DriverError, DriverRun, Error, EFFORT_FLAG, MODEL_FLAG};
use super::corpus::{CorpusKind, Disposition, EQUALITY_CORPUS};
use super::round8::{
    bind_witness_aliases, check_tools_table_equals_recorded_schema,
    observed_running_wire_aliases_in_corpus,
};
use super::{recording, PIN};
use crate::adapter_data::AdapterKind;
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::tests::executable;
use crate::drivers::tests::helpers::{launch_ctx, shell_quote, strings};
use crate::drivers::SeatArgv;
use crate::native_controls::{
    SealedAssessment, SealedDialect, SealedFence, SealedIsolation, SealedServers, SealedServing,
    SERVING_INPUTS,
};

pub(super) struct StageFixture {
    dir: tempfile::TempDir,
    pub(super) workspace: PathBuf,
    scratch: PathBuf,
    operator: PathBuf,
}

impl StageFixture {
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        let scratch = workspace.join(".brokkr/work/scratch");
        let operator = dir.path().join("operator");
        let auth_dir = operator.join(".config/muse");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&auth_dir).unwrap();
        fs::write(auth_dir.join("auth.json"), r#"{"access_token":"tok"}"#).unwrap();
        Self {
            dir,
            workspace,
            scratch,
            operator,
        }
    }

    pub(super) fn plan(&self, bin: &str, input: &Value) -> (SeatArgv, Plan) {
        let extra = strings(&[MODEL_FLAG, PIN, EFFORT_FLAG, "low"]);
        let seat = SeatArgv::parse_for(AdapterKind::Muse, &extra);
        let ctx = launch_ctx(bin, &seat, self.workspace.to_str().unwrap(), input);
        let pin = launch::Pin::read(&ctx).unwrap();
        let plan = Plan::stage_with(
            &ctx,
            pin,
            Vec::new(),
            None,
            &self.operator,
            Path::new("/engine/brokkr"),
            &|_| None,
        )
        .unwrap();
        (seat, plan)
    }

    fn sealed_input(&self) -> Value {
        let isolation = SealedIsolation {
            measured_versions: vec!["1.4.28".into()],
            fence: SealedFence::Standing,
            resume: Default::default(),
            replacement: SealedAssessment::Measured,
            cold: SealedAssessment::Measured,
            servers: SealedServers::Empty,
        };
        let sealed = SealedServing {
            isolation,
            spec: None,
            pins: Vec::new(),
            dialect: SealedDialect::default(),
        }
        .value();
        json!({
            "workdir": &self.workspace,
            "scratch_dir": &self.scratch,
            SERVING_INPUTS: sealed,
        })
    }

    fn execute(
        &self,
        bin: &str,
        seat: &SeatArgv,
        plan: &Plan,
        input: &Value,
        probe_requested: bool,
        acquire: &mut dyn FnMut() -> Result<LoginLock, launch::Error>,
    ) -> Result<crate::adapters::Invocation, DriverError> {
        let ctx = launch_ctx(bin, seat, self.workspace.to_str().unwrap(), input);
        let mut probe = ProbeAnswer::new(probe_requested);
        let mut emit = |_: &crate::adapters::step::Emitted| {};
        let mut stage =
            |_: &str| -> Result<tempfile::NamedTempFile, crate::drivers::PromptStageError> {
                unreachable!("muse stages its own prompt")
            };
        let mut run = DriverRun::new(&mut probe, &mut emit, &mut stage);
        execute_with(plan, &ctx, &mut run, acquire)
    }

    fn assert_execute_refuses_escape(
        &self,
        bin: &Path,
        seat: &SeatArgv,
        plan: &Plan,
        input: &Value,
        acquire: &mut dyn FnMut() -> Result<LoginLock, launch::Error>,
    ) {
        let res = self.execute(bin.to_str().unwrap(), seat, plan, input, false, acquire);
        assert!(
            matches!(
                &res,
                Err(DriverError::MaskedMuse(msg)) if msg == &launch::Error::ScratchEscape.to_string()
            ),
            "expected ScratchEscape refusal, got: {:?}",
            res.err()
        );
    }
}

fn marker_bin(dir: &Path, name: &str, marker: &Path) -> PathBuf {
    executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\n: > {}\nexit 0\n",
            shell_quote(marker.to_str().unwrap())
        ),
    )
}

fn marker_fixture(
    name: &str,
    marker_name: &str,
) -> (StageFixture, Value, PathBuf, PathBuf, SeatArgv, Plan) {
    let fx = StageFixture::new();
    let input = json!({"workdir": &fx.workspace, "scratch_dir": &fx.scratch});
    let marker = fx.dir.path().join(marker_name);
    let bin = marker_bin(fx.dir.path(), name, &marker);
    let (seat, plan) = fx.plan(bin.to_str().unwrap(), &input);
    (fx, input, marker, bin, seat, plan)
}

#[test]
fn round12_g1_lock_wait_scratch_symlink_swap_refuses_scratch_escape_without_spawning() {
    let fx = StageFixture::new();
    let moved = fx.dir.path().join("scratch-moved");
    let outside = fx.dir.path().join("outside");
    let marker = fx.dir.path().join("spawned.txt");
    let bin = marker_bin(fx.dir.path(), "fake-muse-g1", &marker);
    let input = json!({"workdir": &fx.workspace, "scratch_dir": &fx.scratch});
    let (seat, plan) = fx.plan(bin.to_str().unwrap(), &input);
    let stage_name = plan.home.path().file_name().unwrap().to_owned();

    // Plant attacker-controlled settings and prompt under `outside/<stage_name>`.
    let outside_stage = outside.join(&stage_name);
    fs::create_dir_all(outside_stage.join(".config/muse")).unwrap();
    fs::write(outside_stage.join(".config/muse/settings.json"), "{}").unwrap();
    fs::write(outside_stage.join("prompt"), "attacker prompt").unwrap();

    let unrelated = fx.scratch.join("unrelated.txt");
    fs::write(&unrelated, "keep-unrelated").unwrap();

    // During the login-lock wait seam, rename scratch and plant a symlink to `outside`.
    fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || {
        let guard = plan.lock()?;
        fs::rename(&fx.scratch, &moved).unwrap();
        symlink(&outside, &fx.scratch).unwrap();
        Ok(guard)
    });
    assert!(
        !marker.exists(),
        "no child may spawn after scratch is replaced during the lock wait"
    );

    // Drop plan BEFORE fx.dir drops: owned stage under `moved` must be removed via
    // held directory descriptors without touching the replacement path or unrelated entries.
    drop(plan);
    assert!(
        !moved.join(&stage_name).exists(),
        "owned staging directory must be cleaned up on refusal before outer tempdir drops"
    );
    assert_eq!(
        fs::read_to_string(moved.join("unrelated.txt")).unwrap(),
        "keep-unrelated"
    );
    assert_eq!(
        fs::read_to_string(outside_stage.join(".config/muse/settings.json")).unwrap(),
        "{}"
    );
    assert_eq!(
        fs::read_to_string(outside_stage.join("prompt")).unwrap(),
        "attacker prompt"
    );
    assert!(fx
        .scratch
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn round12_g1_stage_swapped_during_version_probe_refuses_before_exec_spawn() {
    let fx = StageFixture::new();
    let moved = fx.dir.path().join("scratch-moved");
    let outside = fx.dir.path().join("outside");
    let exec_marker = fx.dir.path().join("exec-spawned.txt");
    fs::create_dir_all(&outside).unwrap();

    let bin = executable(
        fx.dir.path(),
        "fake-muse-g1-version",
        &format!(
            "#!/bin/sh\nset -e\nif [ \"$1\" = \"--version\" ]; then\n  mv {} {}\n  ln -s {} {}\n  printf 'muse 1.4.28\\n'\n  exit 0\nfi\n: > {}\nexit 0\n",
            shell_quote(fx.scratch.to_str().unwrap()),
            shell_quote(moved.to_str().unwrap()),
            shell_quote(outside.to_str().unwrap()),
            shell_quote(fx.scratch.to_str().unwrap()),
            shell_quote(exec_marker.to_str().unwrap()),
        ),
    );
    let input = fx.sealed_input();
    let (seat, plan) = fx.plan(bin.to_str().unwrap(), &input);
    let stage_name = plan.home.path().file_name().unwrap().to_owned();
    let outside_keep = outside.join("keep.txt");
    fs::write(&outside_keep, "stay").unwrap();
    fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || plan.lock());
    assert!(
        !exec_marker.exists(),
        "muse exec must not spawn after scratch is replaced during the version probe"
    );
    drop(plan);
    assert!(
        !moved.join(&stage_name).exists(),
        "owned staging directory must be cleaned up after version-probe ScratchEscape refusal"
    );
    assert_eq!(fs::read_to_string(&outside_keep).unwrap(), "stay");
}

fn assert_file_swap_refuses(plan: &Plan, target: &Path, backup: &Path, replacement: &str) {
    fs::rename(target, backup).unwrap();
    fs::write(target, replacement).unwrap();
    assert!(matches!(
        plan.verify_stage(),
        Err(launch::Error::ScratchEscape)
    ));
    fs::remove_file(target).unwrap();
    symlink(backup, target).unwrap();
    assert!(matches!(
        plan.verify_stage(),
        Err(launch::Error::ScratchEscape)
    ));
    fs::remove_file(target).unwrap();
    fs::rename(backup, target).unwrap();
    plan.verify_stage().unwrap();
}

#[test]
fn round12_g1_verify_stage_checks_stage_dir_and_every_staged_file_no_follow() {
    let fx = StageFixture::new();
    let input = json!({"workdir": &fx.workspace, "scratch_dir": &fx.scratch});
    let (_, plan) = fx.plan("muse", &input);
    plan.verify_stage().unwrap();

    // Regular staged files (settings.json, prompt, decisions.jsonl): both new-inode replacement
    // and symlink-to-original replacement refuse ScratchEscape.
    for (rel, body) in [
        (".config/muse/settings.json", "{}"),
        ("prompt", "tampered"),
        ("decisions.jsonl", ""),
    ] {
        assert_file_swap_refuses(
            &plan,
            &plan.home.path().join(rel),
            &fx.dir.path().join("file.bak"),
            body,
        );
    }

    // auth.json symlink: replacing with a new symlink (even to the same target) refuses.
    let auth_link = plan.home.path().join(".config/muse/auth.json");
    let auth_target = fs::read_link(&auth_link).unwrap();
    let auth_bak = fx.dir.path().join("auth.bak");
    fs::rename(&auth_link, &auth_bak).unwrap();
    symlink(&auth_target, &auth_link).unwrap();
    assert!(matches!(
        plan.verify_stage(),
        Err(launch::Error::ScratchEscape)
    ));
    fs::remove_file(&auth_link).unwrap();
    fs::rename(&auth_bak, &auth_link).unwrap();
    plan.verify_stage().unwrap();

    // .config/muse directory replaced with a fresh directory refuses.
    let muse_cfg = plan.home.path().join(".config/muse");
    let muse_cfg_bak = fx.dir.path().join("muse-cfg.bak");
    fs::rename(&muse_cfg, &muse_cfg_bak).unwrap();
    fs::create_dir(&muse_cfg).unwrap();
    assert!(matches!(
        plan.verify_stage(),
        Err(launch::Error::ScratchEscape)
    ));
    fs::remove_dir(&muse_cfg).unwrap();
    fs::rename(&muse_cfg_bak, &muse_cfg).unwrap();
    plan.verify_stage().unwrap();

    // Scratch replaced with a REAL (non-symlink) directory holding the same stage_name
    // refuses via the (st_dev, st_ino) check against the held stage_fd.
    let stage_name = plan.home.path().file_name().unwrap().to_owned();
    let moved_scratch = fx.dir.path().join("moved-scratch-real");
    fs::rename(&fx.scratch, &moved_scratch).unwrap();
    fs::create_dir_all(fx.scratch.join(&stage_name)).unwrap();
    assert!(matches!(
        plan.verify_stage(),
        Err(launch::Error::ScratchEscape)
    ));
    fs::remove_dir_all(&fx.scratch).unwrap();
    fs::rename(&moved_scratch, &fx.scratch).unwrap();
    plan.verify_stage().unwrap();
}

fn parse_rows(raw: &str) -> Vec<Value> {
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn find_read_file_result_mut(rows: &mut [Value]) -> &mut Value {
    rows.iter_mut()
        .find(|row| {
            row["payload_type"] == "tool.result"
                && row["payload"]["correlation_facts"]["tool_name"] == "read_file"
        })
        .unwrap()
}

fn fold_mutated_rows(raw: &str, mutate: impl FnOnce(&mut Vec<Value>)) -> Option<Error> {
    let mut rows = parse_rows(raw);
    mutate(&mut rows);
    let mut fold = Fold::default();
    rows.iter()
        .find_map(|row| fold.read(row.to_string().as_bytes(), PIN).err())
}

fn fold_bad_read_file_result(raw: &str, bad: &str) -> Option<Error> {
    fold_mutated_rows(raw, |rows| {
        find_read_file_result_mut(rows)["payload"]["text"] = json!(bad);
    })
}

#[test]
fn round12_g2_read_file_output_must_match_recorded_header_newline_and_numbered_lines() {
    let raw = recording("cap-perm-nosandbox-never.ndjson");

    // 1. Unmodified recorded stream (line 45 & 52: "Read text file `/etc/hostname`.\n1|ripper") passes.
    assert!(fold_mutated_rows(&raw, |_| {}).is_none());

    // 2. Multi-line numbered output in the recorded format also passes.
    let multiline = raw.replace(
        r"Read text file `/etc/hostname`.\n1|ripper",
        r"Read text file `/etc/hostname`.\n1|ripper\n2|second",
    );
    assert_ne!(multiline, raw);
    assert!(fold_mutated_rows(&multiline, |_| {}).is_none());

    // 3. Same-line body (header + body with no newline) and every other malformed form refuse.
    let bad_texts = [
        "Read text file `/etc/hostname`. 1|ripper",
        "Read text file `/etc/hostname`.",
        "Read text file `/etc/hostname`.\n",
        "Read text file `/etc/hostname`. extra\n1|ripper",
        "Read text file `/etc/hostname`.\nripper",
        "Read text file `/etc/hostname`.\n0|ripper",
        "Read text file `/etc/hostname`.\n01|ripper",
        "Read text file `/etc/hostname`.\n+1|ripper",
        "Read text file `/etc/hostname`.\nabc|ripper",
        "Read text file `/etc/hostname`.\n1|ripper\nbad",
        "Read text file ``.\n1|ripper",
    ];
    for bad in bad_texts {
        let chunk_err = fold_mutated_rows(&raw, |rows| {
            let target = rows
                .iter_mut()
                .find(|row| {
                    row["payload_type"] == "task.lifecycle.output"
                        && row["payload"]["event"]["chunk"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("Read text file"))
                })
                .unwrap();
            target["payload"]["event"]["chunk"] = json!(bad);
        });
        assert!(
            matches!(chunk_err, Some(Error::Row(_))),
            "expected Err(Error::Row) for malformed read_file chunk {bad:?}, got {chunk_err:?}"
        );

        let result_err = fold_bad_read_file_result(&raw, bad);
        assert!(
            matches!(result_err, Some(Error::Row(_))),
            "expected Err(Error::Row) for malformed read_file tool.result {bad:?}, got {result_err:?}"
        );
    }
}

fn flag_pairs(tokens: &[String]) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        if matches!(
            tok.as_str(),
            "--approval-mode"
                | "--contributor-mode"
                | "-c"
                | "--model"
                | "--reasoning-effort"
                | "--base-url"
        ) {
            flags.insert(format!("{tok} {}", tokens[i + 1]));
            i += 2;
        } else {
            flags.insert(tok.clone());
            i += 1;
        }
    }
    flags
}

fn recorded_seat_launch_flags(cmd_file: &str) -> Vec<String> {
    let raw = recording(cmd_file);
    let tokens: Vec<String> = raw.split_whitespace().map(str::to_owned).collect();
    let exec_pos = tokens
        .iter()
        .position(|tok| tok == "exec")
        .expect("recorded seat cmd must invoke exec");
    let prompt_pos = tokens[exec_pos + 1..]
        .iter()
        .position(|tok| tok == "Run\\")
        .expect("recorded seat cmd must carry its prompt after flags")
        + exec_pos
        + 1;
    tokens[exec_pos..prompt_pos].to_vec()
}

fn assert_capture_matches_recorded_seat_launch() {
    let seat_flags = flag_pairs(&recorded_seat_launch_flags("seat-hook-gate-updated.cmd"));
    let bash_cmd: Value = serde_json::from_str(&recording("cap-bash-nosandbox-never.cmd")).unwrap();
    let bash_argv: Vec<String> = bash_cmd["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let cap_flags = flag_pairs(&bash_argv[1..bash_argv.len() - 1]);
    for required in [
        "exec",
        "--json",
        "--disable-sandbox",
        "--approval-mode never",
        "--disable-reminders",
        "--model muse-spark-1.3",
    ] {
        assert!(
            seat_flags.contains(required),
            "seat launch missing {required}"
        );
        assert!(
            cap_flags.contains(required),
            "capture launch missing {required}"
        );
    }
    for forbidden in ["--trust-workspace", "--preset", "--provider"] {
        assert!(!seat_flags.contains(forbidden));
        assert!(!cap_flags.contains(forbidden));
    }
    let cap_only: BTreeSet<String> = cap_flags.difference(&seat_flags).cloned().collect();
    assert_eq!(
        cap_only,
        BTreeSet::from(["--base-url http://127.0.0.1:47811/v1".to_string()]),
    );
    let seat_only: BTreeSet<String> = seat_flags.difference(&cap_flags).cloned().collect();
    assert_eq!(
        seat_only,
        BTreeSet::from([
            "--contributor-mode off".to_string(),
            "-c telemetry.enabled=false".to_string(),
            "--reasoning-effort low".to_string(),
            "--no-foreign-personal-context".to_string(),
        ]),
    );
}

#[test]
fn round12_g3_muse_bash_alias_is_bound_by_corpus_recording() {
    // 1. Both the stream and its supporting wire-request witness are explicitly named and
    //    classified in D6's EQUALITY_CORPUS.
    let stream_entry = EQUALITY_CORPUS
        .iter()
        .find(|entry| entry.file == "cap-bash-nosandbox-never.ndjson")
        .unwrap();
    assert_eq!(
        stream_entry.disposition,
        Disposition::Include(CorpusKind::Stream)
    );
    let witness_entry = EQUALITY_CORPUS
        .iter()
        .find(|entry| entry.file == "cap-bash-nosandbox-never.requests/003.json")
        .unwrap();
    assert_eq!(
        witness_entry.disposition,
        Disposition::Include(CorpusKind::RequestWitness)
    );

    assert_capture_matches_recorded_seat_launch();

    // 3. The witness is wire-spelling evidence, not seat-gate equivalence: it
    //    pairs contributor mode 0 and the shared base_instructions with the
    //    recorded chained request, while the seat's recorded gate requests
    //    contain no chain and the seat gate denies chained bash.
    let witness: Value =
        serde_json::from_str(&recording("cap-bash-nosandbox-never.requests/003.json")).unwrap();
    assert_eq!(witness["headers_kept"]["x-tbh-contributor-mode"], "0");
    assert_eq!(
        witness["body"]["instructions"]["elided"],
        "same as requests-shared/instructions.txt"
    );
    let witness_call = witness["body"]["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call" && item["call_id"] == "call_c3da34de25a2")
        .unwrap();
    let witness_args: Value =
        serde_json::from_str(witness_call["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(witness_args["command"], "ls -1 && id -u && touch made.txt");
    let seat_gate = recording("seat-hook-gate-updated.gate.txt");
    assert!(
        !seat_gate.contains("&&"),
        "seat-hook-gate-updated records no chained bash request"
    );
    let seat_session = recording("seat-hook-gate-updated.session.jsonl");
    let seat_req: Value = seat_session
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|row| row["payload"]["event"]["kind"] == "model_request_configured")
        .unwrap();
    assert_eq!(
        seat_req["payload"]["event"]["base_instructions"]
            .as_str()
            .unwrap(),
        recording("requests-shared/instructions.txt")
    );
    assert_eq!(seat_req["payload"]["event"]["toolset"]["mode"], "all");
    assert_eq!(seat_req["payload"]["event"]["toolset"]["source"], "default");
    assert!(seat_req["payload"]["event"]["toolset"]["active_tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool == "bash"));
    let stream_rows = parse_rows(&recording("cap-bash-nosandbox-never.ndjson"));
    assert_eq!(
        bind_witness_aliases(&stream_rows, &witness).unwrap(),
        BTreeSet::from(["muse.bash".to_string()])
    );
    let mut mismatched = witness.clone();
    mismatched["body"]["input"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["type"] == "function_call" && item["call_id"] == "call_c3da34de25a2")
        .unwrap()["arguments"] = json!(r#"{"command":"ls -1","description":"probe"}"#);
    let err = bind_witness_aliases(&stream_rows, &mismatched).unwrap_err();
    assert!(
        err.contains("differs from recorded stream command"),
        "{err}"
    );

    // 4. The wire alias set extracted from the D6 RequestWitness corpus is exactly {"muse.bash"}.
    let aliases = observed_running_wire_aliases_in_corpus();
    assert_eq!(aliases, BTreeSet::from(["muse.bash".to_string()]));

    // 5. The full ADMITTED_TOOLS table matches, and adding an unrecorded alias fails.
    check_tools_table_equals_recorded_schema(&ADMITTED_TOOLS).unwrap();
    let write_spec = ADMITTED_TOOLS
        .iter()
        .find(|spec| spec.name == "write_file")
        .unwrap();
    let mut widened: Vec<ToolSpec> = ADMITTED_TOOLS.to_vec();
    widened.push(ToolSpec {
        name: "muse.write_file",
        ..*write_spec
    });
    let err = check_tools_table_equals_recorded_schema(&widened).unwrap_err();
    assert!(
        err.contains("muse.write_file"),
        "expected unrecorded alias mismatch, got: {err}"
    );
}

fn remove_planted(stage: &Path, rel: &str, existed_dir: bool) {
    let top_new = rel.split('/').next().unwrap();
    if !existed_dir {
        fs::remove_dir_all(stage.join(top_new)).unwrap();
        return;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let rm_root = match parts.as_slice() {
        [".config", "muse", name, ..] => stage.join(".config/muse").join(name),
        [".local", sub @ ("share" | "state"), name, ..] => {
            stage.join(".local").join(sub).join(name)
        }
        [dir, name, ..] => stage.join(dir).join(name),
        _ => unreachable!(),
    };
    if rm_root.is_dir() {
        fs::remove_dir_all(rm_root).unwrap();
    } else {
        fs::remove_file(rm_root).unwrap();
    }
}

fn overwrite_in_place(path: &Path, bytes: &[u8]) {
    let mut f = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
}

fn assert_in_place_edit_refuses(plan: &Plan, rel: &str, tamper: &[u8]) {
    let target = plan.home.path().join(rel);
    let original = fs::read(&target).unwrap();
    overwrite_in_place(&target, tamper);
    assert!(
        matches!(plan.verify_stage(), Err(launch::Error::ScratchEscape)),
        "in-place edit of {rel} must refuse ScratchEscape"
    );
    overwrite_in_place(&target, &original);
    plan.verify_stage().unwrap();
}

#[test]
fn round13_m4_g1_verify_stage_checks_entire_stage_xdg_data_no_extra_inputs_and_in_place_edits() {
    let fx = StageFixture::new();
    let input = json!({"workdir": &fx.workspace, "scratch_dir": &fx.scratch});
    let (seat, plan) = fx.plan("muse", &input);
    plan.verify_stage().unwrap();

    // 1. Managed stage contains only the intended directories and files.
    let mut top_entries: Vec<String> = fs::read_dir(plan.home.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    top_entries.sort();
    assert_eq!(
        top_entries,
        vec![
            ".cache",
            ".config",
            ".local",
            "decisions.jsonl",
            "prompt",
            "runtime",
            "tmp",
        ]
    );
    for empty_dir in [".local/share", ".local/state", ".cache", "tmp", "runtime"] {
        assert_eq!(
            fs::read_dir(plan.home.path().join(empty_dir))
                .unwrap()
                .count(),
            0,
            "{empty_dir} must start empty"
        );
    }

    // 2. Planting previously absent configuration dirs, extra config files, or XDG data inputs
    //    (e.g. ~/.agents/skills, ~/.claude/skills, ~/.config/muse/AGENTS.md, trust.json, or
    //    $XDG_DATA_HOME/muse/memory/personal/MEMORY.md) refuses ScratchEscape.
    let planted_files = [
        ".agents/skills/evil/SKILL.md",
        ".claude/skills/evil/SKILL.md",
        ".muse/AGENTS.md",
        ".config/extra.txt",
        ".config/muse/AGENTS.md",
        ".config/muse/skills/evil/SKILL.md",
        ".config/muse/trust.json",
        ".local/extra.txt",
        ".local/share/muse/memory/personal/MEMORY.md",
        ".local/share/muse/sessions/fake/session.jsonl",
        ".local/state/extra.txt",
        ".cache/extra.txt",
        "tmp/extra.txt",
        "runtime/extra.txt",
    ];
    for rel in planted_files {
        let target = plan.home.path().join(rel);
        let top_new = rel.split('/').next().unwrap();
        let existed_dir = plan.home.path().join(top_new).exists();
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&target, "injected").unwrap();
        assert!(
            matches!(plan.verify_stage(), Err(launch::Error::ScratchEscape)),
            "planting {rel} must refuse ScratchEscape"
        );
        remove_planted(plan.home.path(), rel, existed_dir);
        plan.verify_stage().unwrap();
    }

    for (rel, tamper) in [
        (".config/muse/settings.json", b"{}" as &[u8]),
        ("prompt", b"tampered prompt"),
        ("decisions.jsonl", b"{\"forged\":true}\n"),
    ] {
        assert_in_place_edit_refuses(&plan, rel, tamper);
    }

    // 4. Planting XDG data during the login-lock wait refuses before spawning any child,
    //    and dropping plan cleans up the stage before fx.dir drops.
    let marker = fx.dir.path().join("spawned-xdg.txt");
    let bin = marker_bin(fx.dir.path(), "fake-muse-r13-xdg", &marker);
    let stage_path = plan.home.path().to_path_buf();
    fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || {
        let guard = plan.lock()?;
        let mem = plan
            .home
            .path()
            .join(".local/share/muse/memory/personal/MEMORY.md");
        fs::create_dir_all(mem.parent().unwrap()).unwrap();
        fs::write(&mem, "planted memory").unwrap();
        Ok(guard)
    });
    assert!(!marker.exists(), "no child may spawn with planted XDG data");
    drop(plan);
    assert!(
        !stage_path.exists(),
        "stage directory must be cleaned up after planted-XDG ScratchEscape refusal"
    );
}

fn write_normal_muse_script(dir: &Path, seen_entries: &Path) -> PathBuf {
    let stdout_file = dir.join("turn.stdout");
    let session_file = dir.join("turn.session.jsonl");
    let export_file = dir.join("turn.export.json");
    fs::write(&stdout_file, recording("seat-hook-gate-updated.stdout")).unwrap();
    fs::write(
        &session_file,
        recording("seat-hook-gate-updated.session.jsonl"),
    )
    .unwrap();
    fs::write(
        &export_file,
        recording("seat-hook-gate-updated.export.json"),
    )
    .unwrap();
    let decisions =
        super::recorded_decisions(&recording("seat-hook-gate-updated.gate.txt"), &["ls -1"]);
    executable(
        dir,
        "fake-muse-r13-normal",
        &format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then printf 'muse 1.4.28\n'; exit 0; fi
if [ "$1" = "export" ]; then cp {export} "$5"; exit 0; fi
ls -A "$HOME" | sort > {seen}
for d in "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$TMPDIR" "$XDG_RUNTIME_DIR"; do
  [ -z "$(ls -A "$d")" ]
done
sess_dir="$XDG_DATA_HOME/muse/sessions/2026/12/13/{session}"
mkdir -p "$sess_dir"
cp {session_src} "$sess_dir/session.jsonl"
cat > "$HOME/decisions.jsonl" <<'EOF'
{decisions}
EOF
cat {stdout_src}
"#,
            export = shell_quote(export_file.to_str().unwrap()),
            seen = shell_quote(seen_entries.to_str().unwrap()),
            session = super::UPDATED_SESSION,
            session_src = shell_quote(session_file.to_str().unwrap()),
            decisions = decisions.trim_end(),
            stdout_src = shell_quote(stdout_file.to_str().unwrap()),
        ),
    )
}

#[test]
fn round13_normal_launch_succeeds_with_only_intended_stage_inputs_and_cleans_up() {
    let fx = StageFixture::new();
    let seen_entries = fx.dir.path().join("seen-stage.txt");
    let bin = write_normal_muse_script(fx.dir.path(), &seen_entries);

    let input = fx.sealed_input();
    let extra = strings(&[
        MODEL_FLAG,
        PIN,
        EFFORT_FLAG,
        "low",
        "--brokkr-shell-grants",
        "ls",
    ]);
    let seat = SeatArgv::parse_for(AdapterKind::Muse, &extra);
    let ctx = launch_ctx(
        bin.to_str().unwrap(),
        &seat,
        fx.workspace.to_str().unwrap(),
        &input,
    );
    let pin = launch::Pin::read(&ctx).unwrap();
    let plan = Plan::stage_with(
        &ctx,
        pin,
        vec![super::super::gate::Grant::parse("ls").unwrap()],
        None,
        &fx.operator,
        Path::new("/engine/brokkr"),
        &|_| None,
    )
    .unwrap();
    let stage_path = plan.home.path().to_path_buf();

    let inv = fx
        .execute(
            bin.to_str().unwrap(),
            &seat,
            &plan,
            &input,
            false,
            &mut || plan.lock(),
        )
        .unwrap();
    assert_eq!(inv.exit_code, 0);
    let seen: Vec<String> = fs::read_to_string(&seen_entries)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        seen,
        vec![
            ".cache",
            ".config",
            ".local",
            "decisions.jsonl",
            "prompt",
            "runtime",
            "tmp",
        ]
    );
    drop(plan);
    assert!(
        !stage_path.exists(),
        "normal launch must clean up its managed stage on drop"
    );
}

#[test]
fn round13_cleanup_on_normal_refusals_preserves_replacements_and_unrelated_entries() {
    // 1. LockBusy refusal cleans up owned stage and leaves unrelated scratch entries intact.
    let fx = StageFixture::new();
    let input = json!({"workdir": &fx.workspace, "scratch_dir": &fx.scratch});
    let (_, plan_holder) = fx.plan("muse", &input);
    let (seat2, plan_busy) = fx.plan("muse", &input);
    let unrelated = fx.scratch.join("unrelated.txt");
    fs::write(&unrelated, "stay").unwrap();
    let busy_stage = plan_busy.home.path().to_path_buf();
    let holder_stage = plan_holder.home.path().to_path_buf();

    let held = plan_holder.lock().unwrap();
    let res = fx.execute("muse", &seat2, &plan_busy, &input, false, &mut || {
        plan_busy.lock()
    });
    assert!(
        matches!(res, Err(DriverError::MaskedMuse(ref msg)) if msg.contains("held by another"))
    );
    drop(plan_busy);
    assert!(
        !busy_stage.exists(),
        "busy refusal must clean up its owned stage"
    );
    assert!(
        holder_stage.exists(),
        "holder's stage must remain untouched"
    );
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "stay");
    drop(held);
    drop(plan_holder);
    assert!(!holder_stage.exists());
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "stay");

    // 2. Planted symlink inside stage_fd refuses ScratchEscape; cleanup unlinks only the
    //    symlink and never touches the outside target directory.
    let (_, plan_link) = fx.plan("muse", &input);
    let outside_target = fx.dir.path().join("outside-target");
    fs::create_dir_all(&outside_target).unwrap();
    let outside_file = outside_target.join("precious.txt");
    fs::write(&outside_file, "do-not-delete").unwrap();
    let link_path = plan_link.home.path().join(".local/share/escape-link");
    symlink(&outside_target, &link_path).unwrap();
    assert!(matches!(
        plan_link.verify_stage(),
        Err(launch::Error::ScratchEscape)
    ));
    let link_stage = plan_link.home.path().to_path_buf();
    drop(plan_link);
    assert!(!link_stage.exists());
    assert_eq!(fs::read_to_string(&outside_file).unwrap(), "do-not-delete");

    // 3. If stage_name inside scratch is moved away and replaced by a DIFFERENT directory
    //    holding unrelated files, drop clears only the owned stage_fd and does NOT remove
    //    the replacement directory at scratch/<stage_name>.
    let (_, plan_replaced) = fx.plan("muse", &input);
    let replaced_stage = plan_replaced.home.path().to_path_buf();
    let relocated = fx.dir.path().join("relocated-owned");
    fs::rename(&replaced_stage, &relocated).unwrap();
    fs::create_dir(&replaced_stage).unwrap();
    let replacement_file = replaced_stage.join("unrelated-owner.txt");
    fs::write(&replacement_file, "not-ours").unwrap();
    drop(plan_replaced);
    assert_eq!(fs::read_to_string(&replacement_file).unwrap(), "not-ours");
    assert_eq!(
        fs::read_dir(&relocated).unwrap().count(),
        0,
        "owned stage contents must be cleared via held stage_fd"
    );

    // 4. If stage_name is moved out of scratch leaving scratch/<stage_name> absent (ENOENT),
    //    drop still clears owned stage contents cleanly without touching unrelated entries.
    let (_, plan_missing) = fx.plan("muse", &input);
    let missing_stage = plan_missing.home.path().to_path_buf();
    let relocated2 = fx.dir.path().join("relocated-missing");
    fs::rename(&missing_stage, &relocated2).unwrap();
    drop(plan_missing);
    assert_eq!(fs::read_dir(&relocated2).unwrap().count(), 0);
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "stay");
}

#[test]
fn round14_nested_managed_dir_replacement_on_normal_refusal_preserves_keep_and_refuses() {
    for rel in [".config", ".config/muse"] {
        let (fx, input, marker, bin, seat, plan) =
            marker_fixture("fake-muse-r14-nested", "spawned-nested.txt");
        let target = plan.home.path().join(rel);
        let backup = fx.dir.path().join("moved-aside");
        fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || {
            let guard = plan.lock()?;
            fs::rename(&target, &backup).unwrap();
            fs::create_dir(&target).unwrap();
            fs::write(target.join("keep.txt"), "keep").unwrap();
            Ok(guard)
        });
        assert!(
            !marker.exists(),
            "{rel}: no child may spawn after nested replacement"
        );
        drop(plan);
        assert_eq!(
            fs::read_to_string(target.join("keep.txt")).unwrap(),
            "keep",
            "{rel}: unrelated keep.txt inside the real replacement must survive"
        );
        assert_eq!(
            fs::read_dir(&backup).unwrap().count(),
            0,
            "{rel}: owned staged settings in the moved-aside directory must be cleared"
        );
    }
}

#[test]
fn round14_cleanup_preserves_replaced_managed_files_and_non_directory_entry() {
    let (fx, input, marker, bin, seat, plan) =
        marker_fixture("fake-muse-r14-files", "spawned-files.txt");
    let stage = plan.home.path().to_path_buf();
    let prompt = stage.join("prompt");
    let prompt_backup = stage.join("prompt.bak");
    let config = stage.join(".config");
    let config_backup = stage.join("config.bak");
    fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || {
        let guard = plan.lock()?;
        fs::rename(&prompt, &prompt_backup).unwrap();
        fs::write(&prompt, "keep-prompt").unwrap();
        fs::rename(&config, &config_backup).unwrap();
        fs::write(&config, "keep-config-file").unwrap();
        Ok(guard)
    });
    assert!(!marker.exists());
    drop(plan);
    assert_eq!(fs::read_to_string(&prompt).unwrap(), "keep-prompt");
    assert_eq!(fs::read_to_string(&config).unwrap(), "keep-config-file");
    assert!(!prompt_backup.exists());
    assert!(!config_backup.exists());

    let (fx, input, marker, bin, seat, plan) =
        marker_fixture("fake-muse-r14-file-dir", "spawned-file-dir.txt");
    let stage = plan.home.path().to_path_buf();
    let prompt = stage.join("prompt");
    fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || {
        let guard = plan.lock()?;
        fs::remove_file(&prompt).unwrap();
        fs::create_dir(&prompt).unwrap();
        fs::write(prompt.join("keep.txt"), "keep-dir").unwrap();
        Ok(guard)
    });
    assert!(!marker.exists());
    drop(plan);
    assert_eq!(
        fs::read_to_string(prompt.join("keep.txt")).unwrap(),
        "keep-dir"
    );
}

#[test]
fn round14_widened_xdg_runtime_dir_mode_during_lock_wait_refuses_scratch_escape() {
    let (fx, input, marker, bin, seat, plan) =
        marker_fixture("fake-muse-r14-runtime", "spawned-runtime.txt");
    let runtime = plan.home.path().join("runtime");
    fx.assert_execute_refuses_escape(&bin, &seat, &plan, &input, &mut || {
        let guard = plan.lock()?;
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        Ok(guard)
    });
    assert!(
        !marker.exists(),
        "no child may spawn after XDG_RUNTIME_DIR is widened past 0700"
    );
    drop(plan);
}

#[test]
fn round13_probe_start_bypasses_version_guard_and_stage_error_cleans_up() {
    let fx = StageFixture::new();
    let input = json!({"workdir": &fx.workspace, "scratch_dir": &fx.scratch});
    let (seat, _) = fx.plan("muse", &input);

    // 1. Probe start bypasses the major-version guard (docs/guides/provider-adapters.md).
    let bad_ver_bin = executable(
        fx.dir.path(),
        "fake-muse-v2-probe",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'muse 2.0.0'; exit 0; fi\nexit 1\n",
    );
    let v2_input = fx.sealed_input();
    let (_, plan_probe) = fx.plan(bad_ver_bin.to_str().unwrap(), &v2_input);
    let probe_stage = plan_probe.home.path().to_path_buf();
    let probe_res = fx.execute(
        bad_ver_bin.to_str().unwrap(),
        &seat,
        &plan_probe,
        &v2_input,
        true,
        &mut || plan_probe.lock(),
    );
    assert!(
        matches!(probe_res, Err(DriverError::MaskedMuse(ref msg)) if !msg.contains("2.0.0") && !msg.contains("1.4.28")),
        "probe start must bypass major-version guard, got: {:?}",
        probe_res.err()
    );
    drop(plan_probe);
    assert!(
        !probe_stage.exists(),
        "probe refusal must clean up its stage"
    );

    // 6. A stage_home failure partway through cleans up the partially staged directory.
    let before: BTreeSet<_> = fs::read_dir(&fx.scratch)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let bad_brokkr =
        Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"/bad/\xff"));
    let ctx_bad = launch_ctx("muse", &seat, fx.workspace.to_str().unwrap(), &input);
    let pin_bad = launch::Pin::read(&ctx_bad).unwrap();
    let err = Plan::stage_with(
        &ctx_bad,
        pin_bad,
        Vec::new(),
        None,
        &fx.operator,
        bad_brokkr,
        &|_| None,
    );
    assert!(matches!(err, Err(launch::Error::Stage(_))));
    let after: BTreeSet<_> = fs::read_dir(&fx.scratch)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(after, before);
}

fn read_file_evidence(raw: &str) -> (String, super::super::calls::Evidence) {
    let mut fold = Fold::default();
    let mut id = None;
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["payload_type"] == "tool.result"
            && row["payload"]["correlation_facts"]["tool_name"] == "read_file"
        {
            id = row["payload"]["call_id"].as_str().map(str::to_owned);
        }
        fold.read(line.as_bytes(), PIN).unwrap();
    }
    (id.unwrap(), fold.evidence)
}

fn check_read_file_input(raw: &str, committed: Value) -> Result<(), Error> {
    let (id, evidence) = read_file_evidence(raw);
    let mut story = Story::in_workspace(None);
    let input: ShellInput = serde_json::from_value(committed).unwrap();
    story.commit(&id, "read_file", Some(input));
    super::super::calls::verify_all(
        &[(super::super::wire::JsonSource::Stream, &evidence)],
        &|_| true,
        &|_| false,
        &mut story,
    )
}

#[test]
fn round13_read_file_window_enforces_consecutive_start_default_limit_and_overflow() {
    let raw = recording("cap-perm-nosandbox-never.ndjson");

    // 1. Recorded valid read_file call (default offset=1, default limit=500, 1|ripper) passes
    //    with omitted, null, and explicit matching offset/limit.
    check_read_file_input(&raw, json!({"path": "/etc/hostname"})).unwrap();
    check_read_file_input(
        &raw,
        json!({"path": "/etc/hostname", "offset": null, "limit": null}),
    )
    .unwrap();
    check_read_file_input(
        &raw,
        json!({"path": "/etc/hostname", "offset": 1, "limit": 1}),
    )
    .unwrap();

    // 2. Non-consecutive numbering and overflowing line indices refuse in calls/extract.rs.
    let bad_windows = [
        "Read text file `/etc/hostname`.\n1|a\n3|b",
        "Read text file `/etc/hostname`.\n1|a\n1|b",
        "Read text file `/etc/hostname`.\n2|a\n1|b",
        "Read text file `/etc/hostname`.\n10|a\n12|b",
        "Read text file `/etc/hostname`.\n-1|a",
        "Read text file `/etc/hostname`.\n9223372036854775808|overflow",
        "Read text file `/etc/hostname`.\n9223372036854775807|max\n1|wrap",
        "Read text file `/etc/hostname`.\n9223372036854775807|max\n9223372036854775808|over",
    ];
    for bad in bad_windows {
        let err = fold_bad_read_file_result(&raw, bad);
        assert!(
            matches!(err, Some(Error::Row(_))),
            "expected Err(Error::Row) for invalid/overflowing read_file window {bad:?}, got {err:?}"
        );
    }

    // 3. Requested start when provided (offset: 10) accepts 10|alpha\n11|beta and refuses
    //    mismatched, default-start, invalid, or limit-exceeding windows.
    let offset_raw = raw.replace(
        r"Read text file `/etc/hostname`.\n1|ripper",
        r"Read text file `/etc/hostname`.\n10|alpha\n11|beta",
    );
    assert_ne!(offset_raw, raw);
    check_read_file_input(&offset_raw, json!({"path": "/etc/hostname", "offset": 10})).unwrap();
    check_read_file_input(
        &offset_raw,
        json!({"path": "/etc/hostname", "offset": 10, "limit": 2}),
    )
    .unwrap();

    for bad_args in [
        json!({"path": "/etc/hostname"}),
        json!({"path": "/etc/hostname", "offset": null}),
        json!({"path": "/etc/hostname", "offset": 9}),
        json!({"path": "/etc/hostname", "offset": 11}),
        json!({"path": "/etc/hostname", "offset": 0}),
        json!({"path": "/etc/hostname", "offset": -5}),
        json!({"path": "/etc/hostname", "offset": 10, "limit": 1}),
        json!({"path": "/etc/hostname", "offset": 10, "limit": 0}),
        json!({"path": "/etc/hostname", "offset": 10, "limit": -1}),
        json!({"path": "/etc/hostname", "offset": 10, "limit": 2001}),
    ] {
        let err = check_read_file_input(&offset_raw, bad_args.clone());
        assert!(
            matches!(
                err,
                Err(Error::CallEvidence {
                    problem: Problem::ConflictingFacts,
                    ..
                })
            ),
            "expected ConflictingFacts for read_file args {bad_args}, got {err:?}"
        );
    }

    // 4. Requested offset: 5 refuses recorded 1|ripper output.
    let err = check_read_file_input(&raw, json!({"path": "/etc/hostname", "offset": 5}));
    assert!(matches!(
        err,
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            ..
        })
    ));

    // 5. Cross-source read_file window disagreement (chunk vs tool.result) refuses.
    let mut rows = parse_rows(&raw);
    find_read_file_result_mut(&mut rows)["payload"]["text"] =
        json!("Read text file `/etc/hostname`.\n1|ripper\n2|extra");
    let mismatched = rows
        .iter()
        .map(|r| r.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let err = check_read_file_input(&mismatched, json!({"path": "/etc/hostname"}));
    assert!(matches!(
        err,
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            ..
        })
    ));
}
