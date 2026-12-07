//! Each composed layer's origin as a run's start records it and `recipes
//! show` prints it (#697 ruling 5): one derivation from the compile, so
//! the journal and the CLI cannot tell two chains.

use serde::Serialize;
use serde_json::Value;

use super::Bundle;
use crate::places::{ComposedLayer, Origin};

impl Bundle {
    /// Every layer's origin and directory, leaf first, where the bundle
    /// composed more than one layer or stands on the personal shelf; `None`
    /// for one layer elsewhere, whose start records what it always did.
    pub fn layers(&self) -> Option<Vec<ComposedLayer>> {
        let personal = self.origins.contains(&Origin::Personal);
        let layered = self
            .roots
            .iter()
            .zip(&self.origins)
            .map(|(dir, origin)| ComposedLayer {
                origin: *origin,
                path: dir.display().to_string(),
            });
        (self.roots.len() > 1 || personal).then(|| layered.collect())
    }

    /// The `run/started` payload of a run of this bundle: its `feature`, the
    /// `manifest` it pins and the `charters` its start checked, and its
    /// [`Bundle::layers`] where it has them. The resume pin covers every
    /// layer's bytes through the manifest's chain; the origins are evidence.
    pub(crate) fn run_started(
        &self,
        feature: &str,
        manifest: &Value,
        charters: Value,
        entry: Option<&brokkr_core::entry::RunEntry>,
        (secrets_store, checkout): (Option<&str>, Option<&std::path::Path>),
    ) -> Value {
        #[derive(Serialize)]
        struct RunStartedPayload<'a> {
            feature: &'a str,
            manifest: &'a Value,
            charters: Value,
            phases: &'a [String],
            #[serde(skip_serializing_if = "Option::is_none")]
            layers: Option<Vec<ComposedLayer>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            entry: Option<&'a brokkr_core::entry::RunEntry>,
            #[serde(skip_serializing_if = "Option::is_none")]
            secrets_store: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            checkout: Option<&'a std::path::Path>,
        }
        serde_json::to_value(RunStartedPayload {
            feature,
            manifest,
            charters,
            phases: &self.machine.phases,
            layers: self.layers(),
            entry,
            secrets_store,
            checkout,
        })
        .expect("run/started payload serializes to JSON")
    }
}
