//! Helix kinematics and adaptive entry bounds with known orbit lengths.
use chipwise_feeds::{
    path_feed::{
        helical_circular_feed, planar_circular_feed, HelicalFeedInput, HelicalFeedReference::*,
        PlanarFeedInput, PlanarFeedReference, Side,
    },
    ramp_feed::{adaptive_ramp_feed, AdaptiveRampInput},
};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

fn helix() -> HelicalFeedInput {
    HelicalFeedInput {
        feed_mm_min: 500.,
        input_reference: ToolCenter3d,
        contour_diameter_mm: 30. / PI + 10.,
        cutter_diameter_mm: 10.,
        side: Side::Internal,
        axial_pitch_mm_per_orbit: 40.,
        max_feed_mm_min: 500.,
        max_axial_feed_mm_min: Some(400.),
    }
}

#[test]
fn three_four_five_helix_preserves_orbit_time_and_wire_reference() {
    let r = helical_circular_feed(&helix()).unwrap();
    close(r.tool_center_xy_feed_mm_min, 300.);
    close(r.axial_feed_mm_min, 400.);
    close(r.tool_center_3d_feed_mm_min, 500.);
    close(r.orbit_time_min, 0.1);
    close(r.applied_multiplier, 1.);
    assert!(r.within_feed_limit);
    assert_eq!(r.within_axial_feed_limit, Some(true));
    assert_eq!(json!(r)["input_reference"], "tool_center_3d");
}

#[test]
fn all_four_references_round_trip_on_both_sides() {
    for side in [Side::Internal, Side::External] {
        let input = HelicalFeedInput { side, ..helix() };
        let original = helical_circular_feed(&input).unwrap();
        for (input_reference, feed_mm_min) in [
            (ContourXy, original.contour_xy_feed_mm_min),
            (Contour3d, original.contour_3d_feed_mm_min),
            (ToolCenterXy, original.tool_center_xy_feed_mm_min),
            (ToolCenter3d, original.tool_center_3d_feed_mm_min),
        ] {
            let r = helical_circular_feed(&HelicalFeedInput {
                input_reference,
                feed_mm_min,
                ..input
            })
            .unwrap();
            close(r.tool_center_3d_feed_mm_min, 500.);
            close(r.axial_feed_mm_min, original.axial_feed_mm_min);
            close(
                r.tool_center_xy_feed_mm_min.hypot(r.axial_feed_mm_min),
                500.,
            );
            close(
                r.contour_xy_feed_mm_min.hypot(r.axial_feed_mm_min),
                r.contour_3d_feed_mm_min,
            );
        }
    }
}

#[test]
fn zero_pitch_reduces_to_planar_on_both_sides() {
    for side in [Side::Internal, Side::External] {
        for (planar, refs) in [
            (PlanarFeedReference::Contour, [ContourXy, Contour3d]),
            (
                PlanarFeedReference::ToolCenter,
                [ToolCenterXy, ToolCenter3d],
            ),
        ] {
            let expected = planar_circular_feed(&PlanarFeedInput {
                feed_mm_min: 500.,
                input_reference: planar,
                contour_diameter_mm: 20.,
                cutter_diameter_mm: 10.,
                side,
                max_feed_mm_min: 1000.,
            })
            .unwrap();
            for input_reference in refs {
                let r = helical_circular_feed(&HelicalFeedInput {
                    side,
                    input_reference,
                    contour_diameter_mm: 20.,
                    axial_pitch_mm_per_orbit: 0.,
                    ..helix()
                })
                .unwrap();
                close(
                    r.tool_center_3d_feed_mm_min,
                    expected.tool_center_feed_mm_min,
                );
                close(r.contour_xy_feed_mm_min, expected.contour_feed_mm_min);
                assert_eq!(r.axial_feed_mm_min, 0.);
            }
        }
    }
}

#[test]
fn signed_pitch_and_independent_caps_do_not_clamp_motion() {
    for max_feed_mm_min in [499., 500.] {
        for max_axial_feed_mm_min in [None, Some(399.), Some(400.)] {
            let r = helical_circular_feed(&HelicalFeedInput {
                axial_pitch_mm_per_orbit: -40.,
                max_feed_mm_min,
                max_axial_feed_mm_min,
                ..helix()
            })
            .unwrap();
            close(r.axial_feed_mm_min, -400.);
            close(r.tool_center_3d_feed_mm_min, 500.);
            assert_eq!(r.within_feed_limit, max_feed_mm_min >= 500.);
            assert_eq!(
                r.within_axial_feed_limit,
                max_axial_feed_mm_min.map(|cap| cap >= 400.)
            );
        }
    }
}

#[test]
fn invalid_references_types_and_unrepresentable_helices_fail() {
    for (field, value) in [
        ("input_reference", json!("auto")),
        ("side", json!("inside")),
        ("axial_pitch_mm_per_orbit", json!(true)),
        ("max_axial_feed_mm_min", json!(true)),
    ] {
        let mut input = json!(helix());
        input[field] = value;
        assert!(
            serde_json::from_value::<HelicalFeedInput>(input).is_err(),
            "{field}"
        );
    }
    for bad in [
        HelicalFeedInput {
            axial_pitch_mm_per_orbit: f64::NAN,
            ..helix()
        },
        HelicalFeedInput {
            axial_pitch_mm_per_orbit: f64::INFINITY,
            ..helix()
        },
        HelicalFeedInput {
            max_axial_feed_mm_min: Some(0.),
            ..helix()
        },
        HelicalFeedInput {
            max_axial_feed_mm_min: Some(-1.),
            ..helix()
        },
        HelicalFeedInput {
            max_axial_feed_mm_min: Some(f64::INFINITY),
            ..helix()
        },
        HelicalFeedInput {
            contour_diameter_mm: 10.,
            ..helix()
        },
        HelicalFeedInput {
            feed_mm_min: 0.,
            ..helix()
        },
        HelicalFeedInput {
            max_feed_mm_min: -1.,
            ..helix()
        },
        HelicalFeedInput {
            cutter_diameter_mm: f64::NAN,
            ..helix()
        },
        HelicalFeedInput {
            contour_diameter_mm: 1e308,
            ..helix()
        },
        HelicalFeedInput {
            feed_mm_min: f64::from_bits(1),
            ..helix()
        },
    ] {
        assert!(helical_circular_feed(&bad).is_err(), "{bad:?}");
    }
}

const SOURCE: f64 = 174.725947;
const SLOT: f64 = 497.312156;

fn adaptive() -> AdaptiveRampInput {
    AdaptiveRampInput {
        context: Some(json!({
            "enabled":true,"type":"helix","angle_deg":2.,
            "min_center_diameter_mm":3.175,"max_center_diameter_mm":6.0325,
            "taper_angle_deg":1.,"max_stepdown_mm":1.,
            "source_feed_mm_min":SOURCE,"feed_reference":"tool_center_3d"
        })),
        operation: "adaptive".into(),
        cutter_family: "flat_endmill".into(),
        cutter_diameter_mm: 6.35,
        slotting_feed_mm_min: SLOT,
        axial_feed_ceiling_mm_min: SOURCE,
        machine_feed_ceiling_mm_min: 5000.,
        slotting_reference_valid: true,
        milling_entry: false,
    }
}

#[test]
fn adaptive_helix_scales_slot_reference_without_a_plunge_floor() {
    let mut input = adaptive();
    let r = adaptive_ramp_feed(&input).unwrap();
    let feed = r["path_feed_mm_min"].as_f64().unwrap();
    close(feed, SLOT / 3.);
    assert!(feed < SOURCE);
    let angle = r["ramp_angle_deg"].as_f64().unwrap();
    assert!(angle > 2.);
    close(
        r["axial_feed_mm_min"].as_f64().unwrap(),
        feed * angle.to_radians().sin(),
    );
    assert_eq!(r["limiting_factors"], json!(["cutting"]));
    assert_eq!(r["ramp_capability_confirmed"], false);
    assert_eq!(r["entry_load_validated"], false);

    let ctx = input.context.as_mut().unwrap();
    ctx["min_center_diameter_mm"] = json!(25.);
    ctx["max_center_diameter_mm"] = json!(25.);
    ctx["taper_angle_deg"] = json!(0.);
    let wide = adaptive_ramp_feed(&input).unwrap()["path_feed_mm_min"]
        .as_f64()
        .unwrap();
    assert!(wide > SOURCE);
    close(wide, SLOT * 25. / 31.35);
}

#[test]
fn adaptive_path_obeys_machine_and_axial_limits_independently() {
    for (machine, axial, limiter) in [(20., SOURCE, "machine"), (5000., 0.1, "axial")] {
        let r = adaptive_ramp_feed(&AdaptiveRampInput {
            machine_feed_ceiling_mm_min: machine,
            axial_feed_ceiling_mm_min: axial,
            ..adaptive()
        })
        .unwrap();
        assert_eq!(r["limiting_factors"], json!([limiter]));
        assert!(r["axial_feed_mm_min"].as_f64().unwrap() <= axial + 1e-10);
        assert!(r["path_feed_mm_min"].as_f64().unwrap() <= machine);
    }
}

fn preserves_source(input: &AdaptiveRampInput) {
    let r = adaptive_ramp_feed(input).unwrap();
    assert_eq!(r["status"], "preserved", "{input:?}");
    assert_eq!(r["path_feed_mm_min"], SOURCE);
}

#[test]
fn unsupported_context_operation_or_failed_slot_preserves_source() {
    for (key, value) in [
        ("enabled", json!(false)),
        ("type", json!("plunge")),
        ("type", json!("smooth profile")),
        ("feed_reference", Value::Null),
        ("angle_deg", json!(0)),
        ("angle_deg", json!(4)),
        ("angle_deg", json!(true)),
        ("min_center_diameter_mm", json!(0)),
        ("min_center_diameter_mm", json!(7)),
        ("max_center_diameter_mm", Value::Null),
        ("taper_angle_deg", Value::Null),
        ("taper_angle_deg", json!(-1)),
        ("max_stepdown_mm", json!(0)),
    ] {
        let mut input = adaptive();
        input.context.as_mut().unwrap()[key] = value;
        preserves_source(&input);
    }
    for operation in ["bore", "face", "contour2d"] {
        preserves_source(&AdaptiveRampInput {
            operation: operation.into(),
            ..adaptive()
        });
    }
    preserves_source(&AdaptiveRampInput {
        slotting_reference_valid: false,
        ..adaptive()
    });
}

#[test]
fn unsupported_entry_without_a_numeric_source_never_invents_a_feed() {
    for source in [Value::Null, json!(0), json!(true), json!("174")] {
        let mut input = adaptive();
        let ctx = input.context.as_mut().unwrap();
        ctx["enabled"] = json!(false);
        ctx["source_feed_mm_min"] = source;
        let r = adaptive_ramp_feed(&input).unwrap();
        assert_eq!(r["status"], "unavailable");
        assert!(r["path_feed_mm_min"].is_null());
    }
}

#[test]
fn stepdown_and_radial_taper_determine_worst_axial_slope() {
    let mut input = adaptive();
    input.context.as_mut().unwrap()["max_stepdown_mm"] = json!(0.1);
    let r = adaptive_ramp_feed(&input).unwrap();
    close(r["pitch_ceiling_mm_per_orbit"].as_f64().unwrap(), 0.1);
    close(
        r["ramp_angle_deg"].as_f64().unwrap(),
        (0.1 / (PI * 3.175)).atan().to_degrees(),
    );
    let ctx = input.context.as_mut().unwrap();
    ctx["max_stepdown_mm"] = Value::Null;
    ctx["taper_angle_deg"] = json!(45.);
    let r = adaptive_ramp_feed(&input).unwrap();
    let q = 2_f64.to_radians().tan();
    close(
        r["pitch_ceiling_mm_per_orbit"].as_f64().unwrap(),
        PI * 6.0325 * q / (1. - q * q).sqrt(),
    );
    input.context.as_mut().unwrap()["taper_angle_deg"] = json!(89.);
    preserves_source(&input);
}
