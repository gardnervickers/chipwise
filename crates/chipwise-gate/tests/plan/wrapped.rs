use std::f64::consts::TAU;

use chipwise_camcheck::Case;
use chipwise_camcore::{axis::SolverAxes, pipeline::OpInput};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, SurfaceHint, TriMesh, Unit3, Vec3,
    plane2d::Region2,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_rotary::wrapped::{WrapFrame, WrappedPocket, pocket};
use chipwise_toolpath::{MoveKind, Span};
use chipwise_tools::ToolKind;

use super::{cut_spans, operation, tool};

const RADIUS: f64 = 10.0;
const FLOOR: f64 = 8.0;
const LENGTH: f64 = 24.0;
const POCKET_U: [f64; 2] = [6.0, 18.0];
const HALF_ANGLE: f64 = 0.5;
const CUTTER: f64 = 1.5;
const POCKET_STEPS: u32 = 32;
const CORE_STEPS: u32 = 8;
const REST_STEPS: u32 = 168;
const OUTER: u32 = 1;
const FLOOR_FACE: u32 = 2;
const CORE: u32 = 3;
const WALL: u32 = 4;
const END: u32 = 5;
const GROOVE_U: [f64; 2] = [8.0, 16.0];
const GROOVE_STEPS: u32 = 192;

/// Radial direction at an angle about X measured from +Z, so the pocket
/// faces the spindle of a table machine at its home orientation.
fn radial(theta: f64) -> Vec3 {
    let (sin, cos) = theta.sin_cos();
    Vec3::new(0.0, -sin, cos)
}

/// A bar with one pocket whose four walls are radial and whose floor is a
/// coaxial cylinder. The floor core excludes the band a round cutter cannot
/// reach in the square corners.
fn part() -> Case {
    let mut angles: Vec<f64> = (0..=POCKET_STEPS)
        .map(|j| -HALF_ANGLE + 2.0 * HALF_ANGLE * f64::from(j) / f64::from(POCKET_STEPS))
        .collect();
    angles.extend(
        (1..REST_STEPS)
            .map(|j| HALF_ANGLE + (TAU - 2.0 * HALF_ANGLE) * f64::from(j) / f64::from(REST_STEPS)),
    );
    bar(
        "gate/wrapped-pocket",
        "Bar with a radial-walled pocket",
        &angles,
        |x, _| x,
        |lo, hi, j| lo >= POCKET_U[0] && hi <= POCKET_U[1] && j < POCKET_STEPS as usize,
        |lo, hi, j| {
            lo >= POCKET_U[0] + 2.0
                && hi <= POCKET_U[1] - 2.0
                && (CORE_STEPS as usize..(POCKET_STEPS - CORE_STEPS) as usize).contains(&j)
        },
    )
}

/// A bar with a groove all the way around it between two axial walls.
fn grooved() -> Case {
    let angles: Vec<f64> = (0..GROOVE_STEPS)
        .map(|j| -std::f64::consts::PI + TAU * f64::from(j) / f64::from(GROOVE_STEPS))
        .collect();
    bar(
        "gate/wrapped-groove",
        "Bar with a groove around it",
        &angles,
        |x, _| x,
        |lo, hi, _| lo >= GROOVE_U[0] && hi <= GROOVE_U[1],
        |lo, hi, _| lo >= GROOVE_U[0] + 2.0 && hi <= GROOVE_U[1] - 2.0,
    )
}

/// A closed bar meshed on 1 mm stations and the given angles about X. Cells
/// for which `pocket(start, end, column)` holds lie at the floor radius;
/// those for which `core` holds also form the target face set.
fn bar(
    id: &str,
    name: &str,
    angles: &[f64],
    station: impl Fn(f64, f64) -> f64,
    pocket_cell: impl Fn(f64, f64, usize) -> bool,
    core_cell: impl Fn(f64, f64, usize) -> bool,
) -> Case {
    let stations: Vec<f64> = (0..=24).map(f64::from).collect();
    let pocket_cell = |i: usize, j: usize| pocket_cell(stations[i], stations[i + 1], j);
    let core_cell = |i: usize, j: usize| core_cell(stations[i], stations[i + 1], j);
    let radius = |i: usize, j: usize| if pocket_cell(i, j) { FLOOR } else { RADIUS };
    let at = |i: usize, j: usize, r: f64| {
        let angle = angles[j % angles.len()];
        Vec3::new(station(stations[i], angle), 0.0, 0.0) + r * radial(angle)
    };
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut face_ids = Vec::new();
    let mut quad = |points: [Point3; 4], outward: Vec3, face: u32| {
        let [a, b, c, d] = points;
        let flip = (b - a).cross(c - a).dot(outward) < 0.0;
        let start = vertices.len() as u32;
        vertices.extend(if flip { [a, d, c, b] } else { [a, b, c, d] });
        triangles.extend([[start, start + 1, start + 2], [start, start + 2, start + 3]]);
        face_ids.extend([FaceId(face); 2]);
    };
    let (rows, columns) = (stations.len() - 1, angles.len());
    for i in 0..rows {
        for j in 0..columns {
            let r = radius(i, j);
            let middle = radial(
                0.5 * (angles[j]
                    + angles[(j + 1) % columns]
                    + if j + 1 == columns { TAU } else { 0.0 }),
            );
            let face = if core_cell(i, j) {
                CORE
            } else if pocket_cell(i, j) {
                FLOOR_FACE
            } else {
                OUTER
            };
            quad(
                [
                    at(i, j, r),
                    at(i, j + 1, r),
                    at(i + 1, j + 1, r),
                    at(i + 1, j, r),
                ],
                middle,
                face,
            );
            // Walls face from the higher cell into the lower one.
            let next = radius(i, (j + 1) % columns);
            if next != r {
                let into = radial(angles[(j + 1) % columns] + std::f64::consts::FRAC_PI_2)
                    * if next < r { 1.0 } else { -1.0 };
                quad(
                    [
                        at(i, j + 1, r),
                        at(i + 1, j + 1, r),
                        at(i + 1, j + 1, next),
                        at(i, j + 1, next),
                    ],
                    into,
                    WALL,
                );
            }
            if i + 1 < rows && radius(i + 1, j) != r {
                let next = radius(i + 1, j);
                let into = Vec3::X * if next < r { 1.0 } else { -1.0 };
                quad(
                    [
                        at(i + 1, j, r),
                        at(i + 1, j + 1, r),
                        at(i + 1, j + 1, next),
                        at(i + 1, j, next),
                    ],
                    into,
                    WALL,
                );
            }
        }
    }
    for (i, outward) in [(0, -Vec3::X), (rows, Vec3::X)] {
        let centre = Vec3::new(stations[i], 0.0, 0.0);
        for j in 0..columns {
            quad(
                [centre, at(i, j, RADIUS), at(i, j + 1, RADIUS), centre],
                outward,
                END,
            );
        }
    }
    let cylinder = |radius_mm| SurfaceHint::Cylinder {
        axis_point: Point3::ZERO,
        axis: Unit3::X,
        radius_mm,
    };
    let faces = [
        (OUTER, cylinder(RADIUS)),
        (FLOOR_FACE, cylinder(FLOOR)),
        (CORE, cylinder(FLOOR)),
        (WALL, SurfaceHint::Freeform),
        (END, SurfaceHint::Freeform),
    ]
    .map(|(id, hint)| FaceInfo {
        id: FaceId(id),
        hint,
    })
    .to_vec();
    let part = TriMesh::new(
        vertices,
        triangles,
        face_ids,
        faces,
        MeshBuildOptions {
            drop_degenerate: true,
            weld_tolerance_mm: Some(1e-9),
        },
    )
    .unwrap();
    assert!(part.is_closed());
    let mut case = Case::from_mesh(
        id,
        name,
        part,
        StockShape::Cylinder {
            start: [0.0; 3],
            end: [LENGTH, 0.0, 0.0],
            radius: RADIUS,
        },
    );
    case.face_sets
        .insert("floor-core".into(), [FaceId(CORE)].into());
    case.tools
        .push(tool(ToolKind::FlatEndmill, 2.0 * CUTTER, 6.0));
    case
}

fn pocket_region() -> Region2 {
    Region2::rectangle(
        Point2::new(POCKET_U[0], -HALF_ANGLE * RADIUS),
        Point2::new(POCKET_U[1], HALF_ANGLE * RADIUS),
    )
    .unwrap()
}

fn pocket_pattern() -> WrappedPocket {
    WrappedPocket {
        region: pocket_region(),
        start_level: 0.0,
        final_level: FLOOR - RADIUS,
        stepdown: 1.0,
        stepover: 1.8,
        wall_allowance: 0.0,
        ramp_angle: 5.0_f64.to_radians(),
        wall_pass: true,
        cut_feed_mm_min: 240.0,
        slot_ends: None,
        around: false,
    }
}

const TARGET: &[&str] = &["floor-core"];

fn slice<'a>(case: &'a Case, operation: &'a OpInput<'a>, machine: &'a str) -> Slice<'a> {
    slice_for(case, operation, machine, "iso-tcp")
}

fn slice_for<'a>(
    case: &'a Case,
    operation: &'a OpInput<'a>,
    machine: &'a str,
    dialect: &'a str,
) -> Slice<'a> {
    static FACES: std::sync::LazyLock<Vec<String>> =
        std::sync::LazyLock::new(|| TARGET.iter().map(|face| face.to_string()).collect());
    Slice {
        preparation: &[],
        case,
        operation,
        machine,
        dialect,
        setup: Default::default(),
        assembly: None,
        target_faces: &FACES,
        spacing_mm: 0.2,
        link_options: pocket::link_options(),
    }
}

#[test]
fn wrapped_pocket_has_radial_walls_and_a_true_floor() {
    // The same wrap runs on a single rotary and on a table-table machine.
    for machine in ["xyza-table", "xyzac-table-table"] {
        pocket_on(machine);
    }
}

fn pocket_on(machine_name: &str) {
    let case = part();
    let machine = profiles::named(machine_name).unwrap();
    let frame = WrapFrame::from_face(&case.part, FaceId(OUTER), Unit3::Z).unwrap();
    let arc = pocket_region().bounds();
    frame
        .check_reachable(&machine, &Setup::default(), arc.min.y..=arc.max.y, 1e-9)
        .unwrap();
    let pattern = pocket_pattern();
    let mut op = operation(
        &case,
        "wrapped-pocket",
        frame.chart(),
        &pattern,
        &SolverAxes,
    );
    op.allowance = 0.0;
    op.depth = FLOOR - RADIUS;
    let report = GateRun::verify_twice(&slice(&case, &op, machine_name)).unwrap();
    let path = report.canonical.unwrap();
    let cuts: Vec<_> = cut_spans(&path)
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!cuts.is_empty());
    // Every pose keeps the tool axis in the plane normal to the rotary.
    assert!(cuts.iter().all(|sample| sample.axis.get().x.abs() < 1e-9));
    // The floor is cut true to the cylinder: no cutting tip goes below it.
    assert!(
        cuts.iter()
            .all(|sample| sample.tip.dot(sample.axis.get()) > FLOOR - 1e-9)
    );
    // On the walls along the axis the flank lies in the wall's radial plane:
    // the tool axis is that wall's ruling and the tip sits one radius inside.
    let floor_flank: Vec<_> = cuts
        .iter()
        .filter(|sample| {
            let wall = radial(HALF_ANGLE);
            sample.axis.get().distance(wall) < 1e-9 && (sample.tip.dot(wall) - FLOOR).abs() < 0.01
        })
        .collect();
    assert!(floor_flank.len() >= 2);
    for sample in floor_flank {
        let inward = radial(HALF_ANGLE - std::f64::consts::FRAC_PI_2);
        let offset = sample.tip.dot(inward);
        assert!((offset - CUTTER).abs() < 0.01, "flank offset {offset}");
    }
}

/// A controller without TCP gets the same pocket: the post does the pivot
/// arithmetic and the independent replay of its program still passes.
#[test]
fn wrapped_pocket_posts_for_a_controller_without_tcp() {
    let case = part();
    let frame = WrapFrame::from_face(&case.part, FaceId(OUTER), Unit3::Z).unwrap();
    let pattern = pocket_pattern();
    let mut op = operation(
        &case,
        "wrapped-pocket",
        frame.chart(),
        &pattern,
        &SolverAxes,
    );
    op.allowance = 0.0;
    op.depth = FLOOR - RADIUS;
    let report =
        GateRun::verify_twice(&slice_for(&case, &op, "xyza-table", "linuxcnc-pivot")).unwrap();
    let text = report.posted_text.unwrap();
    // No TCP switching, inverse-time feed on turning blocks, unwrapped A words.
    assert!(!text.contains("G43.4") && !text.contains("M428"));
    assert!(
        text.lines()
            .any(|line| line.contains("G93") && line.contains(" A"))
    );
    assert!(text.lines().any(|line| line.contains("G94")));
    let preview: Vec<_> = text.lines().take(40).collect();
    eprintln!("{}", preview.join("\n"));
}

/// Write the planned pocket as a static Lab case for viewing:
/// `CHIPWISE_LAB_OUT=cam/lab/.cache/lab-data cargo test -p chipwise-gate --test plan export_wrapped -- --ignored`
#[test]
#[ignore = "writes a Lab export for manual viewing"]
fn export_wrapped_pocket_lab_case() {
    let out = std::env::var("CHIPWISE_LAB_OUT").expect("set CHIPWISE_LAB_OUT");
    let mut case = part();
    let frame = WrapFrame::from_face(&case.part, FaceId(OUTER), Unit3::Z).unwrap();
    let pattern = pocket_pattern();
    let mut op = operation(
        &case,
        "wrapped-pocket",
        frame.chart(),
        &pattern,
        &SolverAxes,
    );
    op.allowance = 0.0;
    op.depth = FLOOR - RADIUS;
    let report = GateRun::verify(&slice(&case, &op, "xyza-table")).unwrap();
    case.id = "wrapped/pocket/flat3".into();
    case.tags = vec!["rotary".into(), "wrapped".into()];
    case.operations = vec![chipwise_camcheck::Operation {
        path: report.canonical.unwrap(),
        allowance_mm: 0.0,
        target_faces: vec!["floor-core".into()],
    }];
    chipwise_camcheck::lab::export(
        std::path::Path::new(&out),
        &[case],
        chipwise_camcheck::Tier::Fast,
        &chipwise_camcheck::lab::metrics_root(),
    )
    .unwrap();
}

/// A groove all the way around the bar: rows turn full circles and the two
/// axial walls are finished as closed circles, with no seam left behind.
#[test]
fn wrapped_groove_runs_all_the_way_around() {
    let case = grooved();
    let frame = WrapFrame::from_face(&case.part, FaceId(OUTER), Unit3::Z).unwrap();
    let half = std::f64::consts::PI * RADIUS;
    let pattern = WrappedPocket {
        region: Region2::rectangle(
            Point2::new(GROOVE_U[0], -half),
            Point2::new(GROOVE_U[1], half),
        )
        .unwrap(),
        around: true,
        ..pocket_pattern()
    };
    let mut op = operation(
        &case,
        "wrapped-groove",
        frame.chart(),
        &pattern,
        &SolverAxes,
    );
    op.allowance = 0.0;
    op.depth = FLOOR - RADIUS;
    let report = GateRun::verify(&slice(&case, &op, "xyza-table")).unwrap();
    let path = report.canonical.unwrap();
    let cuts: Vec<_> = cut_spans(&path)
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(cuts.iter().all(|sample| sample.axis.get().x.abs() < 1e-9));
    assert!(
        cuts.iter()
            .all(|sample| sample.tip.dot(sample.axis.get()) > FLOOR - 1e-9)
    );
    // The floor is cut at every angle around the bar.
    let mut seen = [false; 36];
    for sample in &cuts {
        let axis = sample.axis.get();
        let angle = (-axis.y).atan2(axis.z).rem_euclid(TAU);
        seen[((angle / TAU * 36.0) as usize).min(35)] = true;
    }
    assert!(seen.iter().all(|&hit| hit), "{seen:?}");
    // Both axial walls get a flank pass: the tip a cutter radius in from each.
    for wall in GROOVE_U {
        let inside = if wall == GROOVE_U[0] { CUTTER } else { -CUTTER };
        assert!(
            cuts.iter()
                .any(|sample| (sample.tip.x - (wall + inside)).abs() < 0.01),
            "no flank pass at the wall at X{wall}"
        );
    }
}

#[test]
fn wrapped_wavy_groove_finishes_both_flanks_across_the_seam() {
    const FLUTE_LENGTH: f64 = 6.0;
    const FLANK_TOLERANCE: f64 = 0.02;
    let wave = |angle: f64| 0.9 * (2.0 * angle).sin();
    let angles: Vec<_> = (0..GROOVE_STEPS)
        .map(|j| TAU * f64::from(j) / f64::from(GROOVE_STEPS))
        .collect();
    let mut case = bar(
        "gate/wrapped-wavy-groove",
        "Cylinder with a full-turn wavy groove",
        &angles,
        |x, angle| {
            if (6.0..=18.0).contains(&x) {
                x + wave(angle)
            } else {
                x
            }
        },
        |lo, hi, _| lo >= GROOVE_U[0] && hi <= GROOVE_U[1],
        |lo, hi, _| lo >= GROOVE_U[0] + 2.0 && hi <= GROOVE_U[1] - 2.0,
    );
    let frame = WrapFrame::from_face(&case.part, FaceId(OUTER), Unit3::Z).unwrap();
    // A wave in the two trim loops leaves the floor on one cylinder.
    let loops = GROOVE_U.map(|wall| {
        angles
            .iter()
            .map(|&angle| Vec3::X * (wall + wave(angle)) + FLOOR * radial(angle))
            .collect()
    });
    let floor = frame.floor_loops(&loops, 0.01).unwrap();
    assert!(floor.around);
    assert!((floor.level - (FLOOR - RADIUS)).abs() < 1e-9);
    let pattern = WrappedPocket {
        region: floor.region,
        around: floor.around,
        ..pocket_pattern()
    };
    let run = |case: &Case| {
        let mut op = operation(case, "wavy-groove", frame.chart(), &pattern, &SolverAxes);
        op.allowance = 0.0;
        op.depth = floor.level;
        GateRun::run(&slice_for(case, &op, "xyza-table", "linuxcnc-pivot"))
    };
    let report = run(&case);
    assert!(report.failure.is_none(), "{:?}", report.failure);
    assert_eq!(report.metrics.unwrap().gouge_max_mm, 0.0);

    // At the seam and around the turn, intersect the actual cutting
    // cylinders with lines parallel to X above the floor. The extreme
    // X coordinates must reach both walls without crossing them.
    let mut sections: Vec<_> = (0..144)
        .map(|i| {
            let angle = TAU * f64::from(i) / 144.0;
            let probe = (FLOOR + 0.75) * radial(angle);
            (angle, probe, [f64::INFINITY, f64::NEG_INFINITY])
        })
        .collect();
    let path = report.canonical.unwrap();
    for span in cut_spans(&path) {
        let Span::Simultaneous { samples, .. } = span else {
            continue;
        };
        for pair in samples
            .windows(2)
            .filter(|pair| pair[1].kind == MoveKind::Cut)
        {
            for i in 0..=8 {
                let t = f64::from(i) / 8.0;
                let tip = pair[0].tip.lerp(pair[1].tip, t);
                let axis = Unit3::new(pair[0].axis.get().lerp(pair[1].axis.get(), t))
                    .unwrap()
                    .get();
                for (_, probe, [left, right]) in &mut sections {
                    let offset = *probe - Vec3::new(0.0, tip.y, tip.z);
                    let height = offset.dot(axis);
                    if !(0.0..=FLUTE_LENGTH).contains(&height) {
                        continue;
                    }
                    let transverse = (offset - axis * height).length_squared();
                    if transverse <= CUTTER * CUTTER {
                        let reach = (CUTTER * CUTTER - transverse).sqrt();
                        *left = left.min(tip.x - reach);
                        *right = right.max(tip.x + reach);
                    }
                }
            }
        }
    }
    for (angle, _, cuts) in sections {
        for (nominal, actual) in GROOVE_U.into_iter().zip(cuts) {
            let error = actual - (nominal + wave(angle));
            assert!(
                error.abs() <= FLANK_TOLERANCE,
                "flank at X{nominal}, angle {angle:.4}: signed offset {error:.4} mm"
            );
        }
    }

    // The same region rejects a cutter beyond its radial limit at the
    // pattern stage, before producing a path or a post.
    case.tools[0] = tool(ToolKind::FlatEndmill, 9.0, FLUTE_LENGTH);
    let oversized = run(&case);
    assert!(oversized.canonical.is_none());
    assert!(oversized.posted_text.is_none());
    let failure = oversized.failure.unwrap();
    assert_eq!(failure.stage, chipwise_gate::Stage::Plan);
    assert!(failure.detail.contains("pocket floor radius"), "{failure}");
}
