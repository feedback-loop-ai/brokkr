//! Every distribution channel serves the release's own artifacts.
//!
//! The claim these tests defend is provenance: apt, dnf, cargo-binstall,
//! homebrew and nix all hand a user bytes that came out of one
//! attested build, named by one matrix in `release.yml`. So the tests
//! read that matrix and hold every channel's configuration against it,
//! and they run the repository-building scripts for real rather than
//! reading them for plausibility.
//!
//! Two environment variables steer the parts that need tools:
//!
//! - `BROKKR_PACKAGING_TOOLS=required` turns "tool missing, skipped" into
//!   a failure. CI sets it, so a skip can never be mistaken for a pass.
//! - `BROKKR_PACKAGING_DIST=<dir>` points at real nfpm output. Without
//!   it the apt test builds a synthetic `.deb` with `dpkg-deb`, which
//!   exercises the same script against the same file format.

mod glibc_floor;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

/// This file lives at `crates/brokkr-cli/tests/`.
use crate::workspace_root::{read, workspace};

fn tools_are_required() -> bool {
    std::env::var("BROKKR_PACKAGING_TOOLS").as_deref() == Ok("required")
}

fn present(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// The one place a tool's absence is turned into a decision: skip on a
/// laptop, fail where CI promised the tool would be there.
fn usable(tools: &[&str]) -> bool {
    let missing: Vec<&str> = tools.iter().copied().filter(|t| !present(t)).collect();
    if missing.is_empty() {
        return true;
    }
    assert!(
        !tools_are_required(),
        "BROKKR_PACKAGING_TOOLS=required, but these are missing: {missing:?}"
    );
    println!("packaging: skipping — missing {missing:?}");
    false
}

fn run(command: &mut Command) -> String {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    assert!(
        output.status.success(),
        "{command:?}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn sha256(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The value of a `key = "value"` or `key: value` line, first match wins.
fn field(text: &str, key: &str) -> String {
    text.lines()
        .find_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix(key)?;
            let rest = rest.trim_start().strip_prefix(['=', ':'])?;
            Some(rest.trim().trim_matches('"').to_string())
        })
        .unwrap_or_else(|| panic!("no {key} in:\n{text}"))
}

/// `[workspace.package]`'s version, which `doc_truth` holds the living
/// docs to (#365).
pub(crate) fn workspace_version() -> String {
    field(&read("Cargo.toml"), "version")
}

fn repository_url() -> String {
    field(&read("Cargo.toml"), "repository")
}

/// `cargo publish` refuses a path dependency that carries no version,
/// so every sibling crate in `[workspace.dependencies]` names one. A
/// dependency's version cannot be inherited from `[workspace.package]`,
/// which makes each of these a second place the release bump has to
/// touch — this test is what turns a forgotten one into a red bench
/// instead of a publish that pulls last release's crate.
#[test]
fn every_workspace_path_dependency_names_the_workspace_version() {
    let manifest = read("Cargo.toml");
    let version = workspace_version();
    let dependencies = manifest
        .split("[workspace.dependencies]")
        .nth(1)
        .expect("a [workspace.dependencies] table");
    let siblings: Vec<&str> = dependencies
        .lines()
        .filter(|line| line.starts_with("brokkr-"))
        .collect();
    assert!(!siblings.is_empty(), "{dependencies}");
    for line in siblings {
        assert!(line.contains("path = "), "not a path dependency: {line}");
        assert!(
            line.contains(&format!("version = \"{version}\"")),
            "{line}\n  does not name the workspace version {version}"
        );
    }
}

/// The release matrix, read from the workflow that owns it: rust target
/// triple → the artifact file the release publishes for it.
fn release_artifacts() -> BTreeMap<String, String> {
    let text = read(".github/workflows/release.yml");
    let wf = crate::workflow::Workflow::parse(&text).expect("release.yml parses");
    let build = wf.require_job("release.yml", "build").unwrap();
    let matrix = build.matrix.as_ref().expect("release.yml build matrix");
    let mut artifacts = BTreeMap::new();
    for row in &matrix.include {
        let target = row
            .get("target")
            .and_then(|v| v.as_literal())
            .expect("matrix row target");
        let name = row
            .get("name")
            .and_then(|v| v.as_literal())
            .expect("matrix row name");
        // Decision 0063: Linux and macOS are the hosts, so every release
        // asset is a gzipped tar and no leg builds for Windows.
        assert!(!target.contains("windows"), "{target}");
        artifacts.insert(target.to_string(), format!("{name}.tar.gz"));
    }
    assert_eq!(artifacts.len(), 4, "{artifacts:?}");
    artifacts
}

/// `[package.metadata.binstall.overrides."<target>"]` → its `pkg-url`.
fn binstall_overrides() -> BTreeMap<String, String> {
    let manifest = read("crates/brokkr-cli/Cargo.toml");
    let mut overrides = BTreeMap::new();
    let mut target: Option<String> = None;
    for line in manifest.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("[package.metadata.binstall.overrides.") {
            target = Some(rest.trim_end_matches(']').trim_matches('"').to_string());
        } else if line.starts_with('[') {
            target = None;
        } else if let (Some(target), Some(url)) = (&target, line.strip_prefix("pkg-url = ")) {
            overrides.insert(target.clone(), url.trim_matches('"').to_string());
        }
    }
    overrides
}

/// binstall's substitution, as far as our templates use it.
fn resolve(template: &str, target: &str, version: &str, repository: &str) -> String {
    template
        .replace("{ repo }", repository)
        .replace("{ version }", version)
        .replace("{ target }", target)
        .replace("{ name }", "brokkr")
        .replace("{ archive-suffix }", ".tar.gz")
}

/// Part 4. Every target the release builds for has a binstall override,
/// and resolving it lands exactly on that target's release asset — the
/// two cannot drift because the expectation is read from the matrix.
#[test]
fn binstall_resolves_to_the_artifact_the_release_matrix_publishes() {
    let (version, repository) = (workspace_version(), repository_url());
    let overrides = binstall_overrides();

    for (target, artifact) in release_artifacts() {
        let template = overrides
            .get(&target)
            .unwrap_or_else(|| panic!("no binstall override for {target}"));
        assert_eq!(
            resolve(template, &target, &version, &repository),
            format!("{repository}/releases/download/v{version}/{artifact}"),
            "{target}"
        );
    }

    let manifest = read("crates/brokkr-cli/Cargo.toml");
    // The archives hold the bare binary at their root, so bin-dir must
    // carry no directory component — binstall's default one would look
    // inside a directory that is not there.
    assert!(
        manifest.contains(r#"bin-dir = "{ bin }{ binary-ext }""#),
        "{manifest}"
    );
    // Every asset is a gzipped tar: no override carries a format of its
    // own, and none names a Windows target (decision 0063).
    assert!(!manifest.contains("pkg-fmt = \"zip\""), "{manifest}");
    assert!(
        overrides.keys().all(|target| !target.contains("windows")),
        "{overrides:?}"
    );
}

/// Part 1. The package metadata an operator has to trust: dual licence,
/// a homepage, and one binary — no shim rides along (decision 0019).
#[test]
fn the_nfpm_configuration_ships_one_binary_under_the_dual_licence() {
    let config = read("packaging/nfpm.yaml");
    assert_eq!(field(&config, "name"), "brokkr", "{config}");
    assert_eq!(field(&config, "license"), "MIT OR Apache-2.0", "{config}");
    assert_eq!(
        field(&config, "homepage"),
        "https://github.com/feedback-loop-ai/brokkr",
        "{config}"
    );

    let destinations: Vec<&str> = config
        .lines()
        .filter_map(|line| line.trim().strip_prefix("dst: "))
        .collect();
    assert_eq!(
        destinations,
        [
            "/usr/bin/brokkr",
            "/usr/share/doc/brokkr/LICENSE-MIT",
            "/usr/share/doc/brokkr/LICENSE-APACHE",
        ],
        "{config}"
    );
    assert!(!config.contains("/usr/bin/forge"), "{config}");
}

/// Part 1, the other half: the packages enter the same sidecar →
/// SHA256SUMS → attestation pipeline the tarballs already ride, rather
/// than a side channel that skips the manifest.
#[test]
fn the_release_workflow_puts_the_packages_through_the_attested_pipeline() {
    let text = read(".github/workflows/release.yml");
    let wf = crate::workflow::Workflow::parse(&text).expect("release.yml parses");
    let build = wf.require_job("release.yml", "build").unwrap();
    let pkg_idx = build
        .steps
        .iter()
        .position(|st| st.name.as_deref() == Some("package (linux .deb and .rpm)"))
        .expect("the linux packaging step");
    let attest_idx = build
        .steps
        .iter()
        .position(|st| st.name.as_deref() == Some("attest packaged binary and checksum"))
        .expect("the attestation step");
    assert!(pkg_idx < attest_idx, "packaging comes before attestation");
    let pkg_run = build.steps[pkg_idx].run.as_deref().expect("packaging run");
    for fragment in [
        "--packager deb --target \"dist/${{ matrix.name }}.deb\"",
        "--packager rpm --target \"dist/${{ matrix.name }}.rpm\"",
        "shasum -a 256",
    ] {
        assert!(pkg_run.contains(fragment), "{pkg_run}");
    }
    assert_eq!(
        build.steps[attest_idx].with_str("subject-path"),
        Some("dist/*")
    );
    let publish = wf.require_job("release.yml", "publish").unwrap();
    assert!(
        publish.steps.iter().any(|st| st
            .run
            .as_deref()
            .is_some_and(|r| r.contains("cat *.sha256 > SHA256SUMS"))),
        "publish folds every sidecar into SHA256SUMS"
    );
}

/// The tool that fills the attested packages is pinned, and pinned once.
/// `@latest` would let a publication made after this commit decide what
/// goes into a `.deb` the attestation then vouches for; a version is
/// immutable through Go's checksum database. Both workflows read the
/// same file, so the release path can never drift from what CI proved.
/// The exact-coverage gate is the strictest in the repository — literal
/// equality, no threshold — and rode the only unpinned toolchain in CI
/// until a nightly release on 2026-09-07 reddened every pull request on
/// bytes that had not changed (issue #235). One file names the compiler,
/// both workflows and the script read it, and none may say a bare
/// `nightly` again. The measuring tool rides beside it: cargo-llvm-cov's
/// default ignore regex decides which files are test harness, so its
/// version is a second file both workflows read (issue #340). Each
/// workflow's steps and their inputs are read from its parsed document.
#[test]
fn the_coverage_toolchain_is_pinned_in_ci_release_and_the_script() {
    let pin = read("rust-nightly-version.txt");
    let pin = pin.trim();
    let date = pin
        .strip_prefix("nightly-")
        .expect("a dated nightly toolchain");
    let parts: Vec<&str> = date.split('-').collect();
    assert_eq!(parts.len(), 3, "{pin} is not nightly-YYYY-MM-DD");
    for part in parts {
        assert!(
            !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()),
            "{pin} is not nightly-YYYY-MM-DD"
        );
    }

    for path in [".github/workflows/ci.yml", ".github/workflows/release.yml"] {
        let parsed = crate::workflow::Workflow::parse(&read(path)).expect("the workflow parses");
        let nightly = parsed.jobs.iter().flat_map(|job| &job.steps).any(|step| {
            let uses = step
                .uses
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            uses.starts_with("dtolnay/rust-toolchain@nightly")
        });
        assert!(!nightly, "{path} installs an unpinned nightly");
        let reached = parsed.jobs.iter().map(coverage_pin_holds).max();
        if let Some(hold) = COVERAGE_PIN_HOLDS.get(reached.unwrap_or(0)) {
            panic!("{path} {hold}");
        }
    }

    // The measuring tool's pin is an exact release: workflow_pins.rs judges
    // it by the one rule that says what an exact release is.

    let script = read("scripts/coverage-exact.sh");
    assert!(
        !script.contains("cargo +nightly"),
        "coverage-exact.sh invokes an unpinned nightly"
    );
    assert!(
        script.contains(
            r#"nightly="$(tr -d '[:space:]' < "$(dirname "$0")/../rust-nightly-version.txt")""#
        ),
        "coverage-exact.sh does not read the coverage pin"
    );
}

/// What a coverage job must do with the two pins, in step order: the
/// first of these a workflow's furthest job misses is its failure.
const COVERAGE_PIN_HOLDS: [&str; 4] = [
    "does not read the coverage pin",
    "does not read the measuring tool's pin",
    "does not install the toolchain it read",
    "does not install the measuring tool it read",
];

/// How many of [`COVERAGE_PIN_HOLDS`] `job` keeps, in order: its `nightly`
/// step's script echoes both pins as lines, then a later rust-toolchain
/// step and a later install-action step take their parsed inputs from it.
fn coverage_pin_holds(job: &crate::workflow::Job) -> usize {
    let mut steps = job.steps.iter();
    let Some(pins) = steps.find(|s| s.id.as_deref() == Some("nightly")) else {
        return 0;
    };
    let script = pins.run.as_deref().unwrap_or_default();
    let echoes = [
        r#"echo "toolchain=$(tr -d '[:space:]' < rust-nightly-version.txt)" >> "$GITHUB_OUTPUT""#,
        r#"echo "cargo_llvm_cov=$(tr -d '[:space:]' < cargo-llvm-cov-version.txt)" >> "$GITHUB_OUTPUT""#,
    ];
    if let Some(missing) = echoes.iter().position(|e| !script.lines().any(|l| l == *e)) {
        return missing;
    }
    let installs = |s: &crate::workflow::Step, repo: &str, input: &str, value: &str| {
        s.action_match(repo) == Some(crate::workflow::ActionMatch::Exact)
            && s.with_str(input) == Some(value)
    };
    let toolchain = "${{ steps.nightly.outputs.toolchain }}";
    if !steps.any(|s| installs(s, "dtolnay/rust-toolchain", "toolchain", toolchain)) {
        return 2;
    }
    let tool = "cargo-llvm-cov@${{ steps.nightly.outputs.cargo_llvm_cov }}";
    usize::from(steps.any(|s| installs(s, "taiki-e/install-action", "tool", tool))) + 3
}

#[test]
fn the_packaging_tool_is_pinned_and_both_workflows_read_one_pin() {
    // The pin itself is a v2 exact release; workflow_pins.rs judges it by
    // the one rule that says what an exact release is.
    for workflow in [".github/workflows/release.yml", ".github/workflows/ci.yml"] {
        let text = read(workflow);
        assert!(
            !text.contains("cmd/nfpm@latest"),
            "{workflow} installs nfpm unpinned"
        );
        assert!(
            text.contains(r#"nfpm_version="$(tr -d '[:space:]' < packaging/nfpm-version.txt)""#),
            "{workflow} does not read the pin"
        );
        assert!(
            text.contains(r#"go install "github.com/goreleaser/nfpm/v2/cmd/nfpm@${nfpm_version}""#),
            "{workflow} does not install the pinned version"
        );
    }
}

/// Secrets reach their tools by stdin or by the name of an environment
/// variable — never as an argument, which anything else on the runner
/// can read out of the process table while the command runs.
#[test]
fn the_release_workflow_keeps_secret_values_off_the_process_table() {
    let workflow = read(".github/workflows/release.yml");

    assert!(workflow.contains("--passphrase-fd 0"), "{workflow}");
    assert!(
        !workflow.contains("--passphrase \"${BROKKR_APT_SIGNING_KEY_PASSPHRASE}\""),
        "the passphrase is still an argument"
    );
    // The key block already arrives on stdin; keep it that way.
    assert!(
        workflow.contains(r#"printf '%s\n' "${BROKKR_APT_SIGNING_KEY}" | gpg"#),
        "{workflow}"
    );

    // The bucket token left with the scoop channel (decision 0063).
    assert!(!workflow.contains("BROKKR_BUCKET_TOKEN"), "{workflow}");
    let secret = "BROKKR_TAP_TOKEN";
    assert!(
        workflow.contains(&format!("--token-env {secret}")),
        "{secret} is not passed by name"
    );
    assert!(
        !workflow.contains(&format!("--token \"${{{secret}}}\"")),
        "{secret}'s value is still an argument"
    );
}

/// The order of the `channels` job is load-bearing. The sibling-repo
/// step reads a file the bump rendered into the working tree, and
/// `create-pull-request` moves that tree through a branch of its own to
/// build the flake's pull request — it is told to commit `flake.nix`
/// alone, and what it does with the other rendered files in passing is
/// its business, not something a release should depend on. Render,
/// publish the sibling, then hand the tree to the action.
#[test]
fn the_channel_steps_read_the_rendered_tree_before_the_action_moves_it() {
    let text = read(".github/workflows/release.yml");
    let wf = crate::workflow::Workflow::parse(&text).expect("release.yml parses");
    let channels = wf.require_job("release.yml", "channels").unwrap();
    let pos_run = |needle: &str| {
        channels
            .steps
            .iter()
            .position(|st| st.run.as_deref().is_some_and(|r| r.contains(needle)))
            .unwrap_or_else(|| panic!("no run step containing {needle}"))
    };
    let pos_action = |repo: &str| {
        channels
            .steps
            .iter()
            .position(|st| {
                matches!(
                    st.action_match(repo),
                    Some(crate::workflow::ActionMatch::Exact)
                )
            })
            .unwrap_or_else(|| panic!("no action step using {repo}"))
    };
    let bump = pos_run("bash packaging/bump-from-sums.sh");
    let tap = pos_run("--repo \"${GITHUB_REPOSITORY_OWNER}/homebrew-tap\"");
    let app_token = pos_action("actions/create-github-app-token");
    let action = pos_action("peter-evans/create-pull-request");
    assert!(bump < tap);
    assert!(tap < app_token);
    assert!(app_token < action);
    assert!(
        !channels
            .all_scalars
            .iter()
            .any(|sc| sc.to_ascii_lowercase().contains("scoop")),
        "the scoop bucket is retired"
    );
    assert_eq!(
        channels.steps[app_token].with_str("app-id"),
        Some("${{ vars.BROKKR_RELEASE_APP_ID }}")
    );
    assert_eq!(
        channels.steps[app_token].with_str("private-key"),
        Some("${{ secrets.BROKKR_RELEASE_APP_PRIVATE_KEY }}")
    );
    assert_eq!(
        channels.steps[action].with_str("token"),
        Some("${{ steps.flake-app-token.outputs.token }}")
    );
    assert_eq!(
        channels.steps[action]
            .with_value("sign-commits")
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert!(
        channels.steps.iter().any(|st| {
            st.env_value("COMMITS_VERIFIED")
                == Some("${{ steps.flake-pr.outputs.pull-request-commits-verified }}")
                && st
                    .run
                    .as_deref()
                    .is_some_and(|r| r.contains("the flake pull request commit is not verified"))
        }),
        "channels verifies flake pull request commits"
    );
    assert!(
        !channels
            .all_scalars
            .iter()
            .any(|sc| sc.contains("BROKKR_FLAKE_PR_TOKEN")),
        "the unsigned PAT fallback returned"
    );
}

/// The script's half of the same rule: it takes the name of a variable,
/// refuses a value handed to it by mistake, and refuses an empty one
/// rather than reaching for a token it was not given.
#[test]
fn the_channel_pull_request_script_reads_its_token_from_the_environment() {
    if !usable(&["bash"]) {
        return;
    }
    let script = workspace().join("packaging/open-channel-pr.sh");

    let looks_like_a_value = Command::new("bash")
        .arg(&script)
        .args(["--token-env", "ghp_a-real-looking-token"])
        .args(["--repo", "owner/name"])
        .args(["--source", "packaging/homebrew/brokkr.rb"])
        .args(["--destination", "Formula/brokkr.rb"])
        .args(["--version", "0.6.0"])
        .output()
        .expect("the script runs");
    assert!(!looks_like_a_value.status.success());
    assert!(
        String::from_utf8_lossy(&looks_like_a_value.stderr)
            .contains("takes a variable name, not a value"),
        "{looks_like_a_value:?}"
    );

    let unset = Command::new("bash")
        .arg(&script)
        .args(["--token-env", "BROKKR_TOKEN_THAT_IS_NOT_SET"])
        .args(["--repo", "owner/name"])
        .args(["--source", "packaging/homebrew/brokkr.rb"])
        .args(["--destination", "Formula/brokkr.rb"])
        .args(["--version", "0.6.0"])
        .env_remove("BROKKR_TOKEN_THAT_IS_NOT_SET")
        .output()
        .expect("the script runs");
    assert!(!unset.status.success());
    assert!(
        String::from_utf8_lossy(&unset.stderr).contains("is unset or empty"),
        "{unset:?}"
    );

    // And a token that *is* in the environment is read: the run gets all
    // the way to the placeholder guard, which is the next refusal and the
    // furthest this can go without a network.
    let provided = Command::new("bash")
        .arg(&script)
        .args(["--token-env", "BROKKR_TOKEN_FOR_THIS_TEST"])
        .args(["--repo", "owner/name"])
        .args(["--source", "packaging/homebrew/brokkr.rb"])
        .args(["--destination", "Formula/brokkr.rb"])
        .args(["--version", "0.6.0"])
        .env("BROKKR_TOKEN_FOR_THIS_TEST", "not-a-real-token")
        .current_dir(workspace())
        .output()
        .expect("the script runs");
    assert!(!provided.status.success());
    assert!(
        String::from_utf8_lossy(&provided.stderr).contains("still carries a placeholder digest"),
        "{provided:?}"
    );

    // Past that guard the script clones, commits and pushes, and no test
    // can follow it there without a network and a real tap. The one step
    // that has no other witness is the credential the push needs: `gh`
    // authenticates its own clone, but a plain `git push` to an https
    // remote has nothing unless the checkout is told to ask gh. Getting
    // this wrong fails *after* the release published, so it is asserted
    // where it can be — in the order of the script's own lines.
    // bash parses a script as it runs it, so every guard above proves
    // only the lines before it. The clone-commit-push tail is never
    // reached without a network and would carry a syntax error all the
    // way to a release. `-n` parses the whole file and runs none of it.
    run(Command::new("bash").arg("-n").arg(&script));

    let text = std::fs::read_to_string(&script).expect("the script");
    let helper = text
        .find(r#"git config credential.helper '!gh auth git-credential'"#)
        .expect("the push has no credential helper");
    let push = text.find("git push").expect("the push");
    assert!(helper < push, "the helper is configured after the push");
    // And the token reaches git through that helper, never by being
    // written into the remote URL, where `git remote -v` would print it.
    assert!(!text.contains("set-url"), "{text}");
    assert!(!text.contains("x-access-token"), "{text}");
}

/// Part 2's constitutional half (decision 0012): the signing key is a
/// named repository secret consumed by a workflow step, and no key
/// material is anywhere in the tree.
#[test]
fn the_repository_signing_key_is_a_secret_name_and_never_key_material() {
    let text = read(".github/workflows/release.yml");
    let wf = crate::workflow::Workflow::parse(&text).expect("release.yml parses");
    let pages = wf.require_job("release.yml", "pages").unwrap();
    let sign_step = pages
        .steps
        .iter()
        .find(|st| {
            st.env_value("BROKKR_APT_SIGNING_KEY") == Some("${{ secrets.BROKKR_APT_SIGNING_KEY }}")
        })
        .expect("pages signing step with BROKKR_APT_SIGNING_KEY");
    let run_script = sign_step.run.as_deref().expect("signing step run script");
    assert!(
        run_script.contains("refusing to publish an unsigned repository"),
        "{run_script}"
    );
    assert!(
        run_script.contains("--clearsign --output site/apt/dists/stable/InRelease"),
        "{run_script}"
    );
    assert!(run_script.contains("gpg --armor --export"), "{run_script}");

    for file in [
        "packaging/README.md",
        "packaging/apt/build-repo.sh",
        "packaging/rpm/build-repo.sh",
        ".github/workflows/release.yml",
    ] {
        let text = read(file);
        assert!(!text.contains("BEGIN PGP PRIVATE KEY"), "{file}");
        assert!(!text.contains("BEGIN OPENSSH PRIVATE KEY"), "{file}");
    }
}

/// Part 2. The apt repository builder, run for real: a pool, an index
/// per architecture, and a `Release` whose every digest and size is the
/// truth about the file it names.
#[test]
fn the_apt_repository_builder_writes_a_release_that_checks_out() {
    if !usable(&["bash", "dpkg-deb", "dpkg-scanpackages", "gzip"]) {
        return;
    }
    let work = tempfile::tempdir().expect("a temporary directory");
    let debs = packages_under_test(work.path(), "deb");
    let site = work.path().join("site/apt");

    run(Command::new("bash")
        .arg(workspace().join("packaging/apt/build-repo.sh"))
        .arg("--debs")
        .arg(&debs)
        .arg("--out")
        .arg(&site)
        .env("SOURCE_DATE_EPOCH", "1756771200"));

    let dists = site.join("dists/stable");
    let release = std::fs::read_to_string(dists.join("Release")).expect("a Release file");
    assert!(release.contains("Origin: Brokkr"), "{release}");
    assert!(release.contains("Components: main"), "{release}");
    // apt parses this in the C locale: five fields and an explicit zone.
    let date = release
        .lines()
        .find_map(|line| line.strip_prefix("Date: "))
        .expect("a Date line");
    assert!(date.ends_with(" UTC"), "{date}");
    assert_eq!(date.split_whitespace().count(), 6, "{date}");

    // The signature has an end. Without one apt cannot tell a frozen
    // mirror from a current one: an old signature is still a good
    // signature, so anything able to serve stale bytes for this origin
    // could pin a user to an old repository state indefinitely. Same
    // format as `Date`, and reproducible from SOURCE_DATE_EPOCH — the
    // default 90 days past 2025-09-02.
    let valid_until = release
        .lines()
        .find_map(|line| line.strip_prefix("Valid-Until: "))
        .expect("a Valid-Until line");
    assert_eq!(valid_until, "Mon, 01 Dec 2025 00:00:00 UTC", "{release}");

    // One index directory per architecture the pool actually holds.
    let mut architectures: Vec<String> = std::fs::read_dir(dists.join("main"))
        .expect("the component directory")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .strip_prefix("binary-")
                .map(str::to_string)
        })
        .collect();
    architectures.sort();
    assert!(!architectures.is_empty());

    // Signing is the workflow's job; the builder must not have left
    // anything that looks signed behind.
    assert!(!dists.join("InRelease").exists());
    assert!(!dists.join("Release.gpg").exists());

    let mut checked = 0;
    let mut section = None;
    for line in release.lines() {
        if let Some(name) = line.strip_suffix(':').filter(|_| !line.starts_with(' ')) {
            section = Some(name.to_string());
            continue;
        }
        let Some(entry) = line.strip_prefix(' ') else {
            continue;
        };
        if section.as_deref() != Some("SHA256") {
            continue;
        }
        let mut parts = entry.split_whitespace();
        let (digest, size, path) = (
            parts.next().expect("a digest"),
            parts.next().expect("a size"),
            parts.next().expect("a path"),
        );
        let indexed = dists.join(path);
        assert_eq!(sha256(&indexed), digest, "{path}");
        assert_eq!(
            indexed
                .metadata()
                .expect("the indexed file")
                .len()
                .to_string(),
            size,
            "{path}"
        );
        checked += 1;
    }
    // Packages and Packages.gz, for each architecture.
    assert_eq!(checked, 2 * architectures.len(), "{release}");
    assert!(
        release.contains(&format!("Architectures: {}", architectures.join(" "))),
        "{release}"
    );

    for arch in &architectures {
        let packages = std::fs::read_to_string(dists.join(format!("main/binary-{arch}/Packages")))
            .expect("an index");
        assert!(packages.contains("Package: brokkr"), "{packages}");
        assert!(
            packages.contains(&format!("Architecture: {arch}")),
            "{packages}"
        );
        let filename = field(&packages, "Filename");
        assert!(filename.starts_with("pool/main/b/brokkr/"), "{filename}");
        assert!(site.join(&filename).exists(), "{filename}");
    }
}

/// Part 3. The dnf side of the same site: one directory per `$basearch`,
/// a `.repo` file that checks the metadata signature, and — where
/// createrepo_c exists — real repodata.
#[test]
fn the_rpm_repository_builder_lays_out_a_dnf_tree() {
    if !usable(&["bash"]) {
        return;
    }
    let work = tempfile::tempdir().expect("a temporary directory");
    let rpms = work.path().join("rpms");
    std::fs::create_dir_all(&rpms).expect("a directory");

    // Real nfpm output when CI hands it over; otherwise a stand-in that
    // exercises the layout and the refusal, which is all this script
    // decides before createrepo_c takes over.
    let real = provided_packages("rpm");
    let mut expected = Vec::new();
    if real.is_empty() {
        std::fs::write(rpms.join("brokkr-linux-x86_64.rpm"), b"not an rpm").expect("a file");
        std::fs::write(rpms.join("brokkr-linux-aarch64.rpm"), b"not an rpm").expect("a file");
        expected.extend(["x86_64".to_string(), "aarch64".to_string()]);
    } else {
        for package in &real {
            let name = package.file_name().expect("a name");
            std::fs::copy(package, rpms.join(name)).expect("a copy");
            let name = name.to_string_lossy();
            expected.push(
                if name.contains("aarch64") {
                    "aarch64"
                } else {
                    "x86_64"
                }
                .to_string(),
            );
        }
    }

    let site = work.path().join("site/rpm");
    let base_url = "https://feedback-loop-ai.github.io/brokkr/rpm";
    let mut command = Command::new("bash");
    command
        .arg(workspace().join("packaging/rpm/build-repo.sh"))
        .arg("--rpms")
        .arg(&rpms)
        .arg("--out")
        .arg(&site)
        .arg("--base-url")
        .arg(base_url);
    let full = !real.is_empty() && usable(&["createrepo_c"]);
    if !full {
        command.arg("--layout-only");
    }
    run(&mut command);

    let repo = std::fs::read_to_string(site.join("brokkr.repo")).expect("a .repo file");
    assert!(
        repo.contains("baseurl=https://feedback-loop-ai.github.io/brokkr/rpm/$basearch"),
        "{repo}"
    );
    // Metadata is signed, packages are not (yet) — the file says so
    // rather than claiming a guarantee this slice does not provide.
    assert!(repo.contains("repo_gpgcheck=1"), "{repo}");
    assert!(repo.contains("gpgcheck=0"), "{repo}");
    assert!(
        repo.contains(
            "gpgkey=https://feedback-loop-ai.github.io/brokkr/brokkr-archive-keyring.asc"
        ),
        "{repo}"
    );

    for arch in &expected {
        assert!(site.join(arch).is_dir(), "{arch}");
        if full {
            assert!(
                site.join(arch).join("repodata/repomd.xml").is_file(),
                "{arch}"
            );
        }
    }
}

/// Part 3's refusal: an rpm whose name does not say which `$basearch` it
/// belongs to stops the build rather than landing somewhere plausible.
#[test]
fn the_rpm_builder_refuses_a_package_it_cannot_place() {
    if !usable(&["bash"]) {
        return;
    }
    let work = tempfile::tempdir().expect("a temporary directory");
    let rpms = work.path().join("rpms");
    std::fs::create_dir_all(&rpms).expect("a directory");
    std::fs::write(rpms.join("brokkr-linux-s390x.rpm"), b"not an rpm").expect("a file");

    let output = Command::new("bash")
        .arg(workspace().join("packaging/rpm/build-repo.sh"))
        .arg("--rpms")
        .arg(&rpms)
        .arg("--out")
        .arg(work.path().join("site"))
        .arg("--base-url")
        .arg("https://example.invalid/rpm")
        .arg("--layout-only")
        .output()
        .expect("the script runs");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no architecture in its name"),
        "{output:?}"
    );
}

/// Two packages that share a `$basearch` both survive: the stale-package
/// clean runs once per architecture, not once per package, or the second
/// copy would delete the first and the repository would be short one rpm.
#[test]
fn the_rpm_builder_keeps_every_package_sharing_an_architecture() {
    if !usable(&["bash"]) {
        return;
    }
    let work = tempfile::tempdir().expect("a temporary directory");
    let rpms = work.path().join("rpms");
    std::fs::create_dir_all(&rpms).expect("a directory");
    for name in ["brokkr-linux-x86_64.rpm", "brokkr-doc-linux-x86_64.rpm"] {
        std::fs::write(rpms.join(name), b"not an rpm").expect("a file");
    }

    let site = work.path().join("site/rpm");
    run(Command::new("bash")
        .arg(workspace().join("packaging/rpm/build-repo.sh"))
        .arg("--rpms")
        .arg(&rpms)
        .arg("--out")
        .arg(&site)
        .arg("--base-url")
        .arg("https://example.invalid/rpm")
        .arg("--layout-only"));

    for name in ["brokkr-linux-x86_64.rpm", "brokkr-doc-linux-x86_64.rpm"] {
        assert!(site.join("x86_64").join(name).is_file(), "{name} was lost");
    }
}

/// Parts 5 and 6. The bump script renders every channel from one
/// attested manifest: same digests, same version, and running it twice
/// changes nothing the second time.
#[test]
fn the_bump_script_renders_every_channel_from_one_manifest() {
    if !usable(&["bash", "awk", "sed"]) {
        return;
    }
    let work = tempfile::tempdir().expect("a temporary directory");
    let root = work.path().join("tree");
    for relative in ["flake.nix", "packaging/homebrew/brokkr.rb"] {
        let destination = root.join(relative);
        std::fs::create_dir_all(destination.parent().expect("a parent")).expect("a directory");
        std::fs::copy(workspace().join(relative), &destination).expect("a copy");
    }

    // A synthetic manifest in the exact shape the release publishes:
    // `<digest>  <artifact>`, one line per asset.
    let digests: BTreeMap<String, String> = release_artifacts()
        .into_values()
        .enumerate()
        .map(|(index, artifact)| {
            let digit = char::from_digit(index as u32 + 1, 10).expect("a digit");
            (artifact, std::iter::repeat_n(digit, 64).collect::<String>())
        })
        .collect();
    let sums = work.path().join("SHA256SUMS");
    let manifest: String = digests
        .iter()
        .map(|(artifact, digest)| format!("{digest}  {artifact}\n"))
        .collect();
    std::fs::write(&sums, &manifest).expect("a manifest");

    let bump = || {
        run(Command::new("bash")
            .arg(workspace().join("packaging/bump-from-sums.sh"))
            .arg("--version")
            .arg("9.9.9")
            .arg("--sums")
            .arg(&sums)
            .arg("--root")
            .arg(&root))
    };
    bump();
    let rendered: Vec<String> = ["flake.nix", "packaging/homebrew/brokkr.rb"]
        .iter()
        .map(|relative| std::fs::read_to_string(root.join(relative)).expect("a rendered file"))
        .collect();
    bump();

    for (index, relative) in ["flake.nix", "packaging/homebrew/brokkr.rb"]
        .iter()
        .enumerate()
    {
        let text = std::fs::read_to_string(root.join(relative)).expect("a rendered file");
        assert_eq!(text, rendered[index], "{relative} is not idempotent");
        assert!(text.contains("9.9.9"), "{relative}: {text}");
        assert!(
            !text.contains("0000000000000000000000000000000000000000000000000000000000000000"),
            "{relative} still carries a placeholder: {text}"
        );
    }

    let (flake, formula) = (&rendered[0], &rendered[1]);
    for (artifact, digest) in &digests {
        assert!(flake.contains(digest), "{artifact}: {flake}");
        assert!(formula.contains(digest), "{artifact}: {formula}");
    }
}

/// The bump script refuses a manifest that is missing an artifact rather
/// than rendering a channel with a stale digest.
#[test]
fn the_bump_script_refuses_an_incomplete_manifest() {
    if !usable(&["bash"]) {
        return;
    }
    let work = tempfile::tempdir().expect("a temporary directory");
    let sums = work.path().join("SHA256SUMS");
    std::fs::write(
        &sums,
        format!("{}  brokkr-linux-x86_64.tar.gz\n", "a".repeat(64)),
    )
    .expect("a manifest");

    let output = Command::new("bash")
        .arg(workspace().join("packaging/bump-from-sums.sh"))
        .arg("--version")
        .arg("9.9.9")
        .arg("--sums")
        .arg(&sums)
        .arg("--root")
        .arg(work.path())
        .output()
        .expect("the script runs");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not a complete release manifest"),
        "{output:?}"
    );
}

/// The flake's `sha256 = "…"; # <artifact>` lines, as the artifact each
/// is tagged with and the digest it currently carries, in file order.
fn flake_digests(flake: &str) -> Vec<(String, String)> {
    flake
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("sha256 = \"")?;
            let (digest, tail) = rest.split_once('"')?;
            let (_, tag) = tail.split_once('#')?;
            Some((tag.trim().to_string(), digest.to_string()))
        })
        .collect()
}

/// Parts 5 and 6, in the committed tree: no channel can be published
/// from this repository by hand and pass for a real one, and each
/// template names exactly the artifacts the release matrix builds.
///
/// The tap is rendered on a runner and pushed to a sibling repository,
/// so the copy here must stay unrendered — a real digest in it is a
/// formula somebody could publish out of band. `flake.nix`
/// is the one template a release renders *back into this repository*: the
/// `channels` job opens that pull request, and `nix profile install
/// github:…` reads the default branch, so the flake is meant to end up
/// carrying live digests. Asserting the placeholder here would go red the
/// moment that pull request merged and stay red. What holds either way is
/// the shape: four artifact-tagged digests, all rendered together.
#[test]
fn the_committed_channel_templates_are_unrendered_and_name_the_real_artifacts() {
    let placeholder = "0000000000000000000000000000000000000000000000000000000000000000";
    let artifacts: Vec<String> = release_artifacts().into_values().collect();

    let flake = read("flake.nix");
    let formula = read("packaging/homebrew/brokkr.rb");

    assert_eq!(formula.matches(placeholder).count(), 4, "{formula}");
    // Decision 0063 retired the scoop bucket with the Windows archive.
    assert!(!workspace().join("packaging/scoop").exists());

    let digests = flake_digests(&flake);
    let mut tagged: Vec<&str> = digests.iter().map(|(tag, _)| tag.as_str()).collect();
    tagged.sort_unstable();
    let mut built: Vec<&str> = artifacts.iter().map(String::as_str).collect();
    built.sort_unstable();
    assert_eq!(tagged, built, "{flake}");

    for (tag, digest) in &digests {
        assert_eq!(digest.len(), 64, "{tag}: {digest}");
        assert!(
            digest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
            "{tag}: {digest}"
        );
    }
    // `bump-from-sums.sh` renders all four from one manifest and refuses
    // an incomplete one, so the only two honest states are "none" and
    // "all". A flake carrying three real digests and one placeholder
    // would install three platforms and fail the fourth on a hash
    // mismatch — the render is broken, not the release.
    let rendered = digests
        .iter()
        .filter(|(_, digest)| digest.as_str() != placeholder)
        .count();
    assert!(rendered == 0 || rendered == 4, "{flake}");

    for artifact in &artifacts {
        assert!(flake.contains(artifact), "{artifact}");
        assert!(formula.contains(artifact), "{artifact}");
    }

    // One binary, in every channel (decision 0019 ruling 9), and the
    // formula installs its completion (#1305).
    assert!(formula.contains(r#"bin.install "brokkr""#), "{formula}");
    assert!(formula.contains(FORMULA_COMPLETION), "{formula}");
    assert!(
        formula.contains(r##"assert_match "#{bin}/brokkr", (bash_completion/"brokkr").read"##),
        "{formula}"
    );
    assert!(
        flake.contains(r#"install -Dm755 brokkr "$out/bin/brokkr""#),
        "{flake}"
    );
    for template in [&flake, &formula] {
        assert!(!template.contains("bin/forge"), "{template}");
    }
}

/// The completion the formula installs (#1305): decision 0119 ruling 2's
/// live registration, for bash, zsh and fish, `:clap`'s default shells,
/// written as homebrew-core's jj formula writes it. Homebrew's `:clap`
/// format runs the installed binary once per shell with `COMPLETE=<shell>`
/// and no word, and writes what it prints into the keg.
const FORMULA_COMPLETION: &str =
    r#"generate_completions_from_executable(bin/"brokkr", shell_parameter_format: :clap)"#;

/// `text` with every run of whitespace one space, so a sentence holds
/// wherever the paragraph wraps.
fn unwrapped(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The form the formula installs is the form its docs name, and the
/// binary answers Homebrew's request with it: for each shell, a
/// registration that completes `brokkr` by calling back the path it was
/// run as, which the formula's `test do` reads. The registration's bash
/// protocol is `shell_completion`'s to prove.
#[test]
fn the_formula_installs_the_live_registration_its_docs_name() {
    let readme = unwrapped(&read("packaging/README.md"));
    let quickstart = unwrapped(&read("docs/guides/quickstart.md"));
    for named in [
        "shell_parameter_format: :clap",
        "Its form is the live completer's registration",
    ] {
        assert!(readme.contains(named), "{named}");
    }
    let homebrew = "A Homebrew install needs no `source` line. The formula installs the live \
                    completer's registration for bash, zsh and fish";
    assert!(quickstart.contains(homebrew));

    let dir = tempfile::tempdir().expect("a temporary directory");
    for (shell, registers) in [
        ("bash", "-F _clap_complete_brokkr brokkr"),
        ("zsh", "compdef _clap_dynamic_completer_brokkr brokkr"),
        (
            "fish",
            "complete --keep-order --exclusive --command brokkr ",
        ),
    ] {
        // `--` with no word after it is the bare request: the builder is
        // given a first word, and clap_complete drops it.
        let mut request = crate::built::brokkr(["--"]);
        let answer = (request.current_dir(dir.path()).env("COMPLETE", shell))
            .output()
            .expect("brokkr starts");
        let stderr = String::from_utf8_lossy(&answer.stderr);
        assert_eq!(
            (stderr.as_ref(), answer.status.code()),
            ("", Some(0)),
            "{shell}"
        );
        let script = String::from_utf8(answer.stdout).unwrap();
        assert!(script.contains(registers), "{shell}: {script}");
        let program = request.get_program().to_str().unwrap();
        assert!(script.contains(program), "{shell}: {script}");
    }
}

/// Part 7. Both install maps carry a row per channel, and every command
/// in them either ran here or says where it is wired.
#[test]
fn the_install_surfaces_carry_the_manager_matrix() {
    let quickstart = read("docs/guides/quickstart.md");
    let quickstart_install = quickstart
        .split("### Step 1 — install")
        .nth(1)
        .expect("the install step")
        .split("\n### ")
        .next()
        .expect("the step ends");
    let front_page = read("README.md");
    let front_page_install = front_page
        .split("## Install")
        .nth(1)
        .expect("the front-page install section")
        .split("\n## ")
        .next()
        .expect("the section ends");

    for (surface, install) in [
        ("front page", front_page_install),
        ("quickstart", quickstart_install),
    ] {
        for row in [
            "brew install",
            "apt-get install brokkr",
            "dnf install brokkr",
            "cargo binstall brokkr-cli",
            "nix profile install",
            "tar xzf",
        ] {
            assert!(
                install.contains(row),
                "no {surface} row for {row}:\n{install}"
            );
        }
        // The accuracy law, after v0.9.0 and v0.9.1 exercised every
        // channel: a row names the release that lit it, and the bench
        // label that once marked an unexercised channel is gone — a
        // channel is never written as both live and unfinished.
        assert!(install.contains("live from v0.9."), "{install}");
        // Decision 0063: Windows is not a host. The surface says where a
        // Windows user goes instead, and offers no Windows channel.
        assert!(install.contains("WSL2"), "{install}");
        assert!(!install.contains("scoop install"), "{install}");
        assert!(!install.contains("wired at the bench"), "{install}");
    }
    // The forward note about the bootstrap spine resolved itself: the
    // matrix now lives ON the spine, and the tarball row remains the
    // one the 60-second budget gates — assert the merged reality.
    assert!(
        quickstart_install.contains("60-second budget"),
        "the tarball row no longer names the budget it gates:\n{quickstart_install}"
    );
}

/// Secrets a workflow reads that no packaging step does, each with the
/// workflow that reads it: the packaging README need not name them. One
/// no workflow reads any longer fails, so none outlives its workflow.
const NOT_PACKAGING: [(&str, &str); 4] = [
    (
        "DASHSCOPE_API_KEY",
        "research-weekly.yml: the research sweep's model",
    ),
    (
        "DEEPSEEK_API_KEY",
        "research-weekly.yml: the research sweep's search",
    ),
    (
        "RENOVATE_APP_ID",
        "renovate.yml: the dependency bot's GitHub App",
    ),
    (
        "RENOVATE_APP_PRIVATE_KEY",
        "renovate.yml: the dependency bot's GitHub App",
    ),
];

/// The workflows GitHub runs, under either suffix it reads.
const WORKFLOWS: [&str; 2] = [".github/workflows/*.yml", ".github/workflows/*.yaml"];

/// The secrets a `workflow`'s `text` reads as `secrets.NAME`, added to
/// `secrets`, and why it reads one this cannot: by index, spaced or not
/// (`secrets['KEY']`, `secrets [ 'KEY' ]`), or by a name that is not an
/// uppercase word (`secrets.myToken`, which GitHub reads in any case).
fn secrets_read(workflow: &str, text: &str, secrets: &mut BTreeSet<String>) -> Vec<String> {
    let mut found = Vec::new();
    let indexed = text
        .match_indices("secrets")
        .any(|(at, word)| text[at + word.len()..].trim_start().starts_with('['));
    if indexed {
        found.push(format!(
            "{workflow} reads a secret by index, which this does not read: write secrets.NAME"
        ));
    }
    for rest in text.split("secrets.").skip(1) {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() || name.contains(|c: char| c.is_ascii_lowercase()) {
            found.push(format!(
                "{workflow} reads `secrets.{name}`, a name that is not an uppercase word: write secrets.NAME"
            ));
        } else {
            secrets.insert(name);
        }
    }
    found
}

/// Why the packaging README's text `readme` falls short of the
/// [`WORKFLOWS`] tracked under `root`: each secret a workflow reads that
/// [`secrets_read`] cannot read; each secret `not_packaging` names that no
/// workflow reads any longer; and each other secret a workflow reads, but
/// the token GitHub issues itself, that the README does not name.
fn unnamed_secrets(root: &Path, readme: &str, not_packaging: &[(&str, &str)]) -> Vec<String> {
    let mut found = Vec::new();
    let mut secrets = BTreeSet::new();
    for workflow in crate::tracked_files::tracked(root, &WORKFLOWS) {
        let text = std::fs::read_to_string(root.join(&workflow)).expect("a tracked workflow");
        found.extend(secrets_read(&workflow, &text, &mut secrets));
    }
    secrets.remove("GITHUB_TOKEN");
    for (secret, read_by) in not_packaging {
        if !secrets.remove(*secret) {
            found.push(format!(
                "{secret} ({read_by}) is read by no workflow any longer"
            ));
        }
    }
    found.extend(
        secrets
            .into_iter()
            .filter(|secret| !readme.contains(&format!("`{secret}`")))
            .map(|secret| {
                format!("packaging/README.md does not name {secret}, which a workflow reads")
            }),
    );
    found
}

/// The packaging README is where the operator's steps live: every secret
/// a workflow reads, but the token GitHub issues itself and the ones
/// [`NOT_PACKAGING`] names, is named there for the operator to provision,
/// and no key material is. Which channels it calls out of scope is a
/// reviewer's call since #365: the README is held to the workflows, not to
/// an inventory of its own words, nor to one of theirs (#614).
#[test]
fn the_packaging_readme_names_every_secret_a_workflow_reads() {
    let readme = read("packaging/README.md");
    let workflows = crate::tracked_files::tracked(&workspace(), &WORKFLOWS);
    assert!(
        workflows.contains(&".github/workflows/release.yml".to_string()),
        "the workflows were listed: {workflows:?}"
    );
    assert_eq!(
        unnamed_secrets(&workspace(), &readme, &NOT_PACKAGING),
        Vec::<String>::new()
    );
    // The bench label survives only in the accuracy law's history.
    assert!(
        readme.matches("wired at the bench").count() == 1,
        "the bench label should remain only in the law's history:\n{readme}"
    );
    assert!(!readme.contains("BEGIN PGP PRIVATE KEY"), "{readme}");
}

/// A repository tracking each `(file, text)` under `.github/workflows/`.
fn planted_workflows(files: &[(&str, &str)]) -> tempfile::TempDir {
    let work = tempfile::tempdir().expect("a temporary directory");
    let root = work.path();
    let flows = root.join(".github/workflows");
    std::fs::create_dir_all(&flows).expect("the workflows directory");
    for (file, text) in files {
        std::fs::write(flows.join(file), text).expect("a planted workflow");
    }
    run(Command::new("git").current_dir(root).args(["init", "-q"]));
    run(Command::new("git").current_dir(root).args(["add", "."]));
    work
}

#[test]
fn a_secret_a_yml_or_yaml_workflow_reads_is_held_to_the_readme() {
    let work = planted_workflows(&[
        (
            "release.yml",
            "token: ${{ secrets.BROKKR_TAP_TOKEN }}\nauth: ${{ secrets.GITHUB_TOKEN }}\n",
        ),
        ("publish.yaml", "key: ${{ secrets.NEW_SIGNING_KEY }}\n"),
        ("indexed.yml", "key: ${{ secrets['HIDDEN_KEY'] }}\n"),
        ("bot.yml", "id: ${{ secrets.BOT_APP_ID }}\n"),
        ("notes.txt", "key: ${{ secrets.NOT_A_WORKFLOW }}\n"),
    ]);
    let root = work.path();
    let not_packaging = [("BOT_APP_ID", "bot.yml: a bot"), ("GONE_KEY", "gone.yml")];
    assert_eq!(
        unnamed_secrets(root, "Provision `BROKKR_TAP_TOKEN`.", &not_packaging),
        [
            ".github/workflows/indexed.yml reads a secret by index, which this does not read: write secrets.NAME",
            "GONE_KEY (gone.yml) is read by no workflow any longer",
            "packaging/README.md does not name NEW_SIGNING_KEY, which a workflow reads",
        ]
    );
    assert_eq!(
        unnamed_secrets(
            root,
            "Provision `BROKKR_TAP_TOKEN` and `NEW_SIGNING_KEY`.",
            &not_packaging[..1]
        ),
        [".github/workflows/indexed.yml reads a secret by index, which this does not read: write secrets.NAME"],
        "a secret the README names passes, and so does the allowance a workflow still reads"
    );
}

#[test]
fn a_secret_read_by_a_spaced_index_or_a_lowercase_name_is_refused() {
    let work = planted_workflows(&[
        ("lower.yml", "token: ${{ secrets.myToken }}\n"),
        ("mixed.yml", "token: ${{ secrets.BROKKR_tap }}\n"),
        ("spaced.yml", "key: ${{ secrets [ 'KEY' ] }}\n"),
        ("inner.yml", "key: ${{ secrets[ 'KEY' ] }}\n"),
        ("read.yml", "key: ${{ secrets.READ_KEY }}\n"),
    ]);
    assert_eq!(
        unnamed_secrets(work.path(), "Provision `READ_KEY`.", &[]),
        [
            ".github/workflows/inner.yml reads a secret by index, which this does not read: write secrets.NAME",
            ".github/workflows/lower.yml reads `secrets.myToken`, a name that is not an uppercase word: write secrets.NAME",
            ".github/workflows/mixed.yml reads `secrets.BROKKR_tap`, a name that is not an uppercase word: write secrets.NAME",
            ".github/workflows/spaced.yml reads a secret by index, which this does not read: write secrets.NAME",
        ]
    );
}

/// Real nfpm output, when CI built it: one binary at `/usr/bin/brokkr`,
/// the dual licence, and no shim.
#[test]
fn the_built_package_carries_one_binary_and_the_declared_metadata() {
    let debs = provided_packages("deb");
    if debs.is_empty() {
        assert!(
            !tools_are_required(),
            "BROKKR_PACKAGING_TOOLS=required, but BROKKR_PACKAGING_DIST held no .deb"
        );
        println!("packaging: skipping — no BROKKR_PACKAGING_DIST packages");
        return;
    }
    if !usable(&["dpkg-deb"]) {
        return;
    }

    for deb in debs {
        let contents = run(Command::new("dpkg-deb").arg("--contents").arg(&deb));
        assert!(contents.contains("./usr/bin/brokkr"), "{contents}");
        assert!(!contents.contains("./usr/bin/forge"), "{contents}");
        assert!(contents.contains("LICENSE-MIT"), "{contents}");
        assert!(contents.contains("LICENSE-APACHE"), "{contents}");

        let control = run(Command::new("dpkg-deb").arg("--field").arg(&deb));
        assert_eq!(field(&control, "Package"), "brokkr", "{control}");
        assert_eq!(
            field(&control, "Homepage"),
            "https://github.com/feedback-loop-ai/brokkr",
            "{control}"
        );
        assert_eq!(field(&control, "Version"), workspace_version(), "{control}");
    }
}

/// `.deb` or `.rpm` files CI built with nfpm, if it handed any over.
fn provided_packages(extension: &str) -> Vec<PathBuf> {
    let Ok(dist) = std::env::var("BROKKR_PACKAGING_DIST") else {
        return Vec::new();
    };
    let dist = workspace().join(dist);
    let Ok(entries) = std::fs::read_dir(&dist) else {
        panic!("BROKKR_PACKAGING_DIST={} is not readable", dist.display());
    };
    let mut packages: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|found| found == extension))
        .collect();
    packages.sort();
    packages
}

/// The packages the apt test indexes: nfpm's own when CI provides them,
/// otherwise a pair built here with `dpkg-deb` so the script is still
/// run against real archives of the real format.
fn packages_under_test(work: &Path, extension: &str) -> PathBuf {
    let debs = work.join("packages");
    std::fs::create_dir_all(&debs).expect("a directory");

    let provided = provided_packages(extension);
    if !provided.is_empty() {
        for package in provided {
            std::fs::copy(&package, debs.join(package.file_name().expect("a name")))
                .expect("a copy");
        }
        // One architecture is enough for a real-package run; the
        // synthetic path below covers both.
        return debs;
    }

    for (arch, name) in [
        ("amd64", "brokkr-linux-x86_64"),
        ("arm64", "brokkr-linux-aarch64"),
    ] {
        let root = work.join(format!("build-{arch}"));
        std::fs::create_dir_all(root.join("DEBIAN")).expect("a directory");
        std::fs::create_dir_all(root.join("usr/bin")).expect("a directory");
        std::fs::write(root.join("usr/bin/brokkr"), b"#!/bin/sh\necho brokkr\n").expect("a file");
        std::fs::write(
            root.join("DEBIAN/control"),
            format!(
                "Package: brokkr\nVersion: {}\nArchitecture: {arch}\n\
                 Maintainer: feedback-loop-ai <valentin@cmd.bg>\nSection: devel\n\
                 Priority: optional\nHomepage: https://github.com/feedback-loop-ai/brokkr\n\
                 Description: a stand-in for the repository builder test\n",
                workspace_version()
            ),
        )
        .expect("a file");
        run(Command::new("dpkg-deb")
            .arg("--build")
            .arg(&root)
            .arg(debs.join(format!("{name}.deb"))));
    }
    debs
}

/// The crates.io publication the operator ruled on 2026-09-05: one job
/// after the release is published, the token read from the environment
/// by name, the published crates in dependency order so each `cargo publish`
/// can wait on the index for the one before, and a loud skip when the
/// secret is not provisioned rather than a red tail.
#[test]
fn the_crates_are_published_in_dependency_order_after_the_release() {
    let text = read(".github/workflows/release.yml");
    let wf = crate::workflow::Workflow::parse(&text).expect("release.yml parses");
    let crates = wf.require_job("release.yml", "crates").unwrap();
    assert_eq!(crates.needs, ["publish"]);
    let step = crates
        .steps
        .iter()
        .find(|st| {
            st.env_value("CARGO_REGISTRY_TOKEN") == Some("${{ secrets.CARGO_REGISTRY_TOKEN }}")
        })
        .expect("crates publish step");
    let script = step.run.as_deref().expect("crates publish run script");
    assert!(
        script.contains("::warning::CARGO_REGISTRY_TOKEN is not set"),
        "{script}"
    );
    assert!(
        script.contains(r#"cargo publish -p "$crate" --locked"#),
        "{script}"
    );
    assert!(
        script.contains(r#""https://crates.io/api/v1/crates/${crate}/${version}""#),
        "{script}"
    );
    assert!(
        script.contains("is already on crates.io — skipped"),
        "{script}"
    );
    let order = [
        "brokkr-core",
        "brokkr-store",
        "brokkr-store-pg",
        "brokkr-store-http",
        "brokkr-protocol",
        "brokkr-hands",
        "brokkr-drivers",
        "brokkr-provider-io",
        "brokkr-view",
        "brokkr-runtime",
        "brokkr-bridge",
        "brokkr-cli",
    ];
    let published: Vec<_> = script
        .split_once("for crate in ")
        .unwrap()
        .1
        .split_once("; do")
        .unwrap()
        .0
        .split_whitespace()
        .filter(|word| *word != "\\")
        .collect();
    assert_eq!(
        published
            .iter()
            .copied()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        crate::layering::publishable_workspace_names()
    );
    assert_eq!(published, order);
}

/// `cargo publish` packages one crate directory, so what `brokkr init`
/// embeds has to live inside `crates/brokkr-cli`. The realm's own
/// library at the workspace root is what init scaffolds into every
/// adopter, this repository included, so the two are one text in two
/// places and this test is the tie: every file, byte for byte, and no
/// file on either side without its twin. v0.9.0's brokkr-cli could not
/// be published because the includes reached above the crate.
#[test]
fn the_crate_carries_the_dialect_library_it_scaffolds_byte_for_byte() {
    let root = workspace();
    let library = root.join("dialects");
    let embedded = root.join("crates/brokkr-cli/dialects");
    fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in std::fs::read_dir(&current).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let relative = path
                        .strip_prefix(dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(relative, std::fs::read(&path).unwrap());
                }
            }
        }
        out
    }
    let library = files(&library);
    let embedded = files(&embedded);
    assert!(!library.is_empty(), "the realm's dialect library is empty");
    assert_eq!(
        library.keys().collect::<Vec<_>>(),
        embedded.keys().collect::<Vec<_>>(),
        "the crate's dialects and the realm's library name different files"
    );
    for (name, bytes) in &library {
        assert!(
            embedded[name] == *bytes,
            "dialects/{name} differs from crates/brokkr-cli/dialects/{name}"
        );
    }
}

/// A published contract has one home, `contracts/` (#1358). A crate that
/// embeds one includes a path of its own that links there, so the tree
/// holds no second copy and `cargo package`, which follows the link,
/// still packs the published bytes. Every file under `crates/` bearing a
/// published contract's name is exactly such a link.
#[test]
fn the_crates_link_each_contract_they_embed_and_copy_none() {
    let root = workspace();
    let mut found = BTreeMap::new();
    let mut stack = vec![root.join("crates")];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current).unwrap().map(Result::unwrap) {
            let (path, name) = (entry.path(), entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                stack.push(path);
            } else if name.to_string_lossy().ends_with(".schema.json")
                && root.join("contracts").join(&name).is_file()
            {
                let relative = path.strip_prefix(&root).unwrap().to_path_buf();
                // A regular file has no target: `None` is a copy.
                found.insert(relative, std::fs::read_link(&path).ok());
            }
        }
    }
    let seat_records = (1..=10).map(|v| ("brokkr-store", format!("seat-record.v{v}.schema.json")));
    let tool_dialect = ("brokkr-runtime", "tool-dialect.v1.schema.json".to_string());
    let expected: BTreeMap<_, _> = seat_records
        .chain([tool_dialect])
        .map(|(krate, name)| {
            let at = Path::new("crates").join(krate).join("src").join(&name);
            (at, Some(Path::new("../../../contracts").join(name)))
        })
        .collect();
    assert_eq!(found, expected);
}

/// No `include_str!` or `include_bytes!` in any crate reaches above its
/// own directory: such a file is absent from the published tarball and
/// the crate fails to verify at `cargo publish`.
#[test]
#[expect(clippy::excessive_nesting, reason = "baseline 2026-09, #288")]
fn no_crate_includes_a_file_from_outside_itself() {
    let crates = workspace().join("crates");
    let mut offenders = Vec::new();
    for crate_dir in std::fs::read_dir(&crates).unwrap().flatten() {
        let src = crate_dir.path().join("src");
        let mut stack = vec![src.clone()];
        while let Some(current) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&current) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for line in text.lines() {
                    let Some(start) = line
                        .find("include_str!(\"")
                        .or_else(|| line.find("include_bytes!(\""))
                    else {
                        continue;
                    };
                    let rest = &line[start..];
                    let quoted = rest.split('"').nth(1).unwrap_or_default();
                    // Resolve `..` segments against the including file's directory
                    // and refuse a path that leaves the crate directory.
                    let mut depth: i32 = path
                        .parent()
                        .unwrap()
                        .strip_prefix(crate_dir.path())
                        .unwrap()
                        .components()
                        .count() as i32;
                    for segment in quoted.split('/') {
                        match segment {
                            ".." => depth -= 1,
                            "." | "" => {}
                            _ => depth += 1,
                        }
                        if depth < 0 {
                            offenders.push(format!("{}: {quoted}", path.display()));
                            break;
                        }
                    }
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "includes outside their crate:\n{}",
        offenders.join("\n")
    );
}
