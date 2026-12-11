//! Closed prismatic coupon with true rounded-rectangle and circular pocket paths.

use std::{
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, PI, TAU},
};

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, FaceId, Point3, Rigid, TriMesh, Unit3, Vec3, glam::DQuat};
use chipwise_toolpath::{
    Clearance, Feed, Move, MoveKind, MoveTag, OpId, Pose, RepositionReason, Span, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use crate::{
    Case, Error, Fixture, NamedTransform, Operation,
    gate::{Expected, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind, remove_feed},
};

use super::{MeshBuilder, line, tool};

const HALF: f64 = 6.0;
const FLOOR: f64 = -2.0;
const BOTTOM: f64 = -4.0;
const STOCK_TOP: f64 = 1.5;
const FACING_ALLOWANCE: f64 = 0.9;
const CLEAR: f64 = 3.0;
const OVERRUN: f64 = 15.5;
const RECT: f64 = -HALF;
const ROUND: f64 = HALF;
const RECT_HX: f64 = 4.8;
const RECT_HY: f64 = 4.5;
const CORNER_R: f64 = 3.5;
const ROUND_R: f64 = 4.2;
const TOOL_R: f64 = 3.0;
const TOP: u32 = 1;
const SIDES: u32 = 2;
const RECT_FLOOR: u32 = 3;
const RECT_WALLS: u32 = 4;
const ROUND_FLOOR: u32 = 5;
const ROUND_WALL: u32 = 6;
const TOOL: &str = "flat6";
const FACE_ROUGH_OP: &str = "face-prefinish";
const FACE_OP: &str = "face-top";
const RECT_OP: &str = "rect-pocket";
const ROUND_OP: &str = "round-pocket";
const CUT: Feed = Feed::PerMinute(600.0);
const ENTRY: Feed = Feed::PerMinute(240.0);
const TOLERANCE: f64 = 0.05;

pub(super) fn build() -> Result<Case, Error> {
    let (prefinish, prefinish_end) =
        facing(FACE_ROUGH_OP, FACING_ALLOWANCE, point(OVERRUN, -4.0, CLEAR))?;
    let (face, face_end) = facing(FACE_OP, 0.0, prefinish_end)?;
    let (rect, rect_end) = pocket(RECT, face_end, RECT_OP, rect_moves)?;
    let (round, _) = pocket(ROUND, rect_end, ROUND_OP, round_moves)?;
    let rigid = Rigid::from_rotation_translation(DQuat::from_rotation_x(FRAC_PI_2), Vec3::ZERO)
        .map_err(|error| Error::Invalid(error.to_string()))?;
    Ok(Case {
        id: "coupon/pocket-box/flat6".into(),
        title: "Faced block with rounded rectangular and circular pockets".into(),
        tags: ["prismatic", "flat", "pocket", "fixture"]
            .map(String::from)
            .to_vec(),
        part: block_mesh()?,
        face_sets: BTreeMap::from([
            ("top".into(), [FaceId(TOP)].into()),
            ("sides".into(), [FaceId(SIDES)].into()),
            ("rect-floor".into(), [FaceId(RECT_FLOOR)].into()),
            ("rect-walls".into(), [FaceId(RECT_WALLS)].into()),
            ("round-floor".into(), [FaceId(ROUND_FLOOR)].into()),
            ("round-wall".into(), [FaceId(ROUND_WALL)].into()),
            (
                "floor".into(),
                [FaceId(RECT_FLOOR), FaceId(ROUND_FLOOR)].into(),
            ),
            (
                "walls".into(),
                [FaceId(RECT_WALLS), FaceId(ROUND_WALL)].into(),
            ),
        ]),
        stock: StockShape::Box {
            min: [-2.0 * HALF, -HALF, BOTTOM],
            max: [2.0 * HALF, HALF, STOCK_TOP],
        },
        fixtures: vec![vise_jaw()?],
        tools: vec![tool(
            TOOL,
            1,
            ToolKind::FlatEndmill,
            2.0 * TOOL_R,
            3.0,
            7.5,
            Some((10.0, 2.0)),
        )],
        authorized_removal: BTreeMap::new(),
        operations: vec![
            // The unfinished pockets are still filled at this intermediate
            // stage. The final facing operation owns the top-face gate.
            Operation {
                path: prefinish,
                allowance_mm: FACING_ALLOWANCE,
                target_faces: Vec::new(),
            },
            operation(face, &["top"]),
            operation(rect, &["rect-floor", "rect-walls"]),
            operation(round, &["round-floor", "round-wall"]),
        ],
        tolerance_mm: TOLERANCE,
        fast_replay_spacing_mm: None,
        full_replay_spacing_mm: None,
        validation_budget: None,
        expectations: expectations(),
        cusp: Vec::new(),
        benchmark: None,
        mutations: mutations(),
        transforms: vec![NamedTransform {
            name: "side-90-x".into(),
            rigid,
        }],
    })
}

fn operation(path: Toolpath, faces: &[&str]) -> Operation {
    Operation {
        path,
        allowance_mm: 0.0,
        target_faces: faces.iter().copied().map(String::from).collect(),
    }
}

fn point(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn path(op: &str, spans: Vec<Span>) -> Toolpath {
    Toolpath {
        op: OpId(op.into()),
        tool: ToolId(TOOL.into()),
        spans,
        tolerance: Default::default(),
    }
}

fn fixed(moves: Vec<Move>) -> Span {
    Span::ConstantAxis {
        axis: Unit3::Z,
        moves,
    }
}

fn reposition(from: Point3, to: Point3, reason: RepositionReason) -> Span {
    Span::Reposition {
        from: Pose {
            tip: from,
            axis: Unit3::Z,
        },
        to: Pose {
            tip: to,
            axis: Unit3::Z,
        },
        via: Clearance::Plane {
            point: point(0.0, 0.0, CLEAR),
            normal: Unit3::Z,
        },
        reason,
    }
}

fn facing(op: &str, height: f64, from: Point3) -> Result<(Toolpath, Point3), Error> {
    let start = point(-OVERRUN, -4.0, CLEAR);
    let end = point(OVERRUN, 4.0, CLEAR);
    let mut moves = vec![line(
        start,
        point(-OVERRUN, -4.0, height),
        MoveKind::Plunge,
        ENTRY,
    )?];
    let points = [
        point(-OVERRUN, -4.0, height),
        point(OVERRUN, -4.0, height),
        point(OVERRUN, 0.0, height),
        point(-OVERRUN, 0.0, height),
        point(-OVERRUN, 4.0, height),
        point(OVERRUN, 4.0, height),
    ];
    trace(&mut moves, &points)?;
    tag(&mut moves, &[TOP]);
    moves.push(line(points[5], end, MoveKind::Retract, Feed::Rapid)?);
    let link = reposition(from, start, RepositionReason::Start);
    Ok((path(op, vec![link, fixed(moves)]), end))
}

fn pocket(
    x: f64,
    from: Point3,
    op: &str,
    cutting_moves: fn(Point3) -> Result<Vec<Move>, Error>,
) -> Result<(Toolpath, Point3), Error> {
    let start = point(x + 0.25, 0.0, CLEAR);
    let bottom = point(start.x, start.y, FLOOR);
    let entry = Curve3::helix(start, bottom, point(x, 0.0, CLEAR), Unit3::Z, 0, 1e-8)
        .map_err(|error| Error::Invalid(error.to_string()))?;
    let mut moves = vec![motion(entry, MoveKind::Ramp, ENTRY)];
    moves.extend(cutting_moves(bottom)?);
    let last = moves.last().map_or(bottom, |motion| motion.curve.end());
    let end = point(last.x, last.y, CLEAR);
    // Withdraw inside the already cleared pocket before repositioning.
    moves.push(line(last, end, MoveKind::Retract, Feed::Rapid)?);
    let link = reposition(from, start, RepositionReason::BetweenPasses);
    Ok((path(op, vec![link, fixed(moves)]), end))
}

fn motion(curve: Curve3, kind: MoveKind, feed: Feed) -> Move {
    Move {
        curve,
        kind,
        feed,
        tag: MoveTag::default(),
    }
}

fn trace(moves: &mut Vec<Move>, points: &[Point3]) -> Result<(), Error> {
    for points in points.windows(2) {
        moves.push(line(points[0], points[1], MoveKind::Cut, CUT)?);
    }
    Ok(())
}

fn tag(moves: &mut [Move], faces: &[u32]) {
    for movement in moves {
        movement.tag.source = faces.to_vec();
    }
}

fn rect_moves(from: Point3) -> Result<Vec<Move>, Error> {
    // The analytic offset curves have their centres at the four part fillet
    // centres. Only their radius changes, by the cutter radius.
    let hx = RECT_HX - CORNER_R;
    let hy = RECT_HY - CORNER_R;
    let radius = CORNER_R - TOOL_R;
    let corners = [
        (point(RECT + hx, -hy, FLOOR), Vec3::NEG_Y, Vec3::X),
        (point(RECT + hx, hy, FLOOR), Vec3::X, Vec3::Y),
        (point(RECT - hx, hy, FLOOR), Vec3::Y, Vec3::NEG_X),
        (point(RECT - hx, -hy, FLOOR), Vec3::NEG_X, Vec3::NEG_Y),
    ];
    let first = corners[0].0 + corners[0].1 * radius;
    let mut last = from;
    let mut moves = Vec::new();
    for (center, enter, exit) in corners {
        let start = center + enter * radius;
        let end = center + exit * radius;
        trace(&mut moves, &[last, start])?;
        let arc = Curve3::arc_from_center(start, end, center, Unit3::Z, 1e-8)
            .map_err(|error| Error::Invalid(error.to_string()))?;
        moves.push(motion(arc, MoveKind::Cut, CUT));
        last = end;
    }
    trace(&mut moves, &[last, first])?;
    trace(
        &mut moves,
        &[
            first,
            point(RECT + hx, -0.8, FLOOR),
            point(RECT - hx, -0.8, FLOOR),
            point(RECT - hx, 0.0, FLOOR),
            point(RECT + hx, 0.0, FLOOR),
            point(RECT + hx, 0.8, FLOOR),
            point(RECT - hx, 0.8, FLOOR),
        ],
    )?;
    tag(&mut moves, &[RECT_FLOOR, RECT_WALLS]);
    Ok(moves)
}

fn round_moves(from: Point3) -> Result<Vec<Move>, Error> {
    let center = point(ROUND, 0.0, FLOOR);
    let start = center + Vec3::X * (ROUND_R - TOOL_R);
    let arc = Curve3::arc_from_center(start, start, center, Unit3::Z, 1e-8)
        .map_err(|error| Error::Invalid(error.to_string()))?;
    let mut moves = Vec::new();
    trace(&mut moves, &[from, start])?;
    moves.push(motion(arc, MoveKind::Cut, CUT));
    trace(
        &mut moves,
        &[
            start,
            point(ROUND + 0.9, -0.6, FLOOR),
            point(ROUND - 0.9, -0.6, FLOOR),
            point(ROUND - 0.9, 0.0, FLOOR),
            point(ROUND + 0.9, 0.0, FLOOR),
            point(ROUND + 0.9, 0.6, FLOOR),
            point(ROUND - 0.9, 0.6, FLOOR),
        ],
    )?;
    tag(&mut moves, &[ROUND_FLOOR, ROUND_WALL]);
    Ok(moves)
}

fn block_mesh() -> Result<TriMesh, Error> {
    let mut mesh = MeshBuilder::default();
    add_half(&mut mesh, RECT, true, RECT_FLOOR, RECT_WALLS);
    add_half(&mut mesh, ROUND, false, ROUND_FLOOR, ROUND_WALL);
    mesh.build()
}

fn add_half(mesh: &mut MeshBuilder, center: f64, rect: bool, floor: u32, wall: u32) {
    // Use exact binary fractions on the common x=0 seam and the outer rim.
    // The two halves share every edge on the seam, with opposite winding.
    const SIDE_COUNT: usize = 32;
    const COUNT: usize = 4 * SIDE_COUNT;
    let corners = [
        Vec3::new(HALF, -HALF, 0.0),
        Vec3::new(HALF, HALF, 0.0),
        Vec3::new(-HALF, HALF, 0.0),
        Vec3::new(-HALF, -HALF, 0.0),
    ];
    let origin = point(center, 0.0, 0.0);
    let mut outer = Vec::with_capacity(COUNT);
    let mut inner = Vec::with_capacity(COUNT);
    for side in 0..4 {
        for step in 0..SIDE_COUNT {
            let fraction = step as f64 / SIDE_COUNT as f64;
            let offset = corners[side].lerp(corners[(side + 1) % 4], fraction);
            outer.push(origin + offset);
            let direction = offset.normalize();
            let radius = if rect {
                rect_wall_radius(direction)
            } else {
                ROUND_R
            };
            inner.push(origin + direction * radius);
        }
    }
    let base_center = origin + Vec3::Z * BOTTOM;
    let floor_center = origin + Vec3::Z * FLOOR;
    for i in 0..COUNT {
        let j = (i + 1) % COUNT;
        let (oa, ob) = (outer[i], outer[j]);
        let (ia, ib) = (inner[i], inner[j]);
        let (ba, bb) = (oa + Vec3::Z * BOTTOM, ob + Vec3::Z * BOTTOM);
        let (fa, fb) = (ia + Vec3::Z * FLOOR, ib + Vec3::Z * FLOOR);
        mesh.quad([oa, ob, ib, ia], TOP);
        mesh.quad([ia, ib, fb, fa], wall);
        mesh.tri([floor_center, fa, fb], floor);
        mesh.tri([base_center, bb, ba], SIDES);
        let seam = if rect { 0 } else { 2 };
        if i / SIDE_COUNT != seam {
            mesh.quad([oa, ba, bb, ob], SIDES);
        }
    }
}

fn rect_wall_radius(direction: Vec3) -> f64 {
    // Intersect the ray with the rounded rectangle's signed-distance zero.
    // At the zero at least one component lies outside the inset rectangle,
    // so only the norm of its positive exterior offset is needed.
    let (mut low, mut high) = (0.0_f64, HALF * 2.0);
    let direction = direction.abs();
    for _ in 0..48 {
        let mid = low.midpoint(high);
        let x = (direction.x * mid - (RECT_HX - CORNER_R)).max(0.0);
        let y = (direction.y * mid - (RECT_HY - CORNER_R)).max(0.0);
        if x.hypot(y) > CORNER_R {
            high = mid;
        } else {
            low = mid;
        }
    }
    low.midpoint(high)
}

fn vise_jaw() -> Result<Fixture, Error> {
    Fixture::box_from_bounds("vise-jaw", point(-2.0, 8.1, -4.0), point(2.0, 11.5, 4.0))
}

fn expectations() -> Vec<Expected> {
    let point_limit = Threshold::with_spacing(TOLERANCE, 1.0);
    let depth = -FLOOR;
    let face_area = (4.0 * HALF) * (2.0 * HALF);
    let rect_area = 4.0 * RECT_HX * RECT_HY - (4.0 - PI) * CORNER_R.powi(2);
    let round_area = PI * ROUND_R.powi(2);
    let wall_area =
        depth * (4.0 * (RECT_HX + RECT_HY - 2.0 * CORNER_R) + TAU * (CORNER_R + ROUND_R));
    // On the two horizontal grids, the step at the face height samples
    // within h/2, and the difference of two height steps within h. The
    // vertical grid integrates those heights directly. Bound the projected
    // wall error using the simulator's transverse h/sqrt(2) bound.
    let pocket_area = rect_area + round_area;
    let spacing_area =
        (face_area + 2.0 * pocket_area) / 3.0 + wall_area * std::f64::consts::FRAC_1_SQRT_2;
    let mut result = vec![Expected::removed_volume(
        "analytic/removed-volume",
        face_area * STOCK_TOP + depth * pocket_area,
        wall_area * TOLERANCE * crate::sweep::CHORD_FRACTION,
        spacing_area,
    )];
    for (name, face, probe, outward) in [
        (
            "rect-floor",
            "rect-floor",
            point(RECT, 0.0, FLOOR),
            Unit3::Z,
        ),
        (
            "round-floor",
            "round-floor",
            point(ROUND, 0.0, FLOOR),
            Unit3::Z,
        ),
        (
            "rect-wall-positive-x",
            "rect-walls",
            point(RECT + RECT_HX, 0.0, -1.0),
            Unit3::NEG_X,
        ),
        (
            "rect-wall-negative-y",
            "rect-walls",
            point(RECT, -RECT_HY, -1.0),
            Unit3::Y,
        ),
        (
            "round-wall-positive-y",
            "round-wall",
            point(ROUND, ROUND_R, -1.0),
            Unit3::NEG_Y,
        ),
        (
            "round-wall-negative-x",
            "round-wall",
            point(ROUND - ROUND_R, 0.0, -1.0),
            Unit3::X,
        ),
    ] {
        result.push(Expected::surface(
            format!("analytic/{name}"),
            face,
            probe,
            outward,
            0.0,
            point_limit,
        ));
    }
    result
}

fn mutations() -> Vec<Mutation> {
    vec![
        Mutation::new(
            MutationKind::FeedMissing,
            "missing-pocket-feed",
            vec![ExpectedFailure {
                gate: "validation".into(),
                window: LocationWindow {
                    op_id: Some(RECT_OP.into()),
                    spans: Some(1..=1),
                    items: Some(1..=1),
                    min_mm: Some(point(RECT - 1.5, -1.6, FLOOR - 0.01)),
                    max_mm: Some(point(RECT + 1.5, 0.1, FLOOR + 0.01)),
                },
            }],
            |case| remove_feed(case, RECT_OP, 1, 1),
        ),
        Mutation::new(
            MutationKind::LinkThroughStockOrFixture,
            "low-facing-link",
            vec![ExpectedFailure {
                gate: "rapid_through_stock".into(),
                window: LocationWindow {
                    op_id: Some(FACE_ROUGH_OP.into()),
                    spans: Some(0..=0),
                    items: Some(1..=1),
                    min_mm: Some(point(-12.001, -6.001, 0.49)),
                    max_mm: Some(point(12.001, 0.001, 1.501)),
                },
            }],
            |case| {
                let path = find_path(case, FACE_ROUGH_OP)?;
                let Some(span @ Span::Reposition { .. }) = path.spans.first_mut() else {
                    return Err(Error::Invalid("Facing approach is missing".into()));
                };
                let (Some(from), Some(to)) = (span.start_pose(), span.end_pose()) else {
                    return Err(Error::Invalid("Facing approach has no endpoints".into()));
                };
                let lift = from.axis.get() * (CLEAR - 0.5);
                let a = from.tip - lift;
                let b = to.tip - lift;
                *span = Span::ConstantAxis {
                    axis: from.axis,
                    moves: vec![
                        line(from.tip, a, MoveKind::Rapid, Feed::Rapid)?,
                        line(a, b, MoveKind::Rapid, Feed::Rapid)?,
                        line(b, to.tip, MoveKind::Rapid, Feed::Rapid)?,
                    ],
                };
                Ok(())
            },
        ),
        Mutation::new_in_frame(
            MutationKind::AllowanceNegated,
            "negated-facing-allowance",
            vec![ExpectedFailure {
                gate: "gouge".into(),
                window: LocationWindow {
                    op_id: Some(FACE_ROUGH_OP.into()),
                    spans: Some(1..=1),
                    items: Some(1..=5),
                    min_mm: Some(point(-12.001, -6.001, -FACING_ALLOWANCE - 0.001)),
                    max_mm: Some(point(12.001, 6.001, 0.001)),
                },
            }],
            |case, transform| {
                let replacement = facing(
                    FACE_ROUGH_OP,
                    -FACING_ALLOWANCE,
                    point(OVERRUN, -4.0, CLEAR),
                )?
                .0;
                let Some(Span::ConstantAxis {
                    moves: replacement, ..
                }) = replacement.spans.get(1)
                else {
                    return Err(Error::Invalid("Replacement facing cut is missing".into()));
                };
                let path = find_path(case, FACE_ROUGH_OP)?;
                let Some(Span::ConstantAxis { moves, .. }) = path.spans.get_mut(1) else {
                    return Err(Error::Invalid("Prefinish facing cut is missing".into()));
                };
                *moves = replacement
                    .iter()
                    .cloned()
                    .map(|mut motion| {
                        motion.curve = motion.curve.transformed(transform);
                        motion
                    })
                    .collect();
                Ok(())
            },
        ),
        Mutation::new(
            MutationKind::HolderShortened,
            "holder-too-close-to-tip",
            vec![ExpectedFailure {
                gate: "collisions".into(),
                window: LocationWindow {
                    op_id: Some(FACE_OP.into()),
                    spans: Some(1..=1),
                    items: Some(5..=5),
                    min_mm: Some(point(-2.01, 8.09, 3.1)),
                    max_mm: Some(point(2.01, 11.51, 4.01)),
                },
            }],
            |case| {
                let tool = case
                    .tools
                    .iter_mut()
                    .find(|tool| tool.id() == TOOL)
                    .ok_or_else(|| Error::Invalid("Pocket cutter is absent".into()))?;
                // A shorter exposed tool puts the modeled holder closer to the
                // tip. The same cut remains valid but the actual assembly hits.
                tool.definition.stickout = Some(3.2);
                tool.definition.gauge_length = Some(5.2);
                Ok(())
            },
        ),
    ]
}

fn find_path<'a>(case: &'a mut Case, op: &str) -> Result<&'a mut Toolpath, Error> {
    case.operations
        .iter_mut()
        .find(|operation| operation.path.op.0 == op)
        .map(|operation| &mut operation.path)
        .ok_or_else(|| Error::Invalid(format!("Pocket operation {op} is missing")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coupon_and_jaw_are_closed() {
        let case = build().expect("pocket coupon");
        assert!(case.part.is_closed());
        assert!(case.fixtures[0].mesh.is_closed());
    }
}
