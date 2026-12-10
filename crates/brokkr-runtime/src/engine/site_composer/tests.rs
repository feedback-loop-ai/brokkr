use super::*;
use brokkr_protocol::adapter_data::PI_SESSION_ROOT;

#[test]
fn the_pi_store_mark_uses_run_state_after_seat_input_is_composed() {
    let pi = SiteSpawn::inherit(["brokkr", "driver", "pi"].map(str::to_string).to_vec());
    let state = Path::new("/operator/state");
    let mut input = json!({PI_SESSION_ROOT: "/project/session-dir"});
    mark_pi_store(&pi, state, &mut input);
    assert_eq!(
        input[PI_SESSION_ROOT],
        json!(state.join(super::super::SEAT_SCRATCH))
    );
    let raw = SiteSpawn::inherit(vec!["other".into()]);
    let mut raw_input = json!({});
    mark_pi_store(&raw, state, &mut raw_input);
    assert_eq!(raw_input, json!({}));
}
