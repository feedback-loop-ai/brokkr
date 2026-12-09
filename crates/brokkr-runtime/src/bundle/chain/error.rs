//! Typed refusals for recipe outline and ordered chain compilation
//! (decision 0071 ruling 8; decision 0136 rulings 8-10).

use std::path::PathBuf;

use thiserror::Error;

use crate::agents::NAME_GRAMMAR;
use crate::bundle::crew::CrewError;

/// Typed refusal for recipe outline and ordered chain compilation.
#[derive(Debug, Error)]
pub enum ChainError {
    #[error("chain file '{}' failed schema validation: {reason}", .path.display())]
    ParseChainDoc { path: PathBuf, reason: String },
    #[error("chain file '{}' must declare a non-empty 'name'", .path.display())]
    EmptyName { path: PathBuf },
    #[error(
        "chain '{chain}' declares {count} stage(s); an ordered chain requires at least 2 stages"
    )]
    TooFewStages { chain: String, count: usize },
    #[error(
        "chain '{chain}' stage {index} has invalid id '{id}'; stage ids must match {NAME_GRAMMAR}"
    )]
    InvalidStageId {
        chain: String,
        index: usize,
        id: String,
    },
    #[error("chain '{chain}' declares duplicate stage id '{id}'")]
    DuplicateStageId { chain: String, id: String },
    #[error("chain '{chain}' stage '{stage}' declares invalid recipe name '{recipe}': {reason}")]
    InvalidStageRecipe {
        chain: String,
        stage: String,
        recipe: String,
        reason: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' references unknown recipe '{recipe}' in library '{}'",
        .library.display()
    )]
    UnknownStageRecipe {
        chain: String,
        stage: String,
        recipe: String,
        library: PathBuf,
    },
    #[error(
        "chain '{chain}' stage '{stage}' recipe '{recipe}' resolves to '{}', which lies outside \
         library '{}'",
        .resolved.display(),
        .library.display()
    )]
    StageRecipeOutsideLibrary {
        chain: String,
        stage: String,
        recipe: String,
        resolved: PathBuf,
        library: PathBuf,
    },
    #[error("chain composition cycle detected: {cycle}")]
    Cycle { cycle: String },
    #[error("chain nesting exceeds maximum depth of {max}: {path}")]
    MaxDepth { max: usize, path: String },
    #[error(
        "chain '{chain}' final stage '{stage}' declares 'continue_on' ('{ending}'); the final \
         stage has no successor to continue into"
    )]
    FinalStageContinueOn {
        chain: String,
        stage: String,
        ending: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' declares continue_on 'stop'; hard-stop terminals always \
         halt the chain and may never continue into a successor stage (decision 0005)"
    )]
    ContinueOnStop { chain: String, stage: String },
    #[error("recipe '{recipe}' outline failed schema validation: {reason}")]
    InvalidOutline { recipe: String, reason: String },
    #[error(
        "recipe '{recipe}' declares an empty 'outline'; specify 'needs', 'endings', or omit \
         'outline'"
    )]
    EmptyOutline { recipe: String },
    #[error(
        "recipe '{recipe}' outline {place} contains invalid item '{item}'; items must match {}",
        brokkr_core::chain::OUTLINE_ITEM_GRAMMAR
    )]
    InvalidOutlineItem {
        recipe: String,
        place: String,
        item: String,
    },
    #[error("recipe '{recipe}' outline {place} declares duplicate item '{item}'")]
    DuplicateOutlineItem {
        recipe: String,
        place: String,
        item: String,
    },
    #[error(
        "recipe '{recipe}' outline declares ending '{ending}', which is not a terminal phase \
         (terminals: {})",
        .terminals.join(", ")
    )]
    UnknownOutlineEnding {
        recipe: String,
        ending: String,
        terminals: Vec<String>,
    },
    #[error("recipe '{recipe}' outline omits non-stop terminal phase '{terminal}' from 'endings'")]
    MissingOutlineEnding { recipe: String, terminal: String },
    #[error(
        "chain '{chain}' outline omits need(s) required by its first stage '{first_stage}': {}",
        .missing.join(", ")
    )]
    UnsatisfiedChainNeeds {
        chain: String,
        first_stage: String,
        missing: Vec<String>,
    },
    #[error(
        "chain '{chain}' outline ending '{ending}' declares output '{output}', which no stage on \
         the path to '{ending}' produces (produced: {})",
        format_list(.produced)
    )]
    UndeclaredChainOutput {
        chain: String,
        ending: String,
        output: String,
        produced: Vec<String>,
    },
    #[error(
        "chain '{chain}' stage '{stage}' (recipe '{recipe}') has no ending '{ending}' for \
         continue_on (available endings: {})",
        format_list(.available)
    )]
    UnknownStageEnding {
        chain: String,
        stage: String,
        recipe: String,
        ending: String,
        available: Vec<String>,
    },
    #[error(
        "chain '{}' joint '{}' (ending '{}') -> '{}' does not satisfy required need(s) [{}]; \
         predecessor produces [{}]",
        .0.chain,
        .0.from_stage,
        .0.from_ending,
        .0.to_stage,
        .0.missing.join(", "),
        .0.produced.join(", ")
    )]
    UnsatisfiedStageNeeds(Box<StageJointMismatch>),
    #[error(
        "chain '{chain}' stage '{stage}' reaches non-stop terminal '{terminal}' without passing \
         protected phase '{protected}' (decision 0005)"
    )]
    ProtectedPhaseBypassed {
        chain: String,
        stage: String,
        protected: String,
        terminal: String,
    },
    #[error(
        "chain '{chain}' bundle.json changed on disk during compilation; retry against a quiet \
         tree"
    )]
    ChangedDuringCompile { chain: String },
    #[error(
        "chain '{chain}' compiled divergent file digests for shared stage directory '{}'; \
         retry against a quiet tree",
        .dir.display()
    )]
    DivergentStageLayer { chain: String, dir: PathBuf },
    #[error("chain '{chain}' has no stage carrying a protected phase")]
    MissingProtectedPhase { chain: String },
    #[error("chain '{chain}' stage '{stage}' manifest omits pinned 'files' map")]
    MissingStageFiles { chain: String, stage: String },
    #[error("chain '{chain}' stage '{stage}' routed top-level crew sites without a crew record")]
    MissingStageCrewRecord { chain: String, stage: String },
    #[error("chain '{chain}' stage '{stage}' crew record omits routed top-level site '{site}'")]
    MissingStageCrewSite {
        chain: String,
        stage: String,
        site: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' declares both 'continue_on' and 'junction'; choose one routing mode"
    )]
    ContinueOnWithJunction { chain: String, stage: String },
    #[error("chain '{chain}' stage '{stage}' declares an empty 'junction.on_ending' table")]
    EmptyJunction { chain: String, stage: String },
    #[error(
        "chain '{chain}' stage '{stage}' declares a junction arm for 'stop'; hard-stop terminals always halt the chain and may never be routed (decision 0005)"
    )]
    JunctionOnStop { chain: String, stage: String },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' routes to terminal 'stop'; 'stop' is reserved for hard-stop terminals"
    )]
    JunctionEndStop {
        chain: String,
        stage: String,
        ending: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' declares 'crew' on a terminal 'end' arm; 'crew' is only valid on a target 'stage' arm"
    )]
    JunctionEndWithCrew {
        chain: String,
        stage: String,
        ending: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' declares invalid terminal '{terminal}'; terminals must match {} and not contain '__'",
        brokkr_core::chain::JUNCTION_TERMINAL_GRAMMAR
    )]
    InvalidJunctionTerminal {
        chain: String,
        stage: String,
        ending: String,
        terminal: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' declares both 'stage' and 'end'; specify exactly one target"
    )]
    JunctionArmAmbiguous {
        chain: String,
        stage: String,
        ending: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' omits both 'stage' and 'end'; specify exactly one target"
    )]
    JunctionArmMissingTarget {
        chain: String,
        stage: String,
        ending: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' targets unknown stage '{target}'"
    )]
    UnknownJunctionTarget {
        chain: String,
        stage: String,
        ending: String,
        target: String,
    },
    #[error(
        "chain '{chain}' stage '{stage}' junction arm '{ending}' self-loops back to '{stage}'; inter-stage routing must be acyclic (decision 0136 ruling 11)"
    )]
    JunctionSelfLoop {
        chain: String,
        stage: String,
        ending: String,
    },
    #[error(
        "chain '{chain}' uses junctions, so non-final stage '{stage}' must declare either 'junction' or explicit 'continue_on' (implicit fallthrough into '{next_stage}' is refused)"
    )]
    ImplicitFallthroughInJunctionChain {
        chain: String,
        stage: String,
        next_stage: String,
    },
    #[error(
        "chain '{chain}' stage routing graph contains a cycle: {cycle}; inter-stage routing must be a strict DAG (decision 0136 ruling 11)"
    )]
    StageGraphCycle { chain: String, cycle: String },
    #[error(
        "chain '{chain}' stage '{stage}' is unreachable from entry stage (dead stages are refused)"
    )]
    UnreachableStage { chain: String, stage: String },
    #[error(
        "chain '{chain}' stage '{stage}' (recipe '{recipe}') junction arm references undeclared ending '{ending}' (available endings: {})",
        format_list(.available)
    )]
    UnknownJunctionEnding {
        chain: String,
        stage: String,
        recipe: String,
        ending: String,
        available: Vec<String>,
    },
    #[error(
        "chain '{chain}' stage '{stage}' (recipe '{recipe}') junction omits non-stop ending '{ending}'; every declared ending must be routed explicitly"
    )]
    MissingJunctionEnding {
        chain: String,
        stage: String,
        recipe: String,
        ending: String,
    },
    #[error("{0}")]
    Crew(#[from] CrewError),
}

fn format_list(items: &[String]) -> String {
    if items.is_empty() {
        "<none>".to_string()
    } else {
        items.join(", ")
    }
}

/// Details of an unsatisfied inter-stage outline joint (boxed inside
/// [`ChainError::UnsatisfiedStageNeeds`] to keep error sizes compact).
#[derive(Debug)]
pub struct StageJointMismatch {
    pub chain: String,
    pub from_stage: String,
    pub from_ending: String,
    pub to_stage: String,
    pub missing: Vec<String>,
    pub produced: Vec<String>,
}
