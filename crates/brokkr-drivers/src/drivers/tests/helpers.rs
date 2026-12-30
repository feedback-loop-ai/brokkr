//! Shared test fixtures and invocation helpers for `drivers::*` unit tests
//! (decision 0071 rulings 5 and 9).

use std::io::Write;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::adapter_data::AdapterKind;
use crate::adapters::probe::ProbeAnswer;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::Invocation;
use crate::drivers::{
    invoke_driver, Driver, DriverError, DriverRun, HarnessDriver, LaunchContext, PromptStageError,
    SeatArgv,
};

pub(crate) fn adapter_recording(directory: &str, name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(directory)
            .join(name),
    )
    .unwrap()
}

// A replay can borrow its evidence across assertions without reading it
// before the test runs. Each call site owns its recording's storage.
macro_rules! cached_adapter_recording {
    ($harness:literal, $name:expr) => {{
        static RECORDING: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        RECORDING
            .get_or_init(|| $crate::drivers::tests::helpers::adapter_recording($harness, $name))
            .as_str()
    }};
}

pub(crate) use cached_adapter_recording;

pub(crate) fn expose_kept_anchor(anchor: &Path) -> brokkr_hands::protected::Unprotected {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let mode = 0o750;
    fs::set_permissions(anchor, fs::Permissions::from_mode(mode)).unwrap();
    brokkr_hands::protected::Unprotected::Exposed {
        at: anchor.to_path_buf(),
        owner: anchor.metadata().unwrap().uid(),
        mode,
    }
}

pub(crate) fn assert_exposed_kept_anchor(
    driver: crate::adapter_data::AdapterKind,
    error: &dyn std::error::Error,
    expected: &brokkr_hands::protected::Unprotected,
) {
    assert_eq!(
        error.source().and_then(|cause| cause.downcast_ref()),
        Some(expected)
    );
    let provider = driver.command_name();
    assert_eq!(
        error.to_string(),
        format!("{provider} could not place the durable store: {expected}")
    );
}

pub(crate) fn assert_linked_kept_site(driver: AdapterKind, error: &dyn std::error::Error) {
    let source = error
        .source()
        .and_then(|cause| cause.downcast_ref::<std::io::Error>())
        .expect("the kept-home refusal preserves the directory walk error");
    assert!(matches!(
        source.raw_os_error(),
        Some(libc::ENOTDIR | libc::ELOOP)
    ));
    let name = driver.command_name();
    assert_eq!(
        error.to_string(),
        format!("{name} could not open the kept session home: {source}")
    );
}

pub(crate) fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

/// Single-quote `raw` for POSIX `/bin/sh`, escaping embedded apostrophes so
/// `TMPDIR`-derived paths containing `'` never break test scripts.
pub(crate) fn shell_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

/// Stage an executable shim via the crate's child-staged helper (#255) so
/// parallel tests never hit `ETXTBSY` on a freshly written script.
pub(crate) fn executable(dir: &Path, name: &str, body: &str) -> String {
    crate::adapters::tests::executable(dir, name, body)
        .to_string_lossy()
        .into_owned()
}

fn build_argv_recorder(
    dir: &Path,
    name: &str,
    version_line: Option<&str>,
    argv_log: &Path,
    after_record: &str,
    stdout_body: &str,
) -> String {
    let stdout_file = dir.join(format!("{name}.stdout"));
    std::fs::write(&stdout_file, stdout_body).unwrap();
    let version_hook = version_line
        .map(|line| {
            format!(
                "if [ \"$1\" = \"--version\" ]; then printf '%s\\n' {}; exit 0; fi\n",
                shell_quote(line)
            )
        })
        .unwrap_or_default();
    let hook = if after_record.is_empty() {
        String::new()
    } else {
        format!("{after_record}\n")
    };
    let log_q = shell_quote(&argv_log.to_string_lossy());
    let out_q = shell_quote(&stdout_file.to_string_lossy());
    executable(
        dir,
        name,
        &format!(
            "#!/bin/sh\nset -e\n{version_hook}if [ \"$#\" -gt 0 ]; then printf '%s\\0' \"$@\" > {log_q}; else : > {log_q}; fi\n{hook}cat >/dev/null\ncat {out_q}\n"
        ),
    )
}

/// Build an executable shell harness that records its outgoing argv as
/// NUL-terminated records to `argv_log` (0 bytes for zero arguments, one
/// trailing NUL per argument otherwise), drains stdin, and replays
/// `stdout_body` on stdout. When `version_line` is `Some(line)`, a `--version`
/// probe prints `line` and exits 0 without touching `argv_log`.
pub(crate) fn argv_recorder_with_version(
    dir: &Path,
    name: &str,
    version_line: Option<&str>,
    argv_log: &Path,
    stdout_body: &str,
) -> String {
    build_argv_recorder(dir, name, version_line, argv_log, "", stdout_body)
}

/// Build an executable shell harness that records its outgoing argv as
/// NUL-terminated records to `argv_log`, runs `after_record` (with `set -e`
/// active), drains stdin, and replays `stdout_body` on stdout.
pub(crate) fn argv_recorder_with_hook(
    dir: &Path,
    name: &str,
    argv_log: &Path,
    after_record: &str,
    stdout_body: &str,
) -> String {
    build_argv_recorder(dir, name, None, argv_log, after_record, stdout_body)
}

/// Build an executable shell harness that records its outgoing argv as
/// NUL-terminated records to `argv_log`, drains stdin, and replays
/// `stdout_body` on stdout.
pub(crate) fn argv_recorder(dir: &Path, name: &str, argv_log: &Path, stdout_body: &str) -> String {
    build_argv_recorder(dir, name, None, argv_log, "", stdout_body)
}

/// Read exact NUL-delimited argv records written by [`argv_recorder`].
///
/// Using NUL (`0x00`) rather than newline delimiters binds argument boundaries
/// byte-for-byte even when an argument contains newlines or is empty, while an
/// empty file unambiguously represents zero arguments.
pub(crate) fn read_logged_argv(path: &Path) -> Vec<String> {
    let bytes = std::fs::read(path).expect("readable argv log");
    if bytes.is_empty() {
        return Vec::new();
    }
    let trimmed = bytes.strip_suffix(&[0]).expect("NUL-terminated argv log");
    trimmed
        .split(|&byte| byte == 0)
        .map(|arg| String::from_utf8(arg.to_vec()).expect("utf-8 argv element"))
        .collect()
}

/// Build a minimal qualified `resume_context` seat input for `shape` at
/// `version`, shared across driver unit and shipped-argv tests (decision 0071
/// ruling 5).
pub(crate) fn resume_input(shape: &str, version: &str, workdir: &str) -> Value {
    resume_input_standing(shape, version, "not applicable", "none", workdir)
}

/// [`resume_input`] for an explicit `(boundary, hands)` standing.
pub(crate) fn resume_input_standing(
    shape: &str,
    version: &str,
    boundary: &str,
    hands: &str,
    workdir: &str,
) -> Value {
    let entry = supported_resume_shape(version, &[boundary], hands);
    json!({
        "workdir": workdir,
        "role_path": "/dev/null",
        "boundary": boundary,
        "hands": hands,
        "resume_context": {"originating_harness_version": version, "assessment": {shape: entry}},
    })
}

pub(crate) fn supported_resume_shape(version: &str, boundaries: &[&str], hands: &str) -> Value {
    let evidence = json!({"interface": "i", "restrictions": "r", "root": "o", "accounting": "a"});
    json!({
        "status": "supported",
        "identity": {"version": version, "applies_to": version},
        "classes": ["work"],
        "boundaries": boundaries,
        "hands": hands,
        "evidence": evidence,
        "limitations": [],
        "reason": null,
    })
}

/// Run `body` on a worker thread and fail loudly with `timeout_msg` if the
/// worker (including thread-local teardown) does not finish within `deadline`,
/// so a deadlock regression fails `cargo test` instead of hanging the test
/// runner. Panics from the worker thread are propagated via
/// [`std::panic::resume_unwind`] rather than reported as deadlocks.
pub(crate) fn run_bounded<T: Send + 'static>(
    deadline: Duration,
    timeout_msg: &str,
    body: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(body);
    std::thread::spawn(move || {
        let _ = tx.send(worker.join());
    });
    match rx.recv_timeout(deadline) {
        Ok(Ok(value)) => value,
        Ok(Err(payload)) => std::panic::resume_unwind(payload),
        Err(_) => panic!("{timeout_msg}"),
    }
}

pub(crate) fn launch_ctx<'a>(
    bin: &'a str,
    seat: &'a SeatArgv,
    workdir: &'a str,
    input: &'a Value,
) -> LaunchContext<'a> {
    LaunchContext {
        services: crate::DriverServices::default(),
        bin,
        seat,
        prompt: "hi",
        workdir,
        input,
        session: None,
        secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
        idempotency_key: None,
    }
}

pub(crate) fn run_with<T>(
    probe: bool,
    body: impl FnOnce(&mut DriverRun<'_>) -> Result<T, DriverError>,
) -> Result<(T, Vec<(Step, Value)>), DriverError> {
    let mut probe_answer = ProbeAnswer::new(probe);
    let mut emitted = Vec::new();
    let mut emit = |data: &Emitted| emitted.push((data.step, data.row.clone()));
    let mut stage = |prompt: &str| stage_temp_prompt(prompt);
    let mut run = DriverRun::new(&mut probe_answer, &mut emit, &mut stage);
    let value = body(&mut run)?;
    Ok((value, emitted))
}

pub(crate) fn invoke_kind(
    kind: AdapterKind,
    ctx: &LaunchContext<'_>,
    probe: bool,
) -> Result<(Invocation, Vec<(Step, Value)>), DriverError> {
    run_with(probe, |run| Driver::of(kind).invoke(ctx, run))
}

pub(crate) fn invoke_custom<D: HarnessDriver>(
    driver: &D,
    ctx: &LaunchContext<'_>,
    probe: bool,
) -> Result<(Invocation, Vec<(Step, Value)>), DriverError> {
    run_with(probe, |run| invoke_driver(driver, ctx, run))
}

pub(crate) fn stage_temp_prompt(prompt: &str) -> Result<tempfile::NamedTempFile, PromptStageError> {
    let mut file = tempfile::NamedTempFile::new().expect("temp prompt file");
    file.write_all(prompt.as_bytes())
        .expect("write staged prompt");
    Ok(file)
}

#[test]
fn argv_recorder_distinguishes_zero_from_empty_arg_and_survives_apostrophe_paths() {
    let dir = tempfile::tempdir().unwrap();
    let quoted_dir = dir.path().join("operator's-tests");
    std::fs::create_dir(&quoted_dir).unwrap();
    let log = quoted_dir.join("o'clock.argv");
    let bin = argv_recorder(&quoted_dir, "rec", &log, "ok\n");

    let run_with_args = |args: &[&str]| {
        let output = std::process::Command::new(&bin)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("recorder runs");
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"ok\n");
        read_logged_argv(&log)
    };

    assert_eq!(run_with_args(&[]), Vec::<String>::new());
    assert_eq!(run_with_args(&[""]), strings(&[""]));
    assert_eq!(run_with_args(&["", ""]), strings(&["", ""]));
    assert_eq!(
        run_with_args(&["a\nb", "", "c'd"]),
        strings(&["a\nb", "", "c'd"])
    );
}

#[test]
fn run_bounded_propagates_worker_panic_and_reports_timeout() {
    use std::cell::RefCell;

    assert_eq!(run_bounded(Duration::from_secs(5), "never", || 42usize), 42);

    let panicked = std::panic::catch_unwind(|| {
        run_bounded(Duration::from_secs(5), "reported as deadlock", || {
            panic!("worker boom");
        });
    });
    let payload = panicked.expect_err("worker panic must propagate");
    assert_eq!(
        payload.downcast_ref::<&str>().copied(),
        Some("worker boom"),
        "worker panic must not be masked as timeout"
    );

    // Bounded worker wait (>> 20ms deadline) ensures an indefinite-wait mutant
    // in `run_bounded` fails `expect_err` instead of hanging the test runner.
    let worker_cap = Duration::from_secs(1);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let timed_out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_bounded(Duration::from_millis(20), "worker timed out", move || {
            let _ = release_rx.recv_timeout(worker_cap);
        });
    }));
    let _ = release_tx.send(());
    let timeout_payload = timed_out.expect_err("timeout must panic");
    assert_eq!(
        timeout_payload.downcast_ref::<String>().map(String::as_str),
        Some("worker timed out")
    );

    struct BlockOnDrop(Option<(mpsc::Receiver<()>, Duration)>);
    impl Drop for BlockOnDrop {
        fn drop(&mut self) {
            if let Some((rx, cap)) = self.0.take() {
                let _ = rx.recv_timeout(cap);
            }
        }
    }
    thread_local! {
        static TEARDOWN_BLOCK: RefCell<Option<BlockOnDrop>> = const { RefCell::new(None) };
    }
    let (teardown_tx, teardown_rx) = mpsc::channel::<()>();
    let teardown_timed_out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_bounded(Duration::from_millis(20), "teardown timed out", move || {
            TEARDOWN_BLOCK.with(|cell| {
                *cell.borrow_mut() = Some(BlockOnDrop(Some((teardown_rx, worker_cap))));
            });
            7usize
        });
    }));
    let _ = teardown_tx.send(());
    let teardown_payload = teardown_timed_out.expect_err("blocking TLS drop must time out");
    assert_eq!(
        teardown_payload
            .downcast_ref::<String>()
            .map(String::as_str),
        Some("teardown timed out")
    );
}

/// A keyed seat home under `temp`'s seat scratch tree, shared by kept-session
/// driver tests.
pub(crate) fn keyed_seat_home(temp: &Path, seat: &str) -> std::path::PathBuf {
    use brokkr_hands::hands::{Keyed, SEAT_SCRATCH};
    let root = temp.canonicalize().unwrap();
    let keyed = Keyed::of(&root, &root.join("workspace/.forge"));
    keyed
        .path()
        .join(SEAT_SCRATCH)
        .join(uuid::Uuid::from_u128(1).to_string())
        .join(seat)
}

/// Build the unboxed kept-session input two driver test suites share.
pub(crate) fn kept_session_input(mut input: Value, home: &Path, root: &Path) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/adapters/vibe.json");
    let data: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let _ = root;
    input[crate::adapter_data::KEPT_SESSION_HOME] = serde_json::json!(home);
    input["boundary"] = serde_json::json!("not applicable");
    input["hands"] = serde_json::json!("none");
    input["resume_context"] = serde_json::json!({
        "assessment": data["resume"],
        "declared_transcript_kind": data["record_kinds"]["transcript"],
        "declared_root_session_kind": data["record_kinds"]["root_session"],
    });
    input
}
