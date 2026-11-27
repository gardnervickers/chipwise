use chipwise_tools::{
    import_chipwise, validate, Geometry, Holder, HolderRef, HolderSegment, Library, Severity, Tool,
    ToolKind,
};

fn tool(id: &str, kind: ToolKind) -> Tool {
    Tool {
        id: id.into(),
        name: kind.label().into(),
        kind,
        material: "carbide".into(),
        geometry: Geometry {
            diameter: Some(6.0),
            ..Geometry::default()
        },
        ..Tool::default()
    }
}

#[test]
fn validation_reports_geometry_identity_thread_and_holder_problems() {
    let mut library = Library::new("Fixture");
    let mut drill = tool("duplicate", ToolKind::Drill);
    drill.geometry.diameter = Some(-6.0);
    drill.geometry.flute_length = Some(0.0);
    drill.geometry.neck_diameter = Some(5.0);
    drill.geometry.shank_diameter = Some(4.0);
    drill.number = Some(6);
    let mut tap = tool("duplicate", ToolKind::Tap);
    tap.number = Some(6);
    tap.holder = Some(HolderRef::Id("bad-holder".into()));
    let mut ball = tool("ball", ToolKind::BallEndmill);
    ball.geometry.corner_radius = Some(4.0);
    let mut spot = tool("spot", ToolKind::SpotDrill);
    spot.geometry.tip_angle = Some(220.0);
    spot.holder = Some(HolderRef::Id("missing-holder".into()));
    library.tools = vec![drill, tap, ball, spot];
    library.holders.push(Holder {
        id: "bad-holder".into(),
        name: "Bad holder".into(),
        segments: vec![HolderSegment {
            lower_diameter: 0.0,
            upper_diameter: -1.0,
            height: 0.0,
        }],
        ..Holder::default()
    });

    let issues = validate(&library);
    for (id, field, severity) in [
        (Some("duplicate"), "geometry.diameter", Severity::Error),
        (Some("duplicate"), "geometry.flute_length", Severity::Error),
        (Some("duplicate"), "geometry.neck_diameter", Severity::Error),
        (Some("duplicate"), "id", Severity::Error),
        (Some("duplicate"), "number", Severity::Error),
        (Some("duplicate"), "geometry.tip_angle", Severity::Warning),
        (Some("duplicate"), "geometry.pitch", Severity::Error),
        (Some("duplicate"), "geometry.thread_size", Severity::Error),
        (Some("duplicate"), "holder", Severity::Warning),
        (Some("ball"), "geometry.corner_radius", Severity::Error),
        (Some("ball"), "geometry.corner_radius", Severity::Warning),
        (Some("spot"), "geometry.tip_angle", Severity::Error),
        (Some("spot"), "holder", Severity::Error),
        (None, "holders[0].segments[0].height", Severity::Error),
        (
            None,
            "holders[0].segments[0].lower_diameter",
            Severity::Error,
        ),
        (
            None,
            "holders[0].segments[0].upper_diameter",
            Severity::Error,
        ),
    ] {
        assert!(
            issues.iter().any(|issue| issue.tool_id.as_deref() == id
                && issue.field == field
                && issue.severity == severity
                && !issue.message.is_empty()
                && !issue.fix_hint.is_empty()),
            "Missing {severity:?} for {id:?}/{field}: {issues:#?}"
        );
    }
}

#[test]
fn short_stickout_is_valid_and_sets_effective_length() {
    let mut tool = tool("em6", ToolKind::FlatEndmill);
    tool.geometry.flute_length = Some(18.0);
    tool.stickout = Some(12.0);
    let holder = Holder {
        id: "er20".into(),
        name: "ER20".into(),
        gauge_length: Some(30.0),
        spindle_taper: None,
        segments: vec![
            HolderSegment {
                lower_diameter: 12.0,
                upper_diameter: 22.0,
                height: 10.0,
            },
            HolderSegment {
                lower_diameter: 24.0,
                upper_diameter: 24.0,
                height: 20.0,
            },
        ],
    };
    tool.holder = Some(HolderRef::Id(holder.id.clone()));
    assert_eq!(tool.effective_cutting_length(), Some(12.0));
    assert_eq!(tool.assembly_gauge_length(Some(&holder)), Some(42.0));
    assert_eq!(
        tool.max_reachable_depth(Some(&holder), Some(17.0)),
        Some(17.0)
    );
    assert_eq!(
        tool.max_reachable_depth(Some(&holder), Some(23.0)),
        Some(22.0)
    );
    assert_eq!(tool.max_reachable_depth(Some(&holder), None), Some(12.0));
    assert_eq!(
        holder.envelope(),
        vec![(0.0, 6.0), (10.0, 11.0), (10.0, 12.0), (30.0, 12.0)]
    );

    let mut library = Library::new("Fixture");
    library.tools.push(tool);
    library.holders.push(holder);
    assert!(validate(&library).is_empty());
    let report = import_chipwise(&serde_json::to_string(&library).unwrap()).unwrap();
    assert!(report.issues.is_empty());
    assert_eq!(report.library, library);
}

#[test]
fn duplicate_holder_reference_and_invalid_library_version_are_errors() {
    let mut library = Library::new("Fixture");
    library.schema_version = 999;
    let mut tool = tool("em6", ToolKind::FlatEndmill);
    tool.holder = Some(HolderRef::Id("holder".into()));
    library.tools.push(tool);
    let holder = Holder {
        id: "holder".into(),
        name: "Holder".into(),
        ..Holder::default()
    };
    library.holders = vec![holder.clone(), holder];
    let issues = validate(&library);
    for field in ["schema_version", "holders[1].id", "holder"] {
        assert!(issues
            .iter()
            .any(|issue| issue.field == field && issue.severity == Severity::Error));
    }
}

#[test]
fn an_explicit_invalid_drill_point_is_an_error_in_native_and_fusion() {
    let mut library = Library::new("Native");
    let mut drill = tool("drill", ToolKind::Drill);
    drill.geometry.tip_angle = Some(0.0);
    library.tools.push(drill);
    let native = import_chipwise(&serde_json::to_string(&library).unwrap()).unwrap();
    let fusion = chipwise_tools::import_fusion(
        r#"{"data":[{"type":"drill","description":"Drill","geometry":{"DC":6,"SIG":0}}]}"#,
        None,
    )
    .unwrap();
    assert_eq!(fusion.library.tools[0].geometry.tip_angle, Some(0.0));
    let malformed_fusion = chipwise_tools::import_fusion(
        r#"{"data":[{"type":"drill","description":"Drill","geometry":{"DC":6,"SIG":"invalid"}}]}"#,
        None,
    )
    .unwrap();
    for issues in [
        native.issues,
        validate(&fusion.library),
        malformed_fusion.issues,
    ] {
        assert!(issues
            .iter()
            .any(|issue| issue.field == "geometry.tip_angle" && issue.severity == Severity::Error));
    }
}
