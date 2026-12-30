#[path = "holes/coupon.rs"]
mod coupon;
#[path = "holes/threads.rs"]
mod threads;

use std::collections::BTreeMap;

use chipwise_camcheck::{
    Case, CaseReport, Fixture, L4Options, NamedTransform, RunOptions, Tier,
    benchmark::report_plan_budget, posted::post_case, run_case, run_case_with_l4,
};
use chipwise_camcore::pipeline::PlanErrorKind;
use chipwise_geom::{Curve3, Part, Point3, Rigid, Unit3, Vec3, glam::DQuat};
use chipwise_ops_prismatic::holes::{HoleKind, HoleNote, RPlane};
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockView, ToolTable};
use chipwise_toolpath::{
    CycleKind, Feed, HoleTarget, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath,
};

use coupon::{
    BOTTOM, Cut, INITIAL, PITCH, POCKET, TOL, analytic, build, map_axis, map_point, plan,
};

const LINUXCNC: L4Options<'_> = L4Options {
    machine: "xyz-rigid-tap",
    dialect: "linuxcnc-tcp",
    setup: None,
    native_splines: false,
};
const COLD_POCKET_PLAN_LIMIT_MS: f64 = 50.0;

#[test]
fn plate_cycles_interpolation_and_pocket_floor_pass_posted_gates() {
    let (mut case, specs) = build();
    let blank = analytic(&case);
    let missing_pilot = plan(&case, &specs[4], &blank, Rigid::identity(), true).unwrap_err();
    assert_eq!(missing_pilot.kind, PlanErrorKind::InvalidInput);
    assert!(missing_pilot.message.contains("Drill a pilot"));
    let floor = coupon::pocket_floor();
    let dexels = DexelStock::from_analytic(
        &blank,
        DexelSettings {
            spacing: Some(0.045),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let pocket_tool = case.tools.last().unwrap().assembly().unwrap();
    let mut tools = ToolTable::new();
    tools.insert(floor.path.tool.clone(), pocket_tool);
    let recessed = dexels
        .commit(&floor.path, &tools, CommitOptions::default())
        .unwrap();
    assert!(recessed.last_commit().unwrap().collisions.is_empty());
    case.operations.push(floor);

    let mut pilot = Cut {
        id: "tap-pilot",
        tool: "spot",
        holes: coupon::settings(Point3::ZERO, HoleKind::Drilling, 0.8, -BOTTOM),
        word: Some("G81"),
    };
    pilot.holes.holes[0].through = true;
    let pilot_path = plan(&case, &pilot, &blank, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    let pilot = pilot.operation(pilot_path);
    tools.insert(pilot.path.tool.clone(), case.tools[1].assembly().unwrap());
    let tapped_stock = dexels
        .commit(&pilot.path, &tools, CommitOptions::default())
        .unwrap();
    assert!(tapped_stock.last_commit().unwrap().collisions.is_empty());
    case.operations.push(pilot);

    let (reamer_pilot, reamed_stock) = ream_pilot(&case, &specs[6], &blank);
    assert!(reamed_stock.last_commit().unwrap().collisions.is_empty());
    case.operations.push(reamer_pilot);

    let mut plan_ms = BTreeMap::new();
    let mut words = BTreeMap::from([("G81", 2)]);
    let planning_pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for spec in &specs {
        let stock: &dyn StockView = match spec.id {
            POCKET => &recessed,
            "tap" => &tapped_stock,
            "ream" => &reamed_stock,
            _ => &blank,
        };
        let (planned, elapsed) = planning_pool
            .install(|| plan(&case, spec, stock, Rigid::identity(), true))
            .unwrap_or_else(|error| panic!("{}: {error}", spec.id));
        assert!(planned.notes.is_empty(), "{} {:?}", spec.id, planned.notes);
        let path = planned.path.unwrap();
        if spec.id == POCKET {
            // This is the first query against the committed pocket-floor
            // snapshot. It builds a fresh planning scene and links a real cut.
            report_plan_budget(
                "cold pocket-floor hole plan",
                elapsed,
                COLD_POCKET_PLAN_LIMIT_MS,
            );
        }
        if let Some(word) = spec.word {
            let target = cycle_target(&path).1;
            let surface = if spec.id == POCKET { -0.5 } else { 0.0 };
            assert!((target.top.z - surface - spec.holes.retract_mm).abs() <= PITCH);
            assert!(target.top.z > surface);
            *words.entry(word).or_insert(0) += 1;
            if spec.id == "through-peck" {
                assert!((target.top.z - target.depth - (BOTTOM - 0.6 - 0.12)).abs() < 1e-9);
            }
        } else {
            assert!(
                path.spans
                    .iter()
                    .any(|span| matches!(span, Span::ConstantAxis { moves, .. }
                if moves.iter().any(|movement| matches!(movement.curve, Curve3::Helix { .. }))))
            );
        }
        plan_ms.insert(spec.id, elapsed);
        case.operations.push(spec.operation(path));
    }
    let case_report = run_case_with_l4(&case, &run_options(), LINUXCNC).unwrap();
    assert_report(&case_report);
    let posted = post_case(&case, LINUXCNC).unwrap();
    assert_program(&posted.program.text, &words).unwrap();
    let replay = posted.replay(&case, PITCH).unwrap();
    assert!(replay.sweep.simulation.collisions.is_empty());

    let metrics = case_report.metrics.as_ref().unwrap();
    let gates: BTreeMap<_, _> = case_report
        .gates
        .iter()
        .map(|gate| {
            (
                gate.name.as_str(),
                serde_json::json!({
                    "measured": gate.value,
                    "limit": gate.limit,
                }),
            )
        })
        .collect();
    let report = serde_json::json!({
        "replay_spacing_mm": PITCH,
        "planning_stock_spacing_mm": 0.045,
        "tolerance_mm": TOL,
        "cold_planning_ms": plan_ms,
        "cold_pocket_plan_limit_ms": COLD_POCKET_PLAN_LIMIT_MS,
        "cycle_words": words,
        "verified_gates": gates,
        "gouge_volume_mm3": metrics.gouge_volume_mm3,
        "removed_volume_mm3": metrics.removed_volume_mm3,
        "expanded_replay_moves": metrics.sweep_move_count,
    });
    eprintln!("{report}");
    if let Ok(file) = std::env::var("CHIPWISE_HOLE_COUPON_BASELINE") {
        std::fs::write(file, serde_json::to_string_pretty(&report).unwrap() + "\n").unwrap();
    }
}

fn bore_curves(
    case: &Case,
    spec: &Cut,
    stock: &dyn StockView,
    rotation: Rigid<Part, Part>,
) -> Vec<Curve3> {
    let path = plan(case, spec, stock, rotation, true)
        .unwrap()
        .0
        .path
        .unwrap();
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|m| matches!(m.kind, MoveKind::Plunge | MoveKind::Cut | MoveKind::Ramp))
        .map(|m| m.curve)
        .collect()
}

#[test]
fn wide_bore_returns_to_its_seam_between_floors_and_to_center_for_finishing() {
    let (case, specs) = build();
    let mut spec = specs
        .into_iter()
        .find(|spec| spec.id == "large-bore")
        .unwrap();
    spec.holes.helix_pitch_mm = Some(0.55);
    spec.holes.bore_finish_allowance_mm = Some(0.05);
    let center = spec.holes.holes[0].mouth;
    let curves = bore_curves(&case, &spec, &analytic(&case), Rigid::identity());
    let helices: Vec<_> = curves
        .iter()
        .enumerate()
        .filter_map(|(i, curve)| matches!(curve, Curve3::Helix { .. }).then_some(i))
        .collect();
    let [first, second, last] = helices.as_slice() else {
        panic!("expected two full turns and one partial turn, got {curves:?}");
    };
    for &helix in [second, last] {
        let Curve3::Arc {
            from: outer, to, ..
        } = curves[helix - 2]
        else {
            panic!("the outer floor lap should precede the direct return");
        };
        assert_eq!(outer, to);
        let seed = curves[helix].start();
        assert_eq!(
            curves[helix - 1],
            Curve3::Line {
                from: outer,
                to: seed
            }
        );
        assert!(seed.x > center.x && outer.x > seed.x);
    }
    let partial = curves[*last];
    assert!((partial.end().z + 1.25).abs() < 1e-10);
    assert!((partial.start().y - partial.end().y).abs() > 0.01);
    let floor_center = Point3::new(center.x, center.y, partial.end().z);
    let return_to_center = curves[*last + 1..]
        .iter()
        .position(|curve| matches!(curve, Curve3::Line { to, .. } if *to == floor_center))
        .expect("terminal radial return to center");
    assert!(matches!(
        curves[*last + return_to_center + 2],
        Curve3::Arc { from, .. } if from == floor_center
    ));
    assert_eq!(curves[*first].start().x, curves[*last].start().x);
}

#[test]
fn wide_bore_descends_through_empty_floors_and_rolls_into_the_cutting_helix() {
    let (case, specs) = build();
    let mut spec = specs.into_iter().find(|s| s.id == "large-bore").unwrap();
    spec.holes.helix_pitch_mm = Some(0.5);
    spec.holes.r_plane = Some(RPlane::Level(1.));
    spec.holes.bore_finish_allowance_mm = Some(0.05);
    let mouth = spec.holes.holes[0].mouth;
    let run = |stock: &dyn StockView| bore_curves(&case, &spec, stock, Rigid::identity());
    let path = run(&analytic(&case));
    // Two clear pitches become one axial feed and a tangent half-turn
    // with the same slope as the cutting helix.
    let seed = 0.2125;
    assert_eq!(
        path[0],
        Curve3::Line {
            from: mouth + Vec3::Z,
            to: mouth + Vec3::Z * 0.125
        }
    );
    assert!(path[1].end().distance(mouth + Vec3::X * seed) < 1e-10);
    assert!((path[2].end().z + 0.5).abs() < 1e-10);
    assert!(path[1..3].iter().all(|c| matches!(c, Curve3::Helix { .. })));
    assert!((path[1].radius().unwrap() - seed / 2.0).abs() < 1e-10);
    assert!(
        path[1]
            .tangent_at(path[1].length())
            .get()
            .dot(path[2].tangent_at(0.).get())
            > 1. - 1e-10
    );
    assert!(matches!(path[3], Curve3::Arc { from, to, .. } if from == to));

    // Even a thin positive layer above a scheduled level needs its
    // complete rings. The mouth alone says nothing about the stock.
    let raised = chipwise_stockview::AnalyticStock::new(
        chipwise_stockview::StockBlank::Box(chipwise_geom::Aabb3 {
            min: Point3::new(-5., -5., BOTTOM),
            max: Point3::new(5., 5., 0.005),
        }),
        TOL,
    )
    .unwrap();
    let raised_path = run(&raised);
    assert!(matches!(raised_path[3], Curve3::Arc { from, to, .. }
        if from == to && from.z.abs() < 1e-10));
    let resume = raised_path
        .iter()
        .position(|c| c.start().z == 0. && c.end().z < 0.)
        .unwrap();
    assert_eq!(&raised_path[resume..], &path[2..]);
}

#[test]
fn wide_bore_air_entry_follows_the_setup_on_a_tilted_blank() {
    let (case, specs) = build();
    let mut spec = specs.into_iter().find(|s| s.id == "large-bore").unwrap();
    spec.holes.helix_pitch_mm = Some(0.5);
    spec.holes.r_plane = Some(RPlane::AboveMouth(0.7));
    spec.holes.bore_finish_allowance_mm = Some(0.05);
    let turn = Rigid::from_rotation_translation(
        DQuat::from_rotation_y(0.67) * DQuat::from_rotation_z(-0.31),
        Vec3::new(4.0, -7.0, 1.25),
    )
    .unwrap();
    let expected = bore_curves(&case, &spec, &analytic(&case), Rigid::identity());
    // First floor is 0.2 mm clear, second is 0.3 mm into the blank.
    assert!(
        expected[1..3]
            .iter()
            .all(|c| matches!(c, Curve3::Helix { .. }))
    );
    assert!(matches!(expected[3], Curve3::Arc { from, to, .. }
        if from == to && (from.z + 0.3).abs() < 1e-10));
    let rotated = case.transformed(&turn).unwrap();
    spec.holes.axis = map_axis(&turn, spec.holes.axis);
    for hole in &mut spec.holes.holes {
        hole.mouth = map_point(&turn, hole.mouth);
        hole.axis = map_axis(&turn, hole.axis);
    }
    let actual = bore_curves(&rotated, &spec, &analytic(&rotated), turn);
    assert_eq!(expected.len(), actual.len());
    for (a, b) in expected.iter().zip(actual) {
        assert!((a.length() - b.length()).abs() < 1e-9);
        for t in [0.0, 0.25, 0.5, 1.0] {
            let p = map_point(&turn, a.point_at(t * a.length()));
            assert!(p.distance(b.point_at(t * b.length())) < 1e-9);
        }
    }
}

#[test]
fn wide_bore_omits_inner_laps_only_where_stock_proves_air() {
    let (mut case, specs) = build();
    let mut spec = specs
        .into_iter()
        .find(|spec| spec.id == "large-bore")
        .unwrap();
    spec.holes.helix_pitch_mm = Some(0.55);
    spec.holes.bore_finish_allowance_mm = Some(0.05);
    spec.holes.r_plane = Some(RPlane::Level(0.85));
    let center = spec.holes.holes[0].mouth;
    let blank = analytic(&case);
    let dexels = DexelStock::from_analytic(
        &blank,
        DexelSettings {
            spacing: Some(0.05),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    for (id, diameter) in [("pilot", 1.45), ("recess", 2.0)] {
        tools.insert(
            ToolId(id.into()),
            coupon::tool(id, 8, chipwise_tools::ToolKind::FlatEndmill, diameter, None)
                .assembly()
                .unwrap(),
        );
    }
    let pilot = |id: &str, offset, bottom| {
        let from = Point3::new(center.x + offset, center.y, 0.9);
        let to = Point3::new(from.x, from.y, bottom);
        let pass = Toolpath {
            op: OpId("pilot".into()),
            tool: ToolId(id.into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(from, to).unwrap(),
                    kind: MoveKind::Plunge,
                    feed: Feed::PerMinute(90.0),
                    tag: MoveTag::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        dexels
            .commit(&pass, &tools, CommitOptions::default())
            .unwrap()
    };
    let laps = |stock: &dyn StockView, radius: f64| {
        bore_curves(&case, &spec, stock, Rigid::identity())
            .into_iter()
            .filter_map(|curve| match curve {
                Curve3::Arc { from, center, .. }
                    if (from.distance(center) - radius).abs() < 1e-9 =>
                {
                    Some(center.z)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let inner_laps = |stock: &dyn StockView| laps(stock, 0.2125);
    assert_eq!(inner_laps(&blank).len(), 3, "air first, then solid");
    let centered = pilot("pilot", 0.0, -1.40);
    assert_eq!(inner_laps(&centered), vec![-1.25], "keep terminal lap");
    assert_eq!(
        inner_laps(&pilot("pilot", 0.0, -0.70)).len(),
        2,
        "shallow pilot"
    );
    assert_eq!(
        inner_laps(&pilot("pilot", 0.20, -1.40)).len(),
        3,
        "offset pilot leaves a crescent in the inner sweep"
    );
    // A shallow recess can clear the entire orbit below the global
    // stock top. The smaller pilot clears only the inner lap.
    assert_eq!(laps(&centered, 0.425).len(), 3);
    let recessed = pilot("recess", 0., -0.70);
    let outer = laps(&recessed, 0.425);
    assert_eq!(outer.len(), 2, "{outer:?}");
    assert!((outer[0] + 0.80).abs() < 1e-9);
    assert_eq!(outer[1], -1.25);

    // The same pilot clears three of four rings for a smaller cutter.
    // The first stroke that touches the wall must still start at the
    // original helix seam and reach the outer ring.
    case.tools.push(coupon::tool(
        "small",
        9,
        chipwise_tools::ToolKind::FlatEndmill,
        0.35,
        None,
    ));
    spec.tool = "small";
    spec.holes.tool_diameter_mm = 0.35;
    let curves = bore_curves(&case, &spec, &centered, Rigid::identity());
    let floor: Vec<_> = curves
        .iter()
        .filter(|c| (c.start().z + 0.25).abs() < 1e-9 && c.start().z == c.end().z)
        .collect();
    assert_eq!(floor.len(), 3, "{floor:?}");
    let Curve3::Line { from, to } = *floor[0] else {
        panic!("expected radial transfer")
    };
    assert!((from.x - center.x - 0.15).abs() < 1e-9);
    assert!((to.x - center.x - 0.60).abs() < 1e-9);
    assert!(matches!(*floor[1], Curve3::Arc { from, to, .. } if from == to));
    assert_eq!(*floor[2], Curve3::Line { from: to, to: from });
}

#[test]
fn hole_cycles_and_interpolation_reject_a_conflicting_operation_axis() {
    use chipwise_camcore::{axis::Fixed, pipeline::Stage};

    let (case, specs) = build();
    let blank = analytic(&case);
    for spec in [
        specs
            .iter()
            .find(|spec| spec.holes.kind == HoleKind::Drilling)
            .unwrap(),
        specs.iter().find(|spec| spec.id == "large-bore").unwrap(),
    ] {
        let error = coupon::plan_with_axis_policy(
            &case,
            spec,
            &blank,
            Rigid::identity(),
            true,
            &Fixed(Unit3::X),
        )
        .unwrap_err();
        assert_eq!(error.stage, Stage::AxisPolicy);
        assert_eq!(error.kind, PlanErrorKind::AxisPolicyConflict);
        assert_eq!(error.location, Some(spec.holes.holes[0].mouth));
    }
}

#[test]
fn repeated_drill_uses_committed_stock_and_cross_axis_is_reported() {
    let (case, specs) = build();
    let spec = &specs[0];
    let blank = analytic(&case);
    let (planned, _) = plan(&case, spec, &blank, Rigid::identity(), true).unwrap();
    let path = spec.operation(planned.path.unwrap()).path;
    let dexels = DexelStock::from_analytic(
        &blank,
        DexelSettings {
            spacing: Some(TOL * 2.0_f64.sqrt()),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), case.tools[0].assembly().unwrap());
    let next = dexels
        .commit(&path, &tools, CommitOptions::default())
        .unwrap();
    let mouth = spec.holes.holes[0].mouth;
    let (planned, _) = plan(&case, spec, &next, Rigid::identity(), true).unwrap();
    assert_eq!(
        planned.notes,
        [HoleNote::WithinTolerance {
            mouth,
            tolerance_mm: TOL,
            edge_mm: 0.
        }]
    );
    assert!(planned.path.is_none());

    let mut wrong = Cut {
        holes: spec.holes.clone(),
        ..*spec
    };
    wrong.holes.holes[0].axis = Unit3::X;
    let (planned, _) = plan(&case, &wrong, &blank, Rigid::identity(), true).unwrap();
    assert_eq!(planned.notes, [HoleNote::AxisMismatch { mouth }]);
    assert!(planned.path.is_none());

    wrong.holes.holes[0].depth_mm = f64::NAN;
    let error = plan(&case, &wrong, &blank, Rigid::identity(), true).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    assert_eq!(error.location, Some(mouth));
}

#[test]
fn a_missing_height_cannot_skip_a_drill_that_still_crosses_a_web() {
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_stockview::StockBlank;
    let (case, specs) = build();
    let cut = &specs[0];
    let center = cut.holes.holes[0].mouth;
    let blank = DexelStock::new(
        StockBlank::Box(chipwise_geom::Aabb3 {
            min: center - Point3::ONE,
            max: center + Point3::new(1., 1., 0.),
        }),
        DexelSettings {
            spacing: Some(0.5),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    let tool = ToolId("mill".into());
    tools.insert(
        tool.clone(),
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 2. }, 3.).unwrap(),
            AssemblyGeometry {
                stickout: 4.,
                shank_diameter: 2.,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap(),
    );
    // Mill around the drill axis at radius +/- 0.05. Only the larger
    // square leaves the central 0.1 mm web. Neither leaves a sampled ray.
    for d in [1.05, 0.95] {
        let points = [(-d, -d), (d, -d), (d, d), (-d, d), (-d, -d)]
            .map(|(x, y)| center + Point3::new(x, y, -1.1));
        let path = Toolpath {
            op: OpId("perimeter".into()),
            tool: tool.clone(),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: points
                    .windows(2)
                    .map(|p| Move {
                        curve: Curve3::line(p[0], p[1]).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(120.),
                        tag: Default::default(),
                    })
                    .collect(),
            }],
            tolerance: Default::default(),
        };
        let stock = blank
            .commit(&path, &tools, CommitOptions::default())
            .unwrap();
        assert!(stock.material_bounds().is_none());
        let planned = plan(&case, cut, &stock, Rigid::identity(), false)
            .unwrap()
            .0;
        assert_eq!(planned.path.is_some(), d > 1.);
        assert_eq!(planned.notes.is_empty(), d > 1.);
    }
}

#[test]
fn a_bore_skips_only_if_the_remaining_rim_is_within_tolerance() {
    use chipwise_stockview::{AnalyticStock, StockBlank};
    let (mut case, specs) = build();
    let bore = specs.iter().find(|spec| spec.id == "large-bore").unwrap();
    let mouth = bore.holes.holes[0].mouth;
    // The requested radius is 0.825 mm. The last 9x9 cell centre is
    // at 0.733..., so all the sampled columns miss the strip at its rim.
    let stock = |rim| {
        AnalyticStock::new(
            StockBlank::Box(chipwise_geom::Aabb3 {
                min: mouth + Point3::new(0.825 - rim, -0.2, -1.25),
                max: mouth + Point3::new(1., 0.2, 0.),
            }),
            0.002,
        )
        .unwrap()
    };
    let thin = stock(0.01);
    let thick = stock(0.04);
    for (tol, incoming, skip) in [
        (0.02, &thin, true),
        (0.005, &thin, false),
        (0.02, &thick, false),
    ] {
        case.tolerance_mm = tol;
        let result = plan(&case, bore, incoming, Rigid::identity(), false)
            .unwrap()
            .0;
        assert_eq!(result.path.is_none(), skip, "tol={tol}, {:?}", result.notes);
        if skip {
            assert_eq!(
                result.notes,
                [HoleNote::WithinTolerance {
                    mouth,
                    tolerance_mm: tol,
                    edge_mm: tol
                }]
            );
        } else {
            assert!(result.notes.is_empty());
        }
    }
}

#[test]
fn a_tip_contact_inside_the_requested_depth_tolerance_can_still_be_skipped() {
    use chipwise_stockview::{AnalyticStock, StockBlank};
    let (case, specs) = build();
    let cut = &specs[0];
    let mouth = cut.holes.holes[0].mouth;
    // The blind hole has a 1.10 mm full bore and 0.60 mm drill point.
    let bottom = mouth - Point3::Z * 1.70;
    let stock = AnalyticStock::new(
        StockBlank::Box(chipwise_geom::Aabb3 {
            min: bottom - Point3::ONE,
            max: bottom + Point3::new(1., 1., TOL / 2.),
        }),
        TOL,
    )
    .unwrap();
    let planned = plan(&case, cut, &stock, Rigid::identity(), false)
        .unwrap()
        .0;
    assert_eq!(
        planned.notes,
        [HoleNote::WithinTolerance {
            mouth,
            tolerance_mm: TOL,
            edge_mm: 0.
        }]
    );
    assert!(planned.path.is_none());

    let clear = AnalyticStock::new(
        StockBlank::Box(chipwise_geom::Aabb3 {
            min: bottom - Point3::ONE,
            max: bottom + Point3::new(1., 1., -TOL / 2.),
        }),
        TOL,
    )
    .unwrap();
    let planned = plan(&case, cut, &clear, Rigid::identity(), false)
        .unwrap()
        .0;
    assert_eq!(planned.notes, [HoleNote::AlreadyCleared { mouth }]);
    assert!(planned.path.is_none());
}

#[test]
fn compound_tilt_agrees_in_the_part_frame() {
    let (mut normal, specs) = build();
    let spec = &specs[0];
    normal
        .expectations
        .retain(|gate| gate.name.starts_with(spec.id));
    let (baseline, _) = plan(&normal, spec, &analytic(&normal), Rigid::identity(), true).unwrap();
    let z_up = baseline.path.unwrap();
    let rotation = Rigid::from_rotation_translation(
        DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians()),
        Vec3::ZERO,
    )
    .unwrap();
    let mut tilted = normal.transformed(&rotation).unwrap();
    let mut tilted_spec = Cut {
        holes: spec.holes.clone(),
        ..*spec
    };
    tilted_spec.holes.axis = map_axis(&rotation, spec.holes.axis);
    for hole in &mut tilted_spec.holes.holes {
        hole.mouth = map_point(&rotation, hole.mouth);
        hole.axis = map_axis(&rotation, hole.axis);
    }
    let (planned, _) = plan(&tilted, &tilted_spec, &analytic(&tilted), rotation, true).unwrap();
    let tilted_path = planned.path.unwrap();
    let (tilted_axis, tilted_target) = cycle_target(&tilted_path);
    let (axis, target) = cycle_target(&z_up);
    assert!(tilted_target.top.distance(map_point(&rotation, target.top)) < 1e-9);
    assert!(tilted_axis.angle_to(&map_axis(&rotation, axis)) < 1e-9);
    assert!((target.depth - tilted_target.depth).abs() < 1e-9);
    assert!((target.retract - tilted_target.retract).abs() < 1e-9);
    tilted.operations.push(tilted_spec.operation(tilted_path));
    tilted.transforms.push(NamedTransform {
        name: "tilted".into(),
        rigid: rotation.inverse(),
    });
    let report = run_case_with_l4(
        &tilted,
        &run_options(),
        L4Options {
            setup: Some("tilted"),
            ..LINUXCNC
        },
    )
    .unwrap();
    assert_report(&report);
}

#[test]
fn cycle_order_and_canonical_and_posted_bytes_are_deterministic() {
    let (case, specs) = build();
    let mut spec = Cut {
        holes: specs[0].holes.clone(),
        ..specs[0]
    };
    spec.holes.holes.clear();
    for other in &specs[..3] {
        spec.holes.holes.push(other.holes.holes[0]);
    }
    spec.holes.holes.reverse();
    let blank = analytic(&case);
    let replay = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let path = plan(&case, &spec, &blank, Rigid::identity(), true)
                    .unwrap()
                    .0
                    .path
                    .unwrap();
                let mut posted_case = case.clone();
                posted_case.operations.push(spec.operation(path.clone()));
                (
                    path,
                    post_case(&posted_case, LINUXCNC).unwrap().program.text,
                )
            })
    };
    let (path, program) = replay(1);
    let (four_threads, four_threads_program) = replay(4);
    assert_eq!(
        serde_json::to_vec(&path).unwrap(),
        serde_json::to_vec(&four_threads).unwrap()
    );
    assert_eq!(program.as_bytes(), four_threads_program.as_bytes());
    let holes = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::Cycle { holes, .. } => Some(holes.as_slice()),
            _ => None,
        })
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(holes.len(), 3);
    assert!(holes.windows(2).all(|pair| pair[0].top.x < pair[1].top.x));
    assert_eq!(holes[0].retract, 0.0);
    assert_eq!(holes[1].retract, 0.0);
    assert_eq!(holes[2].retract, 0.0);
    assert_program(&program, &[("G81", 3)].into()).unwrap();
}

#[test]
fn obstructed_r_plane_uses_initial_clearance() {
    let (mut case, specs) = build();
    let mut spec = Cut {
        holes: specs[0].holes.clone(),
        ..specs[0]
    };
    spec.holes.holes.push(specs[1].holes.holes[0]);
    case.fixtures.push(
        Fixture::box_from_bounds(
            "raised obstruction",
            Point3::new(-1.4, -2.7, 0.2),
            Point3::new(-1.1, -2.3, 0.7),
        )
        .unwrap(),
    );
    let blank = analytic(&case);
    let path = plan(&case, &spec, &blank, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    let mut count = 0;
    for span in &path.spans {
        if let Span::Cycle { holes, .. } = span {
            for hole in holes {
                assert!((hole.top.z + hole.retract - coupon::INITIAL).abs() <= 1e-9);
                count += 1;
            }
        }
    }
    assert_eq!(count, 2);
    case.operations.push(spec.operation(path));
    let report = run_case_with_l4(&case, &run_options(), LINUXCNC).unwrap();
    for name in ["collisions", "rapid_through_stock"] {
        assert!(
            report
                .gates
                .iter()
                .find(|gate| gate.name == name)
                .unwrap()
                .pass
        );
    }
}

/// A chosen R plane is where each cycle starts feeding: one level for every
/// hole, or a distance above each hole's own mouth. It is refused at the
/// stock surface and above the initial plane.
#[test]
fn a_chosen_r_plane_is_each_cycles_r_level() {
    let (case, specs) = build();
    let blank = analytic(&case);
    let pocket = specs.iter().find(|spec| spec.id == POCKET).unwrap();
    let recessed = pocket.holes.holes[0].mouth.z;
    assert_eq!(recessed, -0.5);
    let r_levels = |r_plane, initial| {
        let mut spec = Cut {
            holes: pocket.holes.clone(),
            ..*pocket
        };
        spec.holes.r_plane = Some(r_plane);
        spec.holes.initial_clearance_mm = Some(initial);
        plan(&case, &spec, &blank, Rigid::identity(), true).map(|(planned, _)| {
            planned
                .path
                .unwrap()
                .spans
                .iter()
                .flat_map(|span| match span {
                    Span::Cycle { holes, .. } => holes.clone(),
                    _ => Vec::new(),
                })
                .map(|hole| hole.top.z)
                .collect::<Vec<_>>()
        })
    };
    // The blank's surface over the recessed mouth is still at Z0.
    for (r_plane, level) in [
        (RPlane::Level(0.6), 0.6),
        (RPlane::AboveMouth(0.9), recessed + 0.9),
    ] {
        let cycles = r_levels(r_plane, INITIAL).unwrap();
        assert_eq!(cycles.len(), 1, "{r_plane:?}");
        assert!(
            (cycles[0] - level).abs() <= 1e-12,
            "{r_plane:?}: {cycles:?}"
        );
    }
    for at_stock in [RPlane::Level(0.0), RPlane::AboveMouth(0.5)] {
        let refused = r_levels(at_stock, INITIAL).unwrap_err();
        assert_eq!(
            refused.message,
            "The retract height is at or below the stock at this hole."
        );
    }
    let low_initial = r_levels(RPlane::Level(0.6), 0.5).unwrap_err();
    assert_eq!(
        low_initial.message,
        "The initial plane is below a hole R plane."
    );
}

#[test]
fn posted_peck_r_plane_follows_the_stock_above_a_recessed_hole() {
    let (case, specs) = build();
    let pocket = specs.iter().find(|spec| spec.id == POCKET).unwrap();
    let mut spec = Cut {
        holes: pocket.holes.clone(),
        word: Some("G83"),
        ..*pocket
    };
    spec.holes.peck_mm = Some(0.65);
    let blank = analytic(&case);
    let floor = coupon::pocket_floor();
    let dexels = DexelStock::from_analytic(
        &blank,
        DexelSettings {
            spacing: Some(0.045),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(
        floor.path.tool.clone(),
        case.tools.last().unwrap().assembly().unwrap(),
    );
    let recessed = dexels
        .commit(&floor.path, &tools, CommitOptions::default())
        .unwrap();

    // Both plans see the same part geometry. Only the incoming stock changes.
    for (stock, prior_cut, surface_z) in [
        (&blank as &dyn StockView, None, 0.0),
        (&recessed, Some(floor), -0.5),
    ] {
        let (planned, _) = plan(&case, &spec, stock, Rigid::identity(), true).unwrap();
        let mut replay_case = case.clone();
        replay_case.operations.extend(prior_cut);
        replay_case
            .operations
            .push(spec.operation(planned.path.unwrap()));
        let posted = post_case(&replay_case, LINUXCNC).unwrap();
        let g83 = posted
            .program
            .text
            .lines()
            .find(|line| line.split_whitespace().any(|word| word == "G83"))
            .unwrap_or_else(|| {
                panic!(
                    "stock surface Z{surface_z}: expected G83\n{}",
                    posted.program.text
                )
            });
        let r = g83
            .split_whitespace()
            .find_map(|word| word.strip_prefix('R'))
            .unwrap()
            .parse::<f64>()
            .unwrap();
        assert!(r > surface_z, "stock surface Z{surface_z}: {g83}");
        assert!(
            (r - (surface_z + spec.holes.retract_mm)).abs() <= TOL,
            "stock surface Z{surface_z}: {g83}"
        );
        let replay = posted.replay(&replay_case, PITCH).unwrap();
        let collisions = &replay.sweep.simulation.collisions;
        assert!(collisions.is_empty(), "{g83}: {collisions:?}");
    }
}

#[test]
fn a_short_bore_cutter_reports_the_required_and_available_reach() {
    let (mut case, specs) = build();
    let bore = &specs[7];
    let mill = case
        .tools
        .iter_mut()
        .find(|tool| tool.definition.id == bore.tool)
        .unwrap();
    mill.definition.geometry.flute_length = Some(1.0);
    let stock = analytic(&case);
    let error = plan(&case, bore, &stock, Rigid::identity(), true).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InsufficientFluteLength);
    assert!(error.message.contains("1.25 mm"), "{error}");
    assert!(error.message.contains("1.00 mm"), "{error}");
    assert!(error.message.contains("longer flutes"), "{error}");
}

#[test]
fn helical_bore_refuses_a_selected_hole_without_orbit_room() {
    let (case, specs) = build();
    let mut spec = Cut {
        holes: specs[7].holes.clone(),
        ..specs[7]
    };
    let mut same_size = specs[6].holes.holes[0];
    same_size.diameter_mm = spec.holes.tool_diameter_mm;
    spec.holes.holes.push(same_size);
    let blank = analytic(&case);
    let error = plan(&case, &spec, &blank, Rigid::identity(), true).unwrap_err();
    assert_eq!(error.location, Some(same_size.mouth));
    assert!(
        error.message.contains("smaller than the requested bore"),
        "{error}"
    );
}

#[test]
fn bore_wall_finish_uses_the_reserved_radius_and_tangent_leads_at_full_depth() {
    let (case, specs) = build();
    let mut spec = Cut {
        holes: specs[7].holes.clone(),
        ..specs[7]
    };
    spec.holes.radial_stock_mm = 0.05;
    spec.holes.axial_stock_mm = 0.1;
    spec.holes.bore_finish_allowance_mm = Some(0.12);
    let hole = spec.holes.holes[0];
    let stock = analytic(&case);
    let path = plan(&case, &spec, &stock, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    let moves: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .map(|motion| motion.curve)
        .collect();
    let floor = hole.mouth - Vec3::Z * (hole.depth_mm - spec.holes.axial_stock_mm);
    let finish_radius =
        (hole.diameter_mm - spec.holes.tool_diameter_mm) / 2.0 - spec.holes.radial_stock_mm;
    let rough_radius = finish_radius - spec.holes.bore_finish_allowance_mm.unwrap();
    let finish = moves
        .iter()
        .position(|curve| {
            matches!(curve, Curve3::Arc { from, to, center, .. }
                if from == to && center.distance(floor) < 1e-9
                    && (from.distance(*center) - finish_radius).abs() < 1e-9)
        })
        .expect("full-depth circle at the finish radius");
    let &[lead_in, circle, lead_out] = &moves[finish - 1..=finish + 1] else {
        unreachable!()
    };
    assert!(matches!(lead_in, Curve3::Arc { .. }));
    assert!(matches!(lead_out, Curve3::Arc { .. }));
    assert!(lead_in.start().distance(floor) < 1e-9);
    assert!(lead_out.end().distance(floor) < 1e-9);
    for (before, after) in [(lead_in, circle), (circle, lead_out)] {
        assert!(before.end().distance(after.start()) < 1e-9);
        assert!(
            before
                .tangent_at(before.length())
                .get()
                .dot(after.tangent_at(0.0).get())
                > 1.0 - 1e-9
        );
    }
    let roughing_helices: Vec<_> = moves[..finish - 1]
        .iter()
        .filter_map(|curve| match curve {
            Curve3::Helix { from, center, .. } => Some(from.distance(*center)),
            _ => None,
        })
        .collect();
    assert!(!roughing_helices.is_empty());
    assert!(
        roughing_helices
            .iter()
            .all(|radius| *radius <= rough_radius + 1e-9)
    );
}

#[test]
fn depth_retract_peck_radius_and_axis_mutations_fail_the_expected_gates() {
    let (case, specs) = build();
    let blind = &specs[0];
    let blank = analytic(&case);
    let blind_path = |spec: &Cut, protect| {
        plan(&case, spec, &blank, Rigid::identity(), protect)
            .unwrap()
            .0
            .path
            .unwrap()
    };
    let mut flat = Cut {
        holes: blind.holes.clone(),
        ..*blind
    };
    flat.holes.point_angle_rad = Some(std::f64::consts::PI);
    let mut changed = case.clone();
    changed.operations = vec![flat.operation(blind_path(&flat, true))];
    failed_gate(
        &run_case_with_l4(&changed, &run_options(), LINUXCNC).unwrap(),
        "blind/depth",
        blind.id,
    );

    let mut too_low = blind_path(blind, true);
    let new_r = -0.2;
    let old_r = cycle_target(&too_low).1.top.z;
    for span in &mut too_low.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for movement in moves {
                    let end = movement.curve.end();
                    if (end.z - old_r).abs() < 1e-9 {
                        movement.curve =
                            Curve3::line(movement.curve.start(), Point3::new(end.x, end.y, new_r))
                                .unwrap();
                    }
                }
            }
            Span::Cycle { holes, .. } => {
                holes[0].top.z = new_r;
                holes[0].depth += new_r - old_r;
                holes[0].retract += old_r - new_r;
            }
            _ => {}
        }
    }
    changed.operations = vec![blind.operation(too_low)];
    failed_gate(
        &run_case(&changed, &run_options()).unwrap(),
        "rapid_through_stock",
        blind.id,
    );

    let peck = &specs[1];
    let mut no_peck = Cut {
        holes: peck.holes.clone(),
        ..*peck
    };
    no_peck.holes.peck_mm = None;
    changed.operations = vec![no_peck.operation(blind_path(&no_peck, true))];
    let program = post_case(&changed, LINUXCNC).unwrap();
    assert!(assert_program(&program.program.text, &[("G83", 1)].into()).is_err());

    let bore = &specs[7];
    let mut uncompensated = Cut {
        holes: bore.holes.clone(),
        ..*bore
    };
    uncompensated.holes.holes[0].diameter_mm += uncompensated.holes.tool_diameter_mm;
    changed.operations = vec![uncompensated.operation(blind_path(&uncompensated, false))];
    failed_gate(
        &run_case_with_l4(&changed, &run_options(), LINUXCNC).unwrap(),
        "large-bore/diameter",
        bore.id,
    );

    let point = blind.holes.holes[0].mouth;
    let top = Point3::new(point.x, point.y, BOTTOM - 0.4);
    let mut reversed = blind_path(blind, true);
    let mut cycle = cycle_target(&reversed).1;
    cycle.top = top;
    cycle.depth = 1.8;
    cycle.retract = 0.0;
    reversed.spans = vec![Span::Cycle {
        axis: Unit3::new(-Vec3::Z).unwrap(),
        cycle: match &reversed
            .spans
            .iter()
            .find(|span| matches!(span, Span::Cycle { .. }))
            .unwrap()
        {
            Span::Cycle { cycle, .. } => *cycle,
            _ => unreachable!(),
        },
        holes: vec![cycle],
    }];
    changed.operations = vec![blind.operation(reversed)];
    failed_gate(
        &run_case(&changed, &run_options()).unwrap(),
        "gouge",
        blind.id,
    );
}

#[test]
fn feed_out_and_spindle_stop_map_to_the_requested_cycle() {
    let (case, specs) = build();
    let mut spec = Cut {
        holes: specs[6].holes.clone(),
        ..specs[6]
    };
    let blank = analytic(&case);
    let stock = ream_pilot(&case, &spec, &blank).1;
    spec.holes.dwell_s = Some(0.1);
    let path = plan(&case, &spec, &stock, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    assert!(
        path.spans
            .iter()
            .any(|span| matches!(span, Span::Cycle { cycle, .. }
        if cycle.kind == CycleKind::BoreDwell))
    );
    spec.holes.dwell_s = None;
    spec.holes.bore_stop = true;
    let path = plan(&case, &spec, &stock, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    assert!(
        path.spans
            .iter()
            .any(|span| matches!(span, Span::Cycle { cycle, .. }
        if cycle.kind == CycleKind::BoreStop && cycle.feed == Feed::PerMinute(120.0)))
    );
}

/// A flat 0.7 mm pilot to the reamer's depth, leaving 0.12 mm a side.
fn ream_pilot(
    case: &chipwise_camcheck::Case,
    ream: &Cut,
    blank: &dyn StockView,
) -> (chipwise_camcheck::Operation, DexelStock) {
    let hole = &ream.holes.holes[0];
    let pilot = Cut {
        id: "ream-pilot",
        tool: "endmill",
        holes: coupon::settings(hole.mouth, HoleKind::Drilling, 0.7, hole.depth_mm),
        word: Some("G81"),
    };
    let path = plan(case, &pilot, blank, Rigid::identity(), true)
        .unwrap()
        .0
        .path
        .unwrap();
    let mut tools = ToolTable::new();
    let endmill = case
        .tools
        .iter()
        .find(|tool| tool.definition.id == "endmill")
        .unwrap();
    tools.insert(path.tool.clone(), endmill.assembly().unwrap());
    let stock = DexelStock::from_analytic(
        &analytic(case),
        DexelSettings {
            spacing: Some(0.045),
            finish_tolerance: TOL,
        },
    )
    .unwrap()
    .commit(&path, &tools, CommitOptions::default())
    .unwrap();
    // A reamer without that pilot is refused at its entry.
    let missing = plan(case, ream, blank, Rigid::identity(), true).unwrap_err();
    assert_eq!(missing.location, Some(hole.mouth));
    assert!(missing.message.contains("before reaming"), "{missing}");
    (pilot.operation(path), stock)
}

fn run_options() -> RunOptions {
    RunOptions {
        tier: Tier::Fast,
        spacing_mm: Some(PITCH),
        ..RunOptions::default()
    }
}

fn cycle_target(path: &Toolpath) -> (Unit3, HoleTarget) {
    path.spans
        .iter()
        .find_map(|span| match span {
            Span::Cycle { axis, holes, .. } => Some((*axis, holes[0])),
            _ => None,
        })
        .unwrap()
}

fn assert_report(report: &CaseReport) {
    let gates = report
        .gates
        .iter()
        .filter(|gate| !gate.pass)
        .collect::<Vec<_>>();
    assert!(report.passed, "{} {:?}", report.case_id, gates);
}

fn failed_gate(report: &CaseReport, name: &str, operation: &str) {
    let gate = report
        .gates
        .iter()
        .find(|gate| gate.name == name && !gate.pass)
        .unwrap_or_else(|| panic!("{name} did not fail: {:?}", report.gates));
    assert_eq!(
        gate.location.as_ref().unwrap().op_id.as_deref(),
        Some(operation),
        "{gate:?}"
    );
}

fn assert_program(text: &str, expected: &BTreeMap<&str, usize>) -> Result<(), String> {
    const WORDS: &[&str] = &[
        "G81", "G82", "G83", "G73", "G84", "G85", "G86", "G89", "G33.1",
    ];
    let mut actual = BTreeMap::new();
    let mut active = None;
    let mut starts = 0;
    let mut cancelled = 0;
    for block in text.lines() {
        let words = block
            .split(['(', ';'])
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>();
        if words.contains(&"G80") && active.take().is_some() {
            cancelled += 1;
        }
        if let Some(word) = words.iter().find(|word| WORDS.contains(word)) {
            if active.is_some() || words.iter().any(|word| word.starts_with(['A', 'B', 'C'])) {
                return Err(format!("Uncancelled cycle or moving rotary: {block}"));
            }
            *actual.entry(*word).or_insert(0) += 1;
            starts += 1;
            active = Some(*word);
        } else if active == Some("G81") && !words.is_empty() {
            // Each XY continuation positions and drills one more hole.
            if !matches!(words.as_slice(), [x, y] if x.starts_with('X') && y.starts_with('Y')) {
                return Err(format!("Unexpected drill continuation: {block}"));
            }
            *actual.entry("G81").or_insert(0) += 1;
        }
    }
    if active.is_some() || &actual != expected || cancelled != starts {
        return Err(format!(
            "Expected {expected:?} and one G80 per cycle group, found {actual:?} and {cancelled} cancels.\n{text}"
        ));
    }
    Ok(())
}

#[test]
fn automatic_cycle_plane_uses_directional_stock_and_fixture_heights() {
    for height in [0.0, 1.4] {
        let (mut case, mut specs) = build();
        if height > 0.0 {
            case.fixtures.push(
                Fixture::box_from_bounds(
                    "clamp",
                    Point3::new(3.0, 1.0, 0.0),
                    Point3::new(4.0, 3.0, height),
                )
                .unwrap(),
            );
        }
        let turn = Rigid::from_rotation_translation(
            DQuat::from_rotation_y(0.67) * DQuat::from_rotation_z(-0.31),
            Vec3::new(4.0, -7.0, 1.25),
        )
        .unwrap();
        let case = case.transformed(&turn).unwrap();
        let spec = &mut specs[0];
        spec.holes.initial_clearance_mm = None;
        spec.holes.axis = map_axis(&turn, spec.holes.axis);
        for hole in &mut spec.holes.holes {
            hole.axis = map_axis(&turn, hole.axis);
            hole.mouth = map_point(&turn, hole.mouth);
        }
        let (result, _) = plan(&case, spec, &analytic(&case), turn, true).unwrap();
        let (axis, target) = cycle_target(&result.path.unwrap());
        let home = target.top + axis.get() * target.retract;
        let local = map_point(&turn.inverse(), home);
        assert!((local.z - (height + INITIAL)).abs() < 1e-9, "{local:?}");
    }
}
