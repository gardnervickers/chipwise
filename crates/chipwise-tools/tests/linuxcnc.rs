use chipwise_tools::{
    export_linuxcnc, import_linuxcnc, import_linuxcnc_with_metadata, BarrelGeometry, BarrelKind,
    Geometry, Holder, HolderRef, Library, SourceFormat, Tool, ToolKind,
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
fn writes_the_derived_barrel_diameter_and_profile_comment() {
    let mut library = Library::new("Circle segment");
    library.tools.push(Tool {
        number: Some(24),
        name: "Finisher".into(),
        kind: ToolKind::BarrelEndmill,
        geometry: Geometry {
            tip_diameter: Some(4.0),
            taper_angle: Some(6.0),
            flute_length: Some(5.0),
            barrel: Some(BarrelGeometry {
                form: BarrelKind::Taper,
                profile_radius: 40.0,
                contact_zone_length: 4.0,
                crown_height: None,
            }),
            ..Geometry::default()
        },
        ..Tool::default()
    });
    let diameter = library.tools[0]
        .geometry
        .barrel_diameters()
        .unwrap()
        .maximum;
    let table = export_linuxcnc(&library).unwrap();
    assert_eq!(
        table,
        format!(
            "T24 P24 D{diameter} ;Finisher conical barrel D{diameter:.4} tip D4.0000 R40.0000 mm\n"
        )
    );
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
fn classifies_real_table_comments() {
    let report = import_linuxcnc(TABLE, None).unwrap();
    let library = &report.library;
    for (kind, expected) in [
        (ToolKind::FlatEndmill, 9),
        (ToolKind::BullnoseEndmill, 4),
        (ToolKind::BallEndmill, 2),
        (ToolKind::FaceMill, 1),
        (ToolKind::Drill, 14),
        (ToolKind::SpotDrill, 2),
        (ToolKind::ThreadMill, 2),
        (ToolKind::Counterbore, 1),
        (ToolKind::Engraver, 1),
        (ToolKind::Reamer, 1),
        (ToolKind::Probe, 1),
        (ToolKind::Other, 51),
    ] {
        assert_eq!(
            library
                .tools
                .iter()
                .filter(|tool| tool.kind == kind)
                .count(),
            expected,
            "{kind:?}"
        );
    }
    for (number, flutes) in [(19, Some(2)), (20, None), (22, Some(3)), (31, Some(1))] {
        let endmill = tool(library, number);
        assert_eq!(endmill.kind, ToolKind::FlatEndmill, "T{number}");
        assert_eq!(endmill.geometry.flutes, flutes, "T{number}");
    }
    for number in [100, 200] {
        assert_eq!(tool(library, number).kind, ToolKind::Other);
    }
}

#[test]
fn reads_fractional_cutter_diameter_when_d_is_missing() {
    for (number, expected) in [
        (13, 3.175),
        (19, 4.7625),
        (20, 0.79375),
        (22, 6.35),
        (25, 3.175),
        (26, 4.7625),
    ] {
        let number_field = format!("T{number}");
        let (fields, comment) = TABLE
            .lines()
            .find(|line| line.split_whitespace().next() == Some(number_field.as_str()))
            .unwrap()
            .split_once(';')
            .unwrap();
        let fields = fields
            .split_whitespace()
            .filter(|field| !field.starts_with('D'))
            .collect::<Vec<_>>()
            .join(" ");
        let report = import_linuxcnc(&format!("{fields};{comment}"), None).unwrap();
        let diameter = tool(&report.library, number).geometry.diameter.unwrap();
        assert!((diameter - expected).abs() < 1e-9, "T{number}");
        assert!(report.issues.iter().any(|issue| {
            issue.field == "geometry.diameter"
                && issue.message.contains("inferred from its comment")
        }));
    }

    let report = import_linuxcnc(
        "T1 P1 D5 ; SpeTool - Carbide 1/32\n\
         T2 P2 D0 ; SpeTool - Carbide 1/32\n\
         T3 P3 ; Carbide end mill with 1/2 LOC\n\
         T4 P4 ; Flat end mill 1/8 shank 1/2 OAL\n\
         T5 P5 ; Flat end mill 1/4 or 3/8\n\
         T6 P6 ; Flat end mill 1-1/4\n\
         T7 P7 ; Flat end mill 1 1/4\n\
         T8 P8 D0 ; Flat end mill 1/4 mm diameter\n\
         T9 P9 D0 ; Flat end mill 1/4 millimetres diameter",
        None,
    )
    .unwrap();
    assert_eq!(tool(&report.library, 1).geometry.diameter, Some(5.0));
    assert_eq!(tool(&report.library, 2).geometry.diameter, Some(0.79375));
    for number in 3..=9 {
        assert_eq!(
            tool(&report.library, number).geometry.diameter,
            None,
            "T{number}"
        );
    }
}

#[test]
fn uses_comment_loc_and_honors_a_supplied_flute_length() {
    let report = import_linuxcnc(TABLE, None).unwrap();
    for (number, length) in [(23, 12.7), (24, 6.35), (25, 12.7), (26, 15.875)] {
        assert_eq!(
            tool(&report.library, number).geometry.flute_length,
            Some(length)
        );
    }
    let enriched = import_linuxcnc_with_metadata(
        TABLE,
        "tools:\n  24:\n    flutes: 2\n  25:\n    flute_length_mm: 12.0\n",
        None,
    )
    .unwrap();
    assert_eq!(
        tool(&enriched.library, 24).geometry.flute_length,
        Some(6.35)
    );
    assert_eq!(
        tool(&enriched.library, 25).geometry.flute_length,
        Some(12.0)
    );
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
