//! DSH pin refusal type and model-pin grammar (#353): owns
//! [`DshPinRefusal`] (shared with effort-pin formatting in `dsh_effort`),
//! [`DshModel`], [`parse_dsh_model`], and [`dsh_model_row`] (#1518).

use crate::adapter_data::{dsh_route, split_route};

/// Why a DSH model or effort pin was refused (#353): one variant per check,
/// whose `Display` reproduces today's text byte for byte.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DshPinRefusal {
    /// The pinned model is not `<id>` or `<provider>/<id>` of plain segments.
    #[error(
        "dsh driver: the pinned model is not `<id>` or `<provider>/<id>` of plain \
         identifiers (the id may carry slashes between plain segments)"
    )]
    InvalidModel,
    /// The pinned effort is not one bounded word.
    #[error("dsh driver: the pinned effort is not one bounded word")]
    InvalidEffort,
}

impl From<DshPinRefusal> for String {
    fn from(refusal: DshPinRefusal) -> String {
        refusal.to_string()
    }
}

/// One pinned model, as dsh addresses it: a provider route in the
/// profile tree and a model id that route serves. `<id>` alone is the
/// official DeepSeek route (`served_route`'s one rule, the compile's
/// pin reading it too); `<provider>/<id>` names another route the
/// profile declares — `dashscope/qwen3.8-max` for Model Studio. The
/// split is on the FIRST slash, exactly as decision 0036 ruling 2 reads
/// a concrete id: the route is the first segment and everything after
/// it is the id the route serves. That id may carry slashes of its own,
/// because an aggregator's catalogue names models as `<vendor>/<name>`
/// — `meta-contributor/meta/muse-spark-1.3-contributor` is the
/// `meta-contributor` route serving OpenRouter's `meta/muse-spark-…` —
/// and the driver has no business reading a vendor's naming as a
/// second route. Every segment is one plain identifier and none is
/// empty, so nothing that reaches the YAML overlay can open a row.
pub(crate) struct DshModel<'a> {
    pub(crate) provider: &'a str,
    pub(crate) model: &'a str,
}

pub(crate) fn parse_dsh_model(pinned: &str) -> Result<DshModel<'_>, DshPinRefusal> {
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    };
    let (provider, model) = (dsh_route(pinned), split_route(pinned).1);
    if !plain(provider) || !model.split('/').all(plain) {
        return Err(DshPinRefusal::InvalidModel);
    }
    Ok(DshModel { provider, model })
}

/// The pinned-model row alone, so the one per-seat overlay can place the
/// validated route rows ahead of it (design D6 mechanism 1; AS3).
pub(super) fn dsh_model_row(model: &str) -> Result<String, DshPinRefusal> {
    let DshModel { provider, model } = parse_dsh_model(model)?;
    Ok(format!(
        "# Written by `brokkr driver dsh` for one seat: the pinned model, as the\n\
         # overlay dsh's launcher composes last. A patch replaces the targeted\n\
         # row's whole config, so the provider is restated beside the model.\n\
         - id: agent-default-model\n\
         \x20 config:\n\
         \x20   provider: {provider}\n\
         \x20   model: {model}\n"
    ))
}
