use std::path::PathBuf;

#[derive(clap::Args)]
#[group(skip)]
pub(crate) struct CompileArgs {
    /// The bundle directory to validate, compiled against the workspace.
    #[arg(long)]
    pub(crate) bundle: PathBuf,
    /// Named crew (`<library>/crews/<name>.json`) or explicit crew file path
    /// bound onto the bundle.
    #[arg(long, value_name = "NAME_OR_PATH")]
    pub(crate) crew: Option<String>,
    /// Per-seat crew override (`<SEAT>=<SPEC>`, repeatable): bare agent name,
    /// comma-separated `key=value` pairs, or JSON object.
    #[arg(long = "seat", value_name = "SEAT=SPEC")]
    pub(crate) seat: Vec<String>,
    /// Per-seat declared-model override (`<SEAT>=<MODEL>`, repeatable): pins
    /// the seat to one model in its agent's declared `models` chain.
    #[arg(long = "model", value_name = "SEAT=MODEL")]
    pub(crate) model: Vec<String>,
}
