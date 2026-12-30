use super::*;

/// The pinned-model row of the seat overlay, in the loader-patch
/// grammar dsh composes after every bundle and profile layer, staged
/// over an injected file so the two ways staging can fail — no file, a
/// file that takes no bytes — are reachable from a test without a full
/// disk. The id is written into YAML verbatim, so it is confined to the
/// characters a model id is made of — a model name is data the operator
/// pinned, never a place to smuggle a second row into the tree.
/// The standalone model overlay stage, used by the staging-failure tests:
/// production composes the model row into the one per-seat overlay beside
/// the route rows.
#[cfg(test)]
pub(super) fn dsh_model_overlay_in(
    model: &str,
    create: impl FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
) -> Result<tempfile::NamedTempFile, String> {
    let body = dsh_pin::dsh_model_row(model)?;
    let mut file = io_context(create(), "could not stage the dsh model overlay")?;
    io_context(
        file.write_all(body.as_bytes()),
        "could not write the dsh model overlay",
    )?;
    Ok(file)
}

/// A DSH storage refusal: its own fixed category, and the errno text the
/// HOST words the failure with — never the path that was tried.
///
/// The shared `io_context` interpolates the whole `io::Error`, and every
/// place this driver allocates storage allocates it beneath the operator's
/// own layout: the seat overlay and its settings document under `TMPDIR`,
/// the retained transcript root under the admitted DSH home. `tempfile`
/// reports a failed allocation as `<errno> at path "<directory>"`, so
/// passing that error through published the operator's temporary root or
/// harness home into a `Result.error` the seat reads back (AS3;
/// tasks 8.8(d)/8.10).
///
/// The errno arrives from the host's own `std::io::Error` rather than as a
/// literal number: the raw OS error where the host gave one, else the
/// kind's own words, which is what a wrapped error keeps. The categories
/// are unchanged — this replaces only what follows them.
pub(super) fn dsh_storage_context<T>(
    result: std::io::Result<T>,
    context: &str,
) -> Result<T, String> {
    result.map_err(|error| {
        let errno = match error.raw_os_error() {
            Some(code) => std::io::Error::from_raw_os_error(code),
            None => std::io::Error::from(error.kind()),
        };
        format!("{context}: {errno}")
    })
}

/// The root over an injected creator, so the one way staging can fail
/// is reachable from a test without a full disk — and without a test
/// moving the harness home out from under every other test in the
/// process.
pub(super) fn dsh_transcript_root_in(
    create: impl FnOnce() -> std::io::Result<std::path::PathBuf>,
) -> Result<std::path::PathBuf, String> {
    dsh_storage_context(create(), "could not stage the dsh session transcript root")
}

/// The overlay row that points dsh's session persistence at this seat's
/// own root, in the encoding an external line reader can follow. The
/// path is written as a single-quoted YAML scalar with its quotes
/// doubled, and a path that could open a line of its own is refused
/// rather than written — same discipline as the model id.
///
/// Accepted by the installed 0.1.0-rc.6 and re-measured on 0.1.2-rc.1
/// (2026-09-04: without `compression: none` that release writes
/// `session.jsonl.zstd`; with this row, the generation-addressed plain
/// file below): `dsh --profile headless --dump-config` composes this row
/// over the `session-persistence-jsonl` id that `@deepseek-ai/dsh-base`
/// already contributes (whose only default is `root:
/// dshHomePath('sessions')`), and a real headless session run with it
/// wrote a plain-text `<root>/--<cwd>--/session-<uuid>/session.v3.jsonl`
/// on the selected `0.1.5-rc.1` core — the layout `find_dsh_transcript`
/// walks and `DSH_TRANSCRIPT` names.
pub(super) fn dsh_transcript_row(root: &std::path::Path) -> Result<String, String> {
    let root = root.to_string_lossy();
    if root.contains('\n') || root.contains('\r') {
        // The field, never the path: this root is composed beneath the
        // admitted DSH home, so echoing it hands the seat the operator's
        // home name and harness layout in a Result.error it can read
        // (AS3; tasks 8.8(d)/8.10).
        return Err(
            "dsh driver: the seat's transcript root spans more than one line, so it cannot be \
             written as one overlay scalar"
                .to_string(),
        );
    }
    Ok(format!(
        "# Written by `brokkr driver dsh` for one seat: this seat's session\n\
         # transcript, raw and line-readable, under a root only this seat\n\
         # writes — so the driver follows the right session by construction\n\
         # and never by scanning a shared directory for the newest file.\n\
         - id: session-persistence-jsonl\n\
         \x20 config:\n\
         \x20   root: '{}'\n\
         \x20   compression: none\n\
         \x20   packChunks: false\n",
        root.replace('\'', "''")
    ))
}

/// One overlay per seat carrying every row this driver pins: the
/// transcript root always, the model when one is pinned, and — when an
/// effort is pinned beside it — the settings row, pointed at a settings
/// document that is this seat's own. It is ONE patch file because
/// `--patch` is the launcher's only override channel and the seat's
/// argv stays as narrow as it was; the settings document is a second
/// file only because dsh reads a level from its settings layer and from
/// nowhere else.
#[derive(Debug)]
pub(crate) struct DshSeatOverlay {
    pub(super) patch: tempfile::NamedTempFile,
    /// Held for the child's lifetime, never read back by this driver:
    /// dsh reads the document live, and a path that vanished mid-seat
    /// would be a level that vanished with it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "held for its Drop: dsh reads the settings file live while the seat runs"
        )
    )]
    pub(super) settings: Option<tempfile::NamedTempFile>,
}

impl DshSeatOverlay {
    pub(crate) fn path(&self) -> &std::path::Path {
        self.patch.path()
    }
}

/// The git metadata a dsh `workspace-write` seat cannot reach, resolved
/// by the trusted driver before the seat starts (decision 0054). `None`
/// when the workspace's git directory already sits inside the writable
/// root, when the mode needs no writes, or when the workspace is not a
/// repository. The session cwd — not the repository toplevel — is the
/// provider's writable root, so a git directory outside it is the defect
/// whether the seat's cwd is a linked worktree or a subdirectory.
///
/// A scope this returns is not automatically served: `dsh_sandbox_row_for`
/// asks `scope_refusal` first, because only a linked worktree Git itself
/// created can be bound without widening the boundary (decision 0054
/// ruling 3).
pub(super) fn dsh_git_runner_scope(
    workdir: &str,
    facts: &GitFacts,
    mode: &str,
) -> Option<dsh_sandbox::GitScope> {
    let common = facts.common_dir.as_ref()?;
    // The git paths are absolute; a relative `--repo .` resolves against
    // the driver's cwd, which is the workspace itself. Both sides are
    // canonicalized so a symlinked or nested spelling agrees with the
    // workspace dsh itself canonicalizes for its profile.
    let workspace = std::path::absolute(workdir).unwrap_or_else(|_| PathBuf::from(workdir));
    let workspace = std::fs::canonicalize(&workspace).unwrap_or(workspace);
    let common = std::fs::canonicalize(common).unwrap_or_else(|_| common.clone());
    if common.starts_with(&workspace) {
        return None;
    }
    if mode == "read-only" || mode == "danger-full-access" {
        return None;
    }
    let git_dir = facts.git_dir.clone().unwrap_or_else(|| common.clone());
    Some(dsh_sandbox::GitScope {
        workspace,
        git_dir: std::fs::canonicalize(&git_dir).unwrap_or(git_dir),
        common_dir: common,
    })
}

/// The scoped-runner row for one seat, the scope it was written for and
/// the host state it names, or `None` when the seat's git metadata
/// already sits inside the writable workspace. A seat whose linked
/// worktree cannot reach its git directory refuses here, before it spends
/// an implementation.
///
/// The caller must hold the staged store for the seat's whole life:
/// dropping it unlinks the private common directory every command in the
/// seat is writing into, and the empty file they mount over `config` and
/// `config.worktree`. It is handed to `promote_seat_commits` afterwards,
/// which is how the seat's branch reaches the shared repository.
pub(super) fn dsh_sandbox_row_for(
    workdir: &str,
    facts: &GitFacts,
    mode: &str,
) -> Result<Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>, String> {
    let Some(scope) = dsh_git_runner_scope(workdir, facts, mode) else {
        return Ok(None);
    };
    // A layout the scoped runner will not serve refuses here, before the
    // seat spends an implementation, rather than at the seat's first
    // commit (decision 0054).
    if let Some(problem) = dsh_sandbox::scope_refusal(&scope) {
        return Err(format!("dsh driver: {problem}"));
    }
    // An override that cannot be read refuses by name before anything is
    // looked up (#355).
    let program = dsh_runner_program().map_err(|refused| format!("dsh driver: {refused}"))?;
    let bwrap = dsh_bwrap()?;
    let staged = dsh_sandbox::stage_seat_store(&scope)?;
    let row = dsh_sandbox::sandbox_row(&program, &bwrap, &staged, &scope)?;
    Ok(Some((row, scope, staged)))
}

/// The bwrap binary the scoped runner needs, or the refusal that names
/// why the seat cannot start. A present-but-unusable bubblewrap is not
/// support: dsh would have fallen back to its Landlock rung, which
/// cannot express an extra writable root either. The path is absolute,
/// so the runner executes exactly this binary rather than searching
/// `PATH` again inside the seat.
#[cfg(target_os = "linux")]
pub(super) fn dsh_bwrap_on(path: &std::ffi::OsStr) -> Result<PathBuf, String> {
    let bwrap = crate::hands::bwrap_on(path).map_err(|problem| {
        format!(
            "dsh driver: {problem}; a linked worktree's git metadata lies outside the seat's \
             writable workspace and this driver will not run the seat without a scoped runner"
        )
    })?;
    let bwrap = std::fs::canonicalize(&bwrap).unwrap_or(bwrap);
    dsh_sandbox::require_usable_bwrap(&bwrap)?;
    Ok(bwrap)
}

#[cfg(target_os = "linux")]
pub(super) fn dsh_bwrap() -> Result<PathBuf, String> {
    dsh_bwrap_on(&std::env::var_os("PATH").unwrap_or_default())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn dsh_bwrap() -> Result<PathBuf, String> {
    Err(format!(
        "dsh driver: this host ({}) has no bubblewrap-compatible runner for a linked \
         worktree's git metadata; use a standalone checkout, or a realm boundary that can \
         write the git directory",
        std::env::consts::OS
    ))
}

/// The runner program the sandbox row names: the override a test or a
/// non-`PATH` installation sets, else this binary, else the name a
/// `PATH` lookup resolves. The `dsh-sandbox-runner` verb is appended by
/// the row, never stored here. The executable arrives as the host's own
/// answer rather than as a rendered error, so the one way it can fail
/// needs no translation step of its own.
pub(super) fn dsh_runner_program_from(
    override_value: Option<String>,
    executable: std::io::Result<PathBuf>,
) -> String {
    if let Some(program) = override_value {
        return program;
    }
    match executable {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => Override::DshRunner.fallback().to_string(),
    }
}

/// The runner program, or the refusal of an override that cannot be read
/// (#355): unreadable is never unset, which would run this binary in
/// place of the pin.
pub(super) fn dsh_runner_program() -> Result<String, OverrideError> {
    Ok(dsh_runner_program_from(
        crate::overrides::read_set(Override::DshRunner)?,
        std::env::current_exe(),
    ))
}

/// This seat's settings document: the pinned model restated as a
/// complete default-model selection with the pinned level on it. dsh
/// 0.1's `agent-default-model` package keeps `reasoningEffort` out of
/// its composition config on purpose and reads it from the settings
/// section instead, where a complete selection wins over the
/// composition row (measured 2026-09-05 on 0.1.2-rc.1). dsh 0.2 reads
/// the composition row instead, so the model row carries the level too
/// (`dsh_effort::model_row`; decision 0035 addendum 2026-10-17). The
/// level is `dsh_effort::pinned_level`'s scalar, as on that row.
pub(super) fn dsh_effort_settings_in(
    model: &str,
    effort: &str,
    create: impl FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
) -> Result<tempfile::NamedTempFile, String> {
    let DshModel { provider, model } = parse_dsh_model(model)?;
    let effort = dsh_effort::pinned_level(effort)?;
    let mut file = dsh_storage_context(create(), "could not stage the dsh seat settings")?;
    let body = format!(
        "# Written by `brokkr driver dsh` for one seat: the effort pin, in the\n\
         # settings section dsh 0.1 reads over its composition. dsh 0.1's\n\
         # composition row cannot carry a level by its own design, so the\n\
         # selection is restated here whole, with the level on it.\n\
         agent-default-model:\n\
         \x20 provider: {provider}\n\
         \x20 model: {model}\n\
         \x20 reasoningEffort: {effort}\n"
    );
    dsh_storage_context(
        file.write_all(body.as_bytes()),
        "could not write the dsh seat settings",
    )?;
    Ok(file)
}

/// The overlay row that points dsh's settings provider at this seat's
/// own document. The row's whole config is its path (measured on
/// 0.1.2-rc.1: `@deepseek-ai/dsh-settings-file` takes `path`, defaulting
/// to `<harness home>/settings.yaml`), so replacing it restates nothing
/// else. It does mean the seat reads no operator settings document,
/// and that is the point: a seat's level is the seat's, not whatever
/// the operator's own document last said.
pub(super) fn dsh_settings_row(path: &std::path::Path) -> Result<String, String> {
    let path = path.to_string_lossy();
    if path.contains('\n') || path.contains('\r') {
        // The field, never the path — the transcript row's rule, for the
        // same reason: this document is staged beneath the operator's own
        // temporary root, so echoing its path hands the seat that root's
        // name in a `Result.error` it can read (AS3; tasks 8.8(d)/8.10).
        return Err(
            "dsh driver: the seat's settings path spans more than one line, so it cannot be \
             written as one overlay scalar"
                .to_string(),
        );
    }
    Ok(format!(
        "# Written by `brokkr driver dsh` for one seat: the settings document\n\
         # carrying this seat's effort, as the settings row's whole config.\n\
         - id: settings\n\
         \x20 config:\n\
         \x20   path: '{}'\n",
        path.replace('\'', "''")
    ))
}
