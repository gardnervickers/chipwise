//! Rotary Finish on bar coupons with known cap faces, radial contact and
//! inaccessible features. Check mixed selections with both ball and flat
//! cutters, then plan again on the reachable subset.

use std::time::{Duration, Instant};

use chipwise_cam::{
    Job, OperationTargets, Part, Planner, analyse_step, analyse_step_with_mesh_limit,
    engine::NextRegistry, intent::Target, spec::targets::ROTARY_FINISH,
};
use serde_json::{Value, json};

/// Each coupon plans in well under this on a loaded machine.
const PLAN_LIMIT: Duration = Duration::from_secs(10);

struct Outcome {
    status: String,
    reason: String,
    notes: Vec<String>,
    took: Duration,
}

fn coupon(step: &[u8]) -> Part {
    analyse_step(step).unwrap()
}

/// A job picking the coupon's faces other than transverse caps, and the
/// finish's id.
fn finish_job(part: &Part, tool: &str, stepover: Option<f64>) -> (Job, String) {
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 12.4}, "length": {"grow": 0.5}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": {"reference": "stock", "xy": "min_min", "z": "top"}
        }],
        "workholding": "none"
    }))
    .unwrap();
    let faces = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| {
            face["kind"] != "plane"
                || face["direction"][0].as_f64().unwrap_or_default().abs() < 1.0 - 1e-9
        })
        .map(|face| face["id"].as_u64().unwrap())
        .collect();
    let picks = OperationTargets {
        faces,
        ..Default::default()
    };
    let mut overrides: serde_json::Map<String, Value> =
        [("tool", json!(tool)), ("rotaryExtent", json!("full_turn"))]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
    if let Some(stepover) = stepover {
        overrides.insert("stepover".into(), json!(stepover));
    }
    let id = job
        .add_operation(ROTARY_FINISH.as_str(), "top", picks, None, overrides)
        .unwrap();
    (job, id)
}

fn outcome(planned: &chipwise_cam::Planned, id: &str, took: Duration) -> Outcome {
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    // The operation's own limit notes.
    let notes = planned.readiness["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|note| note["kind"] == "limit" && note["target"]["op"] == id)
        .filter_map(|note| note["text"].as_str().map(str::to_owned))
        .collect();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Outcome {
        status: text(&outcome["status"]),
        reason: text(&outcome["reason"]),
        notes,
        took,
    }
}

const ECCENTRIC: &[u8] = include_bytes!("../../../cam/fixtures/coupons/rot-eccentric.step");
const JOURNAL_STEP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/rot-journal-step.step");
const GROOVE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/rot-groove.step");
const SLOT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/rot-slot.step");

fn finishes(name: &str, step: &[u8], tool: &str, across: &[u64], unreached: &[u64]) {
    finishes_part(name, &coupon(step), tool, across, unreached);
}

fn finishes_part(name: &str, part: &Part, tool: &str, across: &[u64], unreached: &[u64]) {
    let stepover = if tool == "bm3" { 0.5 } else { 2.0 };
    let (mut job, id) = finish_job(part, tool, Some(stepover));
    let registry = NextRegistry::with_builtin_strategies();
    let mut with_caps = job.clone();
    let picked = &mut with_caps.operations[0].targets.as_mut().unwrap().faces;
    picked.extend(across);
    picked.sort_unstable();
    let planned = Planner::default()
        .plan_preview_with_registry(part, with_caps, &registry)
        .unwrap();
    let rejected = outcome(&planned, &id, Duration::ZERO);
    let ids = |faces: &[u64]| {
        faces
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    assert!(
        rejected
            .reason
            .contains(&format!("Picked faces ({}) lie across", ids(across))),
        "{name} ({tool}): {}",
        rejected.reason
    );
    assert!(
        planned
            .programs
            .iter()
            .all(|program| { program.toolpaths.iter().all(|path| path.op.0 != id) })
    );

    if !unreached.is_empty() {
        let estimates = Planner::default()
            .rotary_finish_estimates(part, &job, &id, &[tool.to_owned()], &registry)
            .unwrap();
        let estimate = &estimates[0];
        assert_ne!(estimate["status"], "estimated", "{name}: {estimate}");
        let reason = estimate["reason"].as_str().unwrap();
        assert!(
            reason.contains(&format!(
                "radial cutting contact with this tool on picked faces ({}).",
                ids(unreached)
            )),
            "{name}: {reason}"
        );
        job.operations[0]
            .targets
            .as_mut()
            .unwrap()
            .faces
            .retain(|face| !unreached.contains(face));
    }
    let expected = job.operations[0].targets.as_ref().unwrap().faces.clone();
    let started = Instant::now();
    let planned = Planner::default()
        .plan_preview_with_registry(part, job, &registry)
        .unwrap();
    let outcome = outcome(&planned, &id, started.elapsed());
    assert_eq!(outcome.status, "planned", "{name}: {}", outcome.reason);
    assert!(
        outcome.took < PLAN_LIMIT,
        "{name} planned in {:?}",
        outcome.took
    );
    assert!(
        planned.programs[0]
            .toolpaths
            .iter()
            .any(|path| path.op.0 == id)
    );
    assert!(outcome.notes.is_empty(), "{name}: {:?}", outcome.notes);
    let intent = planned.operation_outcomes[0].intent().unwrap();
    let Target::RotaryFinish(finish) = &intent.target else {
        panic!("{name}: unexpected machining intent {intent:?}");
    };
    assert_eq!(
        finish
            .band
            .faces
            .iter()
            .map(|face| u64::from(face.0))
            .collect::<Vec<_>>(),
        expected,
        "{name} ({tool})"
    );
    assert!(finish.band.across_axis.is_empty());
    assert!(finish.band.unreached.is_empty());
}

#[test]
fn coupon_rotary_finish_eccentric_ball_mill() {
    finishes("eccentric", ECCENTRIC, "bm3", &[1, 2, 4], &[]);
}

#[test]
fn coupon_rotary_finish_eccentric_flat_end_mill() {
    // The collar's 3 mm tangent line can touch inside the 6 mm flat
    // even when the locator reports only its endpoint on the shoulder.
    finishes("eccentric", ECCENTRIC, "em6", &[1, 2, 4], &[]);
}

#[test]
fn coupon_rotary_finish_eccentric_finer_mesh_and_smaller_flat() {
    let part = analyse_step_with_mesh_limit(ECCENTRIC, 0.005).unwrap();
    assert_ne!(part.mesh["indices"], coupon(ECCENTRIC).mesh["indices"]);
    finishes_part("remeshed eccentric", &part, "em4", &[1, 2, 4], &[]);
}

#[test]
fn coupon_rotary_finish_journal_step_ball_mill() {
    finishes("journal step", JOURNAL_STEP, "bm3", &[1, 2, 4], &[]);
}

#[test]
fn coupon_rotary_finish_journal_step_flat_end_mill() {
    finishes("journal step", JOURNAL_STEP, "em6", &[1, 2, 4], &[]);
}

#[test]
fn coupon_rotary_finish_groove_ball_mill() {
    finishes("groove", GROOVE, "bm3", &[1, 2, 4, 6], &[]);
}

/// The 6 mm flat is wider than the 5 mm groove, leaving its floor out.
#[test]
fn coupon_rotary_finish_groove_flat_end_mill() {
    finishes("groove", GROOVE, "em6", &[1, 2, 4, 6], &[3]);
}

#[test]
fn coupon_rotary_finish_slot_ball_mill() {
    finishes("slot", SLOT, "bm3", &[1, 3], &[2, 4]);
}

/// The 6 mm flat is wider than the 4 mm slot, leaving out its floor and walls.
#[test]
fn coupon_rotary_finish_slot_flat_end_mill() {
    finishes("slot", SLOT, "em6", &[1, 3], &[2, 4, 5]);
}

/// Each tool's cost on the eccentric coupon, from its reach map alone and
/// without laying out a toolpath: the flat end mill's rows step nearly its
/// width on the round and take a fraction of the ball's time.
#[test]
fn coupon_rotary_finish_estimates_compare_tools() {
    let part = coupon(ECCENTRIC);
    let (job, id) = finish_job(&part, "bm3", None);
    let tools = ["bm3".to_owned(), "em6".to_owned()];
    let estimates = Planner::default()
        .rotary_finish_estimates(
            &part,
            &job,
            &id,
            &tools,
            &NextRegistry::with_builtin_strategies(),
        )
        .unwrap();
    let minutes = |index: usize| estimates[index]["estimate"]["minutes"].as_f64().unwrap();
    let rows = |index: usize| estimates[index]["estimate"]["rows"].as_u64().unwrap();
    assert_eq!(estimates[0]["toolId"], "bm3");
    assert!(minutes(1) < 0.5 * minutes(0), "{estimates:?}");
    assert!(rows(1) < rows(0), "{estimates:?}");
    // The job itself is unchanged: its finish still holds the ball.
    assert!(
        job.operations
            .iter()
            .all(|op| !op.overrides.contains_key("rotary_estimate_only"))
    );
}

const BAR_FLAT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat.step");

/// The toolpath of a rotary finish of the 12 mm bar's flat with these
/// overrides.
fn flat_path(overrides: Value) -> chipwise_toolpath::Toolpath {
    let part = coupon(BAR_FLAT);
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 12.4}, "length": {"grow": 0.5}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": {"reference": "stock", "xy": "min_min", "z": "top"}
        }],
        "workholding": "none"
    }))
    .unwrap();
    // The flat faces down.
    let flat = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "plane" && face["direction"][2].as_f64() == Some(-1.0))
        .and_then(|face| face["id"].as_u64())
        .unwrap();
    let picks = OperationTargets {
        faces: vec![flat],
        ..Default::default()
    };
    let id = job
        .add_operation(
            ROTARY_FINISH.as_str(),
            "top",
            picks,
            None,
            overrides.as_object().unwrap().clone(),
        )
        .unwrap();
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes))
        .clone()
}

/// The cutting moves of a rotary finish of the 12 mm bar's flat with these
/// overrides, as (start, end, whether the rotary turns during the move).
fn flat_cuts(overrides: Value) -> Vec<(chipwise_geom::Point3, chipwise_geom::Point3, bool)> {
    use chipwise_toolpath::{MoveKind, Span};
    let path = flat_path(overrides);
    let mut cuts = Vec::new();
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => cuts.extend(
                moves
                    .iter()
                    .filter(|motion| motion.kind == MoveKind::Cut)
                    .map(|motion| (motion.curve.start(), motion.curve.end(), false)),
            ),
            Span::Simultaneous { samples, .. } => cuts.extend(
                samples
                    .windows(2)
                    .filter(|pair| pair[1].kind == MoveKind::Cut)
                    .map(|pair| (pair[0].tip, pair[1].tip, pair[0].axis != pair[1].axis)),
            ),
            _ => {}
        }
    }
    cuts
}

/// Lines along the axis finish the flat with the rotary still while each
/// cuts, and one way only unless both ways are asked for (A3, #322).
#[test]
fn coupon_rotary_finish_lines_along_the_axis_cut_one_way_with_a_locked() {
    // Moves on the part; one-way lines travel back above it, 6 mm out.
    let on_part = |cuts: Vec<(chipwise_geom::Point3, chipwise_geom::Point3, bool)>| {
        cuts.into_iter()
            .filter(|(from, to, _)| from.y.hypot(from.z).max(to.y.hypot(to.z)) < 6.05)
            .collect::<Vec<_>>()
    };
    let along = on_part(flat_cuts(json!({"tool": "em6", "rotary_layout": "along"})));
    assert!(!along.is_empty());
    assert!(along.iter().all(|(_, _, turning)| !turning), "{along:?}");
    // Every cut along the bar runs the same way.
    let ways: Vec<f64> = along
        .iter()
        .map(|(from, to, _)| to.x - from.x)
        .filter(|dx| dx.abs() > 0.5)
        .collect();
    assert!(ways.len() > 2, "{along:?}");
    assert!(
        ways.iter().all(|dx| dx.signum() == ways[0].signum()),
        "{ways:?}"
    );
    // Both ways when asked.
    let zigzag = on_part(flat_cuts(
        json!({"tool": "em6", "rotary_layout": "along", "linking": "zigzag"}),
    ));
    let ways: Vec<f64> = zigzag
        .iter()
        .map(|(from, to, _)| to.x - from.x)
        .filter(|dx| dx.abs() > 1.0e-5)
        .collect();
    assert!(ways.iter().any(|dx| *dx > 0.0) && ways.iter().any(|dx| *dx < 0.0));
}

/// A ball held 0.75 mm beside the rotary axis finishes the eccentric round
/// with its axis line passing the rotary axis at that distance throughout,
/// so it never cuts with its dead centre (A4, #323).
#[test]
fn coupon_rotary_finish_contact_offset_keeps_the_ball_off_its_centre() {
    use chipwise_toolpath::{MoveKind, Span};
    let part = coupon(ECCENTRIC);
    let (mut job, id) = finish_job(&part, "bm3", None);
    let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    op.overrides.insert("contact_offset_mm".into(), json!(0.75));
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
    let mut checked = 0;
    for span in &path.spans {
        let poses: Vec<(chipwise_geom::Point3, chipwise_geom::Vec3)> = match span {
            Span::Simultaneous { samples, .. } => samples
                .iter()
                .filter(|sample| sample.kind == MoveKind::Cut)
                .map(|sample| (sample.tip, sample.axis.get()))
                .collect(),
            Span::ConstantAxis { moves, axis, .. } => moves
                .iter()
                .filter(|motion| motion.kind == MoveKind::Cut)
                .map(|motion| (motion.curve.start(), axis.get()))
                .collect(),
            _ => Vec::new(),
        };
        for (tip, axis) in poses {
            // The tool's axis line's distance from the X axis.
            let normal = axis.cross(chipwise_geom::Vec3::X);
            if normal.length() < 1e-9 {
                continue;
            }
            let distance = (tip - chipwise_geom::Point3::ZERO)
                .dot(normal.normalize())
                .abs();
            assert!(
                (distance - 0.75).abs() < 0.05,
                "axis line {distance} mm from the axis"
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked}");
}

/// Arcs across the flat cut one way. Between them the tool rises just clear
/// of the 12.4 mm bar and the rotary turns back, then the tool comes down
/// onto the next row along it from just above the stock: never out to a
/// retract height for each row, and never a plunge or helix in place.
#[test]
fn coupon_rotary_finish_sector_rows_turn_back_just_clear_of_the_bar() {
    use chipwise_toolpath::{MoveKind, Span};
    let path = flat_path(json!({"tool": "bm3"}));
    let mut moves = Vec::new();
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves: list, .. } => moves.extend(
                list.iter()
                    .map(|motion| (motion.kind, motion.curve.start(), motion.curve.end())),
            ),
            Span::Simultaneous { samples, .. } => moves.extend(
                samples
                    .windows(2)
                    .map(|pair| (pair[1].kind, pair[0].tip, pair[1].tip)),
            ),
            other => eprintln!("span {other:?}"),
        }
    }
    // The bar's axis is the X axis; its stock is 12.4 mm across.
    let radius = |p: chipwise_geom::Point3| p.y.hypot(p.z);
    let count = |kind| moves.iter().filter(|m| m.0 == kind).count();
    // In once and out once; every other move stays within 1.5 mm of the bar.
    // The way in may drop through air as a link.
    assert_eq!(count(MoveKind::Rapid), 2, "{moves:?}");
    assert!(count(MoveKind::Plunge) <= 1, "{moves:?}");
    let farthest = moves
        .iter()
        .skip_while(|m| matches!(m.0, MoveKind::Rapid | MoveKind::Link))
        .filter(|m| m.0 != MoveKind::Rapid && m.0 != MoveKind::Plunge)
        .map(|m| radius(m.1).max(radius(m.2)))
        .fold(0.0, f64::max);
    assert!(farthest < 6.2 + 1.5, "{farthest}");
    // The ramps come down while the rotary turns: far more travel around
    // the bar than toward it.
    let (mut down, mut around) = (0.0, 0.0);
    for &(_, from, to) in moves.iter().filter(|m| m.0 == MoveKind::Ramp) {
        down += (radius(from) - radius(to)).abs();
        around += (from - to).length();
    }
    assert!(
        count(MoveKind::Ramp) > 0 && down < 0.2 * around,
        "{down} {around}"
    );
}

/// The finish keeps the tool off the chuck holding the bar: with the bar
/// stuck out only 1 mm, the band stops short of the jaws by the width of
/// the tool that comes within their reach, and says so (#343).
#[test]
fn coupon_rotary_finish_stops_short_of_the_chuck() {
    use chipwise_toolpath::{MoveKind, Span};
    let part = coupon(JOURNAL_STEP);
    let nearest_cut = |tool: &str, chuck: Option<f64>| {
        let (mut job, id) = if tool == "bm3" {
            radial_helix(&part, tool, 0.5)
        } else {
            finish_job(&part, tool, Some(2.0))
        };
        if let Some(stick_out) = chuck {
            job.setups[0].chuck =
                Some(serde_json::from_value(json!({"stickOut": stick_out})).unwrap());
        }
        let planned = Planner::default()
            .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
            .unwrap();
        let outcome = outcome(&planned, &id, Duration::ZERO);
        assert_eq!(
            outcome.status, "planned",
            "{tool} {chuck:?} {}",
            outcome.reason
        );
        let path = planned.programs[0]
            .toolpaths
            .iter()
            .find(|path| path.op.0 == id)
            .unwrap();
        let nearest = path
            .spans
            .iter()
            .flat_map(|span| match span {
                Span::Simultaneous { samples, .. } => samples
                    .iter()
                    .filter(|sample| sample.kind == MoveKind::Cut)
                    .map(|sample| sample.tip.x)
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .fold(f64::INFINITY, f64::min);
        (nearest, outcome.notes)
    };
    for tool in ["em6", "bm3"] {
        let (free, notes) = nearest_cut(tool, None);
        assert!(
            notes.iter().all(|note| !note.contains("chuck")),
            "{notes:?}"
        );
        let (held, notes) = nearest_cut(tool, Some(1.0));
        let note = notes
            .iter()
            .find(|note| note.contains("short of the chuck"))
            .unwrap_or_else(|| panic!("{notes:?}"));
        // The holder is far wider than the 1 mm of bar between the
        // jaws and the part.
        assert!(held > free + 1.0, "{free} {held} {note}");
    }
}

/// The same pair of full circles must refuse Around and limit axial zig-zag.
#[test]
fn coupon_rotary_finish_circular_boundary_limits_axial_zigzag() {
    use chipwise_toolpath::{MoveKind, Span};

    let part = coupon(JOURNAL_STEP);
    let (mut job, id) = finish_job(&part, "bm3", Some(1.0));
    let caps = [1, 2];
    let chains = caps
        .into_iter()
        .map(|face| {
            let candidates = part.face_chains(face).unwrap();
            candidates
                .into_iter()
                .max_by(|a, b| {
                    let radius = |chain| {
                        let point = part.resolve_chain(chain).unwrap()[0];
                        point[1].hypot(point[2])
                    };
                    radius(a).total_cmp(&radius(b))
                })
                .unwrap()
        })
        .collect();
    job.operations[0].targets.as_mut().unwrap().chains = chains;
    let registry = NextRegistry::with_builtin_strategies();
    let rejected = Planner::default()
        .plan_preview_with_registry(&part, job.clone(), &registry)
        .unwrap();
    assert!(
        outcome(&rejected, &id, Duration::ZERO)
            .reason
            .contains("cannot follow a machining boundary")
    );
    let overrides = &mut job.operations[0].overrides;
    overrides.insert("rotary_layout".into(), json!("along"));
    overrides.insert("linking".into(), json!("zigzag"));
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    let outcome = outcome(&planned, &id, Duration::ZERO);
    assert_eq!(outcome.status, "planned", "{}", outcome.reason);
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap();
    let cuts: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .filter(|motion| motion.kind == MoveKind::Cut)
                .map(|motion| [motion.curve.start().x, motion.curve.end().x])
                .collect::<Vec<_>>(),
            Span::Simultaneous { samples, .. } => samples
                .windows(2)
                .filter_map(|pair| {
                    (pair[1].kind == MoveKind::Cut).then_some([pair[0].tip.x, pair[1].tip.x])
                })
                .collect(),
            _ => Vec::new(),
        })
        .flatten()
        .collect();
    assert!(!cuts.is_empty(), "empty bounded cut");
    assert!(
        cuts.iter().all(|x| (1.4..=10.6).contains(x)),
        "Cut endpoints ranged from {} to {}",
        cuts.iter().copied().fold(f64::INFINITY, f64::min),
        cuts.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
}

/// Supply the persisted operation keys for the authored pitch and extent.
fn radial_helix(part: &Part, tool: &str, pitch: f64) -> (Job, String) {
    let (mut job, id) = finish_job(part, tool, None);
    let settings = &mut job.operations[0].overrides;
    settings.remove("rotaryExtent");
    settings.insert("rotary_extent".into(), json!("full_turn"));
    settings.insert("stepover_mm".into(), json!(pitch));
    (job, id)
}

#[test]
fn radial_ball_follows_the_outer_journal_without_facet_dips_and_still_drops_at_the_step() {
    use chipwise_toolpath::{MoveKind, Span};
    let part = coupon(JOURNAL_STEP);
    let (mut job, id) = radial_helix(&part, "bm3", 0.5);
    job.setups[0].rotary_reversed = true;
    job.setups[0].axes.z.direction = [0., 0.6, 0.8];
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    let out = outcome(&planned, &id, Duration::ZERO);
    assert_eq!(out.status, "planned", "{}", out.reason);
    let mut outer = 0;
    let mut inner = 0;
    let mut worst = 0f64;
    for span in &planned.programs[0]
        .toolpaths
        .iter()
        .find(|p| p.op.0 == id)
        .unwrap()
        .spans
    {
        if let Span::Simultaneous { samples, .. } = span {
            for s in samples.iter().filter(|s| s.kind == MoveKind::Cut) {
                let r = s.tip.y.hypot(s.tip.z);
                if (2.0..10.0).contains(&s.tip.x) {
                    outer += 1;
                    worst = worst.max((r - 6.0).abs());
                }
                if (16.0..22.0).contains(&s.tip.x) && (r - 4.0).abs() < 0.1 {
                    inner += 1;
                }
            }
        }
    }
    assert!(
        outer > 100 && inner > 100,
        "{outer} outer and {inner} inner samples"
    );
    assert!(worst < 1e-8, "R6 journal deviates by {worst} mm");
}

#[test]
fn radial_ball_tracks_unbroken_arcs_beside_the_slot_flat_and_cross_bore() {
    use chipwise_toolpath::{MoveKind, Span};
    let part = coupon(include_bytes!("../../../cam/samples/shaft.step"));
    let (mut job, id) = radial_helix(&part, "bm6", 0.8);
    job.stock = serde_json::from_value(
        json!({"kind":"round","axis":"x","diameter":{"fixed":24.4},"length":{"grow":0.5}}),
    )
    .unwrap();
    let op = &mut job.operations[0];
    op.targets.as_mut().unwrap().faces = vec![0, 11, 2];
    op.overrides.extend(
        json!({"band_start_mm":2.0,"band_end_mm":-2.0})
            .as_object()
            .unwrap()
            .clone(),
    );
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    let out = outcome(&planned, &id, Duration::ZERO);
    assert_eq!(out.status, "planned", "{}", out.reason);
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|p| p.op.0 == id)
        .unwrap();
    let mut rapids = 0;
    assert!(planned.operation_outcomes[0]["cutOmissions"].is_null());
    let mut terminal_ring = 0;
    let mut counts = [0; 4];
    let mut worst = 0f64;
    for span in &path.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            rapids += moves.iter().filter(|m| m.kind == MoveKind::Rapid).count();
        }
        if let Span::Simultaneous { samples, .. } = span {
            for s in samples.iter().filter(|s| s.kind == MoveKind::Cut) {
                let p = s.tip;
                let r = p.y.hypot(p.z);
                if (p.x - 58.0).abs() < 1e-8 {
                    terminal_ring += 1;
                    assert!((r - 12.).abs() < 1e-8, "facet dip at exit {p:?}");
                }
                if (18.0..24.0).contains(&p.x) && p.z < 0.0 {
                    counts[0] += 1;
                    worst = worst.max((r - 12.0).abs());
                    assert_eq!(s.tag.source, vec![0]);
                }
                if (18.0..24.0).contains(&p.x) && p.z > 9.9 && r < 10.2 {
                    counts[1] += 1;
                }
                if (40.0..50.0).contains(&p.x) && p.z < -10.4 && r < 10.7 {
                    counts[2] += 1;
                }
                if (45.0..47.0).contains(&p.x) && p.y > 9.0 && r < 11.5 {
                    counts[3] += 1;
                }
            }
        }
    }
    assert_eq!(
        rapids, 2,
        "no retract at the handoff between solved and projected runs"
    );
    assert!(
        counts.iter().all(|c| *c > 0),
        "outer,slot,flat,bore: {counts:?}"
    );
    assert!(terminal_ring > 100);
    assert!(worst < 1e-8, "R12 journal deviates by {worst} mm");
}

#[test]
fn rotary_finish_warns_only_for_selected_material_the_ball_cannot_reach() {
    // A 3 mm ball fits the middle of this 5 mm groove but cannot finish
    // the square roots. The two shoulders are protected model geometry.
    let part = coupon(GROOVE);
    let (mut job, id) = radial_helix(&part, "bm3", 0.5);
    job.finish_tolerance_mm = 0.05;
    let registry = NextRegistry::with_builtin_strategies();
    let run = |planner: &mut Planner, job: &Job| {
        planner
            .plan_preview_with_registry(&part, job.clone(), &registry)
            .unwrap()
    };
    let mut warm = Planner::default();
    let first = run(&mut warm, &job);
    let kept = first.outcome("top", &id).unwrap();
    assert!(kept.path.is_some());
    let limit = kept.planning_finding.unwrap();
    assert_eq!(limit.code, chipwise_finding::code::BALL_OBSTRUCTION);
    assert_eq!(limit.face, Some(3));
    assert!(!limit.blocks_post());
    let at = limit.at.unwrap();
    assert_eq!(at.frame, chipwise_finding::Frame::Part);
    let [x, y, z] = at.xyz;
    assert!((9.5..14.5).contains(&x) && (4.0..4.3).contains(&y.hypot(z)));
    assert!(limit.observed.unwrap() > limit.limit.unwrap());
    let note = first.readiness["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "finish_coverage")
        .unwrap();
    assert_eq!(note["diagnostic"]["findingEvidence"]["id"], limit.id());
    assert_eq!(note["diagnostic"]["at"]["frame"], "setup");
    assert_eq!(note["target"]["op"], id);
    let original = job.clone();
    // Both lands still span the groove. Do not diagnose the omitted floor.
    job.operations[0]
        .targets
        .as_mut()
        .unwrap()
        .faces
        .retain(|f| *f != 3);
    let lands = run(&mut warm, &job);
    let other = lands.outcome("top", &id).unwrap();
    assert!(other.path.is_some() && other.planning_finding.is_none());
    let fresh = run(&mut Planner::default(), &job);
    assert_eq!(
        json!(lands.operation_outcomes),
        json!(fresh.operation_outcomes)
    );
    assert_eq!(other.path, fresh.outcome("top", &id).unwrap().path);
    let undo = run(&mut warm, &original);
    assert_eq!(
        undo.outcome("top", &id).unwrap().planning_finding,
        Some(limit)
    );
    assert_eq!(undo.outcome("top", &id).unwrap().path, kept.path);
}
