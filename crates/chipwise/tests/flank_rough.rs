//! A host roughs a drafted through wall with the opt-in flank kernel, using
//! the ordinary planning, verification and posting chain.
//!
//! The protected 25.4 mm cube keeps a drafted preform on +Y or, after
//! rotating the job a quarter turn, on -X.
//! The preform foot is 1.2 mm outside the cube at Z 19.4, its draft grows
//! along X and its top stays outside the cube. The blank projects 1.4 mm
//! beyond the foot. Upright levels on XYZ and B-head tilted sweeps on a
//! head-table machine must leave the same band of material.

use std::sync::Arc;

use chipwise::{
    Document, Engine, EngineOptions, Job, Part,
    strategy::{
        self, OpKind, PlanChain, PlannedOperation, Strategy, StrategyError, StrategyInput,
        axis::SolverAxes,
        chart::PlaneChart,
        flank::{FloorTurns, Limits, RuledFit, RuledMode, Section, ThroughFits, ThroughWall},
        geom::{Point3, Rigid, Unit3},
    },
};
use serde_json::json;

const CUBE: f64 = 25.4;
const FLOOR: f64 = CUBE - 6.;
const FOOT: f64 = CUBE + 1.2;
const OUTER: f64 = FOOT + 1.4;
// (part X, inward draft): the preform top lies at FOOT - 6 q.
const DRAFT: [(f64, f64); 2] = [(0., 0.04), (CUBE, 0.16)];
const LIMITS: Limits = Limits {
    leave_min: 0.225,
    leave_max: 0.31,
    width: 1.2,
};
const PITCH: f64 = 0.1;

fn draft(x: f64) -> f64 {
    DRAFT[0].1 + (DRAFT[1].1 - DRAFT[0].1) * (x - DRAFT[0].0) / (DRAFT[1].0 - DRAFT[0].0)
}

/// Outward preform surface at part (x, z).
fn preform(x: f64, z: f64) -> f64 {
    FOOT - draft(x) * (z - FLOOR)
}

struct Flank {
    chart: PlaneChart,
    shape: RuledFit,
    mode: RuledMode,
    tilt_clearance: f64,
}

impl Strategy for Flank {
    fn requires_simultaneous_axes(&self) -> bool {
        !matches!(self.mode, RuledMode::Levels)
    }

    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        strategy::builtin(OpKind::Roughing).plan(input, &|op, links| {
            let wall = ThroughWall {
                floor_turns: FloorTurns::Outside,
                section: Section::Ruled(self.shape.wall(), self.mode),
                limits: LIMITS,
                stepdown: 6.,
                tilt_clearance: self.tilt_clearance,
                feed: 600.,
                link_feed: 600.,
                extension: 1.,
            };
            let framed = op.with_frame(&self.chart, &SolverAxes, None)?;
            chain(&framed.with_pattern(&wall).as_input(), links)
        })
    }
}

/// Rotate the blank and rough preform about the centre of the cube.
fn side([x, y, z]: [f64; 3]) -> [f64; 3] {
    [CUBE - y, x, z]
}

/// Closed mesh of the requested preform, independent of the protected
/// STEP cube. Sixteen intervals bound the linearisation error of the
/// twisted wall by 6 * (0.16-0.04) / (4 * 16) = 0.01125 mm.
fn preform_mesh() -> Vec<[[f64; 3]; 3]> {
    let section = |i| {
        let x = CUBE * f64::from(i) / 16.;
        [
            [x, 0., 0.],
            [x, OUTER, 0.],
            [x, OUTER, FLOOR],
            [x, FOOT, FLOOR],
            [x, preform(x, CUBE), CUBE],
            [x, 0., CUBE],
        ]
        .map(side)
    };
    let mut mesh = Vec::new();
    for i in 0..16 {
        let (a, b) = (section(i), section(i + 1));
        for j in 0..6 {
            let k = (j + 1) % 6;
            mesh.extend([[a[j], a[k], b[k]], [a[j], b[k], b[j]]]);
        }
    }
    let (a, b) = (section(0), section(16));
    for [i, j, k] in [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]] {
        mesh.extend([[a[i], a[k], a[j]], [b[i], b[j], b[k]]]);
    }
    mesh
}

/// Per-axis rotary travel [A, B, C] in degrees: all moves, and removing moves
/// only; and the largest |B| while removing material.
fn run(
    machine: &str,
    mode: RuledMode,
    tilt_clearance: f64,
    rotated: bool,
) -> ([f64; 3], [f64; 3], f64) {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let across = if rotated { [-1., 0., 0.] } else { [0., 1., 0.] };
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2, "machine":machine, "postprocessor":"iso-tcp",
        "material":"aluminum", "workholding":"none",
        // Setup X across the wall: a tilt across the wall is a B rotation.
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":across}},
          "origin":{"custom":[0.,0.,0.]}}]
    }))
    .unwrap();
    job.stock = chipwise::job::Stock::Bounds {
        min: if rotated {
            side([0., OUTER, 0.])
        } else {
            [0.; 3]
        },
        max: if rotated {
            side([CUBE, 0., CUBE])
        } else {
            [CUBE, OUTER, CUBE]
        },
    };
    job.post_options.path_mode = chipwise_post::PathMode::Exact;
    job.stock_accuracy = chipwise::job::StockAccuracy::Custom(PITCH);
    job.add_operation(
        "roughing",
        "top",
        Default::default(),
        None,
        Default::default(),
    )
    .unwrap();
    for (k, v) in [
        ("tool", json!("em6")),
        ("stepdown_mm", json!(6.)),
        ("fine_stepdown_mm", json!(6.)),
        ("radial_allowance_mm", json!(0.2)),
        ("bottom_allowance_mm", json!(0.)),
        ("floor_z_mm", json!(FLOOR)),
        ("stepover_mm", json!(LIMITS.width)),
        ("max_engagement_pct", json!(35.)),
        ("feed_mm_min", json!(600.)),
        ("spindle_rpm", json!(6000.)),
    ] {
        job.operations[0].overrides.insert(k.into(), v);
    }
    let doc = Document::new(part, job);
    // A preform top inside the cube would make the protected part the target.
    assert!(DRAFT.iter().all(|&(x, _)| preform(x, CUBE) > CUBE));
    let (chart, shape) = if rotated {
        let origin = Point3::from_array(side([0., 0., FLOOR]));
        let mut sides = ThroughFits::shoulders(&preform_mesh(), origin, Unit3::Z, 0.0125).unwrap();
        assert_eq!(sides.len(), 1);
        let s = sides.pop().unwrap();
        assert!(s.fits.extruded.is_none());
        let wall = s.fits.ruled.unwrap();
        // A coincident stock top must pass the exact stepdown and height checks.
        assert_eq!(wall.top, CUBE - FLOOR);
        (PlaneChart::new(s.frame), wall)
    } else {
        let frame = Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap();
        (
            PlaneChart::new(frame),
            RuledFit {
                foot: (FLOOR, FOOT),
                top: CUBE,
                stations: DRAFT.to_vec(),
                deviation: 0.,
            },
        )
    };
    let mut registry = strategy::defaults();
    registry.register(
        OpKind::Roughing,
        Flank {
            chart,
            shape,
            mode,
            tilt_clearance,
        },
    );
    let mut options = EngineOptions::default();
    options.strategies = Some(Arc::new(registry));
    let engine = Engine::new(options);

    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let outcomes = &plan.planned().operation_outcomes;
    assert_eq!(plan.toolpaths("top").len(), 1, "{machine}: {outcomes:?}");
    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let findings: Vec<_> = verification
        .findings()
        .map(|f| f.text().to_string())
        .collect();
    assert!(findings.is_empty(), "{machine}: {findings:?}");
    let [sim] = verification.setups() else {
        panic!("{machine}: expected one replayed setup");
    };
    assert!(sim.posted() && sim.stock_chain_complete(), "{machine}");
    let posted = engine.post(&doc, &plan, &verification, &Default::default());
    let posted = posted.unwrap_or_else(|e| panic!("{machine}: held: {e}"));
    let [file] = posted.files.as_slice() else {
        panic!("{machine}: expected one released program");
    };
    assert!(
        file.text.split_whitespace().any(|w| w == "G61"),
        "{machine}"
    );

    let stock = sim.stock();
    assert_eq!(stock.summary.gouge_max_mm, 0., "{machine}");
    assert_eq!(stock.summary.collisions, 0, "{machine}");
    // Everything outside the preform band goes; nothing inside it does.
    // Allow half a stock cell over the wall area for the dexel estimate.
    let removed_by_line = stock.removed_volume_by_line();
    let removed: f64 = removed_by_line.values().sum();
    let mean_band = |leave: f64| 6. * (OUTER - FOOT - leave) + 18. * draft(CUBE / 2.);
    let slack = PITCH / 2. * CUBE * 6.;
    let least = CUBE * mean_band(LIMITS.leave_max) - slack;
    let range = least..=CUBE * mean_band(LIMITS.leave_min) + slack;
    assert!(
        range.contains(&removed),
        "{machine}: removed {removed} mm3, expected {range:?}"
    );

    let frame = chipwise::frame::setup_frame(plan.planned(), Some(sim.setup())).unwrap();
    let work = |p| frame.work(if rotated { side(p) } else { p });
    let initial = |p| stock.contains(work(p), f64::NEG_INFINITY);
    let last = |p| stock.contains(work(p), f64::INFINITY);
    for x in [1., CUBE / 2., CUBE - 1.] {
        for z in [FLOOR + 0.2, FLOOR + 3., CUBE - 0.2] {
            let wall = preform(x, z);
            // Inside the minimum allowance: protected rough stock.
            let kept = [x, wall + LIMITS.leave_min - 0.125, z];
            assert!(last(kept), "{machine}: lost rough stock at {kept:?}");
            // Beyond the maximum allowance: cleared blank.
            let cleared = [x, wall + LIMITS.leave_max + 0.15, z];
            assert!(
                initial(cleared) && !last(cleared),
                "{machine}: left at {cleared:?}"
            );
        }
        // Blank under the floor beside the foot is untouched.
        let below = [x, OUTER - 0.5, FLOOR - 0.1];
        assert!(last(below), "{machine}: cut below the floor at {below:?}");
    }

    let mut turn = [0.; 3];
    let mut loaded = [0.; 3];
    let mut tilt: f64 = 0.;
    for m in &sim.motion().moves {
        let removing = removed_by_line.get(&m.line).is_some_and(|&v| v > 0.);
        for (i, (all, cutting)) in turn.iter_mut().zip(&mut loaded).enumerate() {
            let d = (m.to[3 + i] - m.from[3 + i]).abs();
            *all += d;
            if removing {
                *cutting += d;
            }
        }
        if removing {
            tilt = tilt.max(m.from[4].abs()).max(m.to[4].abs());
        }
    }
    (turn, loaded, tilt)
}

#[test]
fn upright_levels_on_xyz_hold_the_drafted_preform() {
    let (turn, _, tilt) = run("xyz", RuledMode::Levels, 0., false);
    assert_eq!(turn, [0.; 3]);
    assert_eq!(tilt, 0.);
}

#[test]
fn b_head_sweeps_tilt_in_air_and_hold_the_drafted_preform() {
    // Take full upright steps until at least 1 mm above the floor, then tilt.
    let (turn, loaded, tilt) = run("xyzbc-head-table", RuledMode::StepThenFixed, 1., false);
    assert!(turn[1] > 0., "{turn:?}");
    assert_eq!(turn[0], 0.);
    assert_eq!(turn[2], 0., "C stays put: the tilt lies in setup XZ");
    assert_eq!(loaded, [0.; 3], "rotaries move only between strokes");
    let steepest = DRAFT[1].1.atan().to_degrees();
    assert!(tilt > 1. && tilt <= steepest + 1e-6, "{tilt} deg");
}

#[test]
fn imported_side_in_a_rotated_chart_admits_both_wall_models() {
    use chipwise::{
        mesh::{part_indices, part_positions},
        strategy::flank::FitError,
    };
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let points = part_positions(part.inner()).unwrap();
    let indices = part_indices(part.inner()).unwrap();
    // Chart X along part Y, Y along -Z, Z along -X. A nonzero chart
    // origin keeps floor and top distinct from the STEP coordinates.
    let chart = |i: u32| {
        let [x, y, z] = points[i as usize];
        [y - 3., 7. - z, 2. - x]
    };
    let triangles: Vec<_> = indices
        .chunks_exact(3)
        .map(|f| [chart(f[0]), chart(f[1]), chart(f[2])])
        .collect();
    let floor = triangles
        .iter()
        .flatten()
        .map(|p| p[2])
        .reduce(f64::min)
        .unwrap();
    let fits = ThroughFits::recover(&triangles, floor, 0.001).unwrap();
    assert!((floor - (2. - CUBE)).abs() < 1e-6);
    assert!((fits.span[0] + 3.).abs() < 1e-6 && (fits.span[1] - CUBE + 3.).abs() < 1e-6);
    let extruded = fits.extruded.unwrap();
    let ruled = fits.ruled.unwrap();
    assert_eq!(extruded.profile.len(), 2);
    for &(_, y) in &extruded.profile {
        assert!((y - 7.).abs() < 1e-6);
    }
    assert!((ruled.top - 2.).abs() < 1e-6);
    assert!((ruled.foot.1 - 7.).abs() < 1e-6);
    assert!(ruled.stations.iter().all(|&(_, q)| q.abs() < 1e-8));
    assert_eq!(
        ThroughFits::recover(&triangles, floor + 1., 0.001).unwrap_err(),
        FitError::Floor
    );
}

#[test]
fn discovered_side_posts_in_a_rotated_setup() {
    let (turn, loaded, tilt) = run("xyzbc-head-table", RuledMode::StepThenFixed, 1., true);
    assert!(turn[1] > 0. && tilt > 0.);
    assert_eq!(turn[2], 0.);
    assert_eq!(loaded, [0.; 3]);
}
