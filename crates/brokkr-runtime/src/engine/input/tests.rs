//! Seat input refusals (`#1455` Slice 2B): a realm whose house text can no
//! longer be read refuses the seat's input rather than handing it no rules.

use brokkr_core::fold::Cursor;

use crate::engine::tests::{engine_in, state, world_with_house};
use crate::engine::EngineError;
use crate::realms::{World, WorldError};

#[test]
fn a_house_the_world_could_not_read_refuses_the_seat_input() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let housed = world_with_house(dir.path(), &repo, "One realm rule.\n");
    let mut engine = engine_in(dir.path(), Some(housed), &repo);
    std::fs::remove_file(repo.join("HOUSE.md")).unwrap();
    let unread = World::load(&dir.path().join("realms.json")).unwrap();
    let expected = unread.house_for(&repo).unwrap_err().to_string();
    engine.world = Some(unread);

    let refused = engine
        .seat_input(
            &state(Some("work"), Cursor::RequestEffect),
            "work",
            "effect",
        )
        .unwrap_err();
    assert!(
        matches!(&refused, EngineError::World(err) if err.to_string() == expected),
        "{refused:?}"
    );
    assert!(matches!(
        refused,
        EngineError::World(WorldError::RealmText { .. })
    ));
}
