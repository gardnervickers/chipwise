use serde_json::{Value, json};

use super::Planner;
use crate::engine::holes::params_tests::assert_parameter_errors;

/// Open a 4 x 14 mm pilot slot inside the coupon's 16 mm through bore.
/// The blank ends at model Z0, ten millimetres below the setup origin.
#[test]
fn an_explicit_bottom_can_extend_a_through_slot_past_the_exit() {
    use crate::{Job, Operation, OriginXY, Setup, Stock, Workholding, spec::OpKind};

    const PILOT: &str = "4c1f947c-5f3e-49e8-abea-94e9780080cd";
    let part = crate::analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/motor-seats.step"
    ))
    .unwrap();
    let mut setup = Setup::default();
    setup.origin.xy = OriginXY::Center;
    let mut job = Job {
        stock: Stock::grown([0.; 3], [0.; 3]),
        workholding: Some(Workholding::None),
        operations: vec![Operation {
            id: PILOT.into(),
            setup: setup.id.clone(),
            overrides: [("tool".into(), json!("em4"))].into_iter().collect(),
            geometry: Some(json!({"a":[-5.,0.], "b":[5.,0.], "width":4.,
                "top_z":0., "floor_z":-10., "bottom":"through"})),
            ..Operation::new(OpKind::Slot)
        }],
        setups: vec![setup],
        ..Job::default()
    };
    let mut planner = crate::Planner::default();
    let registry = crate::engine::NextRegistry::production();
    let mut plan = |job: &Job| {
        planner
            .plan_preview_with_registry(&part, job.clone(), registry)
            .unwrap()
    };
    let mut floor = |job: &Job| {
        let planned = plan(job);
        let result = &planned.operation_outcomes[0];
        assert_eq!(result["status"], "planned", "{result:?}");
        let Some(crate::intent::Target::Slots(goal)) = result.intent().map(|intent| &intent.target)
        else {
            panic!("expected a through-slot objective")
        };
        let [region] = goal.slots.as_slice() else {
            panic!("one pilot slot")
        };
        assert!(region.through);
        assert_eq!(region.slot.top, 0.);
        assert_eq!(region.slot.ends, [super::SlotEnd::Round; 2]);
        assert_eq!(region.nominal_floor_z, -10.);
        let tip = registry
            .plan_operation(&planned, PILOT)
            .unwrap()
            .bounds()
            .min
            .z;
        // Local Z zero is ten mm above the part-space exit.
        assert!((10. + goal.cut_z(region) - tip).abs() < 1e-6);
        tip
    };
    assert!(floor(&job).abs() < 1e-6);
    job.operations[0]
        .overrides
        .insert("floor_z_mm".into(), json!(-10.6));
    assert!((floor(&job) + 0.6).abs() < 1e-6);
    job.operations[0].overrides.remove("floor_z_mm");
    job.operations[0].overrides.insert(
        "heights".into(),
        json!({"bottom":{"from":"modelBottom","offset":-0.4}}),
    );
    let reached = floor(&job);
    assert!((reached + 0.4).abs() < 1e-6, "reached Z{reached}");
    job.operations[0]
        .overrides
        .insert("bottom_allowance_mm".into(), json!(0.15));
    assert!((floor(&job) + 0.25).abs() < 1e-6);

    // The same cutter only has 12 mm of flute for a 12.85 mm cut.
    job.operations[0].overrides.insert(
        "heights".into(),
        json!({"bottom":{"from":"modelBottom","offset":-3.}}),
    );
    let refused = plan(&job);
    let result = &refused.operation_outcomes[0];
    assert_eq!(result["status"], "refused", "{result:?}");
    assert_eq!(result["diagnostic"]["code"], "flute_length", "{result:?}");
    assert_eq!(result["diagnostic"]["stage"], "Pattern", "{result:?}");
    assert!(registry.plan_operation(&refused, PILOT).is_err());
}

#[test]
fn a_common_bottom_respects_each_slots_floor_and_requires_explicit_breakthrough() {
    let slot = |z: f64, bottom: Option<&str>| -> super::ResolvedSlot {
        serde_json::from_value(json!({"a":[0.,0.], "b":[10.,0.], "width":4.,
            "top_z":0., "floor_z":z, "bottom":bottom}))
        .unwrap()
    };
    let slots = [
        slot(-4., Some("through")),
        slot(-8., Some("through")),
        slot(-3., Some("blind")),
        slot(-2., None),
        slot(-6., Some("unknown")),
    ];
    let floors = |z, explicit| slots.each_ref().map(|s| s.floor(Some(z), explicit));
    assert_eq!(floors(-8., false), [-4., -8., -3., -2., -6.]);
    assert_eq!(floors(-8.5, true), [-8.5, -8.5, -3., -2., -6.]);
    assert_eq!(floors(-1., true), [-1.; 5]);
}

fn slot_errors(tool: Option<&Value>, cases: &[(Value, &str)]) {
    assert_parameter_errors(
        &Planner,
        &json!({"a": [2., 2.], "b": [7., 2.], "width": 4., "top_z": 0., "floor_z": -3.}),
        tool,
        &json!({"calculated": {
            "stepdown_mm": 1., "stepover_mm": 1., "feed_mm_min": 100.,
            "plunge_mm_min": 50., "spindle_rpm": 1000.
        }}),
        cases,
    );
}

#[test]
fn slot_parameter_errors() {
    slot_errors(
        Some(&json!({"id": "test-tool", "diameter": 3.})),
        &[
            (
                json!({"overrides": {"floor_z_mm": "bad", "chip_clearance": "bad"}}),
                "test-op: floor_z_mm must be finite.",
            ),
            (
                json!({"overrides": {"chip_clearance": "bad", "stepdown_mm": "bad"}}),
                "test-op: Slot chip clearance must be true or false.",
            ),
            (
                json!({"overrides": {"stepdown_mm": "bad"}}),
                "test-op: stepdown_mm must be finite.",
            ),
            (
                json!({"overrides": {"stepdown_mm": 0}}),
                "test-op: stepdown_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepdown_mm": -1}}),
                "test-op: stepdown_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be finite.",
            ),
            (
                json!({"overrides": {"stepover_mm": 0}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad"}}),
                "test-op: radial_allowance_mm must be finite.",
            ),
            (
                json!({"params": {"bottom_allowance_mm": {"value": "bad"}}}),
                "test-op: bottom_allowance_mm must be finite.",
            ),
            (
                json!({"calculated": {"clearance_z_mm": "bad"}}),
                "test-op: clearance_z_mm must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: feed_mm_min must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}, "params": {"feed_mm_min": {"value": 0}}}),
                "test-op: feed_mm_min must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"overrides": {"feed_mm_min": -1}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"params": {"plunge_mm_min": {"value": "bad"}}}),
                "test-op: plunge_mm_min must be finite.",
            ),
            (
                json!({"overrides": {"plunge_mm_min": 0}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": -1}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"spindle_rpm": "bad"}}),
                "test-op: spindle_rpm must be finite.",
            ),
            (
                json!({"overrides": {"spindle_rpm": null}, "params": {"spindle_rpm": {"value": 600}}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {"spindle_rpm": -1}}),
                "test-op: spindle_rpm must be positive.",
            ),
        ],
    );
}

#[test]
fn slot_tool_note_errors() {
    slot_errors(
        None,
        &[
            (
                json!({"calculated": {"notes": [42]}}),
                "test-op: Select a flat end mill that fits the slot.",
            ),
            (
                json!({"calculated": {"notes": ["No compatible cutter."]}}),
                "test-op: No compatible cutter.",
            ),
        ],
    );
}

/// Each corner the cutter could not reach is named in cut order and
/// reported where it is in the setup, with what it leaves.
#[test]
fn slot_corner_readouts_are_numbered_and_placed_in_the_setup() {
    use chipwise_geom::Point3;
    use chipwise_ops_prismatic::slot::CornerLeftover;

    let corners = [36.0, 48.0].map(|y| CornerLeftover {
        at: Point3::new(33.0, y, -11.0),
        radius_mm: 4.0,
        remaining_mm: 1.65,
    });
    // The setup origin is 10 mm along X and 2 mm above the chart's.
    let readouts = super::corner_readouts(corners.iter(), |at| [at.x - 10.0, at.y, at.z - 2.0]);
    assert_eq!(
        readouts,
        [
            json!({
                "name": "Slot corner 1", "xyz": [23.0, 36.0, -13.0],
                "radiusMm": 4.0, "remainingMm": 1.65,
                "text": "Slot corner 1 at setup X23.000, Y36.000, Z-13.000 mm leaves a 4.000 mm radius and 1.650 mm of material at the corner.",
            }),
            json!({
                "name": "Slot corner 2", "xyz": [23.0, 48.0, -13.0],
                "radiusMm": 4.0, "remainingMm": 1.65,
                "text": "Slot corner 2 at setup X23.000, Y48.000, Z-13.000 mm leaves a 4.000 mm radius and 1.650 mm of material at the corner.",
            }),
        ]
    );
    assert!(super::corner_readouts([].iter(), |at| at.to_array()).is_empty());
}
