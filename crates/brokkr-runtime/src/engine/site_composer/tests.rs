use brokkr_protocol::process::SpawnEnv;

use super::*;
use crate::engine::{
    seat_tree::AttemptIds,
    tests::{engine, single_body},
    Engine,
};

#[test]
fn model_dispatch_inherits_scoped_git_only_in_container() {
    let command = ["brokkr", "driver", "claude"].map(String::from).to_vec();
    let (_dir, mut engine) = engine(single_body(command.clone()));
    let compose = |engine: &mut Engine, boundary| {
        engine.boundary = boundary;
        engine
            .compose_at(
                None,
                AttemptIds::new("e", "a"),
                false,
                command.clone(),
                None,
                None,
                "",
            )
            .env
    };
    let exact = engine.workdir().canonicalize().unwrap();
    let git = format!(
        "'commit.gpgsign'='false' 'safe.directory'='{}'",
        exact.display()
    );
    assert_eq!(
        compose(&mut engine, Boundary::Container),
        SpawnEnv::InheritOverlay(
            [
                ("GIT_CONFIG_PARAMETERS".into(), git.into()),
                ("GIT_CONFIG_COUNT".into(), "0".into()),
            ]
            .into()
        ),
    );
    for boundary in [Boundary::Namespace, Boundary::Harness, Boundary::Open] {
        assert_eq!(compose(&mut engine, boundary), SpawnEnv::Inherit);
    }
}
