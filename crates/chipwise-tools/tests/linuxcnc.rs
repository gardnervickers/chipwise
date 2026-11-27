use chipwise_tools::{
    export_linuxcnc, import_linuxcnc, import_linuxcnc_with_metadata, Geometry, Holder, HolderRef,
    Library, SourceFormat, Tool, ToolKind,
};

const TABLE: &str = include_str!("../../../tests/fixtures/mill-config/tool.tbl");
const METADATA: &str =
    include_str!("../../../tests/fixtures/mill-config/mymill_feeds/data/tool_table_tools.yaml");

fn tool(library: &Library, number: u32) -> &Tool {
    library
        .tools
        .iter()
        .find(|tool| tool.number == Some(number))
        .unwrap()
}

#[test]
fn reads_real_table_and_number_indexed_yaml() {
    let report = import_linuxcnc(TABLE, Some("tool.tbl")).unwrap();
    assert_eq!(report.library.tools.len(), 89);
    let ball = tool(&report.library, 12);
    assert_eq!(ball.name, "2Fl 1/4in Ball End Mill (Purple)");
    assert_eq!(ball.kind, ToolKind::BallEndmill);
    assert_eq!(ball.geometry.diameter, Some(6.35));
    assert_eq!(ball.geometry.corner_radius, Some(3.175));
    assert_eq!(ball.geometry.flutes, Some(2));
    assert_eq!(ball.gauge_length, Some(89.064367));
    assert_eq!(ball.stickout, None);
    assert_eq!(ball.source.format, SourceFormat::Linuxcnc);
    assert_eq!(ball.source.file.as_deref(), Some("tool.tbl"));
    assert_eq!(ball.source.index, Some(12));
    assert_eq!(tool(&report.library, 16).kind, ToolKind::SpotDrill);
    assert_eq!(tool(&report.library, 47).kind, ToolKind::Counterbore);
    assert_eq!(tool(&report.library, 99).kind, ToolKind::Probe);
    assert_eq!(tool(&report.library, 110).kind, ToolKind::ThreadMill);
    assert_eq!(tool(&report.library, 200).geometry.diameter, None);
    assert!(report
        .issues
        .iter()
        .any(|issue| { issue.tool_id.as_deref() == Some("t200") && issue.field == "kind" }));

    let enriched = import_linuxcnc_with_metadata(TABLE, METADATA, Some("tool.tbl")).unwrap();
    let ball = tool(&enriched.library, 12);
    assert_eq!(ball.stickout, Some(22.0));
    assert_eq!(ball.geometry.flute_length, Some(12.7));
    assert_eq!(ball.geometry.helix_angle, Some(30.0));
    assert_eq!(ball.material, "carbide");
    let face = tool(&enriched.library, 14);
    assert_eq!(face.name, "Face Mill");
    assert_eq!(face.geometry.flutes, Some(4));
    let spot = tool(&enriched.library, 16);
    assert!(spot
        .cutting_data_overrides
        .as_ref()
        .unwrap()
        .pointer("/material_overrides/a36_hot_rolled/chipload_mm/min")
        .is_some());
    let engraving = tool(&enriched.library, 21);
    assert_eq!(engraving.kind, ToolKind::ChamferMill);
    assert_eq!(engraving.geometry.diameter, None);
}

#[test]
fn imports_unordered_fields_and_exports_the_metric_projection() {
    let report = import_linuxcnc(
        "P5 Z+65.2 D+6 T2 X-1.0 ; 6mm 3FL EM\n\
         T3 P7 Z-0.5 D3.175 ; Probe\n\
         T4 P4 Z0 D0 ; Spare tool",
        None,
    )
    .unwrap();
    let mill = tool(&report.library, 2);
    assert_eq!(mill.kind, ToolKind::FlatEndmill);
    assert_eq!(mill.geometry.flutes, Some(3));
    assert_eq!(mill.gauge_length, Some(65.2));
    assert_eq!(tool(&report.library, 3).gauge_length, None);
    assert_eq!(tool(&report.library, 4).gauge_length, None);
    let exported = export_linuxcnc(&report.library).unwrap();
    assert_eq!(
        exported,
        "T2 P2 D6 Z65.2 ;6mm 3FL EM\nT3 P3 D3.175 ;Probe\nT4 P4 ;Spare tool\n"
    );
    let restored = import_linuxcnc(&exported, None).unwrap();
    assert_eq!(restored.library.tools, report.library.tools);
}

#[test]
fn malformed_fields_identify_the_table_line() {
    let error = import_linuxcnc("; header\nT2 P1 DNaN ; drill", None).unwrap_err();
    assert!(error.to_string().contains("line 2"));
    assert!(error.to_string().contains("DNaN"));
    assert!(import_linuxcnc("T1 D1 ; Pocket omitted", None).is_err());
    assert!(import_linuxcnc("T2 P2 T3 ; Duplicate field", None).is_err());
}

#[test]
fn export_rejects_ambiguous_numbers_and_keeps_each_tool_on_one_line() {
    let mut library = Library::new("Test");
    library.tools.push(Tool {
        id: "tool".into(),
        name: "Mill\nT99 P99".into(),
        geometry: Geometry {
            diameter: Some(6.0),
            ..Geometry::default()
        },
        ..Tool::default()
    });
    assert!(export_linuxcnc(&library).is_err());
    library.tools[0].number = Some(1);
    let table = export_linuxcnc(&library).unwrap();
    assert_eq!(table, "T1 P1 D6 ;Mill T99 P99\n");
    library.tools.push(library.tools[0].clone());
    assert!(export_linuxcnc(&library).is_err());
}

#[test]
fn derives_z_from_the_holder_gauge_and_measured_stickout() {
    let mut library = Library::new("Gauge length");
    library.holders.push(Holder {
        id: "h1".into(),
        gauge_length: Some(35.0),
        ..Holder::default()
    });
    library.tools.push(Tool {
        number: Some(1),
        name: "Mill".into(),
        holder: Some(HolderRef::Id("h1".into())),
        stickout: Some(15.0),
        ..Tool::default()
    });
    assert_eq!(export_linuxcnc(&library).unwrap(), "T1 P1 Z50 ;Mill\n");
    library.tools[0].stickout_is_estimate = true;
    assert_eq!(export_linuxcnc(&library).unwrap(), "T1 P1 ;Mill\n");
}
