use chipwise_tools::{
    candidates, FeatureQuery, Geometry, Holder, HolderRef, HolderSegment, Library, Machine,
    QueryReport, Tool, ToolKind,
};
use serde_json::{json, Value};

fn tool(id: &str, kind: ToolKind, diameter: f64, stickout: f64) -> Tool {
    Tool {
        id: id.to_owned(),
        name: id.to_owned(),
        kind,
        material: "carbide".to_owned(),
        geometry: Geometry {
            diameter: Some(diameter),
            shank_diameter: Some(diameter),
            flute_length: Some(22.0),
            ..Geometry::default()
        },
        stickout: Some(stickout),
        ..Tool::default()
    }
}

fn query(tools: Vec<Tool>, feature: Value, machine: Option<&Machine>) -> QueryReport {
    let mut library = Library::new("Test tools");
    library.tools = tools;
    let feature: FeatureQuery = serde_json::from_value(feature).unwrap();
    candidates(&library, &feature, machine)
}

fn ids(report: &QueryReport) -> Vec<&str> {
    report
        .candidates
        .iter()
        .map(|item| item.tool_id.as_str())
        .collect()
}

#[test]
fn hole_checks_diameter_and_through_point_projection() {
    let mut close = tool("close", ToolKind::Drill, 6.02, 26.0);
    close.geometry.tip_angle = Some(118.0);
    let mut short = close.clone();
    short.id = "short".into();
    short.stickout = Some(11.0);
    let mut wide = close.clone();
    wide.id = "wide".into();
    wide.geometry.diameter = Some(6.1);

    let report = query(
        vec![close.clone(), short.clone(), wide],
        json!({"kind":"hole","diameter":6,"depth":10,"through":true}),
        None,
    );
    assert_eq!(ids(&report), ["close"]);
    assert!(report.candidates[0].limits.required_depth > 12.0);
    assert!(report.rejections[0].reasons[0].contains("reaches"));
    assert!(report.rejections[1].reasons[0].contains("diameter"));

    let blind = query(
        vec![short],
        json!({"kind":"hole","diameter":6,"depth":10,"through":false}),
        None,
    );
    assert_eq!(ids(&blind), ["short"]);
}

#[test]
fn threaded_hole_checks_nominal_size_pitch_and_thread_mill_relief() {
    let mut tap = tool("tap", ToolKind::Tap, 6.0, 24.0);
    tap.geometry.pitch = Some(1.0);
    tap.geometry.thread_size = Some("M6".into());
    let mut wrong_pitch = tap.clone();
    wrong_pitch.id = "fine".into();
    wrong_pitch.geometry.pitch = Some(0.75);
    let mut wrong_size = tap.clone();
    wrong_size.id = "wrong-size".into();
    wrong_size.geometry.thread_size = Some("1/4-20".into());
    let mut thread_mill = tool("single-form", ToolKind::ThreadMill, 3.0, 20.0);
    thread_mill.geometry.flute_length = Some(1.0);
    thread_mill.geometry.neck_diameter = Some(2.2);
    thread_mill.geometry.neck_length = Some(14.0);
    thread_mill.geometry.shank_diameter = Some(6.0);
    thread_mill.geometry.min_pitch = Some(0.5);
    thread_mill.geometry.max_pitch = Some(1.0);
    let mut short_neck = thread_mill.clone();
    short_neck.id = "short-neck".into();
    short_neck.geometry.neck_length = Some(5.0);

    let report = query(
        vec![tap, wrong_pitch, wrong_size, thread_mill, short_neck],
        json!({"kind":"hole","diameter":6,"depth":12,"through":false,"thread":{"size":"m6","pitch":1}}),
        None,
    );
    assert_eq!(ids(&report), ["tap", "single-form"]);
    assert!(report.rejections[0].reasons[0].contains("pitch"));
    assert!(report.rejections[1].reasons[0].contains("size"));
    assert!(report.rejections[2].reasons[0].contains("shank"));
}

#[test]
fn pocket_constrains_corner_size_and_ranks_stiffer_tools() {
    let report = query(
        vec![
            tool("small", ToolKind::FlatEndmill, 4.0, 21.0),
            tool("rigid", ToolKind::FlatEndmill, 6.0, 22.0),
            tool("long", ToolKind::FlatEndmill, 6.0, 26.0),
            tool("wide", ToolKind::FlatEndmill, 8.0, 22.0),
        ],
        json!({"kind":"pocket","min_corner_radius":3,"depth":18,"floor_width":20}),
        None,
    );
    assert_eq!(ids(&report), ["rigid", "long", "small"]);
    assert!(report.rejections[0].reasons[0].contains("corner"));
}

#[test]
fn pocket_depth_depends_on_holder_envelope_and_shank_clearance() {
    let mut open = tool("slim-holder", ToolKind::FlatEndmill, 6.0, 12.0);
    open.geometry.flute_length = Some(8.0);
    let mut holder = Holder {
        id: "holder".into(),
        name: "Holder".into(),
        segments: vec![HolderSegment {
            lower_diameter: 12.0,
            upper_diameter: 20.0,
            height: 10.0,
        }],
        ..Holder::default()
    };
    open.holder = Some(HolderRef::Inline(holder.clone()));
    let mut blocked = open.clone();
    blocked.id = "wide-holder".into();
    holder.segments[0].lower_diameter = 19.0;
    blocked.holder = Some(HolderRef::Inline(holder));
    let mut shank = open.clone();
    shank.id = "wide-shank".into();
    shank.geometry.shank_diameter = Some(20.0);

    let report = query(
        vec![open, blocked, shank],
        json!({
            "kind":"pocket", "min_corner_radius":3, "depth":16, "floor_width":18
        }),
        None,
    );
    assert_eq!(ids(&report), ["slim-holder"]);
    assert!(report.candidates[0].limits.max_reachable_depth.unwrap() >= 16.25);
    assert!(report.rejections[0].reasons[0].contains("holder"));
    assert!(report.rejections[1].reasons[0].contains("shank"));
}

#[test]
fn slot_candidate_must_fit_width_and_reach_depth() {
    let report = query(
        vec![
            tool("fits", ToolKind::FlatEndmill, 6.0, 22.0),
            tool("oversize", ToolKind::FlatEndmill, 6.1, 22.0),
            tool("short", ToolKind::FlatEndmill, 6.0, 12.0),
        ],
        json!({"kind":"slot","width":6,"depth":12}),
        None,
    );
    assert_eq!(ids(&report), ["fits"]);
    assert!(
        report.rejections[0].reasons[0].contains("width")
            || report.rejections[0].reasons[0].contains("too wide")
    );
    assert!(report.rejections[1].reasons[0].contains("clearance"));
}

#[test]
fn shoulder_checks_reach_and_axial_wall_height() {
    let good = tool("fits", ToolKind::FlatEndmill, 6.0, 26.0);
    let mut short_flutes = good.clone();
    short_flutes.id = "short-flutes".into();
    short_flutes.geometry.flute_length = Some(6.0);
    let report = query(
        vec![
            good,
            short_flutes,
            tool("short-reach", ToolKind::FlatEndmill, 6.0, 12.0),
        ],
        json!({"kind":"shoulder","depth":20,"wall_height":10}),
        None,
    );
    assert_eq!(ids(&report), ["fits"]);
    assert!(report.rejections[0].reasons[0].contains("cutting edge"));
    assert!(report.rejections[1].reasons[0].contains("clearance"));
}

#[test]
fn chamfer_checks_angle_width_and_cutting_band() {
    let mut good = tool("fits", ToolKind::ChamferMill, 10.0, 22.0);
    good.geometry.tip_angle = Some(90.0);
    good.geometry.tip_diameter = Some(2.0);
    let mut steep = good.clone();
    steep.id = "wrong-angle".into();
    steep.geometry.tip_angle = Some(60.0);
    let mut narrow = good.clone();
    narrow.id = "narrow-band".into();
    narrow.geometry.tip_diameter = Some(8.0);
    let mut short = good.clone();
    short.id = "short-band".into();
    short.geometry.flute_length = Some(1.0);

    let report = query(
        vec![good, steep, narrow, short],
        json!({"kind":"chamfer","width":2,"angle":90}),
        None,
    );
    assert_eq!(ids(&report), ["fits"]);
    assert!(report.rejections[0].reasons[0].contains("angle"));
    assert!(report.rejections[1].reasons[0].contains("radially"));
    assert!(report.rejections[2].reasons[0].contains("cutting edge"));
}

#[test]
fn freeform_checks_cutter_type_radius_and_reach() {
    let ball = tool("ball", ToolKind::BallEndmill, 4.0, 22.0);
    let mut bull = tool("bull", ToolKind::BullnoseEndmill, 8.0, 22.0);
    bull.geometry.corner_radius = Some(1.0);
    let report = query(
        vec![
            ball,
            bull,
            tool("wide", ToolKind::BallEndmill, 6.0, 22.0),
            tool("flat", ToolKind::FlatEndmill, 4.0, 22.0),
        ],
        json!({"kind":"freeform","min_concave_radius":2,"depth":12}),
        None,
    );
    assert_eq!(ids(&report), ["bull", "ball"]);
    assert!(report.rejections[0].reasons[0].contains("concave radius"));
    assert!(report.rejections[1].reasons[0].contains("unsuitable"));
}

#[test]
fn face_prefers_face_mill_and_applies_rpm_envelope() {
    let machine = Machine::from_yaml(include_str!(
        "../../../mymill_feeds/profiles/machines/generic-mill.yaml"
    ))
    .unwrap();
    let mut face = tool("face", ToolKind::FaceMill, 25.0, 25.0);
    face.max_rpm = Some(10_000.0);
    let report = query(
        vec![
            face.clone(),
            tool("flat", ToolKind::FlatEndmill, 6.0, 20.0),
            tool("ball", ToolKind::BallEndmill, 6.0, 20.0),
        ],
        json!({"kind":"face","area":1200,"min_rpm":9000}),
        Some(&machine),
    );
    assert_eq!(ids(&report), ["face", "flat"]);
    assert_eq!(report.candidates[0].limits.min_rpm, Some(9_000.0));
    assert_eq!(report.candidates[0].limits.max_rpm, Some(10_000.0));
    let report = query(
        vec![face, tool("flat", ToolKind::FlatEndmill, 6.0, 20.0)],
        json!({"kind":"face","area":1200,"min_rpm":25000}),
        Some(&machine),
    );
    assert!(report.candidates.is_empty());
    assert!(report
        .rejections
        .iter()
        .all(|rejection| rejection.reasons[0].contains("rpm")));
}

#[test]
fn unmeasured_reach_lowers_score_but_known_short_limits_still_reject() {
    let measured = tool("measured", ToolKind::FlatEndmill, 6.0, 12.0);
    let mut unknown = measured.clone();
    unknown.id = "unknown".into();
    unknown.stickout = None;
    let mut short_flutes = unknown.clone();
    short_flutes.id = "short-flutes".into();
    short_flutes.geometry.flute_length = Some(8.0);
    let mut short_stickout = measured.clone();
    short_stickout.id = "short-stickout".into();
    short_stickout.stickout = Some(8.0);
    let mut estimated = short_stickout.clone();
    estimated.id = "estimated".into();
    estimated.stickout_is_estimate = true;

    let report = query(
        vec![measured, unknown, short_flutes, short_stickout, estimated],
        json!({"kind":"shoulder","depth":10,"wall_height":10}),
        None,
    );
    let by_id = |id: &str| {
        report
            .candidates
            .iter()
            .find(|tool| tool.tool_id == id)
            .unwrap()
    };
    let measured = by_id("measured");
    let unknown = by_id("unknown");
    assert!(measured.score > unknown.score);
    assert!(measured.limits.reach_warning.is_none());
    assert!(unknown.limits.max_reachable_depth.is_none());
    assert!(by_id("estimated")
        .limits
        .reach_warning
        .as_deref()
        .unwrap()
        .contains("estimate"));
    assert_eq!(report.rejections.len(), 2);
    assert!(report.rejections[0]
        .reasons
        .iter()
        .any(|reason| reason.contains("cutting edge")));
    assert!(report.rejections[1]
        .reasons
        .iter()
        .any(|reason| reason.contains("clearance")));
}

#[test]
fn drill_point_angle_is_only_needed_to_verify_through_hole_reach() {
    let drill = tool("drill", ToolKind::Drill, 6.0, 20.0);
    let blind = query(
        vec![drill.clone()],
        json!({"kind":"hole","diameter":6,"depth":10,"through":false}),
        None,
    );
    assert_eq!(ids(&blind), ["drill"]);
    assert!(blind.candidates[0].limits.reach_warning.is_none());
    let through = query(
        vec![drill],
        json!({"kind":"hole","diameter":6,"depth":10,"through":true}),
        None,
    );
    assert_eq!(ids(&through), ["drill"]);
    assert_eq!(through.candidates[0].limits.required_depth, 10.25);
    assert!(through.candidates[0]
        .limits
        .reach_warning
        .as_deref()
        .unwrap()
        .contains("point angle"));
}

#[test]
fn bare_cutter_length_can_rule_out_reach_without_installed_stickout() {
    let mut cutter = tool("ball", ToolKind::BallEndmill, 6.0, 15.0);
    cutter.geometry.overall_length = Some(20.0);
    cutter.geometry.flute_length = Some(16.0);
    cutter.stickout = None;
    let report = query(
        vec![cutter],
        json!({"kind":"freeform","min_concave_radius":3,"depth":30}),
        None,
    );
    assert!(report.candidates.is_empty());
    assert!(report.rejections[0].reasons[0].contains("entire cutter is 20.000 mm long"));
}

#[test]
fn tapered_endmills_use_flute_end_diameter_for_opening_ranking_and_machine_fit() {
    let mut tapered = tool("tapered", ToolKind::FlatEndmill, 3.0, 25.0);
    tapered.geometry.diameter = None;
    tapered.geometry.tip_diameter = Some(3.0);
    tapered.geometry.taper_angle = Some(5.0);
    let diameter = 3.0 + 44.0 * 5_f64.to_radians().tan();
    let straight = tool("straight", ToolKind::FlatEndmill, 6.0, 25.0);
    let slot = json!({"kind":"slot","width":7,"depth":10});
    let report = query(vec![straight, tapered.clone()], slot.clone(), None);
    assert_eq!(ids(&report), ["tapered", "straight"]);
    assert!((report.candidates[0].limits.diameter - diameter).abs() < 1e-9);

    let report = query(
        vec![tapered.clone()],
        json!({"kind":"slot","width":6,"depth":10}),
        None,
    );
    assert!(report.candidates.is_empty());
    assert!(report.rejections[0].reasons[0].contains("too wide"));

    let mut machine = chipwise_tools::bundled_machines().unwrap().remove(0);
    machine.max_tool_diameter = Some(6.0);
    let report = query(vec![tapered], slot, Some(&machine));
    assert!(report.candidates.is_empty());
    assert!(report.rejections[0]
        .reasons
        .iter()
        .any(|reason| reason.contains("machine allows")));
}

#[test]
fn tapered_ball_uses_nose_radius_for_freeform_fit() {
    let mut ball = tool("ball", ToolKind::BallEndmill, 3.0, 25.0);
    ball.geometry.diameter = None;
    ball.geometry.tip_diameter = Some(3.0);
    ball.geometry.taper_angle = Some(5.0);
    let report = query(
        vec![ball],
        json!({"kind":"freeform","min_concave_radius":2,"depth":10}),
        None,
    );
    assert_eq!(ids(&report), ["ball"]);
    assert!(report.candidates[0].limits.diameter > 4.0);
}
