use chipwise_toolpath::{
    DocumentError, Feed, MoveKind, Span, Toolpath, ToolpathDocument, ValidateOptions,
};
use serde_json::{Value, json};
use std::f64::consts::{FRAC_PI_2, TAU};

const EXAMPLES: &[(&str, &str)] = &[
    ("all_spans", include_str!("fixtures/valid/all_spans.json")),
    ("contour", include_str!("fixtures/valid/contour.json")),
    ("tilted", include_str!("fixtures/valid/tilted.json")),
    ("wrap", include_str!("fixtures/valid/wrap.json")),
    (
        "tilted_cycles",
        include_str!("fixtures/valid/tilted_cycles.json"),
    ),
];

fn fixture(index: usize) -> ToolpathDocument {
    ToolpathDocument::from_json_str(EXAMPLES[index].1).unwrap()
}

#[test]
fn fixtures_validate_and_round_trip_as_typed_paths_and_json_values() {
    for &(name, fixture) in EXAMPLES {
        let source = fixture.trim_end();
        let document = ToolpathDocument::from_json_str(source).unwrap();
        document
            .validate(&ValidateOptions::default())
            .unwrap_or_else(|errors| panic!("{name} must validate: {errors:?}"));

        let compact = document.to_json_string().unwrap();
        assert_eq!(compact, source, "{name}");
        let value: Value = serde_json::from_str(&compact).unwrap();
        assert_eq!(value, serde_json::to_value(&document).unwrap(), "{name}");
        assert_eq!(
            serde_json::from_value::<ToolpathDocument>(value).unwrap(),
            document
        );

        let pretty = document.to_pretty_json_string().unwrap();
        let value: Value = serde_json::from_str(&pretty).unwrap();
        assert_eq!(value, serde_json::to_value(&document).unwrap(), "{name}");
        assert_eq!(ToolpathDocument::from_json_str(&pretty).unwrap(), document);

        for path in document.toolpaths {
            let json = serde_json::to_string(&path).unwrap();
            assert_eq!(serde_json::from_str::<Toolpath>(&json).unwrap(), path);
        }
    }
}

#[test]
fn endpoints_lengths_and_bounds_follow_span_intent() {
    let document = fixture(0);
    let path = &document.toolpaths[0];
    assert_eq!(path.start_pose().unwrap().tip.to_array(), [0.0, 0.0, 4.0]);
    assert_eq!(path.end_pose().unwrap().tip.to_array(), [3.0, 0.0, 4.0]);
    assert_eq!(
        path.end_pose().unwrap().axis.get().to_array(),
        [0.0, 0.6, 0.8]
    );
    assert!(path.spans[0].start_pose().is_none());
    assert!(path.spans[0].end_pose().is_none());
    assert_eq!(path.cutting_length(), 4.0);
    let bounds = path.bounds();
    assert_eq!(bounds.min.to_array(), [0.0, -1.2, 2.4]);
    assert_eq!(bounds.max.to_array(), [3.0, 0.0, 4.0]);

    let document = fixture(1);
    let contour = &document.toolpaths[0];
    let length = (4.0 * TAU).hypot(3.0) + 2.0 * (FRAC_PI_2 + TAU);
    assert!((contour.cutting_length() - length).abs() < 1e-12);
    let bounds = contour.bounds();
    assert_eq!(bounds.min.to_array(), [-2.0, -2.0, 0.0]);
    assert_eq!(bounds.max.to_array(), [2.0, 2.0, 7.0]);

    let document = fixture(4);
    let cycles = &document.toolpaths[0];
    assert_eq!(cycles.cutting_length(), 31.0);
    assert_eq!(cycles.start_pose().unwrap().tip.to_array(), [0.0, 3.0, 4.0]);
    assert_eq!(cycles.end_pose().unwrap().tip.to_array(), [9.0, 0.0, 0.0]);
    let bounds = cycles.bounds();
    assert!((bounds.min.y + 7.2).abs() < 1e-12);
    assert!((bounds.min.z + 9.6).abs() < 1e-12);
    assert_eq!(bounds.max.to_array(), [9.0, 3.0, 4.0]);
}

#[test]
fn geometry_members_follow_geom_serde_and_radius_contract() {
    let document = fixture(1);
    let path = &document.toolpaths[0];
    let Span::ConstantAxis { moves, .. } = &path.spans[3] else {
        panic!("expected contour moves");
    };
    assert_eq!(moves[0].curve.radius(), None);
    assert_eq!(moves[1].curve.radius(), Some(2.0));
    assert_eq!(moves[2].curve.radius(), Some(2.0));

    let mut wire = serde_json::to_value(&moves[2]).unwrap();
    wire["curve"]["arc"]["extra"] = json!(1);
    let error = serde_json::from_value::<chipwise_toolpath::Move>(wire).unwrap_err();
    assert!(
        error.to_string().contains("unknown field `extra`"),
        "{error}"
    );

    let bounds = path.bounds();
    let mut wire = serde_json::to_value(bounds).unwrap();
    wire["extra"] = json!(1);
    let error = serde_json::from_value::<chipwise_geom::Aabb3>(wire).unwrap_err();
    assert!(
        error.to_string().contains("unknown field `extra`"),
        "{error}"
    );
}

#[test]
fn simultaneous_length_uses_arriving_segment_kind() {
    let mut document = fixture(0);
    let path = &mut document.toolpaths[0];
    let Span::Simultaneous { samples, .. } = &mut path.spans[3] else {
        panic!("expected simultaneous span");
    };
    samples[0].kind = MoveKind::Link;
    samples[0].feed = Feed::Rapid;
    samples[1].kind = MoveKind::Cut;
    assert_eq!(path.cutting_length(), 4.0);
    path.validate(&ValidateOptions::default()).unwrap();

    let Span::Simultaneous { samples, .. } = &mut path.spans[3] else {
        panic!("expected simultaneous span");
    };
    samples[0].kind = MoveKind::Cut;
    samples[0].feed = Feed::PerMinute(100.0);
    samples[1].kind = MoveKind::Link;
    samples[1].feed = Feed::Rapid;
    assert_eq!(path.cutting_length(), 3.0);
    path.validate(&ValidateOptions::default()).unwrap();
}

#[test]
fn float_round_trip_preserves_negative_zero_and_an_adjacent_float() {
    let mut document = fixture(0);
    let Span::ConstantAxis { moves, .. } = &mut document.toolpaths[0].spans[1] else {
        panic!("expected constant-axis span");
    };
    let feed = 125.0_f64.next_up();
    moves[0].feed = Feed::PerMinute(feed);
    document.toolpaths[0].spans.insert(
        0,
        Span::Event(chipwise_toolpath::MachineEvent::Dwell { seconds: -0.0 }),
    );

    let json = document.to_json_string().unwrap();
    let decoded = ToolpathDocument::from_json_str(&json).unwrap();
    let Span::Event(chipwise_toolpath::MachineEvent::Dwell { seconds }) =
        &decoded.toolpaths[0].spans[0]
    else {
        panic!("expected a dwell");
    };
    assert_eq!(seconds.to_bits(), (-0.0_f64).to_bits());
    let Span::ConstantAxis { moves, .. } = &decoded.toolpaths[0].spans[2] else {
        panic!("expected constant-axis span");
    };
    let Feed::PerMinute(read_feed) = moves[0].feed else {
        panic!("expected a tip speed");
    };
    assert_eq!(read_feed.to_bits(), feed.to_bits());
}

#[test]
fn header_errors_are_typed_even_with_an_incompatible_payload() {
    assert_eq!(
        ToolpathDocument::from_json_str(r#"{"format":"other","version":1,"toolpaths":[]}"#),
        Err(DocumentError::WrongFormat {
            found: "other".to_owned()
        }),
    );
    assert_eq!(
        ToolpathDocument::from_json_str(r#"{"format":"chipwise-toolpath","version":2,"paths":[]}"#),
        Err(DocumentError::UnsupportedVersion { found: 2 }),
    );
    let document = ToolpathDocument::new(Vec::new());
    assert_eq!(
        document.to_json_string().unwrap(),
        r#"{"format":"chipwise-toolpath","version":1,"toolpaths":[]}"#,
    );
}

#[test]
fn tolerance_use_defaults_missing_stages_and_validates_its_wire_fields() {
    let mut path: Value = serde_json::to_value(&fixture(0).toolpaths[0]).unwrap();
    path["tolerance"] = json!({"used":{"orientation":0.001}});
    let decoded: Toolpath = serde_json::from_value(path.clone()).unwrap();
    assert_eq!(decoded.tolerance.total(), 0.001);
    assert_eq!(
        serde_json::to_value(decoded).unwrap()["tolerance"]["used"]["contact"],
        0.0,
    );
    for (usage, message) in [
        (json!({}), "missing field `used`"),
        (json!({"used": {}, "extra": 0.001}), "unknown field `extra`"),
        (
            json!({"used": {"release": 0.001}}),
            "unknown field `release`",
        ),
        (
            json!({"used": {"contact": -0.001}}),
            "Contact deviation must be finite and non-negative",
        ),
    ] {
        path["tolerance"] = usage;
        let error = serde_json::from_value::<Toolpath>(path.clone()).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn validation_options_use_named_stage_keys() {
    let options = ValidateOptions::default();
    let wire = serde_json::to_value(options).unwrap();
    let typed = serde_json::to_string(&options).unwrap();
    assert!(
        typed.contains(
            r#""budget":{"total":0.01,"shares":{"tessellation":0.003,"contact":0.003,"orientation":0.002,"fitting":0.001,"post":0.001}}"#
        ),
        "{typed}"
    );
    assert_eq!(
        serde_json::from_value::<ValidateOptions>(wire.clone()).unwrap(),
        options
    );
    let mut missing_share = wire.clone();
    missing_share["budget"]["shares"]
        .as_object_mut()
        .unwrap()
        .remove("fitting");
    let error = serde_json::from_value::<ValidateOptions>(missing_share).unwrap_err();
    assert!(
        error.to_string().contains("missing field `fitting`"),
        "{error}"
    );

    for (location, value, message) in [
        (
            "/budget/total",
            json!(-0.01),
            "tolerance total must be finite and positive",
        ),
        (
            "/budget/shares/contact",
            json!(0.0),
            "Contact tolerance share must be finite and positive",
        ),
        (
            "/budget/shares/contact",
            json!(-0.001),
            "Contact tolerance share must be finite and positive",
        ),
        (
            "/budget/shares/contact",
            json!(0.03),
            "exceeding the 0.01 mm total",
        ),
    ] {
        let mut mutated = wire.clone();
        *mutated.pointer_mut(location).unwrap() = value;
        let error = serde_json::from_value::<ValidateOptions>(mutated).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }

    for location in ["/budget", "/budget/shares"] {
        let mut mutated = wire.clone();
        mutated.pointer_mut(location).unwrap()["extra"] = json!(0.001);
        let error = serde_json::from_value::<ValidateOptions>(mutated).unwrap_err();
        assert!(
            error.to_string().contains("unknown field `extra`"),
            "{error}"
        );
    }
}
