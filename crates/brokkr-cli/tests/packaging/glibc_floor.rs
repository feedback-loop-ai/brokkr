//! Issue #1530: the published Linux release binaries run on glibc 2.28 and
//! later, held by one recorded floor (`packaging/glibc-floor.txt`), one pinned
//! image table (`packaging/linux-release-images.txt`), and one build/verify
//! script shared by `release.yml` and `ci.yml`.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

use crate::json5;
use crate::workflow::{ActionMatch, Step, Workflow};
use crate::workspace_root::{read, workspace};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum FloorViolation {
    #[error("workflow did not parse: {0}")]
    WorkflowParse(String),
    #[error("missing job `{0}`")]
    MissingJob(&'static str),
    #[error("missing step `{0}`")]
    MissingStep(&'static str),
    #[error("step `{step}` must carry `if: {expected}`, found {found:?}")]
    WrongStepIf {
        step: &'static str,
        expected: &'static str,
        found: Option<String>,
    },
    #[error("step `{step}` lacks expected command fragment `{fragment}`")]
    MissingFragment {
        step: &'static str,
        fragment: &'static str,
    },
    #[error("step `{step}` env `{key}` must be `{expected}`, found {found:?}")]
    WrongEnv {
        step: &'static str,
        key: &'static str,
        expected: &'static str,
        found: Option<String>,
    },
    #[error("step `{earlier}` must precede `{later}`")]
    WrongOrder {
        earlier: &'static str,
        later: &'static str,
    },
    #[error("`release-binary` must run on `ubuntu-24.04`, found {0:?}")]
    WrongRunner(Option<String>),
    #[error("`release-binary` rust-cache must key on `packaging/linux-release-images.txt`")]
    MissingCacheImageKey,
    #[error("`packaging/glibc-floor.txt` holds an invalid floor: `{0}`")]
    InvalidFloor(String),
    #[error("document `{doc}` does not state recorded floor `glibc {floor}`")]
    DocFloorDrift { doc: String, floor: String },
    #[error("workflow `{workflow}` hardcodes floor `{floor}` instead of reading packaging/glibc-floor.txt")]
    HardcodedFloorInWorkflow { workflow: String, floor: String },
    #[error("image table line `{0}` is malformed or unpinned")]
    MalformedImagePin(String),
    #[error("image table keys {found:?} do not match required {expected:?}")]
    WrongImageKeys {
        expected: Vec<String>,
        found: Vec<String>,
    },
    #[error("Renovate regex for linux-release-images.txt did not match key `{0}`")]
    RenovateMissedImage(String),
    #[error("Renovate does not restrict ubuntu/almalinux check images to digest-only updates")]
    RenovateUnboundedCheckImages,
}

fn step_index(steps: &[Step], name: &'static str) -> Result<usize, FloorViolation> {
    steps
        .iter()
        .position(|s| s.name.as_deref() == Some(name))
        .ok_or(FloorViolation::MissingStep(name))
}

fn require_step_if(
    step: &Step,
    name: &'static str,
    expected: &'static str,
) -> Result<(), FloorViolation> {
    if step.if_cond.as_deref() != Some(expected) {
        return Err(FloorViolation::WrongStepIf {
            step: name,
            expected,
            found: step.if_cond.clone(),
        });
    }
    Ok(())
}

fn require_step_env(
    step: &Step,
    name: &'static str,
    key: &'static str,
    expected: &'static str,
) -> Result<(), FloorViolation> {
    if step.env_value(key) != Some(expected) {
        return Err(FloorViolation::WrongEnv {
            step: name,
            key,
            expected,
            found: step.env_value(key).map(str::to_string),
        });
    }
    Ok(())
}

fn require_run_contains(
    step: &Step,
    name: &'static str,
    fragment: &'static str,
) -> Result<(), FloorViolation> {
    let ok = step.run.as_deref().is_some_and(|r| r.contains(fragment));
    if !ok {
        return Err(FloorViolation::MissingFragment {
            step: name,
            fragment,
        });
    }
    Ok(())
}

fn require_order(
    pairs: &[(&'static str, usize, &'static str, usize)],
) -> Result<(), FloorViolation> {
    for &(earlier, e_idx, later, l_idx) in pairs {
        if e_idx >= l_idx {
            return Err(FloorViolation::WrongOrder { earlier, later });
        }
    }
    Ok(())
}

fn check_release_glibc_floor(release_yml: &str) -> Result<(), FloorViolation> {
    let wf =
        Workflow::parse(release_yml).map_err(|e| FloorViolation::WorkflowParse(e.to_string()))?;
    let build = wf.job("build").ok_or(FloorViolation::MissingJob("build"))?;
    let steps = &build.steps;

    let linux_build_idx = step_index(steps, "build (linux at glibc floor)")?;
    let verify_idx = step_index(steps, "verify glibc floor and older distributions")?;
    let macos_build_idx = step_index(steps, "build (macOS)")?;
    let tar_idx = step_index(steps, "package")?;
    let pkg_idx = step_index(steps, "package (linux .deb and .rpm)")?;
    let attest_idx = step_index(steps, "attest packaged binary and checksum")?;

    let lb = &steps[linux_build_idx];
    require_step_if(lb, "build (linux at glibc floor)", "matrix.nfpm_arch")?;
    require_step_env(
        lb,
        "build (linux at glibc floor)",
        "BROKKR_TARGET",
        "${{ matrix.target }}",
    )?;
    require_run_contains(
        lb,
        "build (linux at glibc floor)",
        r#"bash scripts/linux-release.sh build --target "${BROKKR_TARGET}""#,
    )?;

    let vf = &steps[verify_idx];
    require_step_if(
        vf,
        "verify glibc floor and older distributions",
        "matrix.nfpm_arch",
    )?;
    require_step_env(
        vf,
        "verify glibc floor and older distributions",
        "BROKKR_BINARY",
        "target/${{ matrix.target }}/release/brokkr",
    )?;
    require_run_contains(
        vf,
        "verify glibc floor and older distributions",
        r#"bash scripts/glibc-floor.sh "${BROKKR_BINARY}""#,
    )?;
    require_run_contains(
        vf,
        "verify glibc floor and older distributions",
        r#"bash scripts/linux-release.sh verify "${BROKKR_BINARY}""#,
    )?;

    let mb = &steps[macos_build_idx];
    require_step_if(mb, "build (macOS)", "matrix.os == 'macos-latest'")?;
    require_run_contains(
        mb,
        "build (macOS)",
        "cargo build --release --locked -p brokkr-cli --target ${{ matrix.target }}",
    )?;

    require_order(&[
        (
            "build (linux at glibc floor)",
            linux_build_idx,
            "verify glibc floor and older distributions",
            verify_idx,
        ),
        (
            "verify glibc floor and older distributions",
            verify_idx,
            "package",
            tar_idx,
        ),
        ("package", tar_idx, "package (linux .deb and .rpm)", pkg_idx),
        (
            "package (linux .deb and .rpm)",
            pkg_idx,
            "attest packaged binary and checksum",
            attest_idx,
        ),
    ])
}

fn check_ci_release_binary_floor(ci_yml: &str) -> Result<(), FloorViolation> {
    let wf = Workflow::parse(ci_yml).map_err(|e| FloorViolation::WorkflowParse(e.to_string()))?;
    let job = wf
        .job("release-binary")
        .ok_or(FloorViolation::MissingJob("release-binary"))?;

    let runner = job.runs_on.as_ref().and_then(|r| r.as_str());
    if runner != Some("ubuntu-24.04") {
        return Err(FloorViolation::WrongRunner(runner.map(str::to_string)));
    }

    let has_cache_key = job.steps.iter().any(|s| {
        matches!(
            s.action_match("Swatinem/rust-cache"),
            Some(ActionMatch::Exact)
        ) && s
            .with_str("key")
            .is_some_and(|k| k.contains("packaging/linux-release-images.txt"))
    });
    if !has_cache_key {
        return Err(FloorViolation::MissingCacheImageKey);
    }

    let find_run = |needle: &'static str| -> Result<usize, FloorViolation> {
        job.steps
            .iter()
            .position(|s| s.run.as_deref() == Some(needle))
            .ok_or(FloorViolation::MissingStep(needle))
    };

    let build_idx = find_run("bash scripts/linux-release.sh build")?;
    let floor_idx = find_run("bash scripts/glibc-floor.sh target/release/brokkr")?;
    let verify_idx = find_run("bash scripts/linux-release.sh verify target/release/brokkr")?;
    let size_idx =
        find_run("bash scripts/binary-size.sh target/release/brokkr quality/binary-size.json")?;
    let upload_idx = job
        .steps
        .iter()
        .position(|s| {
            matches!(
                s.action_match("actions/upload-artifact"),
                Some(ActionMatch::Exact)
            )
        })
        .ok_or(FloorViolation::MissingStep("actions/upload-artifact"))?;

    require_order(&[
        ("build", build_idx, "glibc-floor", floor_idx),
        ("glibc-floor", floor_idx, "verify", verify_idx),
        ("verify", verify_idx, "binary-size", size_idx),
        ("binary-size", size_idx, "upload-artifact", upload_idx),
    ])
}

fn check_recorded_floor_and_docs(
    raw_floor: &str,
    docs: &[(&str, &str)],
    workflows: &[(&str, &str)],
) -> Result<String, FloorViolation> {
    let lines: Vec<&str> = raw_floor.lines().collect();
    if lines.len() != 1 || !is_valid_glibc_version(lines[0]) {
        return Err(FloorViolation::InvalidFloor(raw_floor.trim().to_string()));
    }
    let floor = lines[0].to_string();
    let expected = format!("glibc {floor}");
    for &(doc, text) in docs {
        if !text.contains(&expected) {
            return Err(FloorViolation::DocFloorDrift {
                doc: doc.to_string(),
                floor,
            });
        }
    }
    for &(wf, text) in workflows {
        if text.contains(&floor) {
            return Err(FloorViolation::HardcodedFloorInWorkflow {
                workflow: wf.to_string(),
                floor,
            });
        }
    }
    Ok(floor)
}

fn is_valid_glibc_version(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return false;
    }
    let valid_part = |part: &str, allow_zero: bool| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && ((part == "0" && allow_zero) || !part.starts_with('0'))
    };
    valid_part(parts[0], false)
        && valid_part(parts[1], true)
        && parts.get(2).is_none_or(|p| valid_part(p, true))
}

fn split_pinned_image_line(line: &str) -> Option<(&str, &str, &str, &str)> {
    let (key, rest) = line.split_once(' ')?;
    if key.is_empty()
        || !key
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    {
        return None;
    }
    let (name_and_tag, digest) = rest.split_once("@sha256:")?;
    let (dep_name, tag) = name_and_tag.split_once(':')?;
    let name_ok = !dep_name.is_empty()
        && dep_name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'/' | b'-'));
    let tag_ok = !tag.is_empty()
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    let digest_ok = digest.len() == 64
        && digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (name_ok && tag_ok && digest_ok).then_some((key, dep_name, tag, digest))
}

fn parse_pinned_images(
    images_text: &str,
) -> Result<(BTreeMap<String, String>, Vec<&str>), FloorViolation> {
    let mut pins = BTreeMap::new();
    let mut raw_lines = Vec::new();
    for line in images_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, ..)) = split_pinned_image_line(line) else {
            return Err(FloorViolation::MalformedImagePin(line.to_string()));
        };
        let image = line.split_once(' ').unwrap().1;
        if pins.insert(key.to_string(), image.to_string()).is_some() {
            return Err(FloorViolation::MalformedImagePin(line.to_string()));
        }
        raw_lines.push(line);
    }
    let expected: Vec<String> = [
        "build-aarch64",
        "build-x86_64",
        "check-floor-almalinux-8",
        "check-ubuntu-22-04",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let found: Vec<String> = pins.keys().cloned().collect();
    if found != expected {
        return Err(FloorViolation::WrongImageKeys { expected, found });
    }
    Ok((pins, raw_lines))
}

fn check_renovate_image_rules(
    raw_lines: &[&str],
    renovate_json5: &str,
) -> Result<(), FloorViolation> {
    let parsed = json5::parse_json5(renovate_json5)
        .map_err(|e| FloorViolation::WorkflowParse(e.to_string()))?;
    let obj = parsed.as_object().expect("renovate root object");
    let managers = obj["customManagers"].as_array().expect("customManagers");
    let pattern = managers
        .iter()
        .find_map(|m| {
            let m = m.as_object()?;
            let pats = m.get("managerFilePatterns")?.as_array()?;
            let matches_file = pats
                .iter()
                .any(|p| p.as_str() == Some("/^packaging/linux-release-images\\.txt$/"));
            if matches_file {
                m.get("matchStrings")?.as_array()?.first()?.as_str()
            } else {
                None
            }
        })
        .ok_or_else(|| FloorViolation::RenovateMissedImage("customManager missing".to_string()))?;

    let expected_suffix =
        " (?<depName>[a-z0-9._/-]+):(?<currentValue>[A-Za-z0-9._-]+)@(?<currentDigest>sha256:[0-9a-f]{64})";
    let key_class = pattern
        .strip_prefix("^[")
        .and_then(|s| s.strip_suffix(&format!("]+{expected_suffix}")));
    for &line in raw_lines {
        let Some((key, ..)) = split_pinned_image_line(line) else {
            return Err(FloorViolation::MalformedImagePin(line.to_string()));
        };
        let key_ok = key_class.is_some_and(|cls| {
            key.chars().all(|c| {
                (c.is_ascii_lowercase() && cls.contains("a-z"))
                    || (c.is_ascii_digit() && cls.contains("0-9"))
                    || cls.contains(c)
            })
        });
        if !key_ok {
            return Err(FloorViolation::RenovateMissedImage(key.to_string()));
        }
    }

    let rules = obj["packageRules"].as_array().expect("packageRules");
    if !rules.iter().any(rule_locks_check_images) {
        return Err(FloorViolation::RenovateUnboundedCheckImages);
    }
    Ok(())
}

fn rule_locks_check_images(rule: &json5::Json5Value) -> bool {
    let Some(r) = rule.as_object() else {
        return false;
    };
    let str_list = |key: &str| -> Vec<&str> {
        r.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default()
    };
    let deps = str_list("matchDepNames");
    let types = str_list("matchUpdateTypes");
    matches!(r.get("enabled"), Some(json5::Json5Value::Bool(false)))
        && deps.contains(&"ubuntu")
        && deps.contains(&"almalinux")
        && types.contains(&"major")
        && types.contains(&"minor")
        && types.contains(&"patch")
        && !types.contains(&"digest")
}

fn check_images_and_renovate(
    images_text: &str,
    renovate_json5: &str,
) -> Result<BTreeMap<String, String>, FloorViolation> {
    let (pins, raw_lines) = parse_pinned_images(images_text)?;
    check_renovate_image_rules(&raw_lines, renovate_json5)?;
    Ok(pins)
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

fn run_with_stub_path(
    script: &str,
    args: &[&str],
    stub_dir: &Path,
    envs: &[(&str, &str)],
) -> Output {
    let base_path = std::env::var("PATH").unwrap_or_default();
    let joined_path = format!("{}:{base_path}", stub_dir.display());
    let mut cmd = Command::new("bash");
    cmd.current_dir(workspace())
        .arg(script)
        .args(args)
        .env("PATH", joined_path);
    for &(k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run script")
}

#[test]
fn release_workflow_builds_linux_at_glibc_floor_and_verifies_before_packaging() {
    let release = read(".github/workflows/release.yml");
    assert_eq!(check_release_glibc_floor(&release), Ok(()));

    let raw_build = release.replace(
        r#"bash scripts/linux-release.sh build --target "${BROKKR_TARGET}""#,
        "cargo build --release --locked -p brokkr-cli --target ${{ matrix.target }}",
    );
    assert_eq!(
        check_release_glibc_floor(&raw_build),
        Err(FloorViolation::MissingFragment {
            step: "build (linux at glibc floor)",
            fragment: r#"bash scripts/linux-release.sh build --target "${BROKKR_TARGET}""#,
        })
    );

    let no_floor = release.replace(
        r#"          bash scripts/glibc-floor.sh "${BROKKR_BINARY}""#,
        "          true",
    );
    assert_eq!(
        check_release_glibc_floor(&no_floor),
        Err(FloorViolation::MissingFragment {
            step: "verify glibc floor and older distributions",
            fragment: r#"bash scripts/glibc-floor.sh "${BROKKR_BINARY}""#,
        })
    );

    let no_verify = release.replace(
        r#"          bash scripts/linux-release.sh verify "${BROKKR_BINARY}""#,
        "          true",
    );
    assert_eq!(
        check_release_glibc_floor(&no_verify),
        Err(FloorViolation::MissingFragment {
            step: "verify glibc floor and older distributions",
            fragment: r#"bash scripts/linux-release.sh verify "${BROKKR_BINARY}""#,
        })
    );

    let verify_block = concat!(
        "      - name: verify glibc floor and older distributions\n",
        "        if: matrix.nfpm_arch\n",
        "        env:\n",
        "          BROKKR_BINARY: target/${{ matrix.target }}/release/brokkr\n",
        "        run: |\n",
        "          bash scripts/glibc-floor.sh \"${BROKKR_BINARY}\"\n",
        "          bash scripts/linux-release.sh verify \"${BROKKR_BINARY}\"\n",
    );
    assert!(release.contains(verify_block));
    let swapped = release.replacen(verify_block, "", 1).replacen(
        "      - uses: actions/setup-go@",
        &format!("{verify_block}      - uses: actions/setup-go@"),
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&swapped),
        Err(FloorViolation::WrongOrder {
            earlier: "verify glibc floor and older distributions",
            later: "package",
        })
    );
}

#[test]
fn ci_release_binary_runs_on_hosted_runner_with_floor_build_and_checks() {
    let ci = read(".github/workflows/ci.yml");
    assert_eq!(check_ci_release_binary_floor(&ci), Ok(()));

    let local_routed = ci.replacen(
        "    runs-on: ubuntu-24.04\n    timeout-minutes: 20\n    steps:\n      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n        with:\n          persist-credentials: false\n      - uses: dtolnay/rust-toolchain@02cb101ec7c40f2c49e1d9714d64511d8e1b74de # master\n        with:\n          toolchain: 1.98.0\n      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n        with:\n          key: ${{ hashFiles('packaging/linux-release-images.txt') }}",
        "    runs-on: ${{ fromJSON(vars.BROKKR_LOCAL_CI == 'true' && '[\"self-hosted\"]' || '[\"ubuntu-24.04\"]') }}\n    timeout-minutes: 20\n    steps:\n      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0\n        with:\n          persist-credentials: false\n      - uses: dtolnay/rust-toolchain@02cb101ec7c40f2c49e1d9714d64511d8e1b74de # master\n        with:\n          toolchain: 1.98.0\n      - uses: Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6 # v2.9.2\n        with:\n          key: ${{ hashFiles('packaging/linux-release-images.txt') }}",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&local_routed),
        Err(FloorViolation::WrongRunner(Some(
            "${{ fromJSON(vars.BROKKR_LOCAL_CI == 'true' && '[\"self-hosted\"]' || '[\"ubuntu-24.04\"]') }}".to_string(),
        )))
    );

    let no_floor = ci.replacen(
        "      - run: bash scripts/glibc-floor.sh target/release/brokkr\n",
        "",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&no_floor),
        Err(FloorViolation::MissingStep(
            "bash scripts/glibc-floor.sh target/release/brokkr"
        ))
    );

    let no_verify = ci.replacen(
        "      - run: bash scripts/linux-release.sh verify target/release/brokkr\n",
        "",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&no_verify),
        Err(FloorViolation::MissingStep(
            "bash scripts/linux-release.sh verify target/release/brokkr"
        ))
    );
}

#[test]
fn recorded_glibc_floor_matches_every_doc_and_is_not_duplicated_in_workflows() {
    let floor_raw = read("packaging/glibc-floor.txt");
    let quickstart = read("docs/guides/quickstart.md");
    let pkg_readme = read("packaging/README.md");
    let pages_index = read("packaging/pages/index.html");
    let unreleased = read("docs/releases/unreleased.md");
    let release_yml = read(".github/workflows/release.yml");
    let ci_yml = read(".github/workflows/ci.yml");

    let docs = [
        ("docs/guides/quickstart.md", quickstart.as_str()),
        ("packaging/README.md", pkg_readme.as_str()),
        ("packaging/pages/index.html", pages_index.as_str()),
        ("docs/releases/unreleased.md", unreleased.as_str()),
    ];
    let wfs = [
        (".github/workflows/release.yml", release_yml.as_str()),
        (".github/workflows/ci.yml", ci_yml.as_str()),
    ];

    assert_eq!(
        check_recorded_floor_and_docs(&floor_raw, &docs, &wfs),
        Ok("2.28".to_string())
    );

    assert_eq!(
        check_recorded_floor_and_docs("2.31\n", &docs, &wfs),
        Err(FloorViolation::DocFloorDrift {
            doc: "docs/guides/quickstart.md".to_string(),
            floor: "2.31".to_string(),
        })
    );

    let drifted_pkg = pkg_readme.replace("glibc 2.28", "glibc 2.31");
    let drifted_docs = [
        ("docs/guides/quickstart.md", quickstart.as_str()),
        ("packaging/README.md", drifted_pkg.as_str()),
        ("packaging/pages/index.html", pages_index.as_str()),
        ("docs/releases/unreleased.md", unreleased.as_str()),
    ];
    assert_eq!(
        check_recorded_floor_and_docs(&floor_raw, &drifted_docs, &wfs),
        Err(FloorViolation::DocFloorDrift {
            doc: "packaging/README.md".to_string(),
            floor: "2.28".to_string(),
        })
    );

    let hardcoded_wf = format!("{release_yml}\n# glibc 2.28\n");
    let mutated_wfs = [
        (".github/workflows/release.yml", hardcoded_wf.as_str()),
        (".github/workflows/ci.yml", ci_yml.as_str()),
    ];
    assert_eq!(
        check_recorded_floor_and_docs(&floor_raw, &docs, &mutated_wfs),
        Err(FloorViolation::HardcodedFloorInWorkflow {
            workflow: ".github/workflows/release.yml".to_string(),
            floor: "2.28".to_string(),
        })
    );
}

#[test]
fn linux_release_images_are_digest_pinned_and_matched_by_renovate() {
    let images = read("packaging/linux-release-images.txt");
    let renovate = read(".github/renovate.json5");

    let pins = check_images_and_renovate(&images, &renovate).expect("pins and renovate match");
    assert_eq!(pins.len(), 4);

    let unpinned = images.replacen(
        "@sha256:13fcfc34ebda190dc5781b8abef30bb4ebd41b947cc9e48af93a21ce73492fd4",
        "",
        1,
    );
    assert!(matches!(
        check_images_and_renovate(&unpinned, &renovate),
        Err(FloorViolation::MalformedImagePin(_))
    ));

    let broken_renovate = renovate.replace("^[a-z0-9_-]+ ", "^[a-z0-9-]+ ");
    assert_eq!(
        check_images_and_renovate(&images, &broken_renovate),
        Err(FloorViolation::RenovateMissedImage(
            "build-x86_64".to_string()
        ))
    );
}

#[test]
fn glibc_floor_script_compares_versions_numerically_and_fails_closed() {
    let tmp = TempDir::new().unwrap();
    let fake_bin = tmp.path().join("fake-brokkr");
    fs::write(&fake_bin, b"not-executed").unwrap();
    let stub_dir = tmp.path().join("bin");
    fs::create_dir(&stub_dir).unwrap();
    let readelf_stub = stub_dir.join("readelf");

    let run_case = |readelf_output: &str, floor_override: Option<&Path>| -> Output {
        let script = format!("#!/usr/bin/env sh\ncat <<'OUT'\n{readelf_output}\nOUT\n");
        write_executable(&readelf_stub, &script);
        let bin_str = fake_bin.to_str().unwrap();
        match floor_override {
            Some(f) => run_with_stub_path(
                "scripts/glibc-floor.sh",
                &[bin_str, f.to_str().unwrap()],
                &stub_dir,
                &[],
            ),
            None => run_with_stub_path("scripts/glibc-floor.sh", &[bin_str], &stub_dir, &[]),
        }
    };

    let at_floor = "\
Version needs section '.gnu.version_r' contains 1 entries:
  000000: Version: 1  File: libc.so.6  Cnt: 3
  0x0010:   Name: GLIBC_2.2.5  Flags: none  Version: 2
  0x0020:   Name: GLIBC_2.9  Flags: none  Version: 3
  0x0030:   Name: GLIBC_2.28  Flags: none  Version: 4";
    let ok = run_case(at_floor, None);
    assert!(ok.status.success(), "{ok:?}");
    let ok_out = String::from_utf8(ok.stdout).unwrap();
    assert!(ok_out.contains("needs at most GLIBC_2.28; the floor is GLIBC_2.28"));

    let above_floor = "\
Version needs section '.gnu.version_r' contains 1 entries:
  000000: Version: 1  File: libc.so.6  Cnt: 2
  0x0010:   Name: GLIBC_2.28  Flags: none  Version: 2
  0x0020:   Name: GLIBC_2.39  Flags: none  Version: 3";
    let fail = run_case(above_floor, None);
    assert_eq!(fail.status.code(), Some(1));
    assert!(String::from_utf8(fail.stdout)
        .unwrap()
        .contains("needs at most GLIBC_2.39; the floor is GLIBC_2.28"));
    assert!(String::from_utf8(fail.stderr)
        .unwrap()
        .contains("glibc floor refusal:"));

    for bad_readelf in [
        "Version needs section '.gnu.version_r' contains 1 entries:\n  0x0010:   Name: GLIBC_2.28.1  Flags: none  Version: 2",
        "Version needs section '.gnu.version_r' contains 1 entries:\n  0x0010:   Name: GLIBC_PRIVATE  Flags: none  Version: 2",
        "No version information found in this file.",
    ] {
        assert_eq!(run_case(bad_readelf, None).status.code(), Some(1));
    }

    let bad_floor = tmp.path().join("bad-floor.txt");
    fs::write(&bad_floor, "2.28\n2.39\n").unwrap();
    assert_eq!(run_case(at_floor, Some(&bad_floor)).status.code(), Some(1));
}

fn setup_linux_release_stubs(tmp: &Path) -> (PathBuf, PathBuf) {
    let stub_dir = tmp.join("bin");
    let sysroot = tmp.join("sysroot");
    fs::create_dir_all(sysroot.join("bin")).unwrap();
    fs::create_dir_all(&stub_dir).unwrap();
    let log_file = tmp.join("calls.log");

    write_executable(&sysroot.join("bin/cargo"), "#!/usr/bin/env sh\nexit 0\n");
    write_executable(&sysroot.join("bin/rustc"), "#!/usr/bin/env sh\nexit 0\n");
    write_executable(
        &stub_dir.join("rustc"),
        &format!(
            "#!/usr/bin/env sh\nif [ \"$1\" = \"--print\" ] && [ \"$2\" = \"sysroot\" ]; then\n  printf '%s\\n' '{}'\n  exit 0\nfi\nexit 1\n",
            sysroot.display()
        ),
    );
    for tool in ["cargo", "docker"] {
        write_executable(
            &stub_dir.join(tool),
            &format!(
                "#!/usr/bin/env sh\nprintf '{tool} %s' \"$*\" | tr '\\n' ' ' >> '{}'\nprintf '\\n' >> '{}'\n",
                log_file.display(),
                log_file.display()
            ),
        );
    }
    (stub_dir, log_file)
}

#[test]
fn linux_release_script_invokes_pinned_offline_containers_with_host_uid() {
    let tmp = TempDir::new().unwrap();
    let (stub_dir, log_file) = setup_linux_release_stubs(tmp.path());

    let cargo_home = tmp.path().join("cargo-home");
    let target_dir = tmp.path().join("target");
    let envs = [
        ("CARGO_HOME", cargo_home.to_str().unwrap()),
        ("CARGO_TARGET_DIR", target_dir.to_str().unwrap()),
    ];
    for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        let out = run_with_stub_path(
            "scripts/linux-release.sh",
            &["build", "--target", target],
            &stub_dir,
            &envs,
        );
        assert!(out.status.success(), "{target}: {out:?}");
    }

    let fake_bin = tmp.path().join("brokkr");
    write_executable(&fake_bin, "#!/usr/bin/env sh\nexit 0\n");
    let verify = run_with_stub_path(
        "scripts/linux-release.sh",
        &["verify", fake_bin.to_str().unwrap()],
        &stub_dir,
        &[],
    );
    assert!(verify.status.success(), "{verify:?}");

    let log = fs::read_to_string(&log_file).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 6, "log:\n{log}");
    assert_eq!(lines[0], "cargo fetch --locked");
    for needle in [
        "--network none",
        "--user ",
        ":/src:ro",
        ":/toolchain:ro",
        "quay.io/pypa/manylinux_2_28_x86_64:2026.12.01-1@sha256:13fcfc34ebda190dc5781b8abef30bb4ebd41b947cc9e48af93a21ce73492fd4",
        "cargo build --release --locked --offline -p brokkr-cli",
    ] {
        assert!(lines[1].contains(needle), "missing `{needle}` in {}", lines[1]);
    }
    assert_eq!(lines[2], "cargo fetch --locked");
    assert!(lines[3].contains(
        "quay.io/pypa/manylinux_2_28_aarch64:2026.12.01-1@sha256:05d90f7f4d0ebc1992532a5da93eaf1e513356ce6c43eed885faf773e41583d5"
    ));
    assert!(
        lines[4].contains("--network none")
            && lines[4].contains(
                "ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb"
            )
    );
    assert!(
        lines[5].contains("--network none")
            && lines[5].contains(
                "almalinux:8@sha256:768bedc30fe0a536adb0a65d2eddb7caad364e514fbddd0ae9e026975f590342"
            )
    );

    let bad_pins = tmp.path().join("bad-images.txt");
    fs::write(
        &bad_pins,
        "build-x86_64 quay.io/pypa/manylinux_2_28_x86_64:latest\n",
    )
    .unwrap();
    let refused = run_with_stub_path(
        "scripts/linux-release.sh",
        &["build", "--target", "x86_64-unknown-linux-gnu"],
        &stub_dir,
        &[("BROKKR_LINUX_RELEASE_IMAGES", bad_pins.to_str().unwrap())],
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8(refused.stderr)
        .unwrap()
        .contains("is not pinned by tag and sha256 digest"));
}
