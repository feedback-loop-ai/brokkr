//! brokkr-runtime's integration tests, linked as one binary (#423): each
//! file under tests/ is a module here, so its tests run as
//! `<file>::<name>`. A file that needs a process of its own is its own
//! `[[test]]` in Cargo.toml instead, which names the reason, and
//! brokkr-cli's `test_targets` refuses a file that is neither.

// Support shared by several files, declared once: a file reaches it as
// `crate::witnesses`.
#[path = "support/chain_library.rs"]
mod chain_library;
#[path = "../../../tests/support/citation_token.rs"]
mod citation_token;
#[path = "support/committed.rs"]
mod committed;
#[path = "support/git.rs"]
mod git;
#[path = "../../../tests/support/hired_office.rs"]
mod hired_office;
#[path = "support/in_own_home.rs"]
mod in_own_home;
#[path = "support/office.rs"]
mod office;
#[path = "support/own_home.rs"]
mod own_home;
#[path = "../../../tests/support/synthetic_mcp.rs"]
mod synthetic_mcp;
#[path = "support/witnesses.rs"]
mod witnesses;

mod adoption;
mod agents_md_visibility;
mod anchor_test;
mod approval_gate;
mod budgets;
mod capability_broker_launch;
mod capability_ledger;
mod chains;
mod claude_resume_agents;
mod crews;
mod crucible_review_sequence;
mod dispatch_seam;
mod effect_replay_safety;
mod fenced_commands;
mod frozen_contracts;
mod gate_read_delta;
mod gpt_flash_shape;
mod harness_gate;
mod inline_resume;
mod journal_ports_parity;
mod junctions;
mod landing_shape;
mod library_data;
mod loopback_boundary;
mod measured_versions;
mod node_recipe_gates;
mod portable_fast;
mod preflight_shape;
mod recipe_library;
mod recovery;
mod release_shape;
mod review_scope;
mod roster;
mod sdd_progress;
mod sdd_shape;
mod table_lints;
mod triage_shape;
mod two_engines_one_journal;
mod wager_parity;
mod witness_digests;
mod worktree_slice1;
