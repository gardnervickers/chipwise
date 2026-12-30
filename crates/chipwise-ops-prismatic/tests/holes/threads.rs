use std::f64::consts::TAU;

use chipwise_camcheck::{
    Case,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
    posted::post_case,
    run_case_with_l4,
};
use chipwise_camcore::pipeline::PlanErrorKind;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, Point3, Rigid, Vec3, removal::RemovalVolumes};
use chipwise_ops_prismatic::holes::{HoleKind, Thread, ThreadMill, ThreadMillForm};
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockView, ToolTable};
use chipwise_toolpath::{CycleKind, MoveKind, Span, Toolpath};
use chipwise_tools::ToolKind;

use super::{
    LINUXCNC,
    coupon::{self, BOTTOM, Cut, PITCH, TOL, analytic, plan, settings, tool},
    failed_gate, run_options,
};

const THREAD_DEPTH: f64 = 1.2;
/// A bottoming tap's lead defaults to one pitch.
const TAP_REACH: f64 = THREAD_DEPTH + 1.0;
const MAJOR: &str = "m6/major-diameter";
const DEPTH: &str = "m6/thread-depth";

fn m6() -> (Case, DexelStock, Cut, Cut) {
    let mut case = Case::from_mesh(
        "holes/m6",
        "M6 x 1 at the modeled 5 mm pilot diameter",
        coupon::m6_part(),
        StockShape::Cylinder {
            start: [0.0, 0.0, BOTTOM],
            end: [0.0, 0.0, 0.0],
            radius: 4.5,
        },
    );
    case.tolerance_mm = TOL;
    let mut tap_tool = tool("m6-tap", 2, ToolKind::Tap, 6.0, None);
    tap_tool.definition.geometry.pitch = Some(1.0);
    tap_tool.definition.geometry.tip_diameter = None;
    let mut mill_tool = tool("thread-mill", 3, ToolKind::ThreadMill, 3.0, None);
    let geometry = &mut mill_tool.definition.geometry;
    geometry.flute_length = Some(0.65);
    geometry.neck_diameter = Some(1.8);
    geometry.neck_length = Some(5.0);
    let mut multi_tool = mill_tool.clone();
    multi_tool.definition.id = "multi-form".into();
    multi_tool.definition.geometry.flute_length = Some(1.2);
    multi_tool.definition.geometry.pitch = Some(1.0);
    multi_tool.tool_number = 4;
    case.tools = vec![
        tool("pilot", 1, ToolKind::Drill, 5.0, Some(140.0)),
        tap_tool,
        mill_tool,
        multi_tool,
    ];
    let mut drill = Cut {
        id: "pilot",
        tool: "pilot",
        holes: settings(Point3::ZERO, HoleKind::Drilling, 5.0, -BOTTOM),
        word: Some("G81"),
    };
    drill.holes.holes[0].through = true;
    let blank = analytic(&case);
    let path = plan(&case, &drill, &blank, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    let pilot = drill.operation(path);
    let stock = commit_pilot(&case, &pilot.path);
    case.operations.push(pilot);
    let mut tap = Cut {
        id: "m6-tap",
        tool: "m6-tap",
        holes: settings(Point3::ZERO, HoleKind::Tapping, 5.0, -BOTTOM),
        word: Some("G33.1"),
    };
    tap.holes.holes[0].thread = Some(Thread {
        major_diameter_mm: 6.0,
        depth_mm: THREAD_DEPTH,
        pitch_mm: 1.0,
    });
    tap.holes.tool_diameter_mm = 6.0;
    tap.holes.tap_pitch_mm = Some(1.0);
    let mut mill = Cut {
        id: "m6-mill",
        tool: "thread-mill",
        holes: tap.holes.clone(),
        word: None,
    };
    mill.holes.kind = HoleKind::ThreadMill;
    mill.holes.tool_diameter_mm = 3.0;
    mill.holes.tap_pitch_mm = None;
    mill.holes.thread_mill = Some(ThreadMill {
        external: false,
        radial_passes: 2,
        spring_passes: 1,
        top_down: false,
        left_hand: false,
        form: ThreadMillForm::SinglePoint,
    });
    for (spec, depth) in [(&tap, TAP_REACH), (&mill, THREAD_DEPTH)] {
        case.authorized_removal.insert(
            spec.id.into(),
            RemovalVolumes::from_cylinders(vec![coupon::m6_envelope(depth)]),
        );
    }
    (case, stock, tap, mill)
}

fn commit_pilot(case: &Case, pilot: &Toolpath) -> DexelStock {
    let blank = analytic(case);
    let mut tools = ToolTable::new();
    tools.insert(pilot.tool.clone(), case.tools[0].assembly().unwrap());
    DexelStock::from_analytic(
        &blank,
        DexelSettings {
            spacing: Some(PITCH),
            finish_tolerance: TOL,
        },
    )
    .unwrap()
    .commit(pilot, &tools, CommitOptions::default())
    .unwrap()
}

fn run(case: &Case, spec: &Cut, stock: &dyn StockView, protect: bool) -> Toolpath {
    plan(case, spec, stock, Rigid::identity(), protect)
        .unwrap()
        .0
        .path
        .unwrap()
}

#[test]
fn m6_tap_depth_pitch_and_finite_envelope_pass_posted_replay() {
    let (mut case, stock, mut tap, _) = m6();
    let path = run(&case, &tap, &stock, true);
    let cycle = path
        .spans
        .iter()
        .find_map(|span| match span {
            Span::Cycle { cycle, holes, .. } => Some((cycle, holes[0])),
            _ => None,
        })
        .unwrap();
    assert_eq!(cycle.0.kind, CycleKind::RigidTap);
    assert_eq!(cycle.0.pitch, Some(1.0));
    // The tip runs one lead past the full-form thread.
    assert!((cycle.1.top.z - cycle.1.depth + TAP_REACH).abs() < 1e-9);

    tap.holes.tap_pitch_mm = Some(1.25);
    let error = plan(&case, &tap, &stock, Rigid::identity(), true).unwrap_err();
    assert_eq!(error.location, Some(Point3::ZERO));
    assert_eq!(
        error.kind,
        PlanErrorKind::ThreadPitchMismatch {
            tool_pitch_mm: 1.25,
            thread_pitch_mm: 1.0,
        }
    );
    tap.holes.tap_pitch_mm = Some(1.0);
    // A blind pilot's full diameter must reach the tap's tip. 0.5 mm of
    // full thread with a 0.3 mm lead needs 0.8 mm of tip travel.
    let mut blind = Cut {
        holes: tap.holes.clone(),
        ..tap
    };
    blind.holes.tap_lead_mm = Some(0.3);
    blind.holes.holes[0].thread.as_mut().unwrap().depth_mm = 0.5;
    let pilot_to = |full_diameter: f64| {
        let mut pilot = case.operations[0].path.clone();
        for span in &mut pilot.spans {
            if let Span::Cycle { holes, .. } = span {
                // 140 degree point on a 5 mm drill.
                holes[0].depth = holes[0].top.z + full_diameter + 2.5 / 70_f64.to_radians().tan();
            }
        }
        commit_pilot(&case, &pilot)
    };
    let blind_path = run(&case, &blind, &pilot_to(0.9), true);
    let blind_tip = blind_path
        .spans
        .iter()
        .find_map(|span| match span {
            Span::Cycle { holes, .. } => Some(holes[0].top.z - holes[0].depth),
            _ => None,
        })
        .unwrap();
    assert!((blind_tip + 0.8).abs() < 1e-9, "{blind_tip}");
    let pilot_error = plan(&case, &blind, &pilot_to(0.6), Rigid::identity(), true).unwrap_err();
    assert_eq!(pilot_error.location, Some(Point3::ZERO));
    assert!(
        pilot_error.message.contains(
            "pilot 0.80 mm deep at full diameter: 0.50 mm of full thread and a 0.30 mm lead"
        ),
        "{pilot_error}"
    );

    case.expectations = observations(tap.id, TAP_REACH);
    case.operations.push(tap.operation(path));
    assert!(
        post_case(&case, LINUXCNC)
            .unwrap()
            .program
            .text
            .contains("G33.1")
    );
    verify(&case);

    case.authorized_removal.remove(tap.id);
    assert!(plan(&case, &tap, &stock, Rigid::identity(), true).is_err());
    let report = run_case_with_l4(&case, &run_options(), LINUXCNC).unwrap();
    failed_gate(&report, "gouge", tap.id);
}

#[test]
fn m6_thread_feeds_preserve_contour_advance_across_passes_and_allowances() {
    let (case, stock, _, mut mill) = m6();
    // The requested 120 mm/min is the 3D center speed on the nominal M6 helix.
    let nominal_turn_time = (TAU * 1.5).hypot(1.0) / 120.0;
    let contour_feed = TAU * 3.0 / nominal_turn_time;
    for allowance in [0.0, 0.1] {
        mill.holes.radial_stock_mm = allowance;
        let path = run(&case, &mill, &stock, true);
        let mut helices = 0;
        for movement in motions(&path) {
            if let Curve3::Helix { from, center, .. } = movement.curve {
                let radius = from.distance(center);
                let expected_time = TAU * (radius + 1.5) / contour_feed;
                let chipwise_toolpath::Feed::PerMinute(feed) = movement.feed else {
                    panic!("expected feed per minute");
                };
                assert!(
                    ((TAU * radius).hypot(1.0) / feed - expected_time).abs() < 1e-10,
                    "allowance={allowance}, radius={radius}, feed={feed}"
                );
                helices += 1;
            }
        }
        assert_eq!(helices, 6); // first, finish, spring, each with a partial final turn
    }
}

#[test]
fn m6_thread_mill_keeps_pitch_and_compensation_through_the_post() {
    let (mut case, stock, _, mill) = m6();
    let no_pilot = plan(&case, &mill, &analytic(&case), Rigid::identity(), true).unwrap_err();
    assert!(no_pilot.message.contains("Drill a pilot"), "{no_pilot}");
    let path = run(&case, &mill, &stock, true);
    let mut radii = Vec::new();
    let mut leads = 0;
    for movement in motions(&path) {
        match movement.curve {
            Curve3::Helix {
                from,
                to,
                center,
                normal,
                ..
            } => {
                assert!(normal.get().z > 0.9999);
                let rise = to.z - from.z;
                let turns = movement.curve.sweep().unwrap() / TAU;
                assert!((rise / turns - 1.0).abs() < 1e-9);
                radii.push(from.distance(center));
            }
            Curve3::Arc { .. } if movement.kind == MoveKind::Lead => leads += 1,
            _ => (),
        }
    }
    assert_eq!(leads, 6);
    let expected = [1.25, 1.25, 1.5, 1.5, 1.5, 1.5];
    assert_eq!(radii.len(), expected.len());
    for (actual, wanted) in radii.into_iter().zip(expected) {
        assert!((actual - wanted).abs() < 1e-9);
    }
    case.expectations = observations(mill.id, THREAD_DEPTH);
    case.operations.push(mill.operation(path.clone()));
    let text = post_case(&case, LINUXCNC).unwrap().program.text;
    assert!(
        text.lines()
            .any(|line| line.contains("G3 ") && line.contains('Z'))
    );
    verify(&case);

    // Omitting cutter-radius compensation produces the same pitch at an
    // oversized orbit. Replay the mutation with the original part target.
    let mut oversized = path;
    let scale = |p: &mut Point3| {
        p.x *= 2.0;
        p.y *= 2.0;
    };
    for span in &mut oversized.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            for movement in moves {
                match &mut movement.curve {
                    Curve3::Arc {
                        from, to, center, ..
                    }
                    | Curve3::Helix {
                        from, to, center, ..
                    } => {
                        scale(from);
                        scale(to);
                        scale(center);
                    }
                    Curve3::Line { from, to } => {
                        scale(from);
                        scale(to);
                    }
                }
            }
        }
    }
    case.operations.pop();
    case.operations.push(mill.operation(oversized));
    let report = run_case_with_l4(&case, &run_options(), LINUXCNC).unwrap();
    failed_gate(&report, MAJOR, mill.id);
}

#[test]
fn m6_multiform_uses_one_pitch_and_preserves_hand_in_either_direction() {
    let (case, stock, _, mut mill) = m6();
    mill.tool = "multi-form";
    mill.holes.tap_pitch_mm = Some(1.0);
    let settings = mill.holes.thread_mill.as_mut().unwrap();
    settings.form = ThreadMillForm::MultiForm;
    settings.radial_passes = 1;
    settings.spring_passes = 0;
    for top_down in [false, true] {
        mill.holes.thread_mill.as_mut().unwrap().top_down = top_down;
        for left_hand in [false, true] {
            mill.holes.thread_mill.as_mut().unwrap().left_hand = left_hand;
            let path = run(&case, &mill, &stock, true);
            let helices = motions(&path)
                .filter_map(|movement| match movement.curve {
                    Curve3::Helix {
                        from, to, normal, ..
                    } => Some((to.z - from.z, normal.get().z)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let rise = if top_down { -1.0 } else { 1.0 };
            let normal = if left_hand { -rise } else { rise };
            assert_eq!(helices.len(), 1);
            assert!((helices[0].0 - rise).abs() < 1e-9);
            assert!((helices[0].1 - normal).abs() < 1e-9);
        }
    }
}

fn motions(path: &Toolpath) -> impl Iterator<Item = &chipwise_toolpath::Move> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
}

fn verify(case: &Case) {
    let report = run_case_with_l4(case, &run_options(), LINUXCNC).unwrap();
    let operation = &case.operations.last().unwrap().path.op.0;
    for name in ["gouge", "collisions", "rapid_through_stock", MAJOR, DEPTH] {
        let gate = report.gates.iter().find(|gate| gate.name == name).unwrap();
        assert!(gate.pass, "{gate:?}");
        if matches!(name, "gouge" | "collisions" | "rapid_through_stock") {
            assert_eq!(gate.value, Some(0.0), "{gate:?}");
        }
        eprintln!(
            "{operation}: {name} {:?} (limit {:?})",
            gate.value, gate.limit
        );
    }
    super::assert_report(&report);
}

/// `depth` is the full-major depth: a plain cylindrical tap model cuts its
/// lead at the major diameter too.
fn observations(id: &'static str, depth: f64) -> Vec<Expected> {
    let limits = Comparison::EqualsWithin(Threshold::with_spacing(TOL, 2.0));
    let location = move || Location::at(Point3::ZERO).with_operation(id);
    vec![
        Expected::custom(MAJOR, None, 6.0, limits, move |_, _, sweep, _| {
            // A single-point tool cuts a helical root. Read the extreme on
            // each side of the pilot over one full pitch of axial sections.
            let mut limits = [0.0_f64; 2];
            for level in 1..=20 {
                let origin = [0.0, 0.0, -0.05 * f64::from(level)];
                let ranges = sweep
                    .simulation
                    .ray_intervals(origin, Vec3::X.to_array())
                    .map_err(chipwise_camcheck::Error::Oracle)?;
                if let Some([_, end]) = ranges.iter().filter(|r| r[1] < 0.0).last() {
                    limits[0] = limits[0].max(-end);
                }
                if let Some([start, _]) = ranges.iter().find(|r| r[0] > 0.0) {
                    limits[1] = limits[1].max(*start);
                }
            }
            Ok(Measurement {
                value: limits[0] + limits[1],
                location: Some(location()),
            })
        }),
        Expected::custom(DEPTH, None, depth, limits, move |_, _, sweep, _| {
            let ranges = sweep
                .simulation
                .ray_intervals([2.75, 0.0, 0.0], Vec3::Z.to_array())
                .map_err(chipwise_camcheck::Error::Oracle)?;
            Ok(Measurement {
                // No material left on the ray: the cut runs through.
                value: ranges.first().map_or(-BOTTOM, |range| -range[1]),
                location: Some(location()),
            })
        }),
    ]
}
