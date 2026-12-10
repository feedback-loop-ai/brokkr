//! Pi's two measured server sets (decision 0152), and the shared binding
//! of the boxed server command for harnesses that carry it out of band.

use std::path::Path;

use super::{
    engine_executable, hands_boundary_of, hands_transport, sealed_container, sealed_reach,
    serve_args_encoded_with, Edge, Isolated, McpRefusal, SealedServers, SealedServing,
    ServeOptions,
};
use crate::native_controls::SealedBoundary;

pub(crate) fn pi_hands(
    edge: &Edge<'_>,
    isolated: &Isolated,
    workdir: &str,
) -> Result<Option<(String, Vec<String>)>, McpRefusal> {
    let refused = McpRefusal::NotSealed { provider: "pi" };
    // `isolated` has already checked that any sealed input decodes and
    // that its intended set matches the site's spec and boundary.
    let sealed = edge.sealed().and_then(|sealed| sealed.as_ref().ok());
    if let Some(sealed) =
        sealed.filter(|sealed| sealed.dialect.stands.is_some_and(SealedBoundary::boxes))
    {
        // The standing fence may let an unmeasured shape through without
        // building its configuration. That never serves a boxed pi seat.
        let admitted = isolated.isolation.as_ref().ok_or(refused.clone())?;
        if admitted.servers != SealedServers::Hands {
            return Err(refused);
        }
        return boxed_command(edge, sealed, workdir, &engine_executable(), refused).map(Some);
    }
    if edge.input.get("hands").and_then(serde_json::Value::as_str) == Some("boxed") {
        return Err(refused);
    }
    Ok(None)
}

pub(super) fn boxed_command(
    edge: &Edge<'_>,
    sealed: &SealedServing,
    workdir: &str,
    brokkr: &Path,
    unbindable: McpRefusal,
) -> Result<(String, Vec<String>), McpRefusal> {
    let input = edge.input;
    let reach = sealed_reach(input);
    // The set's own check of what can be served exactly, every path UTF-8,
    // which a set of the hands has whenever its spec is sealed.
    let hands = hands_transport(sealed, (brokkr, workdir), input, &reach)
        .filter(|hands| hands.expand(&[]).is_some())
        .ok_or(unbindable)?;
    let container = sealed_container(input);
    let options =
        ServeOptions::for_container(hands_boundary_of(sealed.dialect.stands), container.as_ref());
    let args = serve_args_encoded_with(
        hands.workdir,
        hands.artifacts,
        hands.sealed,
        hands.spec,
        options,
    );
    Ok((brokkr.to_string_lossy().into_owned(), args))
}
