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
use crate::workflow::{ActionMatch, Job, Step, Workflow};
use crate::workspace_root::{read, workspace};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum FloorViolation {
    #[error("workflow did not parse: {0}")]
    WorkflowParse(String),
    #[error("missing job `{0}`")]
    MissingJob(&'static str),
    #[error("missing step `{0}`")]
    MissingStep(&'static str),
    #[error("job or step `{0}` must not set `continue-on-error`")]
    ContinueOnError(String),
    #[error("unexpected build step `{0}` outside the designated floor build")]
    UnexpectedBuildStep(String),
    #[error("step `{step}` must carry `if: {expected}`, found {found:?}")]
    WrongStepIf {
        step: &'static str,
        expected: &'static str,
        found: Option<String>,
    },
    #[error("step `{step}` run commands {found:?} do not match expected {expected:?}")]
    WrongRunCommands {
        step: &'static str,
        expected: Vec<String>,
        found: Vec<String>,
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
    #[error("`release-binary` upload-artifact path must be `{expected}`, found {found:?}")]
    WrongUploadPath {
        expected: &'static str,
        found: Option<String>,
    },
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
    #[error("Renovate customManager for linux-release-images.txt is invalid: {0}")]
    RenovateRegexInvalid(String),
    #[error("Renovate regex extracted {found:?}, expected {expected:?}")]
    RenovateExtractionMismatch {
        expected: Vec<String>,
        found: Vec<String>,
    },
    #[error("Renovate does not restrict ubuntu/almalinux check images to digest-only updates")]
    RenovateUnboundedCheckImages,
}

fn step_index(steps: &[Step], name: &'static str) -> Result<usize, FloorViolation> {
    steps
        .iter()
        .position(|s| s.name.as_deref() == Some(name))
        .ok_or(FloorViolation::MissingStep(name))
}

fn check_no_continue_on_error(job_name: &str, job: &Job) -> Result<(), FloorViolation> {
    if job.continue_on_error.is_some() {
        return Err(FloorViolation::ContinueOnError(job_name.to_string()));
    }
    for (idx, step) in job.steps.iter().enumerate() {
        if step.continue_on_error.is_some() {
            let label = step
                .name
                .clone()
                .unwrap_or_else(|| format!("{job_name} step {idx}"));
            return Err(FloorViolation::ContinueOnError(label));
        }
    }
    Ok(())
}

fn check_no_extra_build_steps(steps: &[Step], allowed: &[usize]) -> Result<(), FloorViolation> {
    for (idx, step) in steps.iter().enumerate() {
        if allowed.contains(&idx) {
            continue;
        }
        let builds = step
            .run
            .as_deref()
            .is_some_and(|r| r.contains("cargo build") || r.contains("linux-release.sh build"));
        if builds {
            let label = step.name.clone().unwrap_or_else(|| format!("step {idx}"));
            return Err(FloorViolation::UnexpectedBuildStep(label));
        }
    }
    Ok(())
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

fn step_run_lines(step: &Step) -> Vec<&str> {
    step.run
        .as_deref()
        .map(|r| {
            r.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn require_run_equals(
    step: &Step,
    name: &'static str,
    expected: &[&'static str],
) -> Result<(), FloorViolation> {
    let found = step_run_lines(step);
    if found != expected {
        return Err(FloorViolation::WrongRunCommands {
            step: name,
            expected: expected.iter().map(|s| (*s).to_string()).collect(),
            found: found.into_iter().map(str::to_string).collect(),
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
    check_no_continue_on_error("build", build)?;
    let steps = &build.steps;

    let linux_build_idx = step_index(steps, "build (linux at glibc floor)")?;
    let verify_idx = step_index(steps, "verify glibc floor and older distributions")?;
    let macos_build_idx = step_index(steps, "build (macOS)")?;
    let tar_idx = step_index(steps, "package")?;
    let pkg_idx = step_index(steps, "package (linux .deb and .rpm)")?;
    let attest_idx = step_index(steps, "attest packaged binary and checksum")?;

    check_no_extra_build_steps(steps, &[linux_build_idx, macos_build_idx])?;

    let lb = &steps[linux_build_idx];
    require_step_if(lb, "build (linux at glibc floor)", "matrix.nfpm_arch")?;
    require_step_env(
        lb,
        "build (linux at glibc floor)",
        "BROKKR_TARGET",
        "${{ matrix.target }}",
    )?;
    require_run_equals(
        lb,
        "build (linux at glibc floor)",
        &[r#"bash scripts/linux-release.sh build --target "${BROKKR_TARGET}""#],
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
    require_run_equals(
        vf,
        "verify glibc floor and older distributions",
        &[
            r#"bash scripts/glibc-floor.sh "${BROKKR_BINARY}""#,
            r#"bash scripts/linux-release.sh verify "${BROKKR_BINARY}""#,
        ],
    )?;

    let mb = &steps[macos_build_idx];
    require_step_if(mb, "build (macOS)", "matrix.os == 'macos-latest'")?;
    require_run_equals(
        mb,
        "build (macOS)",
        &["cargo build --release --locked -p brokkr-cli --target ${{ matrix.target }}"],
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

const CI_RELEASE_BIN: &str = "target/x86_64-unknown-linux-gnu/release/brokkr";

fn check_ci_release_binary_floor(ci_yml: &str) -> Result<(), FloorViolation> {
    let wf = Workflow::parse(ci_yml).map_err(|e| FloorViolation::WorkflowParse(e.to_string()))?;
    let job = wf
        .job("release-binary")
        .ok_or(FloorViolation::MissingJob("release-binary"))?;
    check_no_continue_on_error("release-binary", job)?;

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
            .position(|s| step_run_lines(s) == [needle])
            .ok_or(FloorViolation::MissingStep(needle))
    };

    let build_idx =
        find_run("bash scripts/linux-release.sh build --target x86_64-unknown-linux-gnu")?;
    let floor_idx =
        find_run("bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr")?;
    let verify_idx = find_run(
        "bash scripts/linux-release.sh verify target/x86_64-unknown-linux-gnu/release/brokkr",
    )?;
    let size_idx = find_run(
        "bash scripts/binary-size.sh target/x86_64-unknown-linux-gnu/release/brokkr quality/binary-size.json",
    )?;
    check_no_extra_build_steps(&job.steps, &[build_idx])?;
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
    let upload_path = job.steps[upload_idx].with_str("path");
    if upload_path != Some(CI_RELEASE_BIN) {
        return Err(FloorViolation::WrongUploadPath {
            expected: CI_RELEASE_BIN,
            found: upload_path.map(str::to_string),
        });
    }

    require_order(&[
        ("build", build_idx, "glibc-floor", floor_idx),
        ("glibc-floor", floor_idx, "verify", verify_idx),
        ("verify", verify_idx, "binary-size", size_idx),
        ("binary-size", size_idx, "upload-artifact", upload_idx),
    ])
}

/// Scan `lower` for every `<version>` token following `glibc ` (or `glibc_`
/// when `allow_underscore` is true), returning `(version, end_byte_offset)`.
fn scan_glibc_tokens(lower: &str, allow_underscore: bool) -> Vec<(String, usize)> {
    let bytes = lower.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 6 < bytes.len() {
        let sep_ok = bytes[i + 5] == b' ' || (allow_underscore && bytes[i + 5] == b'_');
        if &bytes[i..i + 5] == b"glibc" && sep_ok && bytes[i + 6].is_ascii_digit() {
            let start = i + 6;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            let token = lower[start..end].trim_end_matches('.');
            if !token.is_empty() {
                out.push((token.to_string(), end));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Extract every `<version>` token immediately following `glibc ` or `GLIBC_`
/// (ASCII case-insensitive), up to the next non-digit/non-dot character.
fn extract_glibc_versions(text: &str) -> Vec<String> {
    scan_glibc_tokens(&text.to_ascii_lowercase(), true)
        .into_iter()
        .map(|(token, _)| token)
        .collect()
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
    for &(doc, text) in docs {
        let mentioned = extract_glibc_versions(text);
        if mentioned.is_empty() || mentioned.iter().any(|v| v != &floor) {
            return Err(FloorViolation::DocFloorDrift {
                doc: doc.to_string(),
                floor,
            });
        }
    }
    for &(wf, text) in workflows {
        if contains_version_token(text, &floor) {
            return Err(FloorViolation::HardcodedFloorInWorkflow {
                workflow: wf.to_string(),
                floor,
            });
        }
    }
    Ok(floor)
}

/// Match `version` as a whole version token, not as part of a longer number
/// (e.g. `GLIBC_2.28` and `glibc 2.28` match `2.28`; `1.2.28`, `2.280` and
/// `2.28.1` do not).
fn contains_version_token(text: &str, version: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices(version).any(|(start, _)| {
        let left_ok =
            start == 0 || !(bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.');
        let end = start + version.len();
        let right_ok = end == bytes.len()
            || (!bytes[end].is_ascii_digit()
                && !(bytes[end] == b'.' && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)));
        left_ok && right_ok
    })
}

/// Extract every `<version>` from a floor claim of the form
/// `glibc <version> and later` or `glibc <version> or later`
/// (ASCII case-insensitive, whitespace collapsed).
fn extract_glibc_floor_claims(text: &str) -> Vec<String> {
    let normalized: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    scan_glibc_tokens(&normalized, false)
        .into_iter()
        .filter_map(|(token, end)| {
            let rest = &normalized[end..];
            let after_later = rest
                .strip_prefix(" and later")
                .or_else(|| rest.strip_prefix(" or later"))?;
            let boundary_ok = after_later
                .as_bytes()
                .first()
                .is_none_or(|b| !b.is_ascii_alphanumeric());
            boundary_ok.then_some(token)
        })
        .collect()
}

fn check_unreleased_floor_claims(floor: &str, doc: &str, text: &str) -> Result<(), FloorViolation> {
    let claims = extract_glibc_floor_claims(text);
    if claims.iter().any(|v| v != floor) {
        return Err(FloorViolation::DocFloorDrift {
            doc: doc.to_string(),
            floor: floor.to_string(),
        });
    }
    Ok(())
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
) -> Result<(BTreeMap<String, String>, Vec<String>), FloorViolation> {
    let mut pins = BTreeMap::new();
    let mut ordered_refs = Vec::new();
    for line in images_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, ..)) = split_pinned_image_line(line) else {
            return Err(FloorViolation::MalformedImagePin(line.to_string()));
        };
        let image = line.split_once(' ').unwrap().1.to_string();
        if pins.insert(key.to_string(), image.clone()).is_some() {
            return Err(FloorViolation::MalformedImagePin(line.to_string()));
        }
        ordered_refs.push(image);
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
    Ok((pins, ordered_refs))
}

/// Evaluate Renovate's `custom.regex` pattern in whole-file global mode (`"g"`,
/// without `"m"`) against the full image-table contents, matching Renovate's
/// default extraction behaviour.
fn run_renovate_regex(pattern: &str, content: &str) -> Result<Vec<String>, FloorViolation> {
    let pat_json = serde_json::to_string(pattern).expect("serialize pattern");
    let content_json = serde_json::to_string(content).expect("serialize content");
    let script = format!(
        r#"(() => {{
  const re = new RegExp({pat_json}, "g");
  const text = {content_json};
  const out = [];
  let m;
  while ((m = re.exec(text)) !== null) {{
    if (m[0].length === 0) {{ re.lastIndex++; continue; }}
    const g = m.groups || {{}};
    out.push((g.depName || "") + ":" + (g.currentValue || "") + "@" + (g.currentDigest || ""));
  }}
  return out.join("\n");
}})()"#
    );
    let mut ctx = boa_engine::Context::default();
    let val = ctx
        .eval(boa_engine::Source::from_bytes(script.as_bytes()))
        .map_err(|e| FloorViolation::RenovateRegexInvalid(e.to_string()))?;
    let joined = val
        .as_string()
        .ok_or_else(|| FloorViolation::RenovateRegexInvalid("non-string result".to_string()))?
        .to_std_string_escaped();
    if joined.is_empty() {
        return Ok(Vec::new());
    }
    Ok(joined.lines().map(str::to_string).collect())
}

fn check_renovate_image_rules(
    images_text: &str,
    expected_refs: &[String],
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
            let is_docker_regex = m.get("customType").and_then(|v| v.as_str()) == Some("regex")
                && m.get("datasourceTemplate").and_then(|v| v.as_str()) == Some("docker");
            if matches_file && is_docker_regex {
                m.get("matchStrings")?.as_array()?.first()?.as_str()
            } else {
                None
            }
        })
        .ok_or_else(|| FloorViolation::RenovateRegexInvalid("customManager missing".to_string()))?;

    let found = run_renovate_regex(pattern, images_text)?;
    if found != expected_refs {
        return Err(FloorViolation::RenovateExtractionMismatch {
            expected: expected_refs.to_vec(),
            found,
        });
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
    let (pins, ordered_refs) = parse_pinned_images(images_text)?;
    check_renovate_image_rules(images_text, &ordered_refs, renovate_json5)?;
    Ok(pins)
}

/// Stage an executable stub via a child copy and atomic rename so this test
/// process never holds a write descriptor on the executed inode (avoiding
/// `ETXTBSY` / bash exit 126 when sibling test threads fork).
fn write_executable(path: &Path, body: &str) {
    let dir = path.parent().expect("stub parent");
    let name = path.file_name().expect("stub name").to_string_lossy();
    let source = dir.join(format!(".{name}.src"));
    let staged = dir.join(format!(".{name}.staged"));
    fs::write(&source, body).unwrap();
    let status = Command::new("/bin/cp")
        .args([source.as_os_str(), staged.as_os_str()])
        .status()
        .expect("stage stub copy");
    assert!(status.success(), "copying {}: {status}", path.display());
    fs::remove_file(&source).unwrap();
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(&staged, path).unwrap();
}

fn run_script_in_dir(
    cwd: &Path,
    script: &Path,
    args: &[&str],
    stub_dir: &Path,
    envs: &[(&str, &str)],
) -> Output {
    let base_path = std::env::var("PATH").unwrap_or_default();
    let joined_path = format!("{}:{base_path}", stub_dir.display());
    let mut cmd = Command::new("bash");
    cmd.current_dir(cwd)
        .arg(script)
        .args(args)
        .env("PATH", joined_path);
    for &(k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run script")
}

fn run_with_stub_path(
    script: &str,
    args: &[&str],
    stub_dir: &Path,
    envs: &[(&str, &str)],
) -> Output {
    run_script_in_dir(&workspace(), Path::new(script), args, stub_dir, envs)
}

fn wrong_cmds(step: &'static str, expected: &[&str], found: &[&str]) -> FloorViolation {
    FloorViolation::WrongRunCommands {
        step,
        expected: expected.iter().map(|s| (*s).to_string()).collect(),
        found: found.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn release_workflow_builds_linux_at_glibc_floor_and_verifies_before_packaging() {
    let release = read(".github/workflows/release.yml");
    assert_eq!(check_release_glibc_floor(&release), Ok(()));

    let build_cmd = r#"bash scripts/linux-release.sh build --target "${BROKKR_TARGET}""#;
    let floor_cmd = r#"bash scripts/glibc-floor.sh "${BROKKR_BINARY}""#;
    let verify_cmd = r#"bash scripts/linux-release.sh verify "${BROKKR_BINARY}""#;
    let cargo_cmd = "cargo build --release --locked -p brokkr-cli --target ${{ matrix.target }}";

    let raw_build = release.replace(build_cmd, cargo_cmd);
    assert_eq!(
        check_release_glibc_floor(&raw_build),
        Err(wrong_cmds(
            "build (linux at glibc floor)",
            &[build_cmd],
            &[cargo_cmd],
        ))
    );

    let no_floor = release.replace(&format!("          {floor_cmd}"), "          true");
    assert_eq!(
        check_release_glibc_floor(&no_floor),
        Err(wrong_cmds(
            "verify glibc floor and older distributions",
            &[floor_cmd, verify_cmd],
            &["true", verify_cmd],
        ))
    );

    let no_verify = release.replace(&format!("          {verify_cmd}"), "          true");
    assert_eq!(
        check_release_glibc_floor(&no_verify),
        Err(wrong_cmds(
            "verify glibc floor and older distributions",
            &[floor_cmd, verify_cmd],
            &[floor_cmd, "true"],
        ))
    );

    let swallowed = release.replacen(
        "      - name: verify glibc floor and older distributions\n",
        "      - name: verify glibc floor and older distributions\n        continue-on-error: true\n",
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&swallowed),
        Err(FloorViolation::ContinueOnError(
            "verify glibc floor and older distributions".to_string()
        ))
    );

    let rebuilt = release.replacen(
        "      - name: package\n",
        "      - name: sneaky rebuild\n        run: cargo build --release --locked -p brokkr-cli --target ${{ matrix.target }}\n      - name: package\n",
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&rebuilt),
        Err(FloorViolation::UnexpectedBuildStep(
            "sneaky rebuild".to_string()
        ))
    );
}

#[test]
fn release_workflow_binds_step_commands_by_exact_equality() {
    let release = read(".github/workflows/release.yml");
    let build_cmd = r#"bash scripts/linux-release.sh build --target "${BROKKR_TARGET}""#;
    let floor_cmd = r#"bash scripts/glibc-floor.sh "${BROKKR_BINARY}""#;
    let verify_cmd = r#"bash scripts/linux-release.sh verify "${BROKKR_BINARY}""#;
    let macos_cmd = "cargo build --release --locked -p brokkr-cli --target ${{ matrix.target }}";

    // R1: `: ` no-op prefix is refused.
    let noop_cmd = format!(": {build_cmd}");
    let noop_prefix = release.replacen(
        &format!("        run: {build_cmd}\n"),
        &format!("        run: |\n          {noop_cmd}\n"),
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&noop_prefix),
        Err(wrong_cmds(
            "build (linux at glibc floor)",
            &[build_cmd],
            &[&noop_cmd],
        ))
    );

    // R1: trailing `|| true` is refused.
    let or_true_cmd = format!("{floor_cmd} || true");
    let trailing_or_true = release.replacen(floor_cmd, &or_true_cmd, 1);
    assert_eq!(
        check_release_glibc_floor(&trailing_or_true),
        Err(wrong_cmds(
            "verify glibc floor and older distributions",
            &[floor_cmd, verify_cmd],
            &[&or_true_cmd, verify_cmd],
        ))
    );

    // R1: an added line is refused (verify and macOS build steps).
    let extra_verify_line = release.replacen(
        &format!("          {verify_cmd}\n"),
        &format!("          {verify_cmd}\n          echo extra\n"),
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&extra_verify_line),
        Err(wrong_cmds(
            "verify glibc floor and older distributions",
            &[floor_cmd, verify_cmd],
            &[floor_cmd, verify_cmd, "echo extra"],
        ))
    );

    let extra_macos_line = release.replacen(
        &format!("        run: {macos_cmd}\n"),
        &format!("        run: |\n          {macos_cmd}\n          echo extra\n"),
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&extra_macos_line),
        Err(wrong_cmds(
            "build (macOS)",
            &[macos_cmd],
            &[macos_cmd, "echo extra"],
        ))
    );

    // R1: verify commands in the opposite order are refused.
    let reversed_verify = release.replacen(
        &format!("          {floor_cmd}\n          {verify_cmd}\n"),
        &format!("          {verify_cmd}\n          {floor_cmd}\n"),
        1,
    );
    assert_eq!(
        check_release_glibc_floor(&reversed_verify),
        Err(wrong_cmds(
            "verify glibc floor and older distributions",
            &[floor_cmd, verify_cmd],
            &[verify_cmd, floor_cmd],
        ))
    );
}

fn move_release_step_before(yaml: &str, step_name: &str, anchor_name: &str) -> String {
    let header = format!("      - name: {step_name}\n");
    let start = yaml
        .find(&header)
        .unwrap_or_else(|| panic!("missing step header `{step_name}`"));
    let mut end = start + header.len();
    for line in yaml[end..].split_inclusive('\n') {
        if line.starts_with("      - ")
            || line.starts_with("      #")
            || (!line.trim().is_empty() && !line.starts_with("      "))
        {
            break;
        }
        end += line.len();
    }
    let block = &yaml[start..end];
    let without = format!("{}{}", &yaml[..start], &yaml[end..]);
    let anchor = format!("      - name: {anchor_name}\n");
    let anchor_pos = without
        .find(&anchor)
        .unwrap_or_else(|| panic!("missing anchor header `{anchor_name}`"));
    format!(
        "{}{}{}",
        &without[..anchor_pos],
        block,
        &without[anchor_pos..]
    )
}

#[test]
fn release_workflow_refuses_wrong_step_if_and_env() {
    let release = read(".github/workflows/release.yml");

    for (step, expected_if) in [
        ("build (linux at glibc floor)", "matrix.nfpm_arch"),
        (
            "verify glibc floor and older distributions",
            "matrix.nfpm_arch",
        ),
        ("build (macOS)", "matrix.os == 'macos-latest'"),
    ] {
        let needle = format!("      - name: {step}\n        if: {expected_if}\n");
        let replacement = format!("      - name: {step}\n        if: always()\n");
        let mutated = release.replacen(&needle, &replacement, 1);
        assert_ne!(mutated, release, "{step}");
        assert_eq!(
            check_release_glibc_floor(&mutated),
            Err(FloorViolation::WrongStepIf {
                step,
                expected: expected_if,
                found: Some("always()".to_string()),
            }),
            "{step}"
        );
    }

    for (step, key, expected_val, wrong_val) in [
        (
            "build (linux at glibc floor)",
            "BROKKR_TARGET",
            "${{ matrix.target }}",
            "x86_64-unknown-linux-gnu",
        ),
        (
            "verify glibc floor and older distributions",
            "BROKKR_BINARY",
            "target/${{ matrix.target }}/release/brokkr",
            "target/release/brokkr",
        ),
    ] {
        let needle = format!("          {key}: {expected_val}\n");
        let replacement = format!("          {key}: {wrong_val}\n");
        let mutated = release.replacen(&needle, &replacement, 1);
        assert_ne!(mutated, release, "{step}:{key}");
        assert_eq!(
            check_release_glibc_floor(&mutated),
            Err(FloorViolation::WrongEnv {
                step,
                key,
                expected: expected_val,
                found: Some(wrong_val.to_string()),
            }),
            "{step}:{key}"
        );
    }
}

#[test]
fn release_workflow_refuses_out_of_order_steps_across_the_full_chain() {
    let release = read(".github/workflows/release.yml");

    for (earlier, later) in [
        (
            "build (linux at glibc floor)",
            "verify glibc floor and older distributions",
        ),
        ("verify glibc floor and older distributions", "package"),
        ("package", "package (linux .deb and .rpm)"),
        (
            "package (linux .deb and .rpm)",
            "attest packaged binary and checksum",
        ),
    ] {
        let reordered = move_release_step_before(&release, later, earlier);
        assert_ne!(reordered, release, "{earlier} -> {later}");
        assert_eq!(
            check_release_glibc_floor(&reordered),
            Err(FloorViolation::WrongOrder { earlier, later }),
            "{earlier} -> {later}"
        );
    }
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
        "      - run: bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr\n",
        "",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&no_floor),
        Err(FloorViolation::MissingStep(
            "bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr"
        ))
    );

    let no_verify = ci.replacen(
        "      - run: bash scripts/linux-release.sh verify target/x86_64-unknown-linux-gnu/release/brokkr\n",
        "",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&no_verify),
        Err(FloorViolation::MissingStep(
            "bash scripts/linux-release.sh verify target/x86_64-unknown-linux-gnu/release/brokkr"
        ))
    );

    let swallowed = ci.replacen(
        "      - run: bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr\n",
        "      - run: bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr\n        continue-on-error: true\n",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&swallowed),
        Err(FloorViolation::ContinueOnError(
            "release-binary step 4".to_string()
        ))
    );
}

#[test]
fn ci_release_binary_binds_step_commands_by_exact_equality() {
    let ci = read(".github/workflows/ci.yml");
    let build_cmd = "bash scripts/linux-release.sh build --target x86_64-unknown-linux-gnu";
    let floor_cmd = "bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr";
    let verify_cmd =
        "bash scripts/linux-release.sh verify target/x86_64-unknown-linux-gnu/release/brokkr";

    // R1: prefix, `|| true`, and added line are refused on CI steps.
    let noop_build = ci.replacen(
        &format!("      - run: {build_cmd}\n"),
        &format!("      - run: |\n          : {build_cmd}\n"),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&noop_build),
        Err(FloorViolation::MissingStep(build_cmd))
    );

    let ignored_floor = ci.replacen(floor_cmd, &format!("{floor_cmd} || true"), 1);
    assert_eq!(
        check_ci_release_binary_floor(&ignored_floor),
        Err(FloorViolation::MissingStep(floor_cmd))
    );

    let extra_line = ci.replacen(
        &format!("      - run: {verify_cmd}\n"),
        &format!("      - run: |\n          {verify_cmd}\n          echo extra\n"),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&extra_line),
        Err(FloorViolation::MissingStep(verify_cmd))
    );
}

#[test]
fn ci_release_binary_refuses_cache_upload_and_build_step_mutations() {
    let ci = read(".github/workflows/ci.yml");
    let build_cmd = "bash scripts/linux-release.sh build --target x86_64-unknown-linux-gnu";
    let floor_cmd = "bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr";

    // R4: MissingCacheImageKey, WrongUploadPath, missing build step, extra build step.
    let no_cache_key = ci.replacen(
        "          key: ${{ hashFiles('packaging/linux-release-images.txt') }}\n",
        "          key: static-cache-key\n",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&no_cache_key),
        Err(FloorViolation::MissingCacheImageKey)
    );

    let wrong_upload = ci.replacen(
        "          path: target/x86_64-unknown-linux-gnu/release/brokkr\n",
        "          path: target/release/brokkr\n",
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&wrong_upload),
        Err(FloorViolation::WrongUploadPath {
            expected: CI_RELEASE_BIN,
            found: Some("target/release/brokkr".to_string()),
        })
    );

    let no_build = ci.replacen(&format!("      - run: {build_cmd}\n"), "", 1);
    assert_eq!(
        check_ci_release_binary_floor(&no_build),
        Err(FloorViolation::MissingStep(build_cmd))
    );

    let extra_build = ci.replacen(
        &format!("      - run: {floor_cmd}\n"),
        &format!(
            "      - name: extra build\n        run: cargo build --release --locked -p brokkr-cli\n      - run: {floor_cmd}\n"
        ),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&extra_build),
        Err(FloorViolation::UnexpectedBuildStep(
            "extra build".to_string()
        ))
    );
}

#[test]
fn ci_release_binary_refuses_out_of_order_steps_across_the_full_chain() {
    let ci = read(".github/workflows/ci.yml");
    let build_line =
        "      - run: bash scripts/linux-release.sh build --target x86_64-unknown-linux-gnu\n";
    let floor_line =
        "      - run: bash scripts/glibc-floor.sh target/x86_64-unknown-linux-gnu/release/brokkr\n";
    let verify_line = "      - run: bash scripts/linux-release.sh verify target/x86_64-unknown-linux-gnu/release/brokkr\n";
    let size_line = "      - run: bash scripts/binary-size.sh target/x86_64-unknown-linux-gnu/release/brokkr quality/binary-size.json\n";
    let upload_block = concat!(
        "      - uses: actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02 # v4.6.2\n",
        "        with:\n",
        "          name: brokkr-linux-x86_64\n",
        "          path: target/x86_64-unknown-linux-gnu/release/brokkr\n",
    );

    let swap_build_floor = ci.replacen(
        &format!("{build_line}{floor_line}"),
        &format!("{floor_line}{build_line}"),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&swap_build_floor),
        Err(FloorViolation::WrongOrder {
            earlier: "build",
            later: "glibc-floor",
        })
    );

    let swap_floor_verify = ci.replacen(
        &format!("{floor_line}{verify_line}"),
        &format!("{verify_line}{floor_line}"),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&swap_floor_verify),
        Err(FloorViolation::WrongOrder {
            earlier: "glibc-floor",
            later: "verify",
        })
    );

    let swap_verify_size = ci.replacen(size_line, "", 1).replacen(
        verify_line,
        &format!("{size_line}{verify_line}"),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&swap_verify_size),
        Err(FloorViolation::WrongOrder {
            earlier: "verify",
            later: "binary-size",
        })
    );

    let swap_size_upload = ci.replacen(size_line, "", 1).replacen(
        upload_block,
        &format!("{upload_block}{size_line}"),
        1,
    );
    assert_eq!(
        check_ci_release_binary_floor(&swap_size_upload),
        Err(FloorViolation::WrongOrder {
            earlier: "binary-size",
            later: "upload-artifact",
        })
    );
}

struct FloorDocsFixture {
    floor_raw: String,
    quickstart: String,
    pkg_readme: String,
    pages_index: String,
    release_yml: String,
    ci_yml: String,
}

impl FloorDocsFixture {
    fn load() -> Self {
        Self {
            floor_raw: read("packaging/glibc-floor.txt"),
            quickstart: read("docs/guides/quickstart.md"),
            pkg_readme: read("packaging/README.md"),
            pages_index: read("packaging/pages/index.html"),
            release_yml: read(".github/workflows/release.yml"),
            ci_yml: read(".github/workflows/ci.yml"),
        }
    }

    fn docs(&self) -> [(&str, &str); 3] {
        [
            ("docs/guides/quickstart.md", self.quickstart.as_str()),
            ("packaging/README.md", self.pkg_readme.as_str()),
            ("packaging/pages/index.html", self.pages_index.as_str()),
        ]
    }

    fn workflows(&self) -> [(&str, &str); 2] {
        [
            (".github/workflows/release.yml", self.release_yml.as_str()),
            (".github/workflows/ci.yml", self.ci_yml.as_str()),
        ]
    }
}

#[test]
fn recorded_glibc_floor_matches_every_doc_and_is_not_duplicated_in_workflows() {
    let fx = FloorDocsFixture::load();
    // Persistent living docs are bound here; docs/releases/unreleased.md is
    // bound separately while it holds a floor claim (and passes when emptied).
    let floor_raw = &fx.floor_raw;
    let quickstart = &fx.quickstart;
    let pkg_readme = &fx.pkg_readme;
    let pages_index = &fx.pages_index;
    let docs = fx.docs();
    let wfs = fx.workflows();

    assert_eq!(
        check_recorded_floor_and_docs(floor_raw, &docs, &wfs),
        Ok("2.28".to_string())
    );

    assert_eq!(
        check_recorded_floor_and_docs("2.31\n", &docs, &wfs),
        Err(FloorViolation::DocFloorDrift {
            doc: "docs/guides/quickstart.md".to_string(),
            floor: "2.31".to_string(),
        })
    );

    for (replacement, label) in [
        ("glibc 2.31", "minor drift"),
        ("glibc 2.280", "prefix drift"),
        ("glibc 2.28.1", "patch drift"),
    ] {
        let drifted_pkg = pkg_readme.replace("glibc 2.28", replacement);
        let drifted_docs = [
            ("docs/guides/quickstart.md", quickstart.as_str()),
            ("packaging/README.md", drifted_pkg.as_str()),
            ("packaging/pages/index.html", pages_index.as_str()),
        ];
        assert_eq!(
            check_recorded_floor_and_docs(floor_raw, &drifted_docs, &wfs),
            Err(FloorViolation::DocFloorDrift {
                doc: "packaging/README.md".to_string(),
                floor: "2.28".to_string(),
            }),
            "{label}"
        );
    }

    let conflicting = format!("{quickstart}\nOlder builds needed glibc 2.39.\n");
    let conflicting_docs = [
        ("docs/guides/quickstart.md", conflicting.as_str()),
        ("packaging/README.md", pkg_readme.as_str()),
        ("packaging/pages/index.html", pages_index.as_str()),
    ];
    assert_eq!(
        check_recorded_floor_and_docs(floor_raw, &conflicting_docs, &wfs),
        Err(FloorViolation::DocFloorDrift {
            doc: "docs/guides/quickstart.md".to_string(),
            floor: "2.28".to_string(),
        })
    );

    assert_eq!(
        check_recorded_floor_and_docs("2.28\n2.31\n", &docs, &wfs),
        Err(FloorViolation::InvalidFloor("2.28\n2.31".to_string()))
    );
}

#[test]
fn workflow_floor_guard_matches_whole_version_tokens_only() {
    let fx = FloorDocsFixture::load();
    let docs = fx.docs();

    // R8: whole version tokens fail; longer version numbers pass.
    for copied in ["# glibc 2.28", "# GLIBC_2.28"] {
        let hardcoded_wf = format!("{}\n{copied}\n", fx.release_yml);
        let mutated_wfs = [
            (".github/workflows/release.yml", hardcoded_wf.as_str()),
            (".github/workflows/ci.yml", fx.ci_yml.as_str()),
        ];
        assert_eq!(
            check_recorded_floor_and_docs(&fx.floor_raw, &docs, &mutated_wfs),
            Err(FloorViolation::HardcodedFloorInWorkflow {
                workflow: ".github/workflows/release.yml".to_string(),
                floor: "2.28".to_string(),
            }),
            "{copied}"
        );
    }

    for unrelated in ["# tool 1.2.28", "# version 2.280", "# patch 2.28.1"] {
        let benign_wf = format!("{}\n{unrelated}\n", fx.release_yml);
        let mutated_wfs = [
            (".github/workflows/release.yml", benign_wf.as_str()),
            (".github/workflows/ci.yml", fx.ci_yml.as_str()),
        ];
        assert_eq!(
            check_recorded_floor_and_docs(&fx.floor_raw, &docs, &mutated_wfs),
            Ok("2.28".to_string()),
            "{unrelated}"
        );
    }
}

#[test]
fn unreleased_notes_floor_claim_binds_while_present_and_passes_when_removed() {
    let floor = read("packaging/glibc-floor.txt").trim().to_string();
    let unreleased = read("docs/releases/unreleased.md");

    // Bind the live file only through `check_unreleased_floor_claims` so the
    // suite stays green after a release tag resets `unreleased.md` to empty.
    assert_eq!(
        check_unreleased_floor_claims(&floor, "docs/releases/unreleased.md", &unreleased),
        Ok(())
    );

    // Exercise claim extraction, history exclusion (`before, glibc 2.39`),
    // drift refusal, and tag-reset removal against a fixture entry.
    let fixture = format!(
        "# Unreleased\n\n## Changed\n\n\
         - **Published Linux release binaries now run on glibc {floor} and later** \
         (before, glibc 2.39; #1530).\n\
         - Other unrelated entry.\n"
    );
    assert_eq!(extract_glibc_floor_claims(&fixture), vec![floor.clone()]);
    assert_eq!(
        check_unreleased_floor_claims(&floor, "docs/releases/unreleased.md", &fixture),
        Ok(())
    );

    let wrong_floor = if floor == "2.31" { "2.35" } else { "2.31" };
    let target_phrase = format!("glibc {floor} and later");
    for (replacement, label) in [
        (format!("glibc {wrong_floor} and later"), "and later drift"),
        (format!("glibc {wrong_floor} or later"), "or later drift"),
    ] {
        let drifted = fixture.replacen(&target_phrase, &replacement, 1);
        assert_ne!(drifted, fixture, "{label}");
        assert_eq!(
            check_unreleased_floor_claims(&floor, "docs/releases/unreleased.md", &drifted),
            Err(FloorViolation::DocFloorDrift {
                doc: "docs/releases/unreleased.md".to_string(),
                floor: floor.clone(),
            }),
            "{label}"
        );
    }

    // When the entry is removed (or the file is reset at a release tag), the check passes.
    let removed_entry: String = fixture
        .lines()
        .filter(|line| !line.contains(&target_phrase))
        .collect::<Vec<_>>()
        .join("\n");
    for (text, label) in [
        (removed_entry.as_str(), "entry removed"),
        ("# Unreleased\n\nNothing yet.\n", "tag reset"),
    ] {
        assert!(extract_glibc_floor_claims(text).is_empty(), "{label}");
        assert_eq!(
            check_unreleased_floor_claims(&floor, "docs/releases/unreleased.md", text),
            Ok(()),
            "{label}"
        );
    }
}

#[test]
fn linux_release_images_are_digest_pinned_and_matched_by_renovate() {
    let images = read("packaging/linux-release-images.txt");
    let renovate = read(".github/renovate.json5");

    let pins = check_images_and_renovate(&images, &renovate).expect("pins and renovate match");
    assert_eq!(pins.len(), 4);

    let x86_digest = pins["build-x86_64"]
        .split_once("@sha256:")
        .expect("digest")
        .1;
    let unpinned = images.replacen(&format!("@sha256:{x86_digest}"), "", 1);
    assert!(matches!(
        check_images_and_renovate(&unpinned, &renovate),
        Err(FloorViolation::MalformedImagePin(_))
    ));

    // A comment carrying an image@digest example must not be extracted as a pin.
    let commented = format!(
        "# example-key ubuntu:20.04@sha256:{}\n{images}",
        "0".repeat(64)
    );
    assert!(check_images_and_renovate(&commented, &renovate).is_ok());

    // Anchoring `^` without matching `\n` extracts zero pins on a comment-led table.
    let anchored_start_only = renovate.replace(r"(?:^|\\n)[a-z0-9_-]+ ", "^[a-z0-9_-]+ ");
    assert_ne!(anchored_start_only, renovate);
    assert!(matches!(
        check_images_and_renovate(&images, &anchored_start_only),
        Err(FloorViolation::RenovateExtractionMismatch { found, .. }) if found.is_empty()
    ));

    let no_underscore = renovate.replace(r"(?:^|\\n)[a-z0-9_-]+ ", r"(?:^|\\n)[a-z0-9-]+ ");
    assert_ne!(no_underscore, renovate);
    assert!(matches!(
        check_images_and_renovate(&images, &no_underscore),
        Err(FloorViolation::RenovateExtractionMismatch { found, expected })
            if found.len() + 1 == expected.len() && !found.contains(&pins["build-x86_64"])
    ));

    // R4: WrongImageKeys and RenovateUnboundedCheckImages refusals bind.
    let missing_key: String = images
        .lines()
        .filter(|line| !line.starts_with("check-floor-almalinux-8 "))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        check_images_and_renovate(&missing_key, &renovate),
        Err(FloorViolation::WrongImageKeys {
            expected: vec![
                "build-aarch64".to_string(),
                "build-x86_64".to_string(),
                "check-floor-almalinux-8".to_string(),
                "check-ubuntu-22-04".to_string(),
            ],
            found: vec![
                "build-aarch64".to_string(),
                "build-x86_64".to_string(),
                "check-ubuntu-22-04".to_string(),
            ],
        })
    );

    let unbounded = renovate.replacen(
        "matchDepNames: ['ubuntu', 'almalinux']",
        "matchDepNames: ['ubuntu']",
        1,
    );
    assert_ne!(unbounded, renovate);
    assert_eq!(
        check_images_and_renovate(&images, &unbounded),
        Err(FloorViolation::RenovateUnboundedCheckImages)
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

    let with_relr = "\
Version needs section '.gnu.version_r' contains 1 entries:
  000000: Version: 1  File: libc.so.6  Cnt: 2
  0x0010:   Name: GLIBC_2.28  Flags: none  Version: 2
  0x0020:   Name: GLIBC_ABI_DT_RELR  Flags: none  Version: 3";
    let relr_fail = run_case(with_relr, None);
    assert_eq!(relr_fail.status.code(), Some(1));
    assert!(String::from_utf8(relr_fail.stdout).unwrap().contains(
        "needs non-numeric GLIBC_ABI_DT_RELR (highest numeric GLIBC_2.28); the floor is GLIBC_2.28"
    ));
    assert!(String::from_utf8(relr_fail.stderr)
        .unwrap()
        .contains("glibc floor refusal:"));

    let private_only = "\
Version needs section '.gnu.version_r' contains 1 entries:
  0x0010:   Name: GLIBC_PRIVATE  Flags: none  Version: 2";
    let private_fail = run_case(private_only, None);
    assert_eq!(private_fail.status.code(), Some(1));
    assert!(String::from_utf8(private_fail.stdout)
        .unwrap()
        .contains("needs non-numeric GLIBC_PRIVATE; the floor is GLIBC_2.28"));
    assert!(String::from_utf8(private_fail.stderr)
        .unwrap()
        .contains("glibc floor refusal:"));

    for bad_readelf in [
        "Version needs section '.gnu.version_r' contains 1 entries:\n  0x0010:   Name: GLIBC_2.28.1  Flags: none  Version: 2",
        "No version information found in this file.",
    ] {
        assert_eq!(run_case(bad_readelf, None).status.code(), Some(1));
    }

    let bad_floor = tmp.path().join("bad-floor.txt");
    fs::write(&bad_floor, "2.28\n2.39\n").unwrap();
    assert_eq!(run_case(at_floor, Some(&bad_floor)).status.code(), Some(1));
}

fn write_uname_stub(stub_dir: &Path, machine: &str) {
    write_executable(
        &stub_dir.join("uname"),
        &format!(
            "#!/usr/bin/env sh\nif [ \"${{1:-}}\" = \"-m\" ]; then\n  printf '%s\\n' '{machine}'\n  exit 0\nfi\nexit 1\n"
        ),
    );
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
    write_uname_stub(&stub_dir, "x86_64");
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

fn assert_contains_all(line: &str, needles: &[&str]) {
    for needle in needles {
        assert!(line.contains(needle), "missing `{needle}` in `{line}`");
    }
}

fn run_linux_release_build(cwd: &Path, target: &str, stub_dir: &Path, tmp: &Path) -> Output {
    let cargo_home = tmp.join("cargo-home");
    let target_dir = tmp.join("target");
    let script = workspace().join("scripts/linux-release.sh");
    run_script_in_dir(
        cwd,
        &script,
        &["build", "--target", target],
        stub_dir,
        &[
            ("CARGO_HOME", cargo_home.to_str().unwrap()),
            ("CARGO_TARGET_DIR", target_dir.to_str().unwrap()),
        ],
    )
}

#[test]
fn linux_release_script_invokes_pinned_offline_containers_with_host_uid() {
    let (pins, _) = parse_pinned_images(&read("packaging/linux-release-images.txt")).unwrap();
    let tmp = TempDir::new().unwrap();
    let (stub_dir, log_file) = setup_linux_release_stubs(tmp.path());

    for (target, machine) in [
        ("x86_64-unknown-linux-gnu", "x86_64"),
        ("aarch64-unknown-linux-gnu", "aarch64"),
    ] {
        write_uname_stub(&stub_dir, machine);
        let out = run_linux_release_build(&workspace(), target, &stub_dir, tmp.path());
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
    assert_contains_all(
        lines[1],
        &[
            "--network none",
            "--user ",
            ":/src:ro",
            ":/toolchain:ro",
            pins["build-x86_64"].as_str(),
            "cargo build --release --locked --offline -p brokkr-cli",
            "--target x86_64-unknown-linux-gnu",
        ],
    );
    assert_eq!(lines[2], "cargo fetch --locked");
    assert_contains_all(
        lines[3],
        &[
            "--network none",
            "--user ",
            ":/src:ro",
            ":/toolchain:ro",
            pins["build-aarch64"].as_str(),
            "cargo build --release --locked --offline -p brokkr-cli",
            "--target aarch64-unknown-linux-gnu",
        ],
    );
    for (line, pin_key) in [
        (lines[4], "check-ubuntu-22-04"),
        (lines[5], "check-floor-almalinux-8"),
    ] {
        assert_contains_all(
            line,
            &[
                "--network none",
                "--user ",
                ":/usr/local/bin/brokkr:ro",
                pins[pin_key].as_str(),
                "sh -eu -c",
                "/usr/local/bin/brokkr --version",
                "/usr/local/bin/brokkr init --cli claude .",
                "/usr/local/bin/brokkr library compile --bundle .brokkr",
                "/usr/local/bin/brokkr queue sweep --db",
                "/usr/local/bin/brokkr runs --db",
            ],
        );
    }
}

#[test]
fn linux_release_script_refuses_unpinned_images_and_failing_verify_containers() {
    let tmp = TempDir::new().unwrap();
    let (stub_dir, _) = setup_linux_release_stubs(tmp.path());

    // A failing check container (e.g. loader error on an old glibc) must fail verify.
    let fake_bin = tmp.path().join("brokkr");
    write_executable(&fake_bin, "#!/usr/bin/env sh\nexit 0\n");
    write_executable(&stub_dir.join("docker"), "#!/usr/bin/env sh\nexit 127\n");
    let failed_verify = run_with_stub_path(
        "scripts/linux-release.sh",
        &["verify", fake_bin.to_str().unwrap()],
        &stub_dir,
        &[],
    );
    assert_eq!(failed_verify.status.code(), Some(127));

    // R5: no env seam can swap packaging/linux-release-images.txt; the script
    // always reads the table from its own repository tree.
    let fake_repo = tmp.path().join("fake-repo");
    fs::create_dir_all(fake_repo.join("scripts")).unwrap();
    fs::create_dir_all(fake_repo.join("packaging")).unwrap();
    let script_copy = fake_repo.join("scripts/linux-release.sh");
    fs::copy(workspace().join("scripts/linux-release.sh"), &script_copy).unwrap();
    fs::write(
        fake_repo.join("packaging/linux-release-images.txt"),
        "build-x86_64 quay.io/pypa/manylinux_2_28_x86_64:latest\n",
    )
    .unwrap();
    let real_pins = workspace().join("packaging/linux-release-images.txt");
    let refused = run_script_in_dir(
        &fake_repo,
        &script_copy,
        &["build", "--target", "x86_64-unknown-linux-gnu"],
        &stub_dir,
        &[("BROKKR_LINUX_RELEASE_IMAGES", real_pins.to_str().unwrap())],
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8(refused.stderr)
        .unwrap()
        .contains("is not pinned by tag and sha256 digest"));
}

#[test]
fn linux_release_script_queries_rustc_from_repo_root_and_refuses_cross_arch() {
    let tmp = TempDir::new().unwrap();
    let (stub_dir, log_file) = setup_linux_release_stubs(tmp.path());

    // R6: calling the script from outside the repository still queries
    // `rustc --print sysroot` from the repository root (so rust-toolchain.toml applies).
    let rustc_cwd_log = tmp.path().join("rustc-cwd.log");
    let sysroot = tmp.path().join("sysroot");
    write_executable(
        &stub_dir.join("rustc"),
        &format!(
            "#!/usr/bin/env sh\npwd -P >> '{}'\nif [ \"$1\" = \"--print\" ] && [ \"$2\" = \"sysroot\" ]; then\n  printf '%s\\n' '{}'\n  exit 0\nfi\nexit 1\n",
            rustc_cwd_log.display(),
            sysroot.display()
        ),
    );
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let out = run_linux_release_build(
        &elsewhere,
        "x86_64-unknown-linux-gnu",
        &stub_dir,
        tmp.path(),
    );
    assert!(out.status.success(), "{out:?}");
    let recorded_cwd = fs::read_to_string(&rustc_cwd_log).unwrap();
    let expected_root = fs::canonicalize(workspace()).unwrap();
    assert_eq!(recorded_cwd.trim(), expected_root.to_str().unwrap());

    // I1: mismatched target architecture is refused plainly before invoking cargo or docker.
    fs::remove_file(&log_file).unwrap();
    for (machine, target, expected_host_arch) in [
        ("x86_64", "aarch64-unknown-linux-gnu", "x86_64"),
        ("aarch64", "x86_64-unknown-linux-gnu", "aarch64"),
    ] {
        write_uname_stub(&stub_dir, machine);
        let refused = run_linux_release_build(&workspace(), target, &stub_dir, tmp.path());
        assert_eq!(refused.status.code(), Some(1), "{machine} -> {target}");
        let stderr = String::from_utf8(refused.stderr).unwrap();
        assert!(
            stderr.contains(&format!(
                "does not match host architecture {expected_host_arch}"
            )),
            "unexpected stderr for {machine} -> {target}: {stderr}"
        );
        assert!(
            !log_file.exists(),
            "must refuse before calling cargo/docker"
        );
    }
}

#[test]
fn linux_release_script_uses_canonical_relative_cargo_home_for_fetch_and_mount() {
    let tmp = TempDir::new().unwrap();
    let (stub_dir, log_file) = setup_linux_release_stubs(tmp.path());

    // Record CARGO_HOME, CARGO_TARGET_DIR and cwd seen by `cargo fetch`.
    let cargo_env_log = tmp.path().join("cargo-env.log");
    write_executable(
        &stub_dir.join("cargo"),
        &format!(
            "#!/usr/bin/env sh\nprintf '%s|%s|%s\\n' \"$CARGO_HOME\" \"$CARGO_TARGET_DIR\" \"$(pwd -P)\" >> '{}'\n",
            cargo_env_log.display()
        ),
    );

    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let script = workspace().join("scripts/linux-release.sh");
    let out = run_script_in_dir(
        &elsewhere,
        &script,
        &["build", "--target", "x86_64-unknown-linux-gnu"],
        &stub_dir,
        &[
            ("CARGO_HOME", "rel-cargo-home"),
            ("CARGO_TARGET_DIR", "rel-target"),
        ],
    );
    assert!(out.status.success(), "{out:?}");

    let expected_cargo_home = fs::canonicalize(elsewhere.join("rel-cargo-home")).unwrap();
    let expected_target = fs::canonicalize(elsewhere.join("rel-target")).unwrap();
    let expected_root = fs::canonicalize(workspace()).unwrap();

    let recorded = fs::read_to_string(&cargo_env_log).unwrap();
    assert_eq!(
        recorded.trim(),
        format!(
            "{}|{}|{}",
            expected_cargo_home.display(),
            expected_target.display(),
            expected_root.display()
        )
    );

    let docker_log = fs::read_to_string(&log_file).unwrap();
    assert_contains_all(
        docker_log.trim(),
        &[
            &format!("-v {}:/cargo-home", expected_cargo_home.display()),
            &format!("-v {}:/target", expected_target.display()),
        ],
    );
}
