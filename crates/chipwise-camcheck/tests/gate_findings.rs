//! What a client of camcheck can recover from its serialized verdicts.
use chipwise_camcheck::gate::Gate;
use serde_json::to_value;

#[test]
fn an_invalid_limit_is_not_a_zero_tolerance() {
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let gate = Gate::at_most("clearance", "overlap_mm", Some(1.), invalid, None);
        assert!(!gate.pass);
        assert!(to_value(gate).unwrap()["limit"].is_null());
    }
    let zero = Gate::at_most("clearance", "overlap_mm", Some(1.), 0., None);
    assert!(!zero.pass);
    assert_eq!(to_value(zero).unwrap()["limit"], 0.);
}

#[test]
fn a_missing_measurement_keeps_the_direction_of_the_test() {
    let max = Gate::at_most("depth", "depth_mm", None, 1., None);
    let min = Gate::at_least("depth", "depth_mm", None, 1., None);
    assert!(!max.pass && !min.pass);
    assert_ne!(to_value(max).unwrap(), to_value(min).unwrap());
}
