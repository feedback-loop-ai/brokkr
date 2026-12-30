use crate::drivers::tests::helpers::{launch_ctx, strings};
use crate::drivers::vibe::launch::Plan;
use crate::drivers::vibe::tests::boxed_input;
use crate::drivers::{LaunchContext, SeatArgv};
use crate::env_guard::EnvGuard;
use crate::services::{
    vibe as stage, StagedRefreshError, StagedUpdate, VibeTurn, VibeTurnCoordinator,
};
use brokkr_protocol::adapter_data::AdapterKind;
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const OIDC_MODEL: &str = "mistral-large-4-0";

#[derive(Default, Clone)]
pub(crate) struct TestCoordinator(Rc<RefCell<Vec<&'static str>>>);

struct TestTurn {
    service: TestCoordinator,
    path: PathBuf,
    digest: [u8; 32],
}

impl VibeTurnCoordinator for TestCoordinator {
    fn preview(&self, source: &Path) -> Result<stage::OidcPreview, stage::Error> {
        self.0.borrow_mut().push("preview");
        Ok(stage::preview_oidc(source))
    }

    fn prepare(
        &self,
        source: &Path,
        home: &Path,
        mask: &dyn Fn(&str, Vec<u8>),
    ) -> Result<Box<dyn VibeTurn>, stage::Error> {
        self.0.borrow_mut().push("prepare");
        stage::read_credentials(source, home, mask)?;
        let path = home.join(stage::OIDC_FILE);
        let fixture = br#"{"access_token":"test-seat"}"#;
        fs::write(&path, fixture).unwrap();
        Ok(Box::new(TestTurn {
            service: self.clone(),
            path,
            digest: stage::sha256(fixture),
        }))
    }
}

impl VibeTurn for TestTurn {
    fn coordinate(&mut self) {
        self.service.0.borrow_mut().push("coordinate");
    }

    fn verifier(&self) -> Box<dyn Fn() -> StagedUpdate> {
        let path = self.path.clone();
        let digest = self.digest;
        let events = Rc::clone(&self.service.0);
        Box::new(move || {
            let violation =
                match stage::read_bounded_regular(&path, stage::MAX_STAGED_REFRESH_BYTES) {
                    Ok(bytes) if stage::sha256(&bytes) == digest => None,
                    Ok(_) => Some(StagedRefreshError::InvalidContent { path: path.clone() }),
                    Err(err) => Some(err),
                };
            let mut secrets = Vec::new();
            if events.borrow().last() == Some(&"finalize") {
                events.borrow_mut().push("drain");
                secrets.push((stage::SECRET_NAME, b"last-secret".to_vec()));
            }
            StagedUpdate { secrets, violation }
        })
    }

    fn finalize(self: Box<Self>) {
        assert!(self.path.parent().unwrap().is_dir());
        self.service.0.borrow_mut().push("finalize");
    }
}

const INITIAL: &[u8] = br#"{"access_token":"acc-initial","refresh_token":"ref-initial"}"#;

struct OidcCase {
    service: TestCoordinator,
    _dir: tempfile::TempDir,
    root: PathBuf,
    vibe_dir: PathBuf,
}

impl OidcCase {
    fn new() -> Self {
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
        fs::write(vibe_dir.join("oidc_tokens.json"), INITIAL).unwrap();
        Self {
            service: TestCoordinator::default(),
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

    fn with_launch<T>(&self, bin: &str, run: impl FnOnce(&LaunchContext<'_>) -> T) -> T {
        let input = boxed_input(&self.root);
        let argv = SeatArgv::parse_for(
            AdapterKind::Vibe,
            &strings(&["--model", OIDC_MODEL, "--thinking", "low"]),
        );
        let work_dir = self.root.join("work");
        let mut ctx = launch_ctx(bin, &argv, work_dir.to_str().unwrap(), &input);
        ctx.services.vibe = Some(Rc::new(self.service.clone()));
        run(&ctx)
    }

    fn assert_finished(&self, started: bool) {
        let mut expected = vec!["preview", "prepare"];
        if started {
            expected.push("coordinate");
        }
        expected.extend(["finalize", "drain"]);
        assert_eq!(*self.service.0.borrow(), expected);
        assert_eq!(
            fs::read(self.vibe_dir.join(stage::OIDC_FILE)).unwrap(),
            INITIAL
        );
    }

    fn assert_substitution_refused(&self, bin: &str) {
        let _env = self.lock_oidc_env();
        self.with_launch(bin, |launch| {
            let plan = Plan::build(launch, false).unwrap();
            let expected = plan.vibe_home.join("oidc_tokens.json");
            assert!(matches!(
                super::invoke(plan, launch, None, &mut |_| {}),
                Err(super::TurnError::Staged(StagedRefreshError::InvalidContent { path }))
                    if path == expected
            ));
        });
    }
}

#[test]
fn signal_error_and_drop_never_promote_child_credentials() {
    let rotated_str = r#"{"access_token":"acc-signal"}"#;

    // 1. Child rotates VIBE_HOME/oidc_tokens.json then dies on SIGTERM (timeout/cancel signal).
    let case = OidcCase::new();
    let bin = case.write_script(
        "fake-vibe-signal.sh",
        &format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "vibe 3.2.9"; exit 0; fi
printf '%s' '{rotated_str}' > "$VIBE_HOME/oidc_tokens.json"
kill -TERM $$
"#
        ),
    );
    case.assert_substitution_refused(&bin);
    case.assert_finished(true);

    // 2. Child rotates VIBE_HOME/oidc_tokens.json then emits malformed row causing TurnError::Row.
    let rotated_err_str = r#"{"access_token":"acc-err"}"#;
    let case_err = OidcCase::new();
    let bin_err = case_err.write_script(
        "fake-vibe-err.sh",
        &format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "vibe 3.2.9"; exit 0; fi
printf '%s' '{rotated_err_str}' > "$VIBE_HOME/oidc_tokens.json"
echo 'not-valid-ndjson'
exit 1
"#
        ),
    );
    case_err.assert_substitution_refused(&bin_err);
    case_err.assert_finished(true);

    // 3. Direct Plan::drop without invoke discards a forged staged file before removing VIBE_HOME.
    let rotated_drop = br#"{"access_token":"acc-drop","refresh_token":"ref-drop"}"#;
    let case_drop = OidcCase::new();
    {
        let _env = case_drop.lock_oidc_env();
        case_drop.with_launch("vibe", |launch| {
            let plan = Plan::build(launch, false).unwrap();
            fs::write(plan.vibe_home.join("oidc_tokens.json"), rotated_drop).unwrap();
        });
    }
    case_drop.assert_finished(false);
}

#[test]
fn cancel_timeout_and_spawn_failure_finalize_before_releasing_output() {
    for signal in [Some("TERM"), Some("ALRM"), None] {
        let case = OidcCase::new();
        let _env = case.lock_oidc_env();
        let bin = match signal {
            Some(name) => case.write_script(
                "interrupted",
                &format!("#!/bin/sh\necho last-secret >&2\nkill -{name} $$\n"),
            ),
            None => case.root.join("absent").to_str().unwrap().to_owned(),
        };
        case.with_launch(&bin, |launch| {
            let plan = Plan::build(launch, false).unwrap();
            let home = plan.vibe_home.clone();
            let result = super::invoke(plan, launch, None, &mut |_| {});
            if signal.is_some() {
                let inv = result.unwrap();
                assert_eq!(inv.exit_code, -1);
                assert_eq!(inv.stderr.trim(), "[secret:VIBE_OIDC_TOKEN]");
            } else {
                assert!(matches!(result, Err(super::TurnError::Spawn(_))));
            }
            assert!(!home.exists());
            assert_eq!(launch.secrets.verify_staged(), Ok(()));
            case.assert_finished(true);
        });
    }
}

#[test]
fn latched_staged_violation_prevents_spawn_and_host_promotion() {
    let case = OidcCase::new();
    let _env = case.lock_oidc_env();
    let marker = case.root.join("spawned");
    let bin = case.write_script(
        "must-not-run",
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    case.with_launch(&bin, |launch| {
        let plan = Plan::build(launch, false).unwrap();
        let path = plan.vibe_home.join(stage::OIDC_FILE);
        let original = fs::read(&path).unwrap();
        fs::write(&path, br#"{"access_token":"forged"}"#).unwrap();
        launch.secrets.refresh();
        fs::write(&path, original).unwrap();
        let error = StagedRefreshError::InvalidContent { path };
        let result = super::invoke(plan, launch, None, &mut |_| {});
        assert!(!marker.exists());
        assert!(matches!(result, Err(super::TurnError::Staged(actual)) if actual == error));
        assert_eq!(launch.secrets.verify_staged(), Err(error));
        case.assert_finished(true);
    });
}
