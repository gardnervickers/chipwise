use std::f64::consts::FRAC_PI_2;

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Curve3, FaceId, Part, Point2, Point3, PointIn, Rigid, TriMesh, Unit3, UnitIn, glam::DQuat,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::ToolKind;

use super::super::{MeshBuilder, line, tool};
use crate::{
    Case, Error, NamedTransform, Operation,
    gate::{Comparison, Expected, Location, Measurement, Threshold, signed_thickness},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind, remove_feed},
};

const CLEAR: f64 = 4.0;
const PARK: Point3 = Point3::new(0.0, 0.0, CLEAR);
const CUT: Feed = Feed::PerMinute(240.0);
const ENTRY: Feed = Feed::PerMinute(90.0);
const PRIOR: &str = "prior";
const ROUGH: &str = "rest-rough";
const FINISH: &str = "rest-finish";
const PENCIL: &str = "pencil";
const AIR: &str = "rest/air-cut-fraction";
const BISECTOR: &str = "pencil/bisector";
const ALLOWANCE: f64 = 0.2;
const FILLET: f64 = 0.3;
const PENCIL_RADIUS: f64 = 0.7;
const FIRST_FLAT_RADIUS: f64 = 1.5;
const SMALL_FLAT_RADIUS: f64 = 0.2;
const FIRST_CENTRE: f64 = 3.0 - ALLOWANCE - FIRST_FLAT_RADIUS;

fn point(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn op(id: &str, tool: &str, moves: Vec<Move>, allowance_mm: f64, faces: &[&str]) -> Operation {
    Operation {
        path: Toolpath {
            op: OpId(id.into()),
            tool: ToolId(tool.into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        },
        allowance_mm,
        target_faces: faces.iter().map(|&face| face.into()).collect(),
    }
}

fn append(moves: &mut Vec<Move>, next: Point3, kind: MoveKind, feed: Feed) -> Result<(), Error> {
    let last = moves.last().map_or(PARK, |move_| move_.curve.end());
    if last.distance(next) > 1e-9 {
        moves.push(line(last, next, kind, feed)?);
    }
    Ok(())
}

// Rigid permutation keeps the replay blank a box. The tilted 25°/40°
// strategy check belongs to tests that mount the canonical planner inputs.
fn rigid_replay() -> Result<NamedTransform, Error> {
    Ok(NamedTransform {
        name: "quarter-turn-about-x".into(),
        rigid: Rigid::from_rotation_translation(DQuat::from_rotation_x(FRAC_PI_2), Point3::ZERO)
            .map_err(crate::case::geom_error)?,
    })
}

fn rough_pocket() -> Result<TriMesh, Error> {
    let mut inner = Vec::new();
    for (index, (dx, dy)) in [(1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        let centre = point(dx * 2.5, dy * 2.5, 2.0);
        for i in 0..=12 {
            let angle = FRAC_PI_2 * (index as f64 - 1.0 + f64::from(i) / 12.0);
            let (sin, cos) = angle.sin_cos();
            inner.push(centre + 0.5 * point(cos, sin, 0.0));
        }
    }
    let floor = |p: Point3| p.with_z(0.0);
    let base = |p: Point3| p.with_z(-1.0);
    let rim = |p: Point3| {
        let scale = 4.0 / p.x.abs().max(p.y.abs());
        point(scale * p.x, scale * p.y, p.z)
    };
    let mut mesh = MeshBuilder::default();
    for i in 0..inner.len() {
        let a = inner[i];
        let b = inner[(i + 1) % inner.len()];
        let [r, s] = [rim(a), rim(b)];
        mesh.quad([r, s, b, a], 1);
        mesh.quad([a, b, floor(b), floor(a)], 2);
        mesh.tri([Point3::ZERO, floor(a), floor(b)], 3);
        mesh.quad([r, base(r), base(s), s], 4);
        mesh.tri([base(Point3::ZERO), base(s), base(r)], 4);
    }
    mesh.build()
}

fn rough_prior() -> Result<Operation, Error> {
    let start = point(0.25, 0.0, CLEAR);
    let bottom = start.with_z(ALLOWANCE);
    let mut moves = vec![line(PARK, start, MoveKind::Rapid, Feed::Rapid)?];
    let helix =
        Curve3::helix(start, bottom, PARK, Unit3::Z, 0, 1e-8).map_err(crate::case::geom_error)?;
    moves.push(Move {
        curve: helix,
        kind: MoveKind::Ramp,
        feed: ENTRY,
        tag: Default::default(),
    });
    let c = FIRST_CENTRE;
    for (x, y) in [(c, c), (-c, c), (-c, -c), (c, -c), (c, c)] {
        append(&mut moves, point(x, y, ALLOWANCE), MoveKind::Cut, CUT)?;
    }
    append(&mut moves, point(c, c, CLEAR), MoveKind::Lead, ENTRY)?;
    append(&mut moves, PARK, MoveKind::Rapid, Feed::Rapid)?;
    Ok(op(PRIOR, "flat3", moves, ALLOWANCE, &[]))
}

fn rough_rows(height: f64, air: bool) -> Result<Operation, Error> {
    let mut moves = Vec::new();
    for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
        for i in 0..=8 {
            let y = 1.8 + 0.1 * f64::from(i);
            let limit = FIRST_CENTRE
                + (FIRST_FLAT_RADIUS.powi(2) - (y - FIRST_CENTRE).powi(2))
                    .max(0.0)
                    .sqrt();
            let begin = if air {
                0.0
            } else {
                limit - SMALL_FLAT_RADIUS + 0.005
            };
            let end = 2.5
                + (0.1_f64.powi(2) - (y - 2.5).max(0.0).powi(2))
                    .max(0.0)
                    .sqrt();
            if begin >= end {
                continue;
            }
            append(
                &mut moves,
                point(sx * (begin - 0.4), sy * y, CLEAR),
                MoveKind::Rapid,
                Feed::Rapid,
            )?;
            append(
                &mut moves,
                point(sx * (begin - 0.4), sy * y, height + 0.10),
                MoveKind::Lead,
                ENTRY,
            )?;
            append(
                &mut moves,
                point(sx * begin, sy * y, height),
                MoveKind::Ramp,
                ENTRY,
            )?;
            append(
                &mut moves,
                point(sx * end, sy * y, height),
                MoveKind::Cut,
                CUT,
            )?;
            append(
                &mut moves,
                point(sx * end, sy * y, CLEAR),
                MoveKind::Lead,
                ENTRY,
            )?;
        }
    }
    append(&mut moves, PARK, MoveKind::Rapid, Feed::Rapid)?;
    Ok(op(ROUGH, "flat0.4", moves, ALLOWANCE, &["pocket"]))
}

pub(in crate::coupon) fn roughing() -> Result<Case, Error> {
    let part = rough_pocket()?;
    let mut case = Case::from_mesh(
        "coupon/rest-pocket/flat0.4",
        "Rounded pocket after a larger flat cutter",
        part,
        StockShape::Box {
            min: [-4.0, -4.0, -1.0],
            max: [4.0, 4.0, 2.0],
        },
    );
    case.tags = ["rest", "roughing", "reference"].map(String::from).to_vec();
    case.face_sets
        .insert("pocket".into(), [FaceId(2), FaceId(3)].into());
    case.face_sets.insert("floor".into(), [FaceId(3)].into());
    case.tools = vec![
        tool("flat3", 1, ToolKind::FlatEndmill, 3.0, 3.0, 5.0, None),
        tool("flat0.4", 2, ToolKind::FlatEndmill, 0.4, 3.0, 5.0, None),
    ];
    case.operations = vec![rough_prior()?, rough_rows(ALLOWANCE, false)?];
    case.expectations = vec![
        air_cut_fraction(ROUGH, 0.25, |tip| {
            let radial = (tip.truncate().abs() - Point2::splat(FIRST_CENTRE))
                .max(Point2::ZERO)
                .length();
            radial + SMALL_FLAT_RADIUS <= FIRST_FLAT_RADIUS
        }),
        angular_engagement(),
        allowance_floor(),
    ];
    case.mutations = vec![
        replace_last(
            "ignore-incoming-stock",
            MutationKind::Other,
            failure(AIR, ROUGH),
            || rough_rows(ALLOWANCE, true),
        ),
        replace_last(
            "drop-roughing-allowance",
            MutationKind::AllowanceNegated,
            failure("rest/retained-floor-allowance", ROUGH),
            || rough_rows(0.0, false),
        ),
    ];
    case.transforms.push(rigid_replay()?);
    Ok(case)
}

fn channel_case(id: &str, title: &str, ball: &str, diameter: f64) -> Result<Case, Error> {
    let part = super::channel(FILLET)?;
    let mut case = Case::from_mesh(
        id,
        title,
        part,
        StockShape::Box {
            min: [-5.0, -5.0, -1.0],
            max: [5.0, 5.0, 3.0],
        },
    );
    case.face_sets.insert("floor".into(), [FaceId(4)].into());
    case.face_sets
        .insert("left-fillet".into(), [FaceId(3)].into());
    case.face_sets
        .insert("right-fillet".into(), [FaceId(5)].into());
    case.tools = vec![
        tool("ball5.9", 1, ToolKind::BallEndmill, 5.9, 5.9, 8.0, None),
        tool(ball, 2, ToolKind::BallEndmill, diameter, 3.6, 6.0, None),
    ];
    case.operations
        .push(channel_rows(PRIOR, "ball5.9", 3.1, &[0.0], 0.0, &[])?);
    case.transforms.push(rigid_replay()?);
    Ok(case)
}

fn channel_rows(
    id: &str,
    tool: &str,
    overrun: f64,
    rows: &[f64],
    height: f64,
    faces: &[&str],
) -> Result<Operation, Error> {
    let mut moves = Vec::new();
    let outside = 5.0 + overrun;
    for (i, &y) in rows.iter().enumerate() {
        let sign = if i.is_multiple_of(2) { 1.0 } else { -1.0 };
        append(
            &mut moves,
            point(-sign * outside, y, CLEAR),
            MoveKind::Rapid,
            Feed::Rapid,
        )?;
        append(
            &mut moves,
            point(-sign * outside, y, height),
            MoveKind::Rapid,
            Feed::Rapid,
        )?;
        append(
            &mut moves,
            point(-sign * 5.0, y, height),
            MoveKind::Ramp,
            ENTRY,
        )?;
        append(&mut moves, point(sign * 5.0, y, height), MoveKind::Cut, CUT)?;
        append(
            &mut moves,
            point(sign * outside, y, height),
            MoveKind::Lead,
            ENTRY,
        )?;
        append(
            &mut moves,
            point(sign * outside, y, CLEAR),
            MoveKind::Retract,
            Feed::Rapid,
        )?;
    }
    append(&mut moves, PARK, MoveKind::Rapid, Feed::Rapid)?;
    Ok(op(id, tool, moves, 0.0, faces))
}

fn finish_rows(height: f64, air: bool) -> Result<Operation, Error> {
    let mut rows: Vec<_> = (0..=9).map(|i| 0.84 + 0.20 * f64::from(i)).collect();
    rows.extend(rows.clone().into_iter().map(|y| -y));
    if air {
        rows.extend([-0.6, -0.4, -0.2, 0.0, 0.2, 0.4, 0.6]);
    }
    channel_rows(FINISH, "ball0.5", 0.5, &rows, height, &["floor"])
}

pub(in crate::coupon) fn finishing() -> Result<Case, Error> {
    let mut case = channel_case(
        "coupon/rest-channel/ball0.5",
        "Rest raster after an oversized ball",
        "ball0.5",
        0.5,
    )?;
    case.tags = ["rest", "finishing", "reference"]
        .map(String::from)
        .to_vec();
    case.operations.push(finish_rows(0.0, false)?);
    case.expectations
        .push(air_cut_fraction(FINISH, 0.20, |tip| {
            let radius = 2.95_f64;
            let prior = radius - (radius * radius - tip.y * tip.y).max(0.0).sqrt();
            prior <= 0.10
        }));
    for (name, y) in [("left", -2.2), ("right", 2.2)] {
        case.expectations.push(Expected::surface(
            format!("rest/{name}-floor"),
            "floor",
            point(0.0, y, 0.0),
            Unit3::Z,
            0.0,
            Threshold::with_spacing(0.04, 0.8),
        ));
    }
    case.mutations = vec![
        replace_last(
            "finish-the-cleared-centre",
            MutationKind::Other,
            failure(AIR, FINISH),
            || finish_rows(0.0, true),
        ),
        missing_feed(FINISH),
    ];
    Ok(case)
}

pub(in crate::coupon) fn pencil() -> Result<Case, Error> {
    let mut case = channel_case(
        "coupon/pencil-channel/ball1.4",
        "Ball bitangency in a filleted channel",
        "ball1.4",
        1.4,
    )?;
    case.tags = ["rest", "pencil", "reference"].map(String::from).to_vec();
    case.operations.push(channel_rows(
        PENCIL,
        "ball1.4",
        1.0,
        &[-2.3, 2.3],
        0.0,
        &[],
    )?);
    case.expectations.push(Expected::custom(
        BISECTOR,
        None,
        0.0,
        Comparison::EqualsWithin(Threshold::with_spacing(0.015, 0.0)),
        |_, _, sweep, frame| {
            let inverse = frame.inverse();
            let mut value = 0.0_f64;
            let mut location = None;
            for source in &sweep.motion.origins {
                if source.op_id != PENCIL || source.kind != MoveKind::Cut {
                    continue;
                }
                for end in [source.from, source.to] {
                    let pose = inverse.apply_point(PointIn::new(end.tip)).into_inner();
                    let error = (pose.y.abs() - 2.3).hypot(pose.z);
                    if location.is_none() || error > value {
                        value = error;
                        location = Some(Location::from_origin(source, end.tip));
                    }
                }
            }
            Ok(Measurement { value, location })
        },
    ));
    let normal = Unit3::new(point(0.0, -1.0, 1.0))
        .ok_or_else(|| Error::Invalid("Invalid channel bisector".into()))?;
    let probe = point(0.0, 3.0 - FILLET, FILLET) - FILLET * normal.get();
    let leftover = (PENCIL_RADIUS - FILLET) * (2.0_f64.sqrt() - 1.0);
    case.expectations.push(Expected::surface(
        "pencil/right-fillet-thickness",
        "right-fillet",
        probe,
        normal,
        leftover,
        Threshold::with_spacing(0.035, 0.9),
    ));
    case.mutations = vec![
        replace_last(
            "shift-by-ball-radius",
            MutationKind::CutterRadiusIgnored,
            failure(BISECTOR, PENCIL),
            || {
                channel_rows(
                    PENCIL,
                    "ball1.4",
                    1.0,
                    &[-2.3 + PENCIL_RADIUS, 2.3],
                    0.0,
                    &[],
                )
            },
        ),
        missing_feed(PENCIL),
    ];
    Ok(case)
}

// These fixtures have closed-form prior removal envelopes independent of the
// strategy under test. Measure length only along cutting moves and retain a
// move witness if the path enters the analytically cleared set.
fn air_cut_fraction(
    id: &'static str,
    limit: f64,
    in_air: impl Fn(Point3) -> bool + Send + Sync + 'static,
) -> Expected {
    Expected::custom(
        AIR,
        None,
        0.0,
        Comparison::EqualsWithin(Threshold::with_spacing(limit, 0.0)),
        move |_, _, sweep, frame| {
            let inverse = frame.inverse();
            let mut total = 0.0;
            let mut air = 0.0;
            let mut location = None;
            for source in &sweep.motion.origins {
                if source.kind != MoveKind::Cut || source.op_id != id {
                    continue;
                }
                let distance = source.from.tip.distance(source.to.tip);
                let steps = (distance / 0.05).ceil().max(1.0) as u32;
                let ds = distance / f64::from(steps);
                total += distance;
                for i in 0..steps {
                    let q = source
                        .from
                        .tip
                        .lerp(source.to.tip, (f64::from(i) + 0.5) / f64::from(steps));
                    if in_air(inverse.apply_point(PointIn::new(q)).into_inner()) {
                        air += ds;
                        location.get_or_insert_with(|| Location::from_origin(source, q));
                    }
                }
            }
            Ok(Measurement {
                value: if total > 0.0 { air / total } else { 1.0 },
                location,
            })
        },
    )
}

// The greater cutter swept the dilation of a square. Each earlier cut by
// the small cutter sweeps the dilation of one line. Test the forward
// semicircle against these independent analytic envelopes every 0.05 mm.
// An uncut slot measures 180°, and the 130° gate leaves margin for entry
// from the rounded boundary of the prior envelope.
fn angular_engagement() -> Expected {
    // Sample a common axial slice within 1 µm. Tilted posted coordinates
    // round nominally equal heights independently. The floor gate measures
    // the retained allowance separately.
    const AXIAL_SLICE_RESOLUTION_MM: f64 = 0.001;
    let limit = Threshold::with_spacing(130.0, 0.0);
    Expected::custom(
        "rest/max-sampled-engagement-deg",
        None,
        0.0,
        Comparison::EqualsWithin(limit),
        |_, _, sweep, frame| {
            let inverse = frame.inverse();
            let mut completed = Vec::<(Point2, Point2, f64)>::new();
            let mut value = 0.0_f64;
            let mut location = None;
            for source in &sweep.motion.origins {
                if source.kind != MoveKind::Cut || source.op_id != ROUGH {
                    continue;
                }
                let local = |p| inverse.apply_point(PointIn::new(p)).into_inner();
                let [a, b] = [local(source.from.tip), local(source.to.tip)];
                let [from, to] = [a.truncate(), b.truncate()];
                let delta = to - from;
                let Some(heading) = delta.try_normalize() else {
                    continue;
                };
                let across = heading.perp();
                let count = (delta.length() / 0.05).ceil().max(1.0) as u32;
                for i in 0..count {
                    let t = (f64::from(i) + 0.5) / f64::from(count);
                    let tip = from.lerp(to, t);
                    let height = a.z + t * (b.z - a.z);
                    let fresh = (0..72)
                        .filter(|&j| {
                            let angle = (-FRAC_PI_2) + (f64::from(j) + 0.5) * FRAC_PI_2 / 36.0;
                            let (sin, cos) = angle.sin_cos();
                            let q = tip + SMALL_FLAT_RADIUS * (cos * heading + sin * across);
                            let outside = (q.abs() - Point2::splat(FIRST_CENTRE)).max(Point2::ZERO);
                            (height + AXIAL_SLICE_RESOLUTION_MM < ALLOWANCE
                                || outside.length_squared() > FIRST_FLAT_RADIUS.powi(2))
                                && !completed.iter().any(|&(a, b, cut_height)| {
                                    if cut_height > height + AXIAL_SLICE_RESOLUTION_MM {
                                        return false;
                                    }
                                    let s = b - a;
                                    let f = ((q - a).dot(s) / s.length_squared()).clamp(0.0, 1.0);
                                    q.distance_squared(a + f * s) <= SMALL_FLAT_RADIUS.powi(2)
                                })
                        })
                        .count();
                    let angle = 2.5 * fresh as f64;
                    if angle > value {
                        value = angle;
                        let tip = source.from.tip.lerp(source.to.tip, t);
                        location = Some(Location::from_origin(source, tip));
                    }
                }
                completed.push((from, to, a.z.max(b.z)));
            }
            Ok(Measurement { value, location })
        },
    )
}

fn allowance_floor() -> Expected {
    let probe = point(2.48, 2.48, 0.0);
    Expected::custom_optional(
        "rest/retained-floor-allowance",
        Some("floor".into()),
        ALLOWANCE,
        Comparison::EqualsWithin(Threshold::with_spacing(0.01, 0.55)),
        move |_, _, sweep, frame| {
            let p = frame.apply_point(PointIn::new(probe)).into_inner();
            let n = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
            Ok(
                signed_thickness(&sweep.simulation, p, n)?.map(|value| Measurement {
                    value,
                    location: Some(Location::at(p + value * n.get()).with_operation(ROUGH)),
                }),
            )
        },
    )
    .with_missing_location(Location::at(probe).with_operation(ROUGH))
}

fn failure(gate: &str, id: &str) -> ExpectedFailure {
    ExpectedFailure {
        gate: gate.into(),
        window: LocationWindow {
            op_id: Some(id.into()),
            ..LocationWindow::default()
        },
    }
}

fn replace_last(
    name: &str,
    kind: MutationKind,
    expected: ExpectedFailure,
    replacement: impl Fn() -> Result<Operation, Error> + Send + Sync + 'static,
) -> Mutation {
    Mutation::new_in_frame(
        kind,
        name,
        vec![expected],
        move |case, frame: &Rigid<Part, Part>| {
            let slot = case
                .operations
                .last_mut()
                .ok_or_else(|| Error::Invalid("Missing rest operation".into()))?;
            *slot = replacement()?;
            for span in &mut slot.path.spans {
                if let Span::ConstantAxis { axis, moves } = span {
                    *axis = frame.apply_unit(UnitIn::new(*axis)).into_inner();
                    for movement in moves {
                        movement.curve = movement.curve.transformed(frame);
                    }
                }
            }
            Ok(())
        },
    )
}

fn missing_feed(id: &'static str) -> Mutation {
    Mutation::new(
        MutationKind::FeedMissing,
        "missing-first-cut-feed",
        vec![failure("validation", id)],
        move |case| {
            let Some(Span::ConstantAxis { moves, .. }) =
                case.operations.last().and_then(|op| op.path.spans.first())
            else {
                return Err(Error::Invalid("Missing programmed rest moves".into()));
            };
            let cut = moves
                .iter()
                .position(|movement| movement.kind == MoveKind::Cut)
                .ok_or_else(|| Error::Invalid("Missing first programmed rest cut".into()))?;
            remove_feed(case, id, 0, cut)
        },
    )
}
