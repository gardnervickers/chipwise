use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chipwise_part_insight::{
    Direction, FeatureKind, FitStatus, MouthKind, Options, Report, ThreadBasis, ToolLibrary,
    Verdict, diff, diff_text, report_file, report_text,
};
use serde_json::Value;

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/samples")
}

fn library() -> ToolLibrary {
    ToolLibrary::from_json(include_bytes!("../../../cam/samples/insight/tools.json")).unwrap()
}

fn sample(name: &str) -> Report {
    report_file(
        &samples().join(format!("{name}.step")),
        Some(&library()),
        Options::default(),
    )
    .unwrap()
}

fn bracket() -> &'static Report {
    static BRACKET: OnceLock<Report> = OnceLock::new();
    BRACKET.get_or_init(|| sample("bracket"))
}

fn compare(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!((a - b).abs() <= 0.00101, "{path}: {a} vs {b}");
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (key, value) in b {
                let child = format!("{path}.{key}");
                compare(
                    a.get(key).unwrap_or_else(|| panic!("Missing {child}")),
                    value,
                    &child,
                );
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                compare(a, b, &format!("{path}[{i}]"));
            }
        }
        _ => assert_eq!(actual, expected, "{path}"),
    }
}

fn snapshots(name: &str, report: &Report) {
    let fixture = samples().join("insight").join(format!("{name}.report"));
    let expected = std::fs::read_to_string(format!("{}.json", fixture.display())).unwrap();
    compare(
        &serde_json::to_value(report).unwrap(),
        &serde_json::from_str(&expected).unwrap(),
        name,
    );
    assert_eq!(
        report_text(report),
        std::fs::read_to_string(format!("{}.txt", fixture.display())).unwrap()
    );
    assert_eq!(report.schema_version, 1);
    assert_eq!(report.health.solid_count, 1);
    assert!(report.health.closed && report.health.manifold);
    assert_ne!(report.summary.verdict, Verdict::Blockers);
    assert_eq!(report.health.units.mm_per_step_unit, Some(1.0));
    assert!(report.reachability.unevaluated_face_ids.is_empty());
    assert_eq!(report.reachability.directions.len(), 6);
    assert!(report.reachability.directions.iter().all(|d| {
        (0.0..=100.0).contains(&d.reachable_percent)
            && d.reachable_face_ids
                .iter()
                .all(|id| !d.partially_reachable_face_ids.contains(id))
    }));
    assert!(
        report
            .holes
            .iter()
            .flat_map(|group| &group.positions)
            .all(|position| report.features.iter().any(|f| f.id == position.feature_id))
    );
    assert_eq!(report.features.len(), report.tool_fits.len());
}

#[test]
fn bracket_counterbores_tap_drills_and_slot() {
    let a = bracket();
    assert_eq!(a.health.bbox.size_mm, [120.0, 80.0, 25.0]);
    let cb = a.holes.iter().find(|h| h.diameter_mm == 9.0).unwrap();
    assert_eq!(cb.count, 2);
    assert_eq!(cb.mouth[0].kind, MouthKind::Counterbore);
    assert_eq!((cb.mouth[0].diameter_mm, cb.mouth[0].depth_mm), (15.0, 8.0));
    let tap = a.holes.iter().find(|h| h.diameter_mm == 4.2).unwrap();
    assert_eq!(tap.count, 3);
    assert_eq!(tap.depth_mm, 12.0);
    let guess = tap.thread_guess.as_ref().unwrap();
    assert_eq!(guess.designation, "M5×0.8");
    assert_eq!(guess.basis, ThreadBasis::TapDrillDiameter);
    assert_eq!(guess.pitch_mm, Some(0.8));
    assert_eq!(guess.major_diameter_mm, Some(5.));
    assert_eq!(guess.thread_depth_mm, Some(9.5));
    assert!(
        a.features
            .iter()
            .any(|f| f.kind == FeatureKind::Slot && f.dimensions.width_mm == Some(6.0))
    );
    assert_eq!(a.setup.first.direction, Direction::Top);
    assert!(a.setup.second.is_none());
    snapshots("bracket", a);
}

#[test]
fn bracket_open_slot_has_two_sharp_inside_corners() {
    let a = bracket();
    let sharp: Vec<_> = a
        .corners
        .vertical
        .iter()
        .take_while(|c| c.radius_mm == 0.0)
        .collect();
    assert_eq!(sharp.len(), 2);
    assert_eq!(
        a.corners
            .vertical
            .iter()
            .filter(|c| c.radius_mm == 0.0)
            .count(),
        2
    );
    // The round pocket clips the upper portion of the positive-Y edge at Z19.
    for (corner, (y, z)) in sharp.into_iter().zip([(-6.0, 20.0), (6.0, 17.0)]) {
        assert_eq!(corner.evidence.location.xyz_mm, [-29.0, y, z]);
        assert_eq!(corner.direction, Some(Direction::Top));
        assert_eq!(corner.max_tool_diameter_mm, 0.0);
        assert_eq!(corner.evidence.location.face_ids.len(), 2);
        assert!(
            corner
                .note
                .as_deref()
                .unwrap()
                .contains("No rotating cutter can make it")
        );
    }
    let pocket = a.deepest_pocket.as_ref().unwrap();
    let fit = a
        .tool_fits
        .iter()
        .find(|fit| fit.feature_id == pocket.feature_id)
        .unwrap();
    assert_eq!(fit.status, FitStatus::NeedsReview);
    assert_eq!(fit.best_tool_id.as_deref(), Some("flat-12"));
    assert!(fit.note.contains("flat-12 leaves R6 mm"), "{}", fit.note);
    assert!(fit.note.contains("flat-3, leaves R1.5 mm"), "{}", fit.note);
    assert!(
        a.summary
            .findings
            .iter()
            .any(|line| line.contains("2 sharp inside corners (R0)"))
    );
}

#[test]
fn manifold_deep_pocket_thin_ligament_and_flip() {
    let a = sample("manifold");
    assert_eq!(a.health.bbox.size_mm, [100.0, 70.0, 40.0]);
    let pocket = a.deepest_pocket.as_ref().unwrap();
    assert_eq!(
        (
            pocket.depth_mm,
            pocket.opening_width_mm,
            pocket.depth_to_width
        ),
        (22.0, 40.0, 0.55)
    );
    assert_eq!(pocket.evidence.location.xyz_mm, [-10.0, 0.0, 40.0]);
    assert_eq!(a.corners.vertical[0].radius_mm, 3.0);
    assert!(a.corners.vertical.iter().all(|c| c.radius_mm > 0.0));
    let pocket_fit = a
        .tool_fits
        .iter()
        .find(|f| f.feature_id == pocket.feature_id)
        .unwrap();
    assert_eq!(pocket_fit.best_tool_id.as_deref(), Some("flat-6-long"));
    // The shipped generator places Ø6.8 bores at X=±44 and outside planes at X=±50.
    // Their 2.6 mm ligament governs here. The two pocket walls at X=18 and X=25.5
    // leave 7.5 mm, despite the 2.5 mm comment in the sample description.
    let wall = a.thickness.wall.as_ref().unwrap();
    assert!((wall.value_mm - 2.6).abs() <= 0.025);
    assert!(a.findings.iter().any(|f| f.code == "thin_wall"));
    let tap = a.holes.iter().find(|hole| hole.diameter_mm == 6.8).unwrap();
    assert_eq!(tap.count, 4);
    let guess = tap.thread_guess.as_ref().unwrap();
    assert_eq!(guess.designation, "M8×1.25");
    assert_eq!(guess.basis, ThreadBasis::TapDrillDiameter);
    assert_eq!(guess.pitch_mm, Some(1.25));
    assert_eq!(guess.major_diameter_mm, Some(8.));
    assert_eq!(guess.thread_depth_mm, Some(16.));
    assert_eq!(a.setup.first.direction, Direction::Top);
    assert!(a.setup.flip_needed);
    assert_eq!(
        a.setup.second.as_ref().unwrap().direction,
        Direction::Bottom
    );
    assert!(
        !a.setup
            .second
            .as_ref()
            .unwrap()
            .covers_feature_ids
            .is_empty()
    );
    snapshots("manifold", &a);
}

#[test]
fn mold_freeform_draft_and_floor_fillets() {
    let a = sample("mold");
    assert_eq!(a.health.bbox.size_mm, [110.0, 80.0, 35.0]);
    assert!(a.corners.vertical.iter().all(|c| c.radius_mm > 0.0));
    assert_eq!(a.corners.floor[0].radius_mm, 2.0);
    let boss = a
        .corners
        .floor
        .iter()
        .find(|c| c.evidence.method.contains("boss-base"))
        .unwrap();
    assert_eq!(boss.radius_mm, 2.0);
    assert_eq!(boss.direction, Some(Direction::Top));
    let [x, y, z] = boss.evidence.location.xyz_mm;
    assert!((15.8..18.0).contains(&(x + 28.0).hypot(y)));
    assert!((25.0..26.6).contains(&z));
    let summary = a.summary.findings.join(" ");
    for detail in [
        "filleted dome",
        "spherical recess",
        "8° draft",
        "ball or bull",
        "3D finishing",
        "Ø4 mm ball",
    ] {
        assert!(summary.contains(detail), "Missing {detail} in {summary}");
    }
    assert_eq!(report_text(&a).matches(&a.setup.first.reason).count(), 1);
    assert_eq!(a.deepest_pocket.as_ref().unwrap().depth_mm, 12.0);
    for kind in ["freeform", "spherical", "toroidal", "drafted_pocket"] {
        let feature = a
            .features
            .iter()
            .find(|f| f.kind == FeatureKind::Region3d && f.subtype == kind)
            .unwrap();
        if kind == "drafted_pocket" {
            assert_eq!(feature.dimensions.angle_deg, Some(8.0));
        }
        let tool_fit = a
            .tool_fits
            .iter()
            .find(|fit| fit.feature_id == feature.id)
            .unwrap();
        assert_eq!(tool_fit.status, FitStatus::Fits);
        assert!(
            tool_fit
                .best_tool_id
                .as_deref()
                .unwrap()
                .starts_with("ball-")
        );
    }
    snapshots("mold", &a);
}

#[test]
fn bracket_revision_fingerprints_distinguish_move_resize_and_addition() {
    let new = report_file(
        &samples().join("insight/bracket-revB.step"),
        None,
        Options::default(),
    )
    .unwrap();
    let d = diff(bracket(), &new);
    assert_eq!(d.added.len(), 1);
    assert_eq!(d.added[0].dimensions.diameter_mm, Some(4.5));
    assert!(d.removed.is_empty());
    assert_eq!(d.changed.len(), 2);
    let moved = d.changed.iter().find(|c| c.fields == ["position"]).unwrap();
    assert_eq!(moved.before.evidence.location.xyz_mm, [38.0, 20.0, 15.0]);
    assert_eq!(moved.after.evidence.location.xyz_mm, [38.0, 23.0, 15.0]);
    assert_eq!(
        moved.before.geometry_fingerprint,
        moved.after.geometry_fingerprint
    );
    assert_ne!(
        moved.before.positioned_fingerprint,
        moved.after.positioned_fingerprint
    );
    let resized = d.changed.iter().find(|c| c.fields == ["diameter"]).unwrap();
    assert_eq!(
        (
            resized.before.dimensions.diameter_mm,
            resized.after.dimensions.diameter_mm
        ),
        (Some(6.0), Some(6.4))
    );
    assert_eq!(d.bbox_delta.size_mm, [0.0; 3]);
    assert!((d.volume_delta_mm3.unwrap() - -142.495).abs() <= 0.001);
    compare(
        &serde_json::to_value(&d).unwrap(),
        &serde_json::from_str(include_str!(
            "../../../cam/samples/insight/bracket.diff.json"
        ))
        .unwrap(),
        "diff",
    );
    assert_eq!(
        diff_text(&d),
        include_str!("../../../cam/samples/insight/bracket.diff.txt")
    );
}

#[test]
fn phase_one_default_tool_format_when_present() {
    let path = samples().join("../tools/default-library.json");
    if path.is_file() {
        assert!(
            !ToolLibrary::from_json(&std::fs::read(path).unwrap())
                .unwrap()
                .tools
                .is_empty()
        );
    }
}
