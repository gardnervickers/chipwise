use chipwise_tools::{export_fusion, import_fusion, Coolant, Library, SourceFormat, ToolKind};
use serde_json::json;

const SHOP_LIBRARY: &str = include_str!("fixtures/fusion-shop-library.json");
const FACE_TOOL_READBACK: &str =
    include_str!("../../../tests/fixtures/native-face-apply-normalization.json");

fn close(actual: Option<f64>, expected: f64) {
    let actual = actual.expect("missing dimension");
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

#[test]
fn imports_metric_and_inch_tools_with_shared_holders() {
    let report = import_fusion(SHOP_LIBRARY, Some("shop.json")).unwrap();
    let library = &report.library;
    assert_eq!(library.name, "Sample shop tool library");
    assert_eq!(library.tools.len(), 6);
    assert_eq!(library.holders.len(), 1);

    let endmill = &library.tools[0];
    assert_eq!(endmill.source.format, SourceFormat::Fusion);
    assert_eq!(endmill.source.file.as_deref(), Some("shop.json"));
    assert_eq!(endmill.source.index, Some(0));
    assert_eq!(endmill.number, Some(22));
    assert_eq!(endmill.kind, ToolKind::FlatEndmill);
    assert_eq!(endmill.coating.as_deref(), Some("ZrN"));
    assert_eq!(endmill.geometry.flutes, Some(3));
    close(endmill.geometry.neck_diameter, 5.7);
    close(endmill.geometry.neck_length, 4.0);
    close(endmill.geometry.helix_angle, 35.0);
    close(endmill.gauge_length, 53.0);
    close(endmill.stickout, 24.0);
    assert!(!endmill.stickout_is_estimate);

    let drill = &library.tools[1];
    assert_eq!(drill.kind, ToolKind::Drill);
    close(drill.geometry.diameter, 6.35);
    close(drill.geometry.flute_length, 44.45);
    close(drill.geometry.overall_length, 88.9);
    close(drill.geometry.tip_angle, 118.0);
    assert!(drill.geometry.helix_angle.is_none());
    close(drill.gauge_length, 79.8);
    close(drill.stickout, 50.8);
    assert!(!drill.stickout_is_estimate);
    let holder = library.holder_for(drill).unwrap();
    assert_eq!(holder.id, library.holder_for(endmill).unwrap().id);
    assert_eq!(holder.spindle_taper.as_deref(), Some("BT30"));
    close(holder.gauge_length, 29.0);
    close(Some(holder.segments[0].lower_diameter), 25.0);
    close(Some(holder.segments[0].upper_diameter), 30.0);
    close(Some(holder.segments[0].height), 5.0);

    let tap = &library.tools[2];
    assert_eq!(tap.kind, ToolKind::Tap);
    assert_eq!(tap.material, "hss");
    assert_eq!(tap.geometry.thread_size.as_deref(), Some("M6"));
    close(tap.geometry.pitch, 1.0);
    close(tap.stickout, 35.0);
    assert!(tap.stickout_is_estimate);
    assert!(report
        .issues
        .iter()
        .any(|issue| { issue.tool_id.as_deref() == Some(&tap.id) && issue.field == "stickout" }));

    let chamfer = &library.tools[3];
    assert_eq!(chamfer.kind, ToolKind::ChamferMill);
    close(chamfer.geometry.tip_diameter, 0.5);
    close(chamfer.geometry.taper_angle, 45.0);
    close(chamfer.geometry.tip_angle, 90.0);

    let face = &library.tools[4];
    assert_eq!(face.kind, ToolKind::FaceMill);
    assert!(face.geometry.pitch.is_none());
    assert!(face.geometry.tip_angle.is_none());
    close(face.geometry.taper_angle, 11.0);
    let unsupported = &library.tools[5];
    assert_eq!(unsupported.kind, ToolKind::Other);
    assert!(unsupported.geometry.diameter.is_none());
    assert!(report.issues.iter().any(|issue| {
        issue.tool_id.as_deref() == Some(&unsupported.id)
            && issue.field == "kind"
            && issue.message.contains("waterjet")
    }));
}

#[test]
fn round_trips_model_through_native_json_and_fusion() {
    let initial = import_fusion(SHOP_LIBRARY, None).unwrap().library;
    let native = serde_json::to_string(&initial).unwrap();
    let library: Library = serde_json::from_str(&native).unwrap();
    let exported = export_fusion(&library).unwrap();
    assert_eq!(exported["data"][1]["unit"], "inches");
    close(exported["data"][1]["geometry"]["DC"].as_f64(), 0.25);
    close(exported["data"][1]["geometry"]["SIG"].as_f64(), 118.0);
    assert_eq!(exported["data"][2]["type"], "tap left hand");
    assert_eq!(exported["data"][3]["type"], "engrave/chamfer mill");
    assert_eq!(exported["data"][5]["type"], "waterjet");
    let original: serde_json::Value = serde_json::from_str(SHOP_LIBRARY).unwrap();
    assert_eq!(
        exported["data"][1]["start-values"],
        original["data"][1]["start-values"]
    );

    let round_trip = import_fusion(&exported.to_string(), None).unwrap().library;
    assert_eq!(round_trip.name, initial.name);
    assert_eq!(round_trip.tools.len(), initial.tools.len());
    for (a, b) in initial.tools.iter().zip(&round_trip.tools) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.kind, b.kind);
        assert_eq!(a.number, b.number);
        assert_eq!(a.name, b.name);
        assert_eq!(a.vendor, b.vendor);
        assert_eq!(a.product_id, b.product_id);
        assert_eq!(a.material, b.material);
        assert_eq!(a.coating, b.coating);
        for (a, b) in [
            (a.geometry.diameter, b.geometry.diameter),
            (a.geometry.flute_length, b.geometry.flute_length),
            (a.geometry.overall_length, b.geometry.overall_length),
            (a.geometry.shank_diameter, b.geometry.shank_diameter),
            (a.geometry.neck_diameter, b.geometry.neck_diameter),
            (a.geometry.neck_length, b.geometry.neck_length),
            (a.geometry.corner_radius, b.geometry.corner_radius),
            (a.geometry.tip_angle, b.geometry.tip_angle),
            (a.geometry.taper_angle, b.geometry.taper_angle),
            (a.geometry.tip_diameter, b.geometry.tip_diameter),
            (a.geometry.helix_angle, b.geometry.helix_angle),
            (a.geometry.pitch, b.geometry.pitch),
            (a.gauge_length, b.gauge_length),
            (a.stickout, b.stickout),
        ] {
            match a {
                Some(expected) => close(b, expected),
                None => assert!(b.is_none()),
            }
        }
        assert_eq!(a.geometry.flutes, b.geometry.flutes);
        assert_eq!(a.geometry.thread_size, b.geometry.thread_size);
        assert_eq!(a.stickout_is_estimate, b.stickout_is_estimate);
        assert_eq!(a.cutting_data_overrides, b.cutting_data_overrides);
    }
    assert_eq!(round_trip.holders.len(), 1);
    assert_eq!(round_trip.holders[0].id, initial.holders[0].id);
    close(round_trip.holders[0].gauge_length, 29.0);
}

#[test]
fn round_trips_native_coolant_spindle_limit_and_overrides() {
    let mut library = import_fusion(SHOP_LIBRARY, None).unwrap().library;
    let tool = &mut library.tools[0];
    tool.coolant_capabilities = vec![Coolant::Flood, Coolant::Air, Coolant::ThroughSpindle];
    tool.max_rpm = Some(18_000.0);
    tool.notes = "Use the short collet nut.".into();
    tool.cutting_data_overrides = Some(json!({"aluminum": {"max_doc_mm": 7.0}}));
    tool.geometry.min_pitch = Some(0.5);
    tool.geometry.max_pitch = Some(1.0);

    let exported = export_fusion(&library).unwrap();
    let round_trip = import_fusion(&exported.to_string(), None).unwrap().library;
    let expected = &library.tools[0];
    let tool = &round_trip.tools[0];
    assert_eq!(tool.coolant_capabilities, expected.coolant_capabilities);
    assert_eq!(tool.max_rpm, expected.max_rpm);
    assert_eq!(tool.notes, expected.notes);
    assert_eq!(tool.cutting_data_overrides, expected.cutting_data_overrides);
    assert_eq!(tool.geometry.min_pitch, expected.geometry.min_pitch);
    assert_eq!(tool.geometry.max_pitch, expected.geometry.max_pitch);
}

#[test]
fn fusion_variants_and_explicit_metric_aliases() {
    let records = json!({
        "data": [
            {"type": "flat end mill", "geometry": {"NOF": 1}},
            {"type": "flat end mill", "geometry": {"NOF": 1, "RE": 0.3}},
            {"type": "thread mill", "unit": "inches", "geometry": {
                "DC": 0.25, "diameter_mm": 7.0, "TP": 0.0625
            }},
            {"type": "center drill", "geometry": {"SIG": 60}},
            {"type": "reamer"},
            {"type": "probe"}
        ]
    });
    let library = import_fusion(&records.to_string(), None).unwrap().library;
    let kinds: Vec<_> = library.tools.iter().map(|tool| tool.kind).collect();
    assert_eq!(
        kinds,
        [
            ToolKind::SingleFluteEndmill,
            ToolKind::BullnoseEndmill,
            ToolKind::ThreadMill,
            ToolKind::Other,
            ToolKind::Reamer,
            ToolKind::Probe,
        ]
    );
    close(library.tools[2].geometry.diameter, 7.0);
    close(library.tools[2].geometry.pitch, 1.5875);
    assert!(library.tools[3].geometry.tip_angle.is_none());
}

#[test]
fn reads_live_fusion_face_mill_fixture() {
    let readback: serde_json::Value = serde_json::from_str(FACE_TOOL_READBACK).unwrap();
    let data = json!({"data": [readback["before"]["tool"].clone()]});
    let library = import_fusion(&data.to_string(), None).unwrap().library;
    let tool = &library.tools[0];
    assert_eq!(tool.kind, ToolKind::FaceMill);
    assert_eq!(tool.number, Some(14));
    close(tool.geometry.diameter, 50.0);
    close(tool.stickout, 48.0);
    close(tool.gauge_length, 77.0);
    assert!(!tool.stickout_is_estimate);
    assert_eq!(library.holder_for(tool).unwrap().segments.len(), 8);
    let round_trip = export_fusion(&library).unwrap();
    assert_eq!(
        round_trip["data"][0]["start-values"],
        readback["before"]["tool"]["start-values"]
    );
}

#[test]
fn round_trips_fusion_tapered_flat_and_ball_geometry() {
    // Dimensions and subtype spelling from Fusion's bundled milling tools.
    let input = json!({"data":[
        {"guid":"flat","type":"tapered mill","tapered-type":"tapered_bull_nose",
         "unit":"millimeters","geometry":{"DC":6,"TA":2,"RE":0,"LCF":28}},
        {"guid":"ball","type":"tapered mill","tapered-type":"tapered_ball",
         "unit":"inches","geometry":{"DC":0.15607,"TA":10,"RE":0.093,"LCF":0.444,
         "tip-diameter":-0.02993}}
    ]});
    let imported = import_fusion(&input.to_string(), None).unwrap();
    assert!(imported.issues.is_empty(), "{:?}", imported.issues);
    let mut library = imported.library;
    let flat = &library.tools[0];
    assert_eq!(flat.kind, ToolKind::FlatEndmill);
    close(flat.geometry.tip_diameter, 6.0);
    close(
        flat.geometry.diameter,
        6.0 + 56.0 * 2_f64.to_radians().tan(),
    );
    let ball = &library.tools[1];
    assert_eq!(ball.kind, ToolKind::BallEndmill);
    let angle = 10_f64.to_radians();
    let ball_dc = 0.186 * angle.cos() / (1.0 + angle.sin());
    close(ball.geometry.tip_diameter, 0.186 * 25.4);
    close(
        ball.geometry.diameter,
        (ball_dc + 2.0 * 0.444 * angle.tan()) * 25.4,
    );

    let defined = library.tools.clone();
    for tool in &mut library.tools {
        tool.geometry.diameter = None;
    }
    let exported = export_fusion(&library).unwrap();
    for (index, (subtype, dc, radius)) in [
        ("tapered_bull_nose", 6.0, 0.0),
        ("tapered_ball", ball_dc, 0.093),
    ]
    .into_iter()
    .enumerate()
    {
        let record = &exported["data"][index];
        assert_eq!(record["type"], "tapered mill");
        assert_eq!(record["tapered-type"], subtype);
        close(record["geometry"]["DC"].as_f64(), dc);
        close(record["geometry"]["RE"].as_f64(), radius);
        assert!(record["geometry"].get("tip-diameter").is_none());
    }
    let reimported = import_fusion(&exported.to_string(), None).unwrap();
    assert!(reimported.issues.is_empty());
    for (original, round_tripped) in defined.iter().zip(reimported.library.tools) {
        assert_eq!(round_tripped.kind, original.kind);
        close(
            round_tripped.geometry.diameter,
            original.geometry.diameter.unwrap(),
        );
        close(
            round_tripped.geometry.tip_diameter,
            original.geometry.tip_diameter.unwrap(),
        );
        close(
            round_tripped.geometry.flute_length,
            original.geometry.flute_length.unwrap(),
        );
        close(
            round_tripped.geometry.taper_angle,
            original.geometry.taper_angle.unwrap(),
        );
    }
}

#[test]
fn sparse_fusion_tapered_mills_report_tip_reconstruction() {
    let input = json!({"data":[
        {"guid":"flat","type":"tapered mill","geometry":{"DC":2,"TA":5}},
        {"guid":"ball","type":"tapered mill","tapered-type":"tapered_ball",
         "geometry":{"DC":2,"TA":5}}
    ]});
    let report = import_fusion(&input.to_string(), None).unwrap();
    let angle = 5_f64.to_radians();
    for (tool, (kind, tip)) in report.library.tools.iter().zip([
        (ToolKind::FlatEndmill, 2.0),
        (
            ToolKind::BallEndmill,
            2.0 * (1.0 + angle.sin()) / angle.cos(),
        ),
    ]) {
        assert_eq!(tool.kind, kind);
        close(tool.geometry.tip_diameter, tip);
        assert!(tool.geometry.diameter.is_none());
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.tool_id.as_deref() == Some(&tool.id)
                && issue.field == "geometry.tip_diameter"
                && issue.severity == chipwise_tools::Severity::Warning));
    }
}
