//! Roughing aimed at a picked pocket, floor or bore, planned on coupons with
//! only the operations each test names. The expected positions come from the
//! coupon dimensions in `cam/fixtures/coupons/make_coupons.py`.

use chipwise_cam::{Job, Operation, Part, Planned, Planner, analyse_step};
use chipwise_geom::Point3;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::{Value, json};

#[path = "support/wavefront.rs"]
mod wavefront;

const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");
const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
const PROFILE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/profile.step");
const BORES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bores.step");

const PICKED: &str = "3c1275d1-1008-407e-ba03-abb216640731";
const WHOLE: &str = "8f0e0f6f-5f0b-4c3a-9a43-0f6f3e1f7a10";

/// A coupon with its suggested job. Tests enable what they plan.
struct Coupon {
    part: Part,
    suggested: Job,
}

impl Coupon {
    fn open(step: &[u8]) -> Self {
        let part = analyse_step(step).unwrap();
        let suggested = Planner::default()
            .outline(&part, Job::default(), wavefront::registry())
            .unwrap()
            .job;
        Self { part, suggested }
    }

    /// The suggested operation of this kind in a setup.
    fn suggestion(&self, setup: &str, kind: &str) -> String {
        let mut found = self
            .suggested
            .operations
            .iter()
            .filter(|op| op.setup == setup && op.kind == kind);
        let op = found
            .next()
            .unwrap_or_else(|| panic!("{setup} has no {kind}"));
        assert!(found.next().is_none(), "{setup} has several {kind}");
        op.id.clone()
    }

    /// A job that runs exactly these operations, in this order. Suggested
    /// operations are named by ID; others are added.
    fn job(&self, sequence: Vec<Operation>) -> Job {
        let mut job = self.suggested.clone();
        job.prefs.keep_operation_order = true;
        for op in &mut job.operations {
            op.enabled = false;
        }
        for (place, step) in sequence.into_iter().enumerate() {
            let op = match job.operations.iter().position(|op| op.id == step.id) {
                Some(index) => &mut job.operations[index],
                None => {
                    job.operations.push(step);
                    job.operations.last_mut().unwrap()
                }
            };
            op.enabled = true;
            op.order = Some(place as u32);
        }
        job
    }

    fn plan(&self, sequence: Vec<Operation>) -> Planned {
        Planner::default()
            .plan_preview_with_registry(&self.part, self.job(sequence), wavefront::registry())
            .unwrap()
    }

    fn outline(&self, sequence: Vec<Operation>) -> Planned {
        Planner::default()
            .outline(&self.part, self.job(sequence), wavefront::registry())
            .unwrap()
    }
}

/// A suggested operation, by ID.
fn suggested(id: &str) -> Operation {
    Operation {
        id: id.into(),
        ..Operation::default()
    }
}

/// Roughing aimed at picks, with a named tool or the planner's choice.
fn picked(setup: &str, targets: Value, tool: Option<&str>) -> Operation {
    let mut op = Operation {
        id: PICKED.into(),
        setup: setup.into(),
        kind: "roughing".into(),
        targets: Some(serde_json::from_value(targets).unwrap()),
        ..Operation::default()
    };
    if let Some(tool) = tool {
        op.overrides.insert("tool".into(), json!(tool));
    }
    op
}

fn outcome<'a>(planned: &'a Planned, id: &str) -> &'a Value {
    planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no outcome"))
}

fn geometry<'a>(planned: &'a Planned, id: &str) -> &'a Value {
    planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["operations"].as_array().unwrap())
        .find(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no geometry"))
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

/// The IDs of a setup's toolpaths, in program order.
fn program(planned: &Planned, setup: &str) -> Vec<String> {
    planned
        .programs
        .iter()
        .find(|program| program.setup == setup)
        .unwrap_or_else(|| panic!("{setup} has no program"))
        .toolpaths
        .iter()
        .map(|path| path.op.0.clone())
        .collect()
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
    let aimed = |coupon: &Coupon, targets: Value| {
        let outline = coupon.outline(vec![picked("top", targets.clone(), Some("em8"))]);
        let target = geometry(&outline, PICKED).clone();
        assert!(
            target["refusal"].is_null(),
            "{targets}: {}",
            target["refusal"]
        );
        target
    };
    let by_feature = aimed(&pocket, json!({"features":[POCKET_FEATURE]}));
    let by_floor = aimed(&pocket, json!({"faces":[POCKET_FLOOR_FACE]}));
    // Stock stands 1 mm over the 10 mm part, so the floor is 5 mm down.
    assert_eq!(by_floor["selected_floor_z"], POCKET_FLOOR - 11.);
    assert_eq!(by_feature["selected_floor_z"], by_floor["selected_floor_z"]);
    assert_eq!(by_feature["roughing_region"], by_floor["roughing_region"]);
    assert!(by_floor["roughing_bores"].is_null(), "{by_floor}");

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

// The profile coupon's step is a 3 mm wide open shelf, 2 mm down. A tool
// that cannot reach its floor inside the allowances is refused by name.
#[test]
fn open_step_roughing_refuses_a_tool_that_cannot_reach_the_floor() {
    let coupon = Coupon::open(PROFILE);
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        picked("top", json!({"faces":[11]}), Some("em12")),
    ]);
    let result = outcome(&planned, PICKED);
    assert_eq!(result["status"], "refused", "{result}");
    assert!(
        result["reason"]
            .as_str()
            .unwrap()
            .contains("The selected tool cannot reach the picked roughing floor"),
        "{result}"
    );
    assert_eq!(program(&planned, "top").len(), 1, "only facing is planned");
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

/// Whichever of the bore's two operations runs second finds nothing left
/// to cut. It is skipped with that reason, stays enabled and blocks nothing.
/// With `flip`, the job goes on to the flipped setup, which still plans.
fn second_bore_cut_is_skipped(adaptive_first: bool, flip: bool) {
    let coupon = Coupon::open(BORES);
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
    if flip {
        // The flip grips the walls the outside profile cuts.
        sequence.push(suggested(&coupon.suggestion("top", "outside_profile")));
        sequence.push(suggested(&coupon.suggestion("bottom", "facing")));
    }
    let planned = coupon.plan(sequence);

    let cut = outcome(&planned, first);
    assert_eq!(cut["status"], "planned", "{cut}");
    let skipped = outcome(&planned, second);
    assert_eq!(skipped["status"], "skipped", "{skipped}");
    assert_eq!(skipped["reason"], "No material remaining.", "{skipped}");
    assert_eq!(skipped["diagnostic"]["code"], "no_material_remaining");
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == second)
        .unwrap();
    assert!(op.enabled, "the skipped operation stays in the job");
    let top = program(&planned, "top");
    assert_eq!(top.len(), if flip { 3 } else { 2 }, "{top:?}");
    assert_eq!(top[1], first);
    assert!(
        planned.readiness["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|blocker| blocker["target"]["op"] != second
                && blocker["kind"] != "missing_predecessor_stock"),
        "{}",
        planned.readiness
    );
    if flip {
        let flipped = outcome(&planned, &coupon.suggestion("bottom", "facing"));
        assert_eq!(flipped["status"], "planned", "{flipped}");
        assert_eq!(program(&planned, "bottom").len(), 1);
    }
}

#[test]
fn suggested_bore_is_skipped_after_roughing_clears_it() {
    second_bore_cut_is_skipped(true, false);
}

#[test]
fn picked_bore_roughing_is_skipped_after_the_suggested_bore_and_the_flip_still_plans() {
    second_bore_cut_is_skipped(false, true);
}
