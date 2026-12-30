//! Roughing aimed at a picked pocket, floor or bore, planned on coupons with
//! only the operations each test names. The expected positions come from the
//! coupon dimensions in `cam/fixtures/coupons/make_coupons.py`.

use chipwise_cam::spec::OpKind;
use chipwise_cam::{Job, Operation, Planned};
use chipwise_geom::Point3;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::{Value, json};

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/roughing.rs"]
mod roughing;

use coupon::{Coupon, geometry, outcome, program, suggested};

const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");
const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
const PROFILE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/profile.step");
const BORES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bores.step");
const DEEP_POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/deep-pocket.step");
const DEEP_BOSS_POCKET: &[u8] =
    include_bytes!("../../../cam/fixtures/coupons/deep-boss-pocket.step");
const SLOTS: &[u8] = include_bytes!("../../../cam/fixtures/coupons/slots.step");
const STEP_HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/step-holes.step");
const UNDERSIDE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/underside-pocket.step");
const CHAMFERED: &[u8] = include_bytes!("../../../cam/fixtures/coupons/chamfered-plate.step");
/// The chamfered plate's top face.
const CHAMFERED_TOP: u64 = 7;

const PICKED: &str = "3c1275d1-1008-407e-ba03-abb216640731";
const WHOLE: &str = "8f0e0f6f-5f0b-4c3a-9a43-0f6f3e1f7a10";

/// Roughing aimed at picks, with a named tool or the planner's choice.
fn picked(setup: &str, targets: Value, tool: Option<&str>) -> Operation {
    let mut op = Operation {
        id: PICKED.into(),
        setup: setup.into(),
        targets: Some(serde_json::from_value(targets).unwrap()),
        ..Operation::new(OpKind::Roughing)
    };
    if let Some(tool) = tool {
        op.overrides.insert("tool".into(), json!(tool));
    }
    op
}

fn allowance(planned: &Planned, id: &str, key: &str) -> f64 {
    geometry(planned, id)["params"][key]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("{id} has no {key}"))
}

fn tool_diameter(planned: &Planned, id: &str) -> f64 {
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let tool = &op.calculated.as_ref().unwrap()["tool"];
    let library = chipwise_cam::effective_tool_library(&planned.job).unwrap();
    library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == *tool)
        .unwrap_or_else(|| panic!("no tool {tool}"))["diameter"]
        .as_f64()
        .unwrap()
}

/// The ends of an operation's cutting moves, in part coordinates. An
/// adaptive path never withdraws to clear chips.
fn cut_ends(planned: &Planned, id: &str) -> Vec<Point3> {
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} has no toolpath"));
    let moves: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        moves
            .iter()
            .all(|motion| !(motion.tag.chip_clearance && motion.kind == MoveKind::Retract)),
        "{id} retracts to clear chips"
    );
    let ends: Vec<_> = moves
        .iter()
        .filter(|motion| motion.kind == MoveKind::Cut)
        .flat_map(|motion| [motion.curve.start(), motion.curve.end()])
        .collect();
    assert!(!ends.is_empty(), "{id} has no cutting moves");
    ends
}

fn extent(points: &[Point3], axis: impl Fn(&Point3) -> f64) -> (f64, f64) {
    points
        .iter()
        .map(axis)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
            (low.min(value), high.max(value))
        })
}

/// Cutter centres stay a tool radius inside a closed rectangle's walls.
fn assert_centres_inside(points: &[Point3], x: [f64; 2], y: [f64; 2], radius: f64, context: &str) {
    const TOL: f64 = 0.05;
    let (x_min, x_max) = extent(points, |point| point.x);
    let (y_min, y_max) = extent(points, |point| point.y);
    assert!(
        x_min >= x[0] + radius - TOL
            && x_max <= x[1] - radius + TOL
            && y_min >= y[0] + radius - TOL
            && y_max <= y[1] - radius + TOL,
        "{context}: centres span X {x_min:.3}..{x_max:.3}, Y {y_min:.3}..{y_max:.3}"
    );
}

// The pocket coupon: 20 x 14 x 4 pocket centred on a 40 x 30 x 10 plate.
const POCKET_X: [f64; 2] = [-10., 10.];
const POCKET_Y: [f64; 2] = [-7., 7.];
const POCKET_FLOOR: f64 = 6.;
const POCKET_FEATURE: &str = "pockets:7.9.11.13";
const POCKET_FLOOR_FACE: u64 = 14;
// The underside-pocket coupon is the pocket coupon upside down: its pocket
// opens downward, with its floor at part Z4.
const UNDERSIDE_FEATURE: &str = "pockets:7.9.11.13";
const UNDERSIDE_FLOOR_FACE: u64 = 14;

// The bores coupon: a 16 x 6 flat-bottomed bore at (-11, 0) and a 14 x 4
// counterbore over a 6 mm through hole at (11, 0), in a 12 mm plate.
const BORE_FEATURE: &str = "holes:6";
const BORE_WALL: u64 = 6;
const BORE_FLOOR_FACE: u64 = 9;
const COUNTERBORE_WALL: u64 = 7;
const COUNTERBORE_FLOOR_FACE: u64 = 10;
const THROUGH_WALL: u64 = 8;

// A pocket or bore is one target however it is picked: by its feature, its
// floor or its wall.
#[test]
fn feature_floor_and_wall_picks_aim_the_same_roughing() {
    let pocket = Coupon::open(POCKET);
    let aimed_in = |coupon: &Coupon, setup: &str, targets: Value| {
        let outline = coupon.outline(vec![picked(setup, targets.clone(), Some("em8"))]);
        let target = geometry(&outline, PICKED).clone();
        assert!(
            target["refusal"].is_null(),
            "{targets}: {}",
            target["refusal"]
        );
        target
    };
    let aimed = |coupon: &Coupon, targets: Value| aimed_in(coupon, "top", targets);
    let by_feature = aimed(&pocket, json!({"features":[POCKET_FEATURE]}));
    let by_floor = aimed(&pocket, json!({"faces":[POCKET_FLOOR_FACE]}));
    // Stock stands 1 mm over the 10 mm part, so the floor is 5 mm down.
    assert_eq!(by_floor["selected_floor_z"], POCKET_FLOOR - 11.);
    assert_eq!(by_feature["selected_floor_z"], by_floor["selected_floor_z"]);
    assert_eq!(by_feature["roughing_region"], by_floor["roughing_region"]);
    assert!(by_floor["roughing_bores"].is_null(), "{by_floor}");

    // Turned over, the same pocket picked in the bottom setup is one target
    // too, with the same depth below the stock.
    let underside = Coupon::open(UNDERSIDE);
    let by_feature = aimed_in(
        &underside,
        "bottom",
        json!({"features":[UNDERSIDE_FEATURE]}),
    );
    let by_floor = aimed_in(
        &underside,
        "bottom",
        json!({"faces":[UNDERSIDE_FLOOR_FACE]}),
    );
    assert_eq!(by_floor["selected_floor_z"], POCKET_FLOOR - 11.);
    assert_eq!(by_feature["selected_floor_z"], by_floor["selected_floor_z"]);
    assert_eq!(by_feature["roughing_region"], by_floor["roughing_region"]);

    let bores = Coupon::open(BORES);
    for (picks, centre, radius, floor) in [
        (
            [
                json!({"features":[BORE_FEATURE]}),
                json!({"faces":[BORE_WALL]}),
                json!({"faces":[BORE_FLOOR_FACE]}),
            ],
            [-11., 0.],
            8.,
            6.,
        ),
        (
            [
                json!({"faces":[COUNTERBORE_WALL]}),
                json!({"faces":[COUNTERBORE_FLOOR_FACE]}),
                json!({"faces":[COUNTERBORE_WALL, COUNTERBORE_FLOOR_FACE]}),
            ],
            [11., 0.],
            7.,
            8.,
        ),
    ] {
        for targets in picks {
            let target = aimed(&bores, targets.clone());
            let found = target["roughing_bores"].as_array().unwrap();
            assert_eq!(found.len(), 1, "{targets}: {found:?}");
            let bore = &found[0];
            // The setup origin is the stock corner, 2 mm outside the part
            // and 1 mm above it.
            assert_eq!(bore["centre"], json!([centre[0] + 24., centre[1] + 17.]));
            assert_eq!(bore["radius"], radius, "{targets}");
            assert_eq!(bore["floor"], floor - 13., "{targets}");
            assert_eq!(bore["through"], false, "{targets}");
            assert_eq!(target["selected_floor_z"], floor - 13., "{targets}");
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Prior {
    None,
    Facing,
    WholePart,
}

/// Rough the closed pocket with an 8 mm tool after the given earlier cut.
fn closed_pocket_after(prior: Prior, targets: Value) {
    let coupon = Coupon::open(POCKET);
    let mut sequence = Vec::new();
    match prior {
        Prior::None => {}
        Prior::Facing => sequence.push(suggested(&coupon.suggestion("top", "facing"))),
        Prior::WholePart => {
            // The full-width pass ends above the picked floor, leaving real
            // work for the pocket.
            let mut whole = picked("top", json!({}), Some("em12"));
            whole.id = WHOLE.into();
            whole.targets = Some(Default::default());
            whole.overrides.insert("floor_z_mm".into(), json!(-3.));
            sequence.push(whole);
        }
    }
    let first = sequence.first().map(|op| op.id.clone());
    sequence.push(picked("top", targets, Some("em8")));
    let planned = coupon.plan(sequence);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{prior:?}: {result}");
    if let Some(first) = &first {
        let earlier = outcome(&planned, first);
        assert_eq!(earlier["status"], "planned", "{prior:?}: {earlier}");
    }
    let order = program(&planned, "top");
    match first {
        Some(first) => assert_eq!(order, [first.as_str(), PICKED], "{prior:?}"),
        None => assert_eq!(order, [PICKED], "{prior:?}"),
    }
    let ends = cut_ends(&planned, PICKED);
    assert_centres_inside(&ends, POCKET_X, POCKET_Y, 4., &format!("{prior:?}"));
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(leave > 0., "{prior:?}: no floor allowance");
    assert!(
        (deepest - POCKET_FLOOR - leave).abs() < 0.01,
        "{prior:?}: deepest cut at Z{deepest}, floor allowance {leave}"
    );
}

#[test]
fn closed_pocket_is_roughed_from_untouched_stock() {
    closed_pocket_after(Prior::None, json!({"features":[POCKET_FEATURE]}));
}

#[test]
fn closed_pocket_is_roughed_after_facing() {
    closed_pocket_after(Prior::Facing, json!({"faces":[POCKET_FLOOR_FACE]}));
}

#[test]
fn closed_pocket_is_roughed_after_whole_part_roughing() {
    closed_pocket_after(Prior::WholePart, json!({"features":[POCKET_FEATURE]}));
}

// Left to choose, the planner takes a tool that fits the pocket.
#[test]
fn closed_pocket_roughing_chooses_a_tool_that_fits() {
    let coupon = Coupon::open(POCKET);
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked("top", json!({"features":[POCKET_FEATURE]}), None),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let diameter = tool_diameter(&planned, PICKED);
    assert!(diameter < POCKET_Y[1] - POCKET_Y[0], "Ø{diameter} tool");
    let ends = cut_ends(&planned, PICKED);
    assert_centres_inside(&ends, POCKET_X, POCKET_Y, diameter / 2., "chosen tool");
}

// Left to choose, the planner takes a tool that can helix into the 16 mm
// bore, and clears it from inside.
#[test]
fn bore_roughing_chooses_a_tool_with_room_to_enter() {
    let coupon = Coupon::open(BORES);
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked("top", json!({"features":[BORE_FEATURE]}), None),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let diameter = tool_diameter(&planned, PICKED);
    let wall = allowance(&planned, PICKED, "radial_allowance_mm");
    let largest = chipwise_cam::spec::adaptive::largest_tool_for_bore(16., wall);
    assert!(diameter <= largest, "Ø{diameter} tool, largest Ø{largest}");
    let reach = 8. - wall - diameter / 2.;
    let ends = cut_ends(&planned, PICKED);
    for end in &ends {
        let off = chipwise_trig::hypot(end.x + 11., end.y);
        assert!(off <= reach, "cut {off:.3} from the bore axis");
    }
    // Probe the whole circumference just inside the requested allowance
    // on the blind floor. Each witness needs an actual cutter footprint
    // at depth. A single approach to one side cannot satisfy the check.
    let floor = 6. + allowance(&planned, PICKED, "bottom_allowance_mm");
    let probe_radius = 8. - wall - 0.05;
    let at_floor = ends.iter().filter(|p| (p.z - floor).abs() < 1e-6);
    for angle in 0..360 {
        let (sin, cos) = chipwise_trig::sin_cos(f64::from(angle).to_radians());
        let x = -11. + probe_radius * cos;
        let y = probe_radius * sin;
        assert!(
            at_floor
                .clone()
                .any(|p| chipwise_trig::hypot(p.x - x, p.y - y) <= diameter / 2.),
            "uncut band at {angle}° on Z{floor}"
        );
    }
}

// A named tool with no room to helix into the bore is refused up front,
// with the largest tool that fits.
#[test]
fn bore_roughing_refuses_a_tool_with_no_room_to_enter() {
    let coupon = Coupon::open(BORES);
    let planned = coupon.plan(vec![picked(
        "top",
        json!({"features":[BORE_FEATURE]}),
        Some("em12"),
    )]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "refused", "{result}");
    let finding = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == PICKED)
        .unwrap()
        .planning_finding
        .as_ref()
        .unwrap();
    assert_eq!(finding.op.as_deref(), Some(PICKED));
    assert_eq!(finding.setup.as_deref(), Some("top"));
    assert!(!finding.blocks_post());
    assert_eq!(finding.code.scope(), "plan");
    let reason = result["reason"].as_str().unwrap();
    assert!(
        reason.contains("no room to helix into and clear the picked Ø16 mm bore")
            && reason.contains("Select a tool of Ø"),
        "{reason}"
    );
}

// The flip coupon's 12 x 10 x 3 pocket opens downward at (8, 0): in the
// bottom setup the tool comes up to its floor at part Z3.
#[test]
fn underside_pocket_is_roughed_in_the_flipped_setup() {
    let coupon = Coupon::open(FLIP);
    let planned = coupon.plan(vec![picked("bottom", json!({"faces":[23]}), Some("em4"))]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    assert_eq!(program(&planned, "bottom"), [PICKED]);
    assert!(
        planned
            .programs
            .iter()
            .all(|p| p.setup == "bottom" || p.toolpaths.is_empty())
    );
    let ends = cut_ends(&planned, PICKED);
    assert_centres_inside(&ends, [2., 14.], [-5., 5.], 2., "underside pocket");
    let (_, highest) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(
        (3. - highest - leave).abs() < 0.01,
        "highest cut at Z{highest}, floor allowance {leave}"
    );
}

// Picked by its pocket feature in the bottom setup, the underside pocket is
// roughed from below: inside its 20 x 14 outline and up to its floor at
// part Z4.
#[test]
fn underside_pocket_feature_is_roughed_in_the_bottom_setup() {
    let coupon = Coupon::open(UNDERSIDE);
    let planned = coupon.plan(vec![picked(
        "bottom",
        json!({"features":[UNDERSIDE_FEATURE]}),
        Some("em8"),
    )]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    assert_eq!(program(&planned, "bottom"), [PICKED]);
    let ends = cut_ends(&planned, PICKED);
    assert_centres_inside(&ends, POCKET_X, POCKET_Y, 4., "underside pocket");
    let (_, highest) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(
        (4. - highest - leave).abs() < 0.01,
        "highest cut at Z{highest}, floor allowance {leave}"
    );
}

// The profile coupon's step is a 3 mm wide open shelf, 2 mm down. A tool
// that cannot reach its floor inside the allowances is skipped, with a
// warning that names why; it does not block the job.
#[test]
fn open_step_roughing_warns_of_a_tool_that_cannot_reach_the_floor() {
    let coupon = Coupon::open(PROFILE);
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked("top", json!({"faces":[11]}), Some("em12")),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "skipped", "{result}");
    assert!(
        result["reason"]
            .as_str()
            .unwrap()
            .contains("The selected tool cannot reach the picked roughing floor"),
        "{result}"
    );
    assert_eq!(program(&planned, "top").len(), 1, "only facing is planned");
    let finding = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == PICKED)
        .and_then(|outcome| outcome.planning_finding.as_ref())
        .expect("typed roughing floor refusal");
    assert_eq!(
        finding.code.as_str(),
        "plan.picked_roughing_floor_unreachable"
    );
    assert_eq!(finding.class, chipwise_finding::Class::Skipped);
    assert_eq!(finding.severity, chipwise_finding::Severity::Warning);
    assert!(finding.at.is_some(), "{finding:?}");
}

#[test]
fn an_unreachable_picked_floor_preserves_the_reachable_upper_passes() {
    let coupon = Coupon::open(PROFILE);
    let mut rough = picked("top", json!({"faces":[11]}), Some("em12"));
    rough.overrides.insert("stepdown_mm".into(), json!(0.5));
    let planned = coupon.plan(vec![rough]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let (deepest, _) = extent(&cut_ends(&planned, PICKED), |point| point.z);
    assert!(deepest > 6.0 + allowance(&planned, PICKED, "bottom_allowance_mm") + 0.01);
    assert!(
        planned
            .job
            .operations
            .iter()
            .find(|op| op.id == PICKED)
            .unwrap()
            .readouts["operationNotes"][0]
            .as_str()
            .is_some_and(|note| note.contains("Picked roughing floor") && note.contains("omitted"))
    );
}

// After facing, with the tool left to the planner, the open step is roughed
// down to its floor at part Z6.
#[test]
fn open_step_is_roughed_with_a_tool_the_planner_chooses() {
    let coupon = Coupon::open(PROFILE);
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked("top", json!({"faces":[11]}), None),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    assert_eq!(program(&planned, "top").len(), 2);
    let ends = cut_ends(&planned, PICKED);
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(
        (deepest - 6. - leave).abs() < 0.01,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
    // The shelf runs along the +Y edge; nothing is cut on the far side.
    let (nearest, _) = extent(&ends, |point| point.y);
    assert!(nearest > 0., "cut at Y{nearest}");
}

// A shoulder picked as a feature roughs it down to its floor, out past the
// part's open sides: step-holes' +X half steps down to part Z4, 16 below
// the top.
#[test]
fn a_picked_shoulder_is_roughed_down_to_its_floor() {
    let coupon = Coupon::open(STEP_HOLES);
    let planned = coupon.plan(vec![picked(
        "top",
        json!({"features":["through_steps:6.7"]}),
        Some("em8"),
    )]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let ends = cut_ends(&planned, PICKED);
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(
        (deepest - 4. - leave).abs() < 0.01,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
    // Only the stepped half is cut: every cutting move, swept by the 4 mm
    // radius, stays the wall allowance clear of the raised half's footprint,
    // X -20 to -1 and Y -15 to 15. A pass may run round the step's ends in
    // the air beyond the block's sides.
    let clear = 4. + allowance(&planned, PICKED, "radial_allowance_mm");
    let to_raised = |p: Point3| {
        let dx = (p.x + 1.).max(-20. - p.x).max(0.);
        let dy = (p.y.abs() - 15.).max(0.);
        dx.hypot(dy)
    };
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == PICKED)
        .unwrap();
    let mut nearest = (f64::INFINITY, Point3::ZERO);
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
            for pair in motion.curve.flatten(0.001).windows(2) {
                // Sampled 0.01 mm apart: the distance changes no faster than
                // the point moves, so between samples it is within 0.005 mm
                // of theirs.
                let steps = (pair[0].distance(pair[1]) / 0.01).ceil().max(1.);
                for k in 0..=steps as usize {
                    let p = pair[0].lerp(pair[1], k as f64 / steps);
                    if to_raised(p) < nearest.0 {
                        nearest = (to_raised(p), p);
                    }
                }
            }
        }
    }
    // Within the planner's chord tolerance of the wall.
    assert!(nearest.0 >= clear - 0.01, "{nearest:?}");
}

// A step level picked as a feature roughs to that level: the slots
// coupon's 12 mm wide slot, 11 deep in the 16 mm plate, under a 1 mm
// skin of stock above the part.
#[test]
fn a_picked_step_level_is_roughed_down_to_it() {
    let coupon = Coupon::open(SLOTS);
    let planned = coupon.plan(vec![picked(
        "top",
        json!({"features":["step_levels:9"]}),
        Some("em8"),
    )]);
    assert_eq!(outcome(&planned, PICKED)["status"], "planned");
    let resolved = geometry(&planned, PICKED);
    let depth =
        resolved["top_z"].as_f64().unwrap() - resolved["selected_floor_z"].as_f64().unwrap();
    assert!(
        (depth - 12.0).abs() < 0.01,
        "roughed {depth} deep: {resolved}"
    );
}

// A through hole narrower than the tool is left, with the reason.
#[test]
fn bore_roughing_refuses_a_tool_wider_than_the_bore() {
    let coupon = Coupon::open(BORES);
    let planned = coupon.plan(vec![picked(
        "top",
        json!({"faces":[THROUGH_WALL]}),
        Some("em8"),
    )]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "refused", "{result}");
    let reason = result["reason"].as_str().unwrap();
    assert!(
        reason.contains("cannot fit the picked Ø6 mm bore"),
        "{reason}"
    );
    assert!(
        planned
            .programs
            .iter()
            .all(|program| program.toolpaths.is_empty())
    );
}

// A tool that enters the 6 mm through hole but leaves no room to clear it
// is refused up front too, with the largest tool that fits: adaptive
// roughing does not slot.
#[test]
fn bore_roughing_refuses_a_bore_too_narrow_to_clear() {
    let coupon = Coupon::open(BORES);
    let planned = coupon.plan(vec![picked(
        "top",
        json!({"faces":[THROUGH_WALL]}),
        Some("em4"),
    )]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "refused", "{result}");
    let reason = result["reason"].as_str().unwrap();
    assert!(
        reason.contains("no room to helix into and clear the picked Ø6 mm bore")
            && reason.contains("Select a tool of Ø"),
        "{reason}"
    );
    assert!(
        planned
            .programs
            .iter()
            .all(|program| program.toolpaths.is_empty())
    );
}

/// Whichever of the bore's two operations runs second finds nothing left
/// to cut beyond the requested tolerance. It stays enabled and blocks nothing.
/// With `second_side`, the job goes on to the operator's second setup,
/// which still plans.
fn second_bore_cut_is_skipped(adaptive_first: bool, second_side: bool) {
    // Nothing turns the part over on its own: the second side is the
    // operator's setup (#45).
    let coupon = if second_side {
        Coupon::open_with(
            BORES,
            Job {
                setups: ["top", "bottom"]
                    .map(|side| chipwise_cam::Setup {
                        id: side.into(),
                        axes: chipwise_cam::SetupAxes::facing(side).unwrap(),
                        secondary_roughing: side == "bottom",
                        ..chipwise_cam::Setup::default()
                    })
                    .into(),
                ..Job::default()
            },
        )
    } else {
        Coupon::open(BORES)
    };
    let bore = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.name == "Machine 1 × Ø16 mm")
        .expect("suggested bore")
        .id
        .clone();
    // Clear to finished size. The default roughing allowances would leave
    // genuine floor and wall stock for the bore to finish.
    let mut adaptive = picked("top", json!({"features":[BORE_FEATURE]}), Some("em8"));
    adaptive
        .overrides
        .insert("radial_allowance_mm".into(), json!(0.));
    adaptive
        .overrides
        .insert("bottom_allowance_mm".into(), json!(0.));
    let mut sequence = vec![suggested(&coupon.suggestion("top", "facing"))];
    let (first, second) = if adaptive_first {
        sequence.extend([adaptive, suggested(&bore)]);
        (PICKED, bore.as_str())
    } else {
        sequence.extend([suggested(&bore), adaptive]);
        (bore.as_str(), PICKED)
    };
    if second_side {
        // The second side grips the walls the outside profile cuts.
        sequence.push(suggested(&coupon.outline_contour("top")));
        sequence.push(suggested(&coupon.suggestion("bottom", "facing")));
    }
    let mut job = coupon.job(sequence);
    let mut planner = chipwise_cam::Planner::default();
    let planned = coupon.plan_with(&mut planner, job.clone());

    let cut = outcome(&planned, first);
    assert_eq!(cut["status"], "planned", "{cut}");
    let skipped = outcome(&planned, second);
    assert_eq!(skipped["status"], "skipped", "{skipped}");
    if adaptive_first {
        assert_eq!(job.finish_tolerance_mm, 0.1);
        assert_eq!(
            skipped["reason"], "Remaining stock is within the requested tolerance.",
            "{skipped}"
        );
        assert!(
            skipped["diagnostic"]["detail"]
                .as_str()
                .unwrap()
                .contains("0.1 mm")
        );
        assert_eq!(skipped["hole_notes"][0]["kind"], "within_tolerance");
        assert_eq!(skipped["hole_notes"][0]["tolerance_mm"], 0.1);
        assert_eq!(skipped["hole_notes"][0]["edge_mm"], 0.1);
        // The rougher leaves about 0.058 mm at the wall. Halving the
        // allowed stock must invalidate the skip and finish the bore.
        job.finish_tolerance_mm = 0.05;
        let tight = coupon.plan_with(&mut planner, job.clone());
        let fresh = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
        for plan in [&tight, &fresh] {
            let rough = outcome(plan, first);
            let bore = outcome(plan, second);
            assert_eq!(rough["status"], "planned", "{rough}");
            assert_eq!(bore["status"], "planned", "{bore}");
            assert_eq!(
                program(plan, "top"),
                [
                    coupon.suggestion("top", "facing"),
                    first.to_owned(),
                    second.to_owned()
                ]
            );
        }
        assert_eq!(cut_ends(&tight, second), cut_ends(&fresh, second));
    } else {
        assert_eq!(skipped["reason"], "No material remaining.", "{skipped}");
    }
    assert_eq!(skipped["diagnostic"]["code"], "no_material_remaining");
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == second)
        .unwrap();
    assert!(op.enabled, "the skipped operation stays in the job");
    let top = program(&planned, "top");
    assert_eq!(top.len(), if second_side { 3 } else { 2 }, "{top:?}");
    assert_eq!(top[1], first);
    assert!(
        planned.readiness["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|blocker| blocker["target"]["op"] != second),
        "{}",
        planned.readiness
    );
    if second_side {
        let facing = outcome(&planned, &coupon.suggestion("bottom", "facing"));
        assert_eq!(facing["status"], "planned", "{facing}");
        assert_eq!(program(&planned, "bottom").len(), 1);
    }
}

#[test]
fn suggested_bore_is_skipped_after_roughing_clears_it() {
    second_bore_cut_is_skipped(true, false);
}

#[test]
fn picked_bore_roughing_is_skipped_after_the_suggested_bore_and_the_second_side_still_plans() {
    second_bore_cut_is_skipped(false, true);
}

// Whole-part roughing with a 12 mm tool cannot clear the 14 mm wide pocket,
// so the job prepares the floor finish with a rest pass of its own. That
// pass is roughing like any other: inside the pocket, down to the floor
// allowance.
#[test]
fn generated_floor_rest_is_roughed_inside_the_pocket() {
    let coupon = Coupon::open(POCKET);
    let rest = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.id.starts_with("top-roughing-rest-"))
        .expect("generated floor rest")
        .id
        .clone();
    let whole = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Roughing && op.id != rest)
        .expect("whole-part roughing")
        .id
        .clone();
    let floor = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == OpKind::FlatFinish && op.name.starts_with("Finish floor"))
        .expect("pocket floor finish")
        .id
        .clone();
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&whole),
        suggested(&rest),
        suggested(&floor),
    ]);
    let result = outcome(&planned, &rest);
    assert_eq!(result["status"], "planned", "{result}");
    assert_eq!(result["kind"], "roughing", "{result}");
    let target = geometry(&planned, &rest);
    assert_eq!(target["generated_rest"], true, "{target}");
    assert_eq!(target["target_faces"], json!([POCKET_FLOOR_FACE]));
    assert_eq!(target["selected_floor_z"], POCKET_FLOOR - 11.);
    let diameter = tool_diameter(&planned, &rest);
    assert!(
        diameter <= target["max_tool_diameter"].as_f64().unwrap(),
        "Ø{diameter} tool: {target}"
    );
    let ends = cut_ends(&planned, &rest);
    assert_centres_inside(&ends, POCKET_X, POCKET_Y, diameter / 2., "floor rest");
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, &rest, "bottom_allowance_mm");
    assert!(
        (deepest - POCKET_FLOOR - leave).abs() < 0.01,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
    // The finish it prepares then plans.
    assert_eq!(outcome(&planned, &floor)["status"], "planned");
}

// The deep-pocket coupon: a 34 x 24 x 10 pocket centred on a 50 x 40 x 12 plate.
const DEEP_X: [f64; 2] = [-17., 17.];
const DEEP_Y: [f64; 2] = [-12., 12.];
const DEEP_FLOOR: f64 = 2.;

/// Whole-part roughing stops beside the part at the top of the vise jaws,
/// and goes on below them inside a closed pocket, where the jaws are not.
/// The pocket's suggested floor and wall finishes then plan (#204).
#[test]
fn deep_pocket_is_roughed_below_the_vise_jaws() {
    let coupon = Coupon::open(DEEP_POCKET);
    let find = |kind: &str, name: &str| {
        coupon
            .suggested
            .operations
            .iter()
            .find(|op| op.kind.as_str() == kind && op.name.starts_with(name))
            .unwrap_or_else(|| panic!("no suggested {name}"))
            .id
            .clone()
    };
    let whole = find("roughing", "Rough stock");
    let floor = find("flat_finish", "Finish floor");
    let wall = find("outside_profile", "Finish pocket wall");
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&whole),
        suggested(&floor),
        suggested(&wall),
    ]);
    for id in [&whole, &floor, &wall] {
        let result = outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
    }
    let ends = cut_ends(&planned, &whole);
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, &whole, "bottom_allowance_mm");
    assert!(
        (deepest - DEEP_FLOOR - leave).abs() < 0.01,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
    // The jaws' top in part Z. The setup's Z0 is the stock top, 1 mm above
    // the 12 mm plate.
    let jaws = planned.plan["setups"][0]["vise_lowest_side_z"]["value"]
        .as_f64()
        .unwrap()
        + 13.;
    assert!(jaws > DEEP_FLOOR + 1., "jaws reach Z{jaws}");
    let (below, above): (Vec<Point3>, Vec<Point3>) =
        ends.iter().partition(|point| point.z < jaws + leave - 0.01);
    let radius = tool_diameter(&planned, &whole) / 2.;
    assert_centres_inside(&below, DEEP_X, DEEP_Y, radius, "below the jaws");
    // Above them it still roughs the stock around the plate.
    let (x_min, x_max) = extent(&above, |point| point.x);
    assert!(x_min < -25. && x_max > 25., "X {x_min:.3}..{x_max:.3}");
}

/// A boss in the middle of the deep pocket leaves the floor as two lobes
/// 13 mm wide. A 10 mm rest tool fits them with no room for a round helix:
/// it looped in at some levels and not at others, and the lobe it missed
/// stood 4 mm high under the floor finish. The rest tool is sized to have
/// helix room in each lobe, and the floor finish plans (#204).
#[test]
fn deep_pocket_lobes_beside_a_boss_get_a_rest_tool_with_helix_room() {
    let coupon = Coupon::open(DEEP_BOSS_POCKET);
    let ops = &coupon.suggested.operations;
    let rest = ops
        .iter()
        .find(|op| op.id.starts_with("top-roughing-rest-"))
        .expect("generated floor rest")
        .id
        .clone();
    let floor = ops
        .iter()
        .find(|op| op.kind == OpKind::FlatFinish && op.name.starts_with("Finish floor"))
        .expect("pocket floor finish")
        .id
        .clone();
    // The wall finishes, which also size the rest tool, stay off.
    let planned = coupon.plan(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == floor)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    for id in [&rest, &floor] {
        let result = outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
    }
    let diameter = tool_diameter(&planned, &rest);
    assert!(diameter < 10., "Ø{diameter} rest tool");
    let ends = cut_ends(&planned, &rest);
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, &rest, "bottom_allowance_mm");
    assert!(
        (deepest - DEEP_FLOOR - leave).abs() < 0.01,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
}

/// A loop picked as a machining boundary limits whole-part roughing by the
/// tool containment and signed offset. The loop here is
/// the outline of the pocket coupon's 40 x 30 plate, in stock 20 mm wider
/// on every side.
#[test]
fn machining_boundary_follows_the_tool_containment_and_offset() {
    let coupon = Coupon::open_with(
        POCKET,
        Job {
            stock: serde_json::from_value(json!({
                "kind": "relative", "xMin": 20., "xMax": 20., "yMin": 20., "yMax": 20., "zMin": 1.,
                "zMax": 1.
            }))
            .unwrap(),
            ..Job::default()
        },
    );
    let top = coupon.part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| {
            face["centroid"][2]
                .as_f64()
                .is_some_and(|z| (z - 10.).abs() < 1e-6)
        })
        .max_by(|a, b| {
            a["area"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["area"].as_f64().unwrap())
        })
        .expect("the plate's top face")["id"]
        .as_u64()
        .unwrap() as usize;
    let outline: Vec<_> = coupon
        .part
        .face_chains(top)
        .unwrap()
        .into_iter()
        .filter(|chain| chain.edges.len() == 4)
        .collect();
    assert_eq!(outline.len(), 1, "the plate outline");
    // The standalone loop limits whole-stock roughing. At the guarded
    // deck the cutter can sweep the plate. Below that it must go around
    // the plate or stay in the pocket.
    let reach = |settings: Value, x: f64, y: f64| {
        let mut op = picked("top", json!({}), Some("em8"));
        op.targets = Some(serde_json::from_value(json!({ "chains": outline })).unwrap());
        op.overrides.insert("floor_z_mm".into(), json!(-2.0));
        for (key, value) in settings.as_object().unwrap() {
            op.overrides.insert(key.clone(), value.clone());
        }
        let planned = coupon.plan(vec![op]);
        let result = outcome(&planned, PICKED);
        assert_eq!(result["status"], "planned", "{settings}: {result}");
        let ends = cut_ends(&planned, PICKED);
        assert_centres_inside(&ends, [-x, x], [-y, y], 0., "moved boundary");
        let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
        let deck = 10. + leave;
        let (cap, lower): (Vec<_>, Vec<_>) =
            ends.into_iter().partition(|p| (p.z - deck).abs() < 1e-8);
        assert!(!cap.is_empty() && !lower.is_empty(), "{settings}");
        let (bottom, upper) = extent(&lower, |p| p.z);
        assert!(
            upper < deck && (bottom - (9. + leave)).abs() < 1e-8,
            "{settings}"
        );
        for (actual, expected) in [(extent(&cap, |p| p.x), x), (extent(&cap, |p| p.y), y)] {
            assert!(
                actual.0 < -expected + 0.05 && actual.1 > expected - 0.05,
                "{settings}: deck centres {actual:?}, expected ±{expected}"
            );
        }
        if x <= 20. {
            assert_centres_inside(&lower, POCKET_X, POCKET_Y, 4., "below the deck");
        }
        let (low, high) = extent(&lower, |point| point.x);
        high.max(-low)
    };
    // With the whole tool or its centre inside the plate outline, the
    // 8 mm tool has only the pocket to cut below the deck.
    let inside = reach(json!({}), 16., 11.);
    assert!(inside < 6., "inside: centres reach X{inside:.2}");
    let center = reach(json!({"boundary_containment":"center"}), 20., 15.);
    assert!(
        (center - inside).abs() < 0.01,
        "center: centres reach X{center:.2}"
    );
    // The offset moves the boundary: 10 mm out, the centre reaches 30 mm,
    // in a channel wide enough to helix into this deep in the stock.
    let moved = reach(
        json!({"boundary_containment":"center","boundary_offset_mm":10.0}),
        30.,
        25.,
    );
    assert!(
        moved > 29. && moved <= 30.05,
        "center, 10 mm out: centres reach X{moved:.2}"
    );
    // Overhang admits a radius beyond the shifted outline. The center
    // reach is independent of the allowance and minimum clearing width.
    let outside = reach(
        json!({"boundary_containment":"overhang","boundary_offset_mm":6.0}),
        30.,
        25.,
    );
    assert!(
        outside > 29. && outside <= 30.05,
        "overhang, 6 mm out: centres reach X{outside:.2}"
    );
}

#[test]
fn stay_inside_limits_automatic_roughing_without_a_floor_pick() {
    let coupon = Coupon::open(POCKET);
    let outline = coupon.outline(vec![]);
    let setup = &outline.plan["setups"][0];
    let origin = setup["origin_model"][0].as_f64().unwrap();
    let origin_y = setup["origin_model"][1].as_f64().unwrap();
    let mut rough = picked("top", json!({}), Some("em4"));
    rough.overrides.insert(
        "containment".into(),
        json!({
            "minX": -2.0 - origin, "maxX": 8.0 - origin,
            "minY": -6.0 - origin_y, "maxY": 6.0 - origin_y,
        }),
    );
    let planned = coupon.plan(vec![rough]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    assert_centres_inside(
        &cut_ends(&planned, PICKED),
        [-2., 8.],
        [-6., 6.],
        0.,
        "Stay inside",
    );
}

#[test]
fn stay_off_protects_a_picked_face_while_other_stock_is_roughed() {
    use chipwise_cam::intent::{MachiningIntent, RoughingExclusion, Target};

    let coupon = Coupon::open_with(
        POCKET,
        Job {
            workholding: Some(chipwise_cam::Workholding::None),
            stock: serde_json::from_value(json!({
                "kind":"relative","xMin":10.,"xMax":10.,"yMin":10.,"yMax":10.,"zMin":1.,"zMax":1.
            }))
            .unwrap(),
            ..Job::default()
        },
    );
    let mut rough = picked("top", json!({}), Some("em8"));
    rough.overrides.insert(
        "avoid".into(),
        json!([{
            "name":"Pocket floor", "faces":[format!("face-{POCKET_FLOOR_FACE}")], "clearance":0.5
        }]),
    );
    let planned = coupon.plan(vec![rough]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let intent = planned
        .operation_outcomes
        .iter()
        .filter_map(|outcome| outcome.intent())
        .find(|goal| goal.operation == PICKED)
        .expect("resolved roughing objective");
    let bytes = serde_json::to_vec(intent).unwrap();
    let restored: MachiningIntent = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(&restored, intent);
    let Target::Roughing(target) = &restored.target else {
        panic!("expected a roughing target");
    };
    let selection = target
        .keep_outs
        .iter()
        .find(|shape| matches!(shape.exclusion, RoughingExclusion::SelectedFaces(_)))
        .expect("the pocket floor stays protected even above its own height");
    assert!(selection.at(100.0).unwrap().is_some());
    assert!(
        cut_ends(&planned, PICKED)
            .iter()
            .all(|point| point.x.abs() >= 10. || point.y.abs() >= 7.)
    );
}

/// A loop picked on a pocket's rim, with no floor picked, bounds roughing
/// to the pocket. The roughing goes as deep as the part does inside the
/// loop: the levels below the pocket's floor find nothing to cut there,
/// and that is not a floor the tool cannot reach.
#[test]
fn rim_loop_alone_roughs_the_pocket_to_its_floor() {
    let coupon = Coupon::open(DEEP_POCKET);
    let top = coupon.part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| {
            face["centroid"][2]
                .as_f64()
                .is_some_and(|z| (z - 12.).abs() < 1e-6)
        })
        .max_by(|a, b| {
            a["area"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["area"].as_f64().unwrap())
        })
        .expect("the plate's top face")["id"]
        .as_u64()
        .unwrap() as usize;
    let rim: Vec<_> = coupon
        .part
        .face_chains(top)
        .unwrap()
        .into_iter()
        .filter(|chain| chain.edges.len() == 8)
        .collect();
    assert_eq!(rim.len(), 1, "the pocket rim");
    let mut op = picked("top", json!({}), Some("em8"));
    op.targets = Some(serde_json::from_value(json!({ "chains": rim })).unwrap());
    let planned = coupon.plan(vec![op]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let ends = cut_ends(&planned, PICKED);
    assert_centres_inside(&ends, DEEP_X, DEEP_Y, 4., "rim loop");
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(
        (deepest - DEEP_FLOOR - leave).abs() < 0.02,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
}

/// A rest cut sizes its tool's stickout from the stock top down to the
/// deepest face it may reach, not from the part top: the pencil ball in the
/// deep pocket hangs out past the pocket depth, with its holder clear.
#[test]
fn a_pencil_in_the_deep_pocket_sticks_out_past_the_pocket_floor() {
    let coupon = Coupon::open(DEEP_POCKET);
    let pencil = Operation {
        id: PICKED.into(),
        setup: "top".into(),
        targets: Some(Default::default()),
        ..Operation::new(OpKind::Pencil)
    };
    let planned = coupon.plan(vec![pencil]);
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == PICKED)
        .unwrap();
    let calculated = op.calculated.as_ref().expect("pencil cut data");
    let stickout = calculated["minimum_stickout_mm"].as_f64().unwrap();
    // The setup's Z0 is the stock top, 1 mm above the 12 mm plate.
    let depth = 13. - DEEP_FLOOR;
    assert!(
        stickout > depth,
        "stickout {stickout} mm for a {depth} mm reach: {calculated}"
    );
}

/// The closed loops of an upward face of a coupon at `z`, in part Z.
fn face_loops(coupon: &Coupon, z: f64) -> Vec<chipwise_cam::GeometryChain> {
    let face = coupon.part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| {
            face["centroid"][2]
                .as_f64()
                .is_some_and(|c| (c - z).abs() < 1e-6)
                && face["direction"][2].as_f64().is_some_and(|n| n > 0.99)
        })
        .unwrap_or_else(|| panic!("no upward face at Z{z}"))["id"]
        .as_u64()
        .unwrap() as usize;
    coupon.part.face_chains(face).unwrap()
}

/// Roughing bounded by one loop, with a named tool.
fn bounded(chain: &chipwise_cam::GeometryChain, tool: &str) -> Operation {
    let mut op = picked("top", json!({}), Some(tool));
    op.targets = Some(serde_json::from_value(json!({ "chains": [chain] })).unwrap());
    op
}

/// The central bore opens through the underside. The loop on the seat
/// sets only the boundary. Stock extends 1 mm above and below the model.
#[test]
fn a_through_boundary_obeys_the_programmed_bottom_and_small_allowances() {
    let coupon = Coupon::open(include_bytes!(
        "../../../cam/fixtures/coupons/motor-seats.step"
    ));
    let rim = face_loops(&coupon, 7.5)
        .into_iter()
        .find(|chain| {
            let [x, y, _] = coupon.part.resolve_chain(chain).unwrap()[0];
            (x.hypot(y) - 8.).abs() < 1e-6
        })
        .expect("Ø16 through opening");
    for leave in [0., 0.001] {
        let mut rough = bounded(&rim, "em6");
        rough.overrides.insert(
            "heights".into(),
            json!({"bottom":{"from":"stockTop","offset":-12.}}),
        );
        rough
            .overrides
            .insert("radial_allowance_mm".into(), json!(0.));
        rough
            .overrides
            .insert("bottom_allowance_mm".into(), json!(leave));
        let planned = coupon.plan(vec![rough]);
        let result = outcome(&planned, PICKED);
        assert_eq!(result["status"], "planned", "{result}");
        let (deepest, _) = extent(&cut_ends(&planned, PICKED), |p| p.z);
        assert!((deepest - (-1. + leave)).abs() < 1e-8, "{leave}: {deepest}");
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == PICKED)
            .unwrap();
        assert!(op.readouts["viseLimited"].is_null(), "{}", op.readouts);
        assert!(op.readouts["fixtureNote"].is_null(), "{}", op.readouts);
        assert!(
            !op.readouts["operationNotes"]
                .to_string()
                .contains("0.005 mm"),
            "{}",
            op.readouts
        );
    }
}

#[test]
fn unbounded_exterior_roughing_reports_the_applied_vise_limit() {
    let coupon = Coupon::open(POCKET);
    let mut rough = picked("top", json!({}), Some("em8"));
    rough.overrides.insert("floor_z_mm".into(), json!(-11.));
    let planned = coupon.plan(vec![rough]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let jaws = planned.plan["setups"][0]["vise_lowest_side_z"]["value"]
        .as_f64()
        .unwrap();
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    let (deepest, _) = extent(&cut_ends(&planned, PICKED), |p| p.z);
    assert!(
        (deepest - (11. + jaws + leave)).abs() < 1e-6,
        "{jaws}: {deepest}"
    );
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == PICKED)
        .unwrap();
    assert_eq!(op.readouts["viseLimited"], true, "{}", op.readouts);
    assert!(
        op.readouts["fixtureNote"]
            .as_str()
            .unwrap()
            .contains("vise")
    );
}

#[test]
fn an_inverted_blind_floor_reports_clearance_only_when_it_limits_the_stop() {
    let coupon = Coupon::open(UNDERSIDE);
    for (bottom, expected, guarded) in [(-5., 4. - 0.005, true), (-4., 3., false)] {
        let mut rough = picked(
            "bottom",
            json!({"faces":[UNDERSIDE_FLOOR_FACE]}),
            Some("em8"),
        );
        rough.overrides.insert("floor_z_mm".into(), json!(bottom));
        rough
            .overrides
            .insert("bottom_allowance_mm".into(), json!(0.));
        let planned = coupon.plan(vec![rough]);
        let result = outcome(&planned, PICKED);
        assert_eq!(result["status"], "planned", "{result}");
        assert!(result["stockLeft"].is_null(), "{result}");
        let (_, deepest) = extent(&cut_ends(&planned, PICKED), |p| p.z);
        assert!((deepest - expected).abs() < 1e-8, "{bottom}: {deepest}");
        let notes = &planned
            .job
            .operations
            .iter()
            .find(|op| op.id == PICKED)
            .unwrap()
            .readouts["operationNotes"];
        assert_eq!(notes.to_string().contains("0.005 mm"), guarded, "{notes}");
    }
}

// The slots coupon: a 12 mm slot open at X-20, floor at Z5, from X-21 to
// X8 and Y-14 to Y-2, and a closed 6 x 24 mm obround 4 mm deep at Y10, in a
// 40 x 40 x 16 plate.
const OPEN_SLOT_FLOOR: f64 = 5.;

/// A loop picked on the open slot's floor bounds roughing to the slot. The
/// slot runs below the top of the vise jaws, but it lies inside the part's
/// outline where the jaws cannot be, so the roughing goes to its floor.
#[test]
fn open_slot_loop_is_roughed_to_its_floor_below_the_vise_jaws() {
    let coupon = Coupon::open(SLOTS);
    let loops = face_loops(&coupon, OPEN_SLOT_FLOOR);
    assert_eq!(loops.len(), 1, "the slot floor's outline");
    let planned = coupon.plan(vec![bounded(&loops[0], "em8")]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let ends = cut_ends(&planned, PICKED);
    let (deepest, _) = extent(&ends, |point| point.z);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    assert!(
        (deepest - OPEN_SLOT_FLOOR - leave).abs() < 0.02,
        "deepest cut at Z{deepest}, floor allowance {leave}"
    );
    // The top of the jaws, Z6 here, is above the slot floor.
    let jaws = planned.plan["setups"][0]["vise_lowest_side_z"]["value"]
        .as_f64()
        .unwrap()
        + 17.;
    assert!(jaws > OPEN_SLOT_FLOOR + 0.5, "jaws reach Z{jaws}");
    // The loop is the slot floor's own outline, so it picks that floor,
    // which opens through the slot's mouth: the stock in front of it,
    // beyond the part's face at X-20, goes too.
    assert!(
        ends.iter()
            .any(|point| point.z < jaws && point.x < -21. && (-14. ..-2.).contains(&point.y)),
        "nothing cut in front of the mouth below the jaws"
    );
}

/// Roughing the open slot's floor face, or the whole part, clears the
/// stock in front of the slot's mouth too, down to the floor and below the
/// top of the jaws: the jaws hold the plate's sides along Y, not X.
#[test]
fn open_slot_mouth_is_roughed_below_the_vise_jaws() {
    let coupon = Coupon::open(SLOTS);
    let floor = coupon.part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| {
            face["centroid"][2]
                .as_f64()
                .is_some_and(|z| (z - OPEN_SLOT_FLOOR).abs() < 1e-6)
                && face["direction"][2].as_f64().is_some_and(|n| n > 0.99)
        })
        .expect("the slot floor")["id"]
        .as_u64()
        .unwrap();
    for targets in [json!({ "faces": [floor] }), json!({})] {
        let planned = coupon.plan(vec![picked("top", targets.clone(), Some("em8"))]);
        let result = outcome(&planned, PICKED);
        assert_eq!(result["status"], "planned", "{targets}: {result}");
        let jaws = planned.plan["setups"][0]["vise_lowest_side_z"]["value"]
            .as_f64()
            .unwrap()
            + 17.;
        let ends = cut_ends(&planned, PICKED);
        let mouth = ends
            .iter()
            .filter(|point| point.z < jaws && point.x < -21. && (-14. ..-2.).contains(&point.y))
            .count();
        assert!(
            mouth > 0,
            "{targets}: nothing cut in front of the mouth below the jaws"
        );
        let (deepest, _) = extent(&ends, |point| point.z);
        assert!(
            deepest < OPEN_SLOT_FLOOR + 0.25,
            "{targets}: deepest cut at Z{deepest}"
        );
    }
}

/// A loop round the obround, whose floor lies above the operation's: the
/// part fills the loop below it, which is not a floor the tool cannot
/// reach. An 8 mm tool cannot enter the 6 mm obround at all: the toolpath
/// is skipped with a warning that says where the stock stands, instead of
/// calling it nothing left to rough or blocking the job.
#[test]
fn a_loop_the_tool_cannot_enter_is_reported_where_it_is() {
    let coupon = Coupon::open(SLOTS);
    let loops = face_loops(&coupon, 16.);
    let obround = loops
        .iter()
        .find(|chain| chain.edges.len() == 4)
        .expect("the obround's rim");
    let planned = coupon.plan(vec![bounded(obround, "em8")]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "skipped", "{result}");
    let reason = result["reason"].as_str().unwrap();
    assert!(
        reason.contains("outside tool reach") && reason.contains("Y 10.00"),
        "{reason}"
    );
    assert!(!reason.contains("picked roughing floor"), "{reason}");
}

fn rough_boss_pocket(engagement: Option<f64>) -> Planned {
    let coupon = Coupon::open(DEEP_BOSS_POCKET);
    let floor = coupon.part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| {
            face["centroid"][2]
                .as_f64()
                .is_some_and(|z| (z - DEEP_FLOOR).abs() < 1e-6)
                && face["direction"][2].as_f64().is_some_and(|n| n > 0.99)
        })
        .expect("the pocket floor")["id"]
        .as_u64()
        .unwrap();
    let mut op = picked("top", json!({ "faces": [floor] }), Some("em8"));
    if let Some(percent) = engagement {
        op.overrides
            .insert("max_engagement_pct".into(), json!(percent));
    }
    let planned = coupon.plan(vec![op]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    assert_eq!(tool_diameter(&planned, PICKED), 8.);
    assert_eq!(allowance(&planned, PICKED, "radial_allowance_mm"), 0.3);
    assert_eq!(allowance(&planned, PICKED, "bottom_allowance_mm"), 0.2);
    planned
}

/// Signed distance from a point to the Ø8 flat end mill's swept footprint
/// at that height. Include entries, links and all deeper passes.
fn boss_sweep_clearance(planned: &Planned, [x, y, z]: [f64; 3]) -> f64 {
    let point = chipwise_geom::Point2::new(x, y);
    let mut nearest = f64::INFINITY;
    for path in planned
        .programs
        .iter()
        .flat_map(|p| &p.toolpaths)
        .filter(|p| p.op.0 == PICKED)
    {
        for span in &path.spans {
            let Span::ConstantAxis { moves, .. } = span else {
                assert!(matches!(span, Span::Event(_)));
                continue;
            };
            for motion in moves {
                let points = motion.curve.flatten(0.001);
                assert!(points.len() >= 2);
                for chord in points.windows(2) {
                    let (mut a, mut b) = (chord[0], chord[1]);
                    if a.z > b.z {
                        std::mem::swap(&mut a, &mut b);
                    }
                    if a.z > z {
                        continue;
                    }
                    if b.z > z {
                        b = a.lerp(b, (z - a.z) / (b.z - a.z));
                    }
                    let line = chipwise_geom::Seg2::Line {
                        from: a.truncate(),
                        to: b.truncate(),
                    };
                    nearest = nearest.min(line.closest_point(point).distance(point));
                }
            }
        }
    }
    assert!(nearest.is_finite());
    nearest - 4.
}

fn largest_boss_gap(planned: &Planned) -> &chipwise_cam::engine::AdaptiveGap {
    let gap = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == PICKED)
        .unwrap()
        .adaptive_gaps()
        .iter()
        .max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))
        .expect("remaining stock beside the boss");
    assert_eq!(
        gap.reason,
        chipwise_cam::engine::AdaptiveGapReason::EngagementLimitedSlot
    );
    gap
}

/// The default 15% cap now clears the old warning site. Smaller
/// remnants still exist beside the boss.
#[test]
fn roughing_cuts_the_old_boss_marker_and_leaves_subthreshold_stock() {
    let planned = rough_boss_pocket(None);
    assert_eq!(allowance(&planned, PICKED, "max_engagement_pct"), 15.);
    // Just above the Z2 floor plus 0.2 mm leave. The previous warning
    // was at X0 Y7.69. Probe the opposite neck at the same depth too.
    for y in [7.69, -7.69] {
        let clearance = boss_sweep_clearance(&planned, [0., y, DEEP_FLOOR + 0.201]);
        assert!(
            clearance < -0.001,
            "uncut neck at Y{y}, clearance {clearance}"
        );
    }
    // The warning threshold applies to each connected region.
    let area = largest_boss_gap(&planned).area_mm2;
    assert!(area > 0. && area < 16., "{area} mm²");
    assert!(outcome(&planned, PICKED)["stockLeft"].is_null());
}

/// A tighter engagement cap leaves a significant reachable region.
/// The marker must land on material that the planned cutter never touched.
#[test]
fn roughing_locates_engagement_limited_stock_beside_a_boss() {
    let planned = rough_boss_pocket(Some(10.));
    assert_eq!(allowance(&planned, PICKED, "max_engagement_pct"), 10.);
    let warning = &outcome(&planned, PICKED)["stockLeft"];
    let text = warning["text"].as_str().unwrap_or_default();
    assert_eq!(
        text, "Stock left: no further cut found within the radial engagement setting",
        "{warning}"
    );
    let [x, y, z] = [0, 1, 2].map(|axis| warning["xyzPart"][axis].as_f64().unwrap());
    assert!(x.abs() < 4. && (4. ..12.).contains(&y.abs()), "{warning}");
    let gap = largest_boss_gap(&planned);
    assert!(gap.area_mm2 >= 16., "{warning}");
    // The stock top is 1 mm above the 12 mm plate.
    assert!((z - (13. + gap.level_depth_mm)).abs() < 1e-6, "{warning}");
    assert!((DEEP_FLOOR..12.).contains(&z), "{warning}");
    // A centre at (±3.5, ±7.6) clears both the R4 boss and Y±12 wall
    // with the 0.3 mm allowance. Its cutter disc reaches the marker.
    assert!((x.abs() - 3.5).hypot(y.abs() - 7.6) < 4., "{warning}");
    let clearance = boss_sweep_clearance(&planned, [x, y, z + 0.001]);
    assert!(clearance > 0.001, "{warning} has clearance {clearance}");
}

/// A keep-out under the part is kept off only by the levels that come
/// down to it. A fixture plate under the pocket coupon, 60 x 20 across its
/// middle, used to keep every level off its footprint, the pocket included;
/// the pocket is now roughed to its floor above it.
#[test]
fn a_keep_out_below_the_part_keeps_out_only_the_levels_that_reach_it() {
    let coupon = Coupon::open_with(
        POCKET,
        Job {
            fixtures: serde_json::from_value(json!({"items":[{
                "id":"plate", "name":"Fixture plate", "kind":"box", "center":[0, 0],
                "size":[60, 20], "zMin":-6, "zMax":-1, "frame":"model",
                "appliesTo":"all", "setup":"top"
            }]}))
            .unwrap(),
            ..Job::default()
        },
    );
    let planned = coupon.plan(vec![picked("top", json!({}), Some("em8"))]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    // Over the plate's footprint, in the pocket, down to its floor.
    let ends = cut_ends(&planned, PICKED);
    assert!(
        ends.iter()
            .any(|point| point.x.abs() < 6. && point.y.abs() < 3. && point.z < POCKET_FLOOR + 0.5),
        "the pocket over the fixture plate was not roughed to its floor"
    );
}

/// A pick on the part kept linked (#83): a face gives its deepest point, an
/// edge the place along it, a point itself. On the deep pocket, a point
/// picked 1 mm under the plate makes a pencil's stickout reach it.
#[test]
fn a_picked_reach_point_sets_how_far_the_tool_reaches() {
    use chipwise_cam::spec::resolve_part_pick;
    let coupon = Coupon::open(DEEP_POCKET);
    let part = &coupon.part;
    let down = [0.0, 0.0, -1.0];
    // The deepest point of every face is at or above the pocket floor, and
    // the floor's own is on it.
    let faces = part.analysis["faces"].as_array().unwrap();
    let lowest = faces
        .iter()
        .filter_map(|face| resolve_part_pick(part, &json!({"face": face["id"]}), down))
        .map(|point| point[2])
        .fold(f64::INFINITY, f64::min);
    assert!((lowest - 0.0).abs() < 1e-6, "lowest face point Z{lowest}");
    assert_eq!(
        resolve_part_pick(part, &json!({"point": [1.0, 2.0, 3.0]}), down),
        Some([1.0, 2.0, 3.0])
    );
    let edge = resolve_part_pick(part, &json!({"edge": "edge-0", "at": 0.5}), down);
    assert!(
        edge.is_some_and(|p| p.iter().all(|v| v.is_finite())),
        "{edge:?}"
    );
    assert_eq!(resolve_part_pick(part, &json!({"face": 9999}), down), None);

    // Reach Z-1 from a stock top 1 mm over the 12 mm plate, past the
    // plate's foot that the pencil reaches on its own.
    let mut pencil = Operation {
        id: PICKED.into(),
        setup: "top".into(),
        targets: Some(Default::default()),
        ..Operation::new(OpKind::Pencil)
    };
    let stickout = |pencil: Operation| {
        let planned = coupon.plan(vec![pencil]);
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == PICKED)
            .unwrap();
        op.calculated
            .as_ref()
            .unwrap_or_else(|| panic!("{}", outcome(&planned, PICKED)))["minimum_stickout_mm"]
            .as_f64()
            .unwrap_or_else(|| panic!("{:?}", op.calculated))
    };
    let unpicked = stickout(pencil.clone());
    pencil
        .overrides
        .insert("reach_point".into(), json!([0.0, 0.0, -1.0]));
    let picked = stickout(pencil);
    assert!(
        picked >= 14.0 + 1.0 - 1e-6 && picked > unpicked,
        "{unpicked} -> {picked}"
    );
}

// The chamfered plate's top face (40 x 30, centred on the setup) ends at
// 1 mm chamfers, not at open edges. Roughing picked on it overhangs the
// chamfers out to the part's outline, so a finish of the face that follows
// meets no band of stock along its edges (#59).
#[test]
fn picked_floor_roughing_overhangs_a_chamfered_edge() {
    let coupon = Coupon::open(CHAMFERED);
    let finish = coupon.suggestion("top", "flat_finish");
    let planned = coupon.plan(vec![
        picked("top", json!({"faces":[CHAMFERED_TOP]}), Some("em8")),
        suggested(&finish),
    ]);
    assert_eq!(outcome(&planned, PICKED)["status"], "planned");
    let ends = cut_ends(&planned, PICKED);
    let (x_min, x_max) = extent(&ends, |point| point.x);
    let (y_min, y_max) = extent(&ends, |point| point.y);
    assert!(
        x_min <= -16. && x_max >= 16. && y_min <= -11. && y_max >= 11.,
        "centres span X {x_min:.3}..{x_max:.3}, Y {y_min:.3}..{y_max:.3}"
    );
    let result = outcome(&planned, &finish);
    assert_eq!(result["status"], "planned", "{result}");
}

#[test]
fn mixed_bore_roughing_reaches_the_counterbore_seat_and_blind_floor() {
    let coupon = Coupon::open(BORES);
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked(
            "top",
            json!({"features":[BORE_FEATURE,"holes:7.8"]}),
            Some("em6"),
        ),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let ends = cut_ends(&planned, PICKED);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    for (side, z) in [(-1., 6.), (1., 8.)] {
        let bottom = ends
            .iter()
            .filter(|point| point.x * side > 0.)
            .map(|point| point.z)
            .fold(f64::INFINITY, f64::min);
        assert!(
            (bottom - z - leave).abs() < 0.02,
            "side={side}, bottom={bottom}, expected {}",
            z + leave
        );
    }
}

#[test]
fn motor_mount_roughing_visits_both_counterbore_depths() {
    let coupon = Coupon::open(include_bytes!(
        "../../../cam/fixtures/coupons/motor-seats.step"
    ));
    let features: Vec<_> = coupon.part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["family"] == "holes")
        .map(|f| &f["id"])
        .collect();
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked("top", json!({"features":features}), None),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "planned", "{result}");
    let ends = cut_ends(&planned, PICKED);
    let leave = allowance(&planned, PICKED, "bottom_allowance_mm");
    for (x, y, z, r) in [
        (0., 0., 7.5, 11.25),
        (-15.5, -15.5, 6.7, 3.25),
        (15.5, -15.5, 6.7, 3.25),
        (-15.5, 15.5, 6.7, 3.25),
        (15.5, 15.5, 6.7, 3.25),
    ] {
        let bottom = ends
            .iter()
            .filter(|point| (point.x - x).hypot(point.y - y) < r)
            .map(|point| point.z)
            .fold(f64::INFINITY, f64::min);
        assert!(
            (bottom - z - leave).abs() < 0.02,
            "seat at ({x},{y}), bottom={bottom}, expected {}",
            z + leave
        );
    }
}

fn bounded_boss_pocket(extra: f64, stepdown: f64) -> (Coupon, Operation) {
    let job = Job {
        stock: chipwise_cam::Stock::grown([2., 2., 1.], [2., 2., extra]),
        ..Job::default()
    };
    let coupon = Coupon::open_with(
        include_bytes!("../../../cam/fixtures/coupons/boss-pocket.step"),
        job,
    );
    let rim = face_loops(&coupon, 8.)
        .into_iter()
        .find(|chain| chain.edges.len() == 8)
        .expect("rounded pocket perimeter");
    let mut op = bounded(&rim, "em4");
    for (key, value) in [
        ("stepdown_mm", stepdown),
        ("bottom_allowance_mm", 0.2),
        ("radial_allowance_mm", 0.25),
    ] {
        op.overrides.insert(key.into(), json!(value));
    }
    (coupon, op)
}

fn check_boss_path(planned: &Planned, expected: [f64; 2]) {
    assert_eq!(
        outcome(planned, PICKED)["status"],
        "planned",
        "{}",
        outcome(planned, PICKED)
    );
    let ends = cut_ends(planned, PICKED);
    let (deepest, highest) = extent(&ends, |p| p.z);
    assert!((deepest - expected[0]).abs() < 0.01, "{deepest}");
    assert!((highest - expected[1]).abs() < 0.01, "{highest}");
    let mut over_centre = false;
    let mut wall_top = f64::NEG_INFINITY;
    let mut wall_bottom = f64::INFINITY;
    let centre = chipwise_geom::Point2::new(5., 2.);
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == PICKED)
        .unwrap();
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for motion in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
            for pair in motion.curve.flatten(0.001).windows(2) {
                let chord = chipwise_geom::Seg2::Line {
                    from: pair[0].truncate(),
                    to: pair[1].truncate(),
                };
                // Boss radius 3, cutter radius 2, plus radial allowance.
                let d = chord.closest_point(centre).distance(centre);
                if pair[0].z.min(pair[1].z) < 12.2 - 1e-8 {
                    assert!(d >= 5.25 - 0.01, "{chord:?} at {d}");
                    if d < 5.3 {
                        wall_top = wall_top.max(pair[0].z);
                        wall_bottom = wall_bottom.min(pair[0].z);
                    }
                } else {
                    over_centre |= d < 2. && (pair[0].z - 12.2).abs() < 1e-8;
                }
            }
        }
    }
    assert!(
        (wall_bottom - deepest).abs() < 1e-8,
        "no cut beside the boss at Z{deepest}"
    );
    if expected[1] < 12.2 {
        assert!(
            (wall_top - highest).abs() < 1e-8,
            "no cut beside the boss at Z{highest}"
        );
    } else {
        assert!(over_centre, "the cap above the boss is still standing");
    }
}

#[test]
fn a_boundary_around_a_boss_preserves_its_allowance_from_an_oversized_blank() {
    // The cutter crosses the boss only while trimming the extra stock
    // to its axial leave. The deeper layers leave the wall standing.
    let (coupon, op) = bounded_boss_pocket(1., 1.);
    check_boss_path(&coupon.plan(vec![op]), [8.2, 12.2]);
}

#[test]
fn a_first_step_just_above_the_boss_still_respects_its_wall_allowance() {
    // Start at the axial stop. Two 0.16 mm steps to the programmed
    // bottom plus leave put the first cut above the boss but below
    // its Z12.2 guard. The cutter must already stay beside it.
    let (coupon, mut op) = bounded_boss_pocket(0.2, 0.16);
    op.overrides.insert("floor_z_mm".into(), json!(-0.52));
    check_boss_path(&coupon.plan(vec![op]), [11.88, 12.04]);
}
