use std::{env, fs, io, path::Path};

use chipwise_tools::{import_default, HolderRef, SourceFormat, ToolKind};
use serde_json::Value;

#[test]
fn imports_flat_cam_records_and_shares_equal_holder_envelopes() {
    let report = import_default(
        r#"{
            "name": "Test tools",
            "only_use_these": true,
            "tools": [
                {"id":"em3","type":"end_mill","diameter":3,"flute_length":9,"overall_length":50,
                 "stickout":15,"holder_length":35,"holder_diameter":16,"shank_diameter":4,
                 "flutes":2,"tool_material":"carbide"},
                {"id":"bm3","type":"ball_mill","diameter":3,"holder_length":35,"holder_diameter":16},
                {"id":"bull6r1","type":"bull_mill","diameter":6,"corner_radius":1},
                {"id":"chamfer6","type":"chamfer_mill","diameter":6,"angle":90,"tip_diameter":0.5},
                {"id":"drill5","type":"drill","diameter":5,"point_angle":118},
                {"id":"tap-m5","name":"M5 × 0.8 tap","type":"tap","diameter":5,"pitch_mm":0.8},
                {"id":"fm25","type":"face_mill","diameter":25,"material_overrides":{"aluminum":{"value":12}},
                 "facing_limits":{"max_axial_doc_mm":1.5}},
                {"id":"tm3","type":"thread_mill","diameter":3,"tooth_height":0.8,
                 "neck_diameter":2,"neck_length":14,"min_pitch_mm":0.5,"max_pitch_mm":1}
            ]
        }"#,
        Some("cam/tools/default-library.json"),
    ).unwrap();
    assert!(report.issues.is_empty());
    let library = &report.library;
    assert_eq!(library.name, "Test tools");
    let tools = &library.tools;
    assert_eq!(tools[0].kind, ToolKind::FlatEndmill);
    assert_eq!(tools[0].material, "carbide");
    assert_eq!(tools[0].geometry.flute_length, Some(9.0));
    assert_eq!(tools[0].geometry.overall_length, Some(50.0));
    assert_eq!(tools[0].geometry.shank_diameter, Some(4.0));
    assert_eq!(tools[0].geometry.flutes, Some(2));
    assert_eq!(tools[0].stickout, Some(15.0));
    assert_eq!(tools[0].source.format, SourceFormat::Chipwise);
    assert_eq!(
        tools[0].source.file.as_deref(),
        Some("cam/tools/default-library.json")
    );
    assert_eq!(tools[0].source.index, Some(0));
    assert_eq!(tools[1].kind, ToolKind::BallEndmill);
    assert_eq!(tools[1].geometry.corner_radius, Some(1.5));
    assert_eq!(tools[1].stickout, None);
    assert_eq!(tools[0].holder, tools[1].holder);
    assert_eq!(library.holders.len(), 1);
    let holder = library.holder_for(&tools[0]).unwrap();
    assert_eq!(holder.segments[0].lower_diameter, 16.0);
    assert_eq!(holder.segments[0].height, 35.0);
    assert_eq!(tools[2].kind, ToolKind::BullnoseEndmill);
    assert_eq!(tools[2].geometry.corner_radius, Some(1.0));
    assert_eq!(tools[3].geometry.tip_angle, Some(90.0));
    assert_eq!(tools[3].geometry.tip_diameter, Some(0.5));
    assert_eq!(tools[4].geometry.tip_angle, Some(118.0));
    assert_eq!(tools[5].geometry.thread_size.as_deref(), Some("M5"));
    assert_eq!(tools[5].geometry.pitch, Some(0.8));
    let facing = tools[6].cutting_data_overrides.as_ref().unwrap();
    assert_eq!(facing["facing_limits"]["max_axial_doc_mm"], 1.5);
    assert_eq!(facing["material_overrides"]["aluminum"]["value"], 12);
    assert_eq!(tools[7].geometry.neck_diameter, Some(2.0));
    assert_eq!(tools[7].geometry.neck_length, Some(14.0));
    assert_eq!(tools[7].geometry.min_pitch, Some(0.5));
    assert_eq!(tools[7].geometry.max_pitch, Some(1.0));
    assert_eq!(
        tools[7].cutting_data_overrides.as_ref().unwrap()["tooth_height"],
        0.8
    );
}

#[test]
fn accepts_nested_geometry_and_reports_unrecognized_types() {
    let report = import_default(
        r#"{
            "schema_version":1,"units":"mm","name":"Nested",
            "holders":[{"id":"h1","name":"Holder","segments":[{"lower_diameter":20,"upper_diameter":30,"height":15}]}],
            "tools":[
                {"id":"em","kind":"flat_endmill","diameter_mm":1,
                 "geometry":{"diameter":6,"flutes":3},"holder":"h1"},
                {"id":"odd","kind":"laser cutter","geometry":{}}
            ]
        }"#,
        None,
    ).unwrap();
    assert_eq!(report.library.tools[0].geometry.diameter, Some(6.0));
    assert_eq!(
        report.library.tools[0].holder,
        Some(HolderRef::Id("h1".into()))
    );
    assert_eq!(report.library.tools[1].kind, ToolKind::Other);
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.issues[0].tool_id.as_deref(), Some("odd"));
    assert!(import_default(r#"{"units":"inches","tools":[]}"#, None).is_err());
}

#[test]
fn loads_phase_one_file_when_present() {
    let supplied = env::var_os("CHIPWISE_PHASE1_TOOL_LIBRARY");
    let path = supplied.as_deref().map(Path::new).unwrap_or_else(|| {
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../cam/tools/default-library.json"
        ))
    });
    let input = match fs::read_to_string(path) {
        Ok(input) => input,
        Err(error) if supplied.is_none() && error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("could not read {}: {error}", path.display()),
    };
    let source: Value = serde_json::from_str(&input).unwrap();
    let flat = source["tools"].as_array().unwrap();
    let report = import_default(&input, path.to_str()).unwrap();
    assert!(report.issues.is_empty());
    assert!(!flat.is_empty());
    assert_eq!(report.library.tools.len(), flat.len());
    for (tool, original) in report.library.tools.iter().zip(flat) {
        assert_eq!(Some(tool.id.as_str()), original["id"].as_str());
        assert_eq!(tool.geometry.diameter, original["diameter"].as_f64());
        assert_eq!(tool.stickout, original["stickout"].as_f64());
        assert_ne!(tool.kind, ToolKind::Other, "{}", tool.id);
        let holder = report.library.holder_for(tool).unwrap();
        assert_eq!(holder.gauge_length, original["holder_length"].as_f64());
        assert_eq!(
            Some(holder.segments[0].lower_diameter),
            original["holder_diameter"].as_f64()
        );
    }
}

#[test]
fn imports_tapered_endmill_tip_diameter_aliases() {
    let report = import_default(r#"{"tools":[
        {"id":"flat","type":"end_mill","tip_diameter":2,"taper_angle":5,"flute_length":10},
        {"id":"ball","type":"ball_mill","geometry":{"tip_diameter_mm":2,"taper_angle_deg":5,"flute_length_mm":10}}
    ]}"#, None).unwrap();
    assert!(report.issues.is_empty());
    for tool in &report.library.tools {
        assert_eq!(tool.geometry.tip_diameter, Some(2.0));
        assert_eq!(tool.geometry.taper_angle, Some(5.0));
        assert!(tool.geometry.diameter.is_none());
        assert!(tool.max_cutting_diameter().unwrap() > 2.0);
    }
    assert_eq!(report.library.tools[1].geometry.corner_radius, Some(1.0));
}
