use brokkr_hands::hands::ContainerProfile;
use brokkr_protocol::adapter_data::PI_SESSION_ROOT;

use super::*;
use crate::engine::tests::{engine, seat_input_of, single_body};

#[test]
fn the_pi_store_mark_uses_run_state_after_seat_input_is_composed() {
    let command = ["brokkr", "driver", "pi"].map(str::to_string).to_vec();
    let (dir, mut engine) = engine(single_body(command.clone()));
    let state = dir.path().join("state");
    engine.state = Some(state.clone());
    engine.set_container_profile(ContainerProfile {
        workspace_scratch: Some(true),
        ..ContainerProfile::default()
    });

    let mut input = seat_input_of(&engine, "work");
    let scratch = engine.workdir().join(".brokkr/work/scratch");
    assert_eq!(input["scratch_dir"], json!(scratch));

    let mut raw = SiteSpawn::inherit(vec!["other".into()]);
    let mut raw_input = input.clone();
    engine.mark_capabilities("work", None, Some(&mut raw), &mut raw_input);
    assert_eq!(raw_input.get(PI_SESSION_ROOT), None);

    let mut pi = SiteSpawn::inherit(command);
    input[PI_SESSION_ROOT] = json!(engine.workdir().join("project-session-dir"));
    engine.mark_capabilities("work", None, Some(&mut pi), &mut input);
    assert_eq!(
        input[PI_SESSION_ROOT],
        json!(state.join(super::super::SEAT_SCRATCH))
    );
}
