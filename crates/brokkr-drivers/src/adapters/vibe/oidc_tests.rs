use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use brokkr_protocol::adapter_data::AdapterKind;
use serde_json::Value;

use crate::adapters::step::Step;
use crate::adapters::Invocation;
use crate::drivers::secret_mask::AttemptSecrets;
use crate::drivers::tests::helpers::{invoke_custom, launch_ctx, strings};
use crate::drivers::vibe::launch::Plan;
use crate::drivers::vibe::oidc_sync::tests::oidc_doc;
use crate::drivers::vibe::tests::boxed_input;
use crate::drivers::vibe::VibeDriver;
use crate::drivers::{DriverError, SeatArgv};
use crate::env_guard::EnvGuard;

const OIDC_MODEL: &str = "mistral-large-4-0";

struct OidcCase {
    _dir: tempfile::TempDir,
    root: PathBuf,
    vibe_dir: PathBuf,
}

impl OidcCase {
    fn new(initial_oidc: &[u8]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let vibe_dir = root.join(".vibe");
        for path in [
            root.join("work"),
            root.join("scratch"),
            root.join("artifacts"),
            vibe_dir.clone(),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        fs::write(vibe_dir.join("oidc_tokens.json"), initial_oidc).unwrap();
        Self {
            _dir: dir,
            root,
            vibe_dir,
        }
    }

    fn lock_oidc_env(&self) -> EnvGuard {
        let mut guard = EnvGuard::lock();
        guard.set("HOME", self.root.to_str().unwrap());
        guard.remove("MISTRAL_API_KEY");
        guard
    }

    fn write_script(&self, name: &str, body: &str) -> String {
        let path = self.root.join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn run_boxed(&self, bin: &str) -> Result<(Invocation, Vec<(Step, Value)>), DriverError> {
        let input = boxed_input(&self.root);
        let argv = SeatArgv::parse_for(
            AdapterKind::Vibe,
            &strings(&["--model", OIDC_MODEL, "--thinking", "low"]),
        );
        let work_dir = self.root.join("work");
        let mut launch = launch_ctx(bin, &argv, work_dir.to_str().unwrap(), &input);
        launch.secrets = AttemptSecrets::new(Vec::new());
        invoke_custom(&VibeDriver, &launch, false)
    }

    fn invoke(&self, bin: &str) -> Result<(Invocation, Vec<(Step, Value)>), DriverError> {
        let _env = self.lock_oidc_env();
        self.run_boxed(bin)
    }
}

#[test]
fn signal_and_error_exit_paths_sync_rotated_oidc_back_to_host() {
    let initial = oidc_doc("acc-initial", "ref-initial");
    let rotated = oidc_doc("acc-signal", "ref-signal");
    let rotated_str = String::from_utf8(rotated.clone()).unwrap();

    // 1. Child rotates VIBE_HOME/oidc_tokens.json then dies on SIGTERM (timeout/cancel signal).
    let case = OidcCase::new(&initial);
    let bin = case.write_script(
        "fake-vibe-signal.sh",
        &format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "vibe 3.2.7"; exit 0; fi
printf '%s' '{rotated_str}' > "$VIBE_HOME/oidc_tokens.json"
kill -TERM $$
"#
        ),
    );
    let (inv, _) = case
        .invoke(&bin)
        .expect("signal exit settles as signal invocation");
    assert_eq!(inv.exit_code, -1);
    assert_eq!(
        fs::read(case.vibe_dir.join("oidc_tokens.json")).unwrap(),
        rotated
    );

    // 2. Child rotates VIBE_HOME/oidc_tokens.json then emits malformed row causing TurnError::Row.
    let rotated_err = oidc_doc("acc-err", "ref-err");
    let rotated_err_str = String::from_utf8(rotated_err.clone()).unwrap();
    let case_err = OidcCase::new(&initial);
    let bin_err = case_err.write_script(
        "fake-vibe-err.sh",
        &format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "vibe 3.2.7"; exit 0; fi
printf '%s' '{rotated_err_str}' > "$VIBE_HOME/oidc_tokens.json"
echo 'not-valid-ndjson'
exit 1
"#
        ),
    );
    match case_err.invoke(&bin_err) {
        Err(DriverError::MaskedVibe(msg)) => {
            assert_eq!(msg, "vibe wrote an unreadable stream row");
        }
        Err(other) => panic!("expected TurnError::Row mapped to MaskedVibe, got {other:?}"),
        Ok((inv, _)) => panic!(
            "expected TurnError::Row mapped to MaskedVibe, got Ok(exit_code={})",
            inv.exit_code
        ),
    }
    assert_eq!(
        fs::read(case_err.vibe_dir.join("oidc_tokens.json")).unwrap(),
        rotated_err
    );

    // 3. Direct Plan::drop without invoke still syncs a rotated staged file before removing VIBE_HOME.
    let rotated_drop = oidc_doc("acc-drop", "ref-drop");
    let case_drop = OidcCase::new(&initial);
    {
        let _env = case_drop.lock_oidc_env();
        let input = boxed_input(&case_drop.root);
        let argv = SeatArgv::parse_for(
            AdapterKind::Vibe,
            &strings(&["--model", OIDC_MODEL, "--thinking", "low"]),
        );
        let work_dir = case_drop.root.join("work");
        let mut launch = launch_ctx("vibe", &argv, work_dir.to_str().unwrap(), &input);
        launch.secrets = AttemptSecrets::new(Vec::new());
        let plan = Plan::build(&launch, false).unwrap();
        fs::write(plan.vibe_home.join("oidc_tokens.json"), &rotated_drop).unwrap();
    }
    assert_eq!(
        fs::read(case_drop.vibe_dir.join("oidc_tokens.json")).unwrap(),
        rotated_drop
    );
}

#[test]
fn live_turn_syncs_rotation_before_exit_and_masks_sibling_pulled_secrets() {
    let initial = oidc_doc("acc-init", "ref-init");
    let sibling = oidc_doc("SIBLING-ACC-SECRET", "SIBLING-REF-SECRET");
    let child_rotated = oidc_doc("CHILD-ACC-ROTATED", "CHILD-REF-ROTATED");
    let child_rotated_str = String::from_utf8(child_rotated.clone()).unwrap();
    let case = OidcCase::new(&initial);
    let ready_marker = case.root.join("ready");

    // Fake vibe signals readiness, waits until the live watcher propagates the
    // sibling's rotated token into its isolated VIBE_HOME, immediately rotates
    // VIBE_HOME/oidc_tokens.json to a newer child token BEFORE emitting any
    // stdout line (so AttemptSecrets never observes SIBLING-ACC-SECRET on disk
    // and masking genuinely depends on Plan::absorb_oidc_masks), then prints
    // the pulled sibling secret on stdout and exits cleanly.
    let bin = case.write_script(
        "fake-vibe-live.sh",
        &format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "vibe 3.2.7"; exit 0; fi
SESSION=""
OUTDIR=""
while [ $# -gt 0 ]; do
  case "$1" in
    --session-id) SESSION="$2"; shift 2 ;;
    --output-dir) OUTDIR="$2"; shift 2 ;;
    *) shift ;;
  esac
done
touch '{ready}'
i=0
TOKEN=""
while [ $i -lt 250 ]; do
  TOKEN="$(cat "$VIBE_HOME/oidc_tokens.json")"
  case "$TOKEN" in
    *SIBLING-ACC-SECRET*) break ;;
  esac
  sleep 0.02
  i=$((i + 1))
done
case "$TOKEN" in
  *SIBLING-ACC-SECRET*) ;;
  *) echo "sibling token was not propagated" >&2; exit 2 ;;
esac
printf '%s' '{child_rotated_str}' > "$VIBE_HOME/.oidc.tmp"
mv "$VIBE_HOME/.oidc.tmp" "$VIBE_HOME/oidc_tokens.json"
printf '{{"type":"message","role":"assistant","sessionId":"%s","turnId":"t1","content":"saw SIBLING-ACC-SECRET"}}\n' "$SESSION"
cat > "$OUTDIR/export.json" <<JSON
{{"schema_version":1,"vibe_version":"3.2.7","session_id":"$SESSION","outcome":"finished","steps":1,"stop_reason":"end_turn","error":null,"warnings":[],"config":{{"active_model":"mistral-large-4-0"}},"usage":{{"input_tokens":1,"output_tokens":1,"cached_input_tokens":0,"total_tokens":2}},"cost_usd":0.0}}
JSON
exit 0
"#,
            ready = ready_marker.display(),
        ),
    );

    let host_oidc = case.vibe_dir.join("oidc_tokens.json");
    let ready_watch = ready_marker.clone();
    let sibling_bytes = sibling.clone();
    let _env = case.lock_oidc_env();
    let sibling_thread = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready_watch.exists() {
            assert!(Instant::now() < deadline, "fake vibe did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::write(&host_oidc, &sibling_bytes).unwrap();
    });

    let (inv, _) = case
        .run_boxed(&bin)
        .expect("boxed OIDC turn succeeds with sibling pull");
    sibling_thread.join().unwrap();

    assert_eq!(inv.exit_code, 0);
    let answer = inv.answer.unwrap().as_str().unwrap().to_owned();
    assert!(
        !answer.contains("SIBLING-ACC-SECRET"),
        "pulled sibling secret leaked into answer: {answer}"
    );
    assert!(answer.contains("[secret:VIBE_OIDC_TOKEN]"));
    assert_eq!(
        fs::read(case.vibe_dir.join("oidc_tokens.json")).unwrap(),
        child_rotated
    );
}

#[test]
fn plan_sync_oidc_reverted_latches_sync_and_blocks_host_promotion() {
    let initial = oidc_doc("REVERT-INIT-ACC", "REVERT-INIT-REF");
    let rotated = oidc_doc("REVERT-NEW-ACC", "REVERT-NEW-REF");
    let v3_after_revert = oidc_doc("REVERT-V3-ACC", "REVERT-V3-REF");
    let v3_after_invalid = oidc_doc("INVALID-V3-ACC", "INVALID-V3-REF");

    let assert_violation_blocks_promotion =
        |v3: &[u8], trigger_violation: &dyn Fn(&Plan, &AttemptSecrets)| {
            let case = OidcCase::new(&initial);
            let _env = case.lock_oidc_env();
            let input = boxed_input(&case.root);
            let argv = SeatArgv::parse_for(
                AdapterKind::Vibe,
                &strings(&["--model", OIDC_MODEL, "--thinking", "low"]),
            );
            let work_dir = case.root.join("work");
            let mut launch = launch_ctx("vibe", &argv, work_dir.to_str().unwrap(), &input);
            launch.secrets = AttemptSecrets::new(Vec::new());
            let plan = Plan::build(&launch, false).unwrap();

            trigger_violation(&plan, &launch.secrets);

            // Keep host at `initial`, write a brand-new valid `v3` to staged, and
            // verify `sync_oidc_reverted` blocks promotion on both explicit sync and drop.
            fs::write(plan.vibe_home.join("oidc_tokens.json"), v3).unwrap();
            plan.sync_oidc_reverted(&launch);
            plan.sync_refreshed_oidc();
            drop(plan);
            assert_eq!(
                fs::read(case.vibe_dir.join("oidc_tokens.json")).unwrap(),
                initial
            );
        };

    // 1. Reverted violation.
    assert_violation_blocks_promotion(&v3_after_revert, &|plan, secrets| {
        fs::write(plan.vibe_home.join("oidc_tokens.json"), &rotated).unwrap();
        secrets.refresh();
        fs::write(plan.vibe_home.join("oidc_tokens.json"), &initial).unwrap();
        secrets.refresh();
        assert!(matches!(
            secrets.violation(),
            Some(crate::drivers::secret_mask::StagedRefreshError::Reverted { .. })
        ));
    });

    // 2. Non-Reverted violation (`InvalidContent`) must also latch `OidcSync`.
    assert_violation_blocks_promotion(&v3_after_invalid, &|plan, secrets| {
        fs::write(plan.vibe_home.join("oidc_tokens.json"), b"{}").unwrap();
        secrets.refresh();
        assert!(matches!(
            secrets.violation(),
            Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { .. })
        ));
    });
}
