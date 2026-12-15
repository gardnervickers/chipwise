use std::collections::BTreeSet;

use chipwise_camcheck::{L4Options, posted::post_case};
use chipwise_camcore::{
    axis::Fixed,
    pipeline::{PlanErrorKind, Stage},
};
use chipwise_dexel::stock::StockShape;
use chipwise_gcode::{
    contract::{CutterCompensation, InterpretedProgram, Segment, SegmentKind},
    linuxcnc::interpret,
};
use chipwise_geom::{Point2, Unit3, plane2d::Seg2};
use chipwise_ops_prismatic::contour::{Compensation, Direction, Lead, Side};
use chipwise_toolpath::MoveKind;

use crate::{coupons::boss, oracle};

const WEAR: f64 = 0.05;
const WALL_TOLERANCE: f64 = 0.0003;

fn decode(source: &str, config: &chipwise_gcode::contract::MachineConfig) -> InterpretedProgram {
    let decoded = interpret(source, config);
    assert!(decoded.program_ended, "{:?}", decoded.diagnostics);
    assert!(decoded.diagnostics.is_empty(), "{:?}", decoded.diagnostics);
    decoded
}

fn segment_xy(segment: &Segment) -> Seg2 {
    let xy = |[x, y, _]: [f64; 3]| Point2::new(x, y);
    let [from, to] = [segment.start_work, segment.end_work].map(xy);
    match &segment.arc {
        Some(arc) => Seg2::Arc {
            from,
            to,
            center: xy(arc.center_work),
            ccw: segment.kind == SegmentKind::ArcCcw,
        },
        None => Seg2::Line { from, to },
    }
}

fn wall_distance(wall: Point2, segments: &[Segment], lines: &BTreeSet<usize>) -> f64 {
    segments
        .iter()
        .filter(|segment| lines.contains(&segment.line))
        .map(segment_xy)
        .map(|path| wall.distance(path.closest_point(wall)))
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn mixed_coupon_replays_nominal_and_signed_wear_on_each_wall() {
    let (mut case, mut contour) = boss();
    // Pre-cleared approach stock isolates the posted wall positions from
    // changing entry choices. Both sides use the same mixed line/arc outline.
    case.stock = StockShape::Box {
        min: [-3.0, -3.0, -1.5],
        max: [3.0, 3.0, -1.0],
    };
    contour.stepdown = -contour.floor;
    case.tools[0].definition.geometry.diameter = Some(0.5);
    case.tools[0].definition.geometry.shank_diameter = Some(0.5);
    let cutter_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    let walls: Vec<_> = contour.boundaries[0]
        .contour
        .segments()
        .iter()
        .map(|edge| edge.point_at(0.5))
        .collect();
    let chart = oracle::plane();
    let tool = case.tools[0].number();
    for side in [Side::Outside, Side::Inside] {
        contour.boundaries[0].side = side;
        for direction in [Direction::Climb, Direction::Conventional] {
            contour.direction = direction;
            for lead in [Lead::Line(0.35), Lead::ArcWithLine(0.3)] {
                let mut run = oracle::Run::xyz();
                // The existing boss mesh protects its outside. The inside
                // case measures the same analytic outline as a pocket wall.
                run.protect_part = side == Side::Outside;
                run.lead_in = lead;
                run.lead_out = lead;
                let mut post = |compensation| {
                    contour.compensation = compensation;
                    let path = oracle::plan(&case, &contour, &run, &Fixed(Unit3::Z), &chart)
                        .unwrap_or_else(|error| panic!("{side:?} {direction:?} {lead:?}: {error}"));
                    oracle::assign(&mut case, path, &[]);
                    post_case(
                        &case,
                        L4Options {
                            dialect: "linuxcnc-tcp",
                            ..L4Options::new(run.machine)
                        },
                    )
                    .unwrap()
                };

                let computer = post(Compensation::Computer);
                let wear = post(Compensation::Wear);
                let plain = decode(&computer.program.text, &computer.program.machine_config);
                let zero = decode(&wear.program.text, &wear.program.machine_config);
                assert_eq!(zero.segments.len(), plain.segments.len());
                for (actual, expected) in zero.segments.iter().zip(&plain.segments) {
                    assert_eq!(actual.start_work, expected.start_work);
                    assert_eq!(actual.end_work, expected.end_work);
                    assert_eq!(actual.arc, expected.arc);
                }

                let (on, expected_transition) = match direction {
                    Direction::Climb => ("G41", CutterCompensation::Left { register: tool }),
                    Direction::Conventional => {
                        ("G42", CutterCompensation::Right { register: tool })
                    }
                    Direction::BothWays { .. } => unreachable!("wear test uses one-way passes"),
                };
                let transitions = zero
                    .segments
                    .iter()
                    .filter_map(|segment| segment.compensation.map(|value| (segment, value)))
                    .collect::<Vec<_>>();
                assert_eq!(transitions.len(), 2);
                for ((segment, transition), (word, expected)) in transitions
                    .into_iter()
                    .zip([(on, expected_transition), ("G40", CutterCompensation::Off)])
                {
                    assert_eq!(transition, expected);
                    assert_eq!(segment.kind, SegmentKind::Feed);
                    let line = wear.program.text.lines().nth(segment.line - 1).unwrap();
                    assert!(line.split_whitespace().any(|item| item == word), "{line}");
                }

                let cut_lines = wear
                    .lowered
                    .moves()
                    .zip(&wear.program.move_lines)
                    .filter(|(movement, _)| movement.semantic == MoveKind::Cut)
                    .flat_map(|(_, mapping)| {
                        let lines = mapping.lines.expect("posted cut line");
                        lines.first..=lines.last
                    })
                    .collect::<BTreeSet<_>>();
                let mut config = wear.program.machine_config.clone();
                config.wear_diameters_mm.insert(tool, 2.0 * WEAR);
                let worn = decode(&wear.program.text, &config);

                let swapped_on = if on == "G41" { "G42" } else { "G41" };
                let swapped_text = wear
                    .program
                    .text
                    .replace(&format!("{on} D"), &format!("{swapped_on} D"));
                assert_ne!(swapped_text, wear.program.text);
                let swapped = decode(&swapped_text, &config);
                for &wall in &walls {
                    let nominal = wall_distance(wall, &zero.segments, &cut_lines);
                    let delta = wall_distance(wall, &worn.segments, &cut_lines) - nominal;
                    let wrong_delta = wall_distance(wall, &swapped.segments, &cut_lines) - nominal;
                    assert!(
                        (nominal - cutter_radius).abs() <= WALL_TOLERANCE,
                        "{wall}: {nominal}"
                    );
                    assert!((delta - WEAR).abs() <= WALL_TOLERANCE, "{wall}: {delta}");
                    assert!(
                        (wrong_delta + WEAR).abs() <= WALL_TOLERANCE,
                        "{wall}: {wrong_delta}"
                    );
                }
                let missing_off = interpret(&wear.program.text.replace("G40 ", ""), &config);
                assert!(!missing_off.diagnostics.is_empty(), "{missing_off:?}");
            }
        }
    }
}

#[test]
fn absent_arc_only_and_short_wear_leads_are_refused() {
    let (case, mut contour) = boss();
    contour.compensation = Compensation::Wear;
    let mut run = oracle::Run::xyz();
    run.lead_out = Lead::Line(1.0);
    for lead in [Lead::None, Lead::Arc(1.0), Lead::Line(0.05)] {
        run.lead_in = lead;
        let error =
            oracle::plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap_err();
        assert_eq!(error.stage, Stage::Linking);
        assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry);
        assert_eq!(error.finding().code.as_str(), "plan.wear_lead_in");
    }
    run.lead_in = Lead::Line(1.0);
    run.lead_out = Lead::None;
    let error =
        oracle::plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap_err();
    assert_eq!(error.finding().code.as_str(), "plan.wear_lead_out");
}
