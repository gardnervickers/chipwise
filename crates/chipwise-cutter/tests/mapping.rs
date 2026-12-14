use chipwise_cutter::{Assembly, Cutter, CutterError, CutterShape, SegmentRole};
use chipwise_tools::{
    Geometry, Holder, HolderRef, HolderSegment, Library, Tool, ToolKind, import_default,
    import_fusion,
};

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() <= 1e-9, "{actual} != {expected}");
}

fn tool(kind: ToolKind) -> Tool {
    Tool {
        kind,
        geometry: Geometry {
            diameter: Some(10.0),
            flute_length: Some(12.0),
            shank_diameter: Some(8.0),
            neck_diameter: Some(4.0),
            neck_length: Some(3.0),
            corner_radius: Some(1.0),
            tip_angle: Some(90.0),
            tip_diameter: Some(0.0),
            ..Geometry::default()
        },
        stickout: Some(20.0),
        ..Tool::default()
    }
}

#[test]
fn maps_every_kind_to_the_expected_revolved_envelope() {
    for (kind, expected) in [
        (ToolKind::FlatEndmill, "flat"),
        (ToolKind::BallEndmill, "ball"),
        (ToolKind::BullnoseEndmill, "bull"),
        (ToolKind::SingleFluteEndmill, "flat"),
        (ToolKind::ChamferMill, "chamfer"),
        (ToolKind::FaceMill, "flat"),
        (ToolKind::SpotDrill, "chamfer"),
        (ToolKind::Drill, "drill"),
        (ToolKind::Tap, "flat"),
        (ToolKind::ThreadMill, "flat"),
        (ToolKind::Reamer, "flat"),
        (ToolKind::BoringBar, "flat"),
        (ToolKind::Counterbore, "flat"),
        (ToolKind::Countersink, "chamfer"),
        (ToolKind::Engraver, "chamfer"),
        (ToolKind::SlotMill, "slot"),
        (ToolKind::Dovetail, "dovetail"),
        (ToolKind::Lollipop, "lollipop"),
        (ToolKind::Probe, "probe"),
        (ToolKind::Other, "flat"),
    ] {
        let mut native = tool(kind);
        if kind == ToolKind::Dovetail {
            native.geometry.tip_angle = None;
        }
        let mapped = Cutter::from_tool(&native).unwrap();
        let shape = match mapped.cutter.shape() {
            CutterShape::Flat { .. } => "flat",
            CutterShape::Ball { .. } => "ball",
            CutterShape::Bull { .. } => "bull",
            CutterShape::Drill { .. } => "drill",
            CutterShape::Chamfer { .. } => "chamfer",
            CutterShape::Lollipop { .. } => "lollipop",
            CutterShape::Dovetail { .. } => "dovetail",
            CutterShape::TSlot { .. } => "slot",
            CutterShape::Generic(_) => "probe",
            shape => panic!("Unexpected mapping for {kind:?}: {shape:?}"),
        };
        assert_eq!(shape, expected, "{kind:?}");
        near(mapped.cutter.profile().max_radius(), 5.0);
        if matches!(
            kind,
            ToolKind::Tap
                | ToolKind::ThreadMill
                | ToolKind::BoringBar
                | ToolKind::Reamer
                | ToolKind::Probe
                | ToolKind::Other
        ) {
            assert!(
                mapped.notes.iter().any(|note| note.field == "kind"),
                "{kind:?}"
            );
        }
        if kind == ToolKind::Probe {
            assert_eq!(mapped.cutter.profile().cutting_z_range(), None);
            assert_eq!(mapped.cutter.flute_length(), 0.0);
            assert!(
                mapped
                    .cutter
                    .profile()
                    .segments()
                    .iter()
                    .all(|segment| segment.role() == SegmentRole::NonCutting)
            );
        }
    }
}

#[test]
fn maps_native_angle_and_tip_fields_with_documented_precedence() {
    let mut chamfer = tool(ToolKind::ChamferMill);
    chamfer.geometry.taper_angle = Some(15.0);
    chamfer.geometry.tip_diameter = Some(2.0);
    let mapped = Cutter::from_tool(&chamfer).unwrap();
    assert!(
        matches!(mapped.cutter.shape(), CutterShape::Chamfer { tip_diameter: 2.0, half_angle, .. } if *half_angle == 45_f64.to_radians())
    );
    near(mapped.cutter.profile().radius_at(0.0).unwrap(), 1.0);
    assert!(
        mapped
            .notes
            .iter()
            .any(|note| note.field == "geometry.taper_angle")
    );
    chamfer.geometry.tip_angle = None;
    chamfer.geometry.taper_angle = Some(30.0);
    let mapped = Cutter::from_tool(&chamfer).unwrap();
    assert!(
        matches!(mapped.cutter.shape(), CutterShape::Chamfer { half_angle, .. } if *half_angle == 30_f64.to_radians())
    );
    assert!(
        mapped
            .notes
            .iter()
            .all(|note| note.field != "geometry.taper_angle")
    );

    let mut drill = tool(ToolKind::Drill);
    drill.geometry.tip_angle = None;
    let mapped = Cutter::from_tool(&drill).unwrap();
    assert!(
        matches!(mapped.cutter.shape(), CutterShape::Drill { point_angle, .. } if *point_angle == 118_f64.to_radians())
    );
    assert!(
        mapped
            .notes
            .iter()
            .any(|note| note.field == "geometry.tip_angle")
    );
}

#[test]
fn tapered_endmills_use_explicit_tip_geometry() {
    let angle = 10_f64.to_radians();
    let length = 12.0;
    for kind in [
        ToolKind::FlatEndmill,
        ToolKind::BallEndmill,
        ToolKind::SingleFluteEndmill,
    ] {
        let mut tapered = tool(kind);
        tapered.geometry.taper_angle = Some(10.0);
        tapered.geometry.tip_diameter = Some(4.0);
        tapered.geometry.diameter = None;
        tapered.geometry.shank_diameter = None;
        let mapped = Cutter::from_tool(&tapered).unwrap();
        let profile = mapped.cutter.profile();
        let end_radius = if kind == ToolKind::BallEndmill {
            assert_eq!(
                mapped.cutter.shape(),
                &CutterShape::TaperedBall {
                    ball_diameter: 4.0,
                    half_angle: angle,
                    length,
                }
            );
            near(profile.radius_at(1.0).unwrap(), 3_f64.sqrt());
            let tangent_z = 2.0 * (1.0 - angle.sin());
            near(profile.radius_at(tangent_z).unwrap(), 2.0 * angle.cos());
            2.0 * angle.cos() + (length - tangent_z) * angle.tan()
        } else {
            assert_eq!(
                mapped.cutter.shape(),
                &CutterShape::TaperedFlat {
                    tip_diameter: 4.0,
                    half_angle: angle,
                    length,
                }
            );
            near(profile.radius_at(0.0).unwrap(), 2.0);
            2.0 + length * angle.tan()
        };
        near(profile.radius_at(length).unwrap(), end_radius);
        assert!(mapped.notes.is_empty());
        assert!(Assembly::from_tool(&tapered, None).is_ok());

        tapered.geometry.diameter = Some(2.0 * end_radius + 0.009);
        assert_eq!(Cutter::from_tool(&tapered).unwrap(), mapped);
        tapered.geometry.diameter = Some(2.0 * end_radius + 0.011);
        assert!(matches!(
            Cutter::from_tool(&tapered),
            Err(CutterError::InvalidDimension { field, message })
                if field == "geometry.diameter" && message.contains("geometry.tip_diameter")
        ));
        tapered.geometry.tip_diameter = None;
        assert!(matches!(
            Cutter::from_tool(&tapered),
            Err(CutterError::MissingDimension { field }) if field == "geometry.tip_diameter"
        ));
        tapered.geometry.tip_diameter = Some(4.0);
        tapered.geometry.flute_length = None;
        assert!(matches!(
            Cutter::from_tool(&tapered),
            Err(CutterError::MissingDimension { field }) if field == "geometry.flute_length"
        ));
    }
}

#[test]
fn a_positive_unmodeled_taper_is_reported() {
    let mut bullnose = tool(ToolKind::BullnoseEndmill);
    let untapered = Cutter::from_tool(&bullnose).unwrap();
    bullnose.geometry.taper_angle = Some(0.0);
    assert_eq!(Cutter::from_tool(&bullnose).unwrap(), untapered);
    bullnose.geometry.taper_angle = Some(5.0);
    assert!(
        matches!(Cutter::from_tool(&bullnose), Err(CutterError::InvalidDimension { field, .. }) if field == "geometry.taper_angle")
    );

    for kind in [
        ToolKind::FaceMill,
        ToolKind::Drill,
        ToolKind::SpotDrill,
        ToolKind::Tap,
        ToolKind::ThreadMill,
        ToolKind::Reamer,
        ToolKind::BoringBar,
        ToolKind::Counterbore,
        ToolKind::SlotMill,
        ToolKind::Lollipop,
        ToolKind::Probe,
        ToolKind::Other,
    ] {
        let mut native = tool(kind);
        let untapered = Cutter::from_tool(&native).unwrap();
        assert!(
            untapered
                .notes
                .iter()
                .all(|note| note.field != "geometry.taper_angle")
        );
        native.geometry.taper_angle = Some(0.0);
        assert_eq!(Cutter::from_tool(&native).unwrap(), untapered, "{kind:?}");
        native.geometry.taper_angle = Some(5.0);
        let mapped = Cutter::from_tool(&native).unwrap();
        assert_eq!(mapped.cutter, untapered.cutter, "{kind:?}");
        assert!(
            mapped
                .notes
                .iter()
                .any(|note| note.field == "geometry.taper_angle"),
            "{kind:?}"
        );
    }
}

#[test]
fn named_errors_and_assembly_assumptions_are_visible() {
    let mut other = tool(ToolKind::Other);
    other.geometry.diameter = None;
    assert!(
        matches!(Cutter::from_tool(&other), Err(CutterError::MissingDimension { field }) if field == "geometry.diameter")
    );
    let mut burr = tool(ToolKind::BullnoseEndmill);
    burr.geometry.corner_radius = None;
    assert!(
        matches!(Cutter::from_tool(&burr), Err(CutterError::MissingDimension { field }) if field == "geometry.corner_radius")
    );
    let mut short = tool(ToolKind::BallEndmill);
    short.geometry.flute_length = Some(2.0);
    assert!(
        matches!(Cutter::from_tool(&short), Err(CutterError::InvalidDimension { field, .. }) if field == "geometry.flute_length")
    );

    let mut flat = tool(ToolKind::FlatEndmill);
    flat.stickout = None;
    flat.holder = Some(HolderRef::Id("holder".into()));
    let mut library = Library::new("test");
    assert!(
        matches!(Assembly::from_library_tool(&library, &flat), Err(CutterError::UnresolvedHolder { id }) if id == "holder")
    );
    library.holders.push(Holder {
        id: "holder".into(),
        gauge_length: Some(7.0),
        segments: vec![HolderSegment {
            lower_diameter: 8.0,
            upper_diameter: 12.0,
            height: 7.0,
        }],
        ..Holder::default()
    });
    let estimated = Assembly::from_library_tool(&library, &flat).unwrap();
    assert_eq!(estimated.assembly.stickout(), 15.0);
    assert!(estimated.notes.iter().any(|note| note.field == "stickout"));

    flat.stickout = Some(20.0);
    let holder = library.holder_for(&flat);
    let modeled = Assembly::from_library_tool(&library, &flat)
        .unwrap()
        .assembly;
    near(
        modeled.gauge_length(),
        flat.assembly_gauge_length(holder).unwrap(),
    );
    near(
        modeled.reach(),
        flat.max_reachable_depth(holder, flat.geometry.diameter)
            .unwrap(),
    );
    // Library reach begins at the holder. Compare where the entire cutter
    // and the exposed neck and shank can pass through the opening first.
    for opening in [10.0, 11.0, 12.0, 13.0] {
        near(
            modeled.reach_for_opening(opening).unwrap(),
            flat.max_reachable_depth(holder, Some(opening)).unwrap(),
        );
    }
    near(modeled.reach_for_opening(8.0).unwrap(), 12.0);
}

#[test]
fn maps_every_bundled_default_tool_to_an_assembly() {
    let source = include_str!("../../../cam/tools/default-library.json");
    let records: serde_json::Value = serde_json::from_str(source).unwrap();
    let count = records["tools"].as_array().unwrap().len();
    let library = import_default(source, None).unwrap().library;
    assert!(count > 0);
    assert_eq!(library.tools.len(), count);
    for tool in &library.tools {
        let mapped = Assembly::from_library_tool(&library, tool)
            .unwrap_or_else(|error| panic!("{}: {error}", tool.id));
        assert_eq!(mapped.assembly.profile().z_range().0, 0.0, "{}", tool.id);
    }
}

#[test]
fn maps_fusion_fixture_tools_or_reports_named_missing_dimensions() {
    let fusion = import_fusion(
        include_str!("../../chipwise-tools/tests/fixtures/fusion-shop-library.json"),
        None,
    )
    .unwrap();
    let readback: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/native-face-apply-normalization.json"
    ))
    .unwrap();
    let data = serde_json::json!({"data": [readback["before"]["tool"]]});
    let face = import_fusion(&data.to_string(), None).unwrap();
    for library in [fusion.library, face.library] {
        assert!(!library.tools.is_empty(), "{}", library.name);
        let mut mapped = 0;
        for tool in &library.tools {
            match Cutter::from_tool(tool) {
                Ok(cutter) => {
                    assert_eq!(cutter.cutter.profile().z_range().0, 0.0, "{}", tool.id);
                    mapped += 1;
                }
                Err(
                    CutterError::MissingDimension { field }
                    | CutterError::InvalidDimension { field, .. },
                ) => {
                    assert!(field.starts_with("geometry."), "{} {field}", tool.id);
                }
                Err(error) => panic!("{}: {error}", tool.id),
            }
        }
        assert!(mapped > 0, "{}", library.name);
    }
}
