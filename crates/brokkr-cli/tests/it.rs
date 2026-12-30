//! brokkr-cli's integration tests, linked as one binary (#423): each file
//! under tests/ is a module here, so its tests run as `<file>::<name>`. A
//! file that needs a process of its own is its own `[[test]]` in
//! Cargo.toml instead, which names the reason, and `layering::test_targets`
//! refuses a file that is neither.

// Support shared by several files, declared once: a file reaches it as
// `crate::<name>`.
#[path = "support/built.rs"]
mod built;
#[path = "../../../tests/support/contracts_tree.rs"]
mod contracts_tree;
#[path = "support/engine.rs"]
mod engine;
#[path = "support/fake_office.rs"]
mod fake_office;
#[path = "../../../tests/support/git.rs"]
mod git;
#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/json5.rs"]
mod json5;
#[path = "support/namespace.rs"]
mod namespace;
#[path = "support/numbered.rs"]
mod numbered;
#[path = "support/pidns.rs"]
mod pidns;
#[path = "support/records.rs"]
mod records;
#[path = "support/rust_source.rs"]
mod rust_source;
#[path = "support/test_paths.rs"]
mod test_paths;
#[path = "support/tracked.rs"]
mod tracked_files;
#[path = "support/tracked_text.rs"]
mod tracked_text;
#[path = "support/workflow.rs"]
mod workflow;
#[path = "support/workspace.rs"]
mod workspace_root;

mod acknowledge;
mod after_terminal;
mod agent_fallback;
mod agent_readouts;
mod agy_driver;
mod analytics;
mod approvals;
mod binary_names;
mod bootstrap_bench;
mod boundary_readouts;
mod boundary_verbs;
mod brokkr_folder;
mod budget_frame;
mod capability_artifacts;
mod capability_broker;
mod capability_verbs;
mod chains;
mod choke_point;
mod claude_resume;
mod cli_aliases;
mod codex_resume;
mod composed_view;
mod container_boundary;
mod contract_lifecycle;
mod contributing;
mod costs_read;
mod crews;
mod damaged_journal;
mod decisions_index;
mod delivered_by_brokkr;
mod diagrams;
mod dispatch;
mod doc_samples;
mod doc_truth;
mod doctor_dsh_selection;
mod driver_dispatch;
mod driver_tree;
mod dsh_key;
mod dsh_resume;
mod dsh_sandbox_runner;
mod effect_replay;
mod fake_driver;
mod folder_seats;
mod gate_readouts;
mod grok_driver;
mod hands;
mod harness_probe;
mod host_secrets;
mod hosts;
mod house_prose;
mod init_cli;
mod init_doctor;
mod init_stacks;
mod journal_backup;
mod json_documents;
#[path = "layering/main.rs"]
mod layering;
mod literal_journal;
mod machine_profiles;
mod machine_proof;
mod muninn;
mod muse_driver;
mod mutants_gate;
mod opencode_driver;
mod openspec_retention;
mod packaging;
mod parallel_journal;
mod pg_store_e2e;
mod pi_driver;
mod portable_recipes;
mod private_hosts;
mod provenance;
mod qoder_driver;
mod queue_store;
mod ratchets;
mod readable_profiles;
mod realms;
mod recipe_usage;
mod recipes;
mod rename_guard;
mod research_registry;
mod retired_overrides;
mod route_credential_delivery;
mod route_overlay_driver;
mod run_it_tests;
mod script_gates;
mod seat_items;
mod seat_rows;
mod seat_view;
mod shelf;
mod shell_completion;
mod status_pages;
mod store_ports_cli;
mod store_runs_snapshot;
mod suppressions;
mod test_shards;
mod transcript_command;
mod transcript_privacy;
mod vibe_driver;
mod view_derivations;
mod witness_journal;
mod workflow_digests;
mod workflow_pins;
mod writer_lease;

#[path = "../../../tests/support/entry_records.rs"]
mod entry_records;
