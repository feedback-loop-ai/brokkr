//! Staging the single patch dsh reads at launch.

use std::{io::Write, path::Path};

use serde_json::Value;

use crate::native_controls::dsh::Web;

use super::{
    dsh_effort, dsh_effort_settings_in, dsh_hands::Selection, dsh_settings_row,
    dsh_storage_context, dsh_transcript_row, DshArgv, DshSeatOverlay,
};

struct SeatPatch<'a> {
    model: Option<&'a str>,
    effort: Option<&'a str>,
    root: &'a Path,
    route: Option<&'a [u8]>,
    sandbox: Option<&'a str>,
    web: Option<Web>,
}

/// The hands composition already disables the entire tool-web row.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum StageRefusal {
    #[error(
        "dsh driver: boxed hands disable the tool-web row, which a native web holding would enable"
    )]
    Boxed,
    #[error("{0}")]
    Write(String),
}

fn web_for(web: Web, sandbox: &Selection) -> Result<Option<Web>, StageRefusal> {
    match sandbox {
        Selection::Hands { .. } if web.any_enabled() => Err(StageRefusal::Boxed),
        Selection::Hands { .. } => Ok(None),
        Selection::Runner(_) => Ok(Some(web)),
    }
}

pub(super) fn stage_launch(
    argv: &DshArgv,
    root: &Path,
    route: Option<&[u8]>,
    sandbox: &Selection,
    (workdir, input): (&str, &Value),
) -> Result<DshSeatOverlay, StageRefusal> {
    let web = web_for(argv.web, sandbox)?;
    let temp = super::mcp::host_config_root(workdir, input)
        .map_err(|error| StageRefusal::Write(error.to_string()))?;
    stage(
        SeatPatch {
            model: argv.model.as_deref(),
            effort: argv.effort.as_deref(),
            root,
            route,
            sandbox: sandbox.rows(),
            web,
        },
        &temp,
        || {
            tempfile::Builder::new()
                .prefix("brokkr-dsh-seat-")
                .suffix(".yml")
                .tempfile_in(&temp)
        },
    )
    .map_err(StageRefusal::Write)
}

fn stage(
    patch: SeatPatch<'_>,
    temp: &Path,
    create: impl FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
) -> Result<DshSeatOverlay, String> {
    let SeatPatch {
        model,
        effort,
        root,
        route,
        sandbox,
        web,
    } = patch;
    #[cfg(test)]
    tests::note_staging();
    let mut rows = dsh_transcript_row(root)?;
    let settings = match (model, effort) {
        (Some(model), Some(effort)) => {
            let settings = dsh_effort_settings_in(model, effort, || {
                tempfile::Builder::new()
                    .prefix("brokkr-dsh-seat-settings-")
                    .suffix(".yaml")
                    .tempfile_in(temp)
            })?;
            rows.push_str(&dsh_settings_row(settings.path())?);
            Some(settings)
        }
        (None, Some(_)) => {
            return Err(
                "dsh driver: `--effort` needs a `--model` beside it: the level rides the \
                 seat's default-model selection, which names its provider and model, and this \
                 driver does not read the profile's default back to restate it"
                    .to_string(),
            );
        }
        _ => None,
    };
    // Brokkr's sandbox rows, a linked worktree's scoped runner (decision
    // 0054) or a boxed seat's hands rows (#896), ride with its own rows,
    // after the route's: the route may not reach what they name.
    if let Some(sandbox) = sandbox {
        rows.push_str(sandbox);
    }
    let mut body = route_prefix(route)
        .map_err(|_| "dsh driver: validated route overlay is not UTF-8".to_string())?;
    if let Some(model) = model {
        body.push_str(&dsh_effort::model_row(model, effort)?);
    }
    body.push_str(&rows);
    if let Some(web) = web {
        body.push_str(&web.row());
    }
    let mut patch = dsh_storage_context(create(), "could not stage the dsh seat overlay")?;
    // The write carries a path too: `tempfile` wraps a failed write on its
    // own handle with the file it holds, so this half is as path-bearing
    // as the allocation above.
    dsh_storage_context(
        patch.write_all(body.as_bytes()),
        "could not write the dsh seat overlay",
    )?;
    Ok(DshSeatOverlay { patch, settings })
}

fn route_prefix(route: Option<&[u8]>) -> Result<String, std::str::Utf8Error> {
    let mut body = String::new();
    if let Some(route) = route {
        let text = std::str::from_utf8(route)?;
        body.push_str(text);
        if !text.ends_with('\n') {
            body.push('\n');
        }
    }
    Ok(body)
}

#[cfg(test)]
pub(super) mod tests;
