//! Fixed-axis wall coupons with independent stock preparation and reference paths.

use std::f64::consts::FRAC_1_SQRT_2;

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Curve3, FaceId, Point2, Point3, TriMesh, Unit3,
    plane2d::{Contour2, Seg2},
};
use chipwise_toolpath::{
    Clearance, Feed, MachineEvent, Move, MoveKind, OpId, Pose, RepositionReason, Span,
    SpindleDirection, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::{
    Case, Error, Fixture, Operation,
    case::geom_error,
    gate::{Expected, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
};

const ROUGH: &str = "roughing-reference";
/// Stable operation ID of the finishing path.
pub const FINISH: &str = "finish-wall";
const TOOL: &str = "flat2";
const RADIUS: f64 = 1.0;
const STOCK: f64 = 0.48;
const FLOOR_CLEARANCE: f64 = 0.04;
const REFERENCE_ALLOWANCE: f64 = 0.010;
const LEAD: f64 = 0.85;
const SAFE_Z: f64 = 3.0;
const BOTTOM: f64 = -3.6;
const POCKET_FLOOR: f64 = -2.40;
const POCKET_HALF: Point2 = Point2::new(6.0, 5.0);
const POCKET_CORNER: f64 = 2.0;
const ISLAND_RADIUS: f64 = 1.40;
const SHOULDER_HALF_Y: f64 = 4.0;
const UPPER_X: f64 = -2.0;
const LOWER_X: f64 = 1.0;
const UPPER_FLOOR: f64 = -1.25;
const LOWER_FLOOR: f64 = -2.75;
const POCKET_WALL: &str = "pocket-wall";
const ISLAND_WALL: &str = "island-wall";
const UPPER_WALL: &str = "upper-riser";
const LOWER_WALL: &str = "lower-riser";

/// Independent wall finishing coupons.
#[derive(Clone, Copy, Debug)]
pub enum Coupon {
    /// Rounded rectangular pocket with a circular island.
    PocketIsland,
    /// Open shoulder with two risers and two floor heights.
    SteppedShoulder,
    /// Rectangular pocket that retains a tool-radius fillet at each corner.
    SharpPocket,
}

/// Nominal contour and wall height band for a generated-plan acceptance test.
pub struct Wall {
    /// Contour in setup XY, oriented with free space to the left.
    pub contour: Contour2,
    /// True for an inside loop or the left side of an open contour.
    pub inside: bool,
    /// Upper end of the wall in setup Z.
    pub top: f64,
    /// Floor immediately below the wall in setup Z.
    pub floor: f64,
}

impl Coupon {
    /// Fixtures for focused verification.
    pub const ALL: [Self; 3] = [Self::PocketIsland, Self::SteppedShoulder, Self::SharpPocket];

    /// Nominal walls for requesting a generated finish plan.
    pub fn walls(self) -> Result<Vec<Wall>, Error> {
        Ok(match self {
            Self::PocketIsland => vec![
                wall(rounded_rectangle(0.0)?, true, 0.0, POCKET_FLOOR),
                wall(circle(ISLAND_RADIUS)?, false, 0.0, POCKET_FLOOR),
            ],
            Self::SteppedShoulder => vec![
                wall(shoulder(UPPER_X, 0.0)?, true, 0.0, UPPER_FLOOR),
                wall(shoulder(LOWER_X, 0.0)?, true, UPPER_FLOOR, LOWER_FLOOR),
            ],
            Self::SharpPocket => vec![wall(rectangle(0.0)?, true, 0.0, POCKET_FLOOR)],
        })
    }
}

fn wall(contour: Contour2, inside: bool, top: f64, floor: f64) -> Wall {
    Wall {
        contour,
        inside,
        top,
        floor,
    }
}

/// Build the stock, mesh, operation references, and targeted mutation gates.
pub fn coupon(kind: Coupon) -> Result<Case, Error> {
    let (id, title, mesh, half, faces): (_, _, _, _, &[_]) = match kind {
        Coupon::PocketIsland => (
            "coupon/wall-rounded-pocket-island/flat2",
            "Rounded pocket and island walls",
            pocket_mesh()?,
            POCKET_HALF + Point2::splat(2.0),
            &[POCKET_WALL, ISLAND_WALL],
        ),
        Coupon::SteppedShoulder => (
            "coupon/wall-stepped-shoulder/flat2",
            "Open stepped shoulder with two risers",
            shoulder_mesh()?,
            Point2::new(6.0, SHOULDER_HALF_Y),
            &[UPPER_WALL, LOWER_WALL],
        ),
        Coupon::SharpPocket => (
            "coupon/wall-sharp-pocket/flat2",
            "Rectangular pocket with sharp inside corners",
            sharp_pocket_mesh()?,
            POCKET_HALF + Point2::splat(2.0),
            &[POCKET_WALL],
        ),
    };
    let mut case = Case::from_mesh(
        id,
        title,
        mesh,
        StockShape::Box {
            min: [-half.x, -half.y, BOTTOM],
            max: [half.x, half.y, 0.0],
        },
    );
    case.tags = ["prismatic", "wall", "roughed-stock"]
        .map(str::to_owned)
        .into();
    case.tolerance_mm = 0.040;
    for (index, &face) in faces.iter().enumerate() {
        case.face_sets
            .insert(face.into(), [FaceId(index as u32)].into());
    }
    case.fixtures.push(Fixture::box_from_bounds(
        "side-jaw",
        Point3::new(-half.x - 2.0, -1.0, BOTTOM),
        Point3::new(-half.x - 0.25, 1.0, 0.5),
    )?);
    case.tools = vec![
        tool(
            ROUGH,
            1,
            ToolKind::FlatEndmill,
            2.0 * RADIUS,
            4.0,
            7.0,
            Some((3.5, 2.0)),
        ),
        tool(
            TOOL,
            2,
            ToolKind::FlatEndmill,
            2.0 * RADIUS,
            4.0,
            7.0,
            Some((3.5, 2.0)),
        ),
    ];
    case.operations.push(prepare(kind)?);
    case.operations
        .push(reference(kind, REFERENCE_ALLOWANCE, false)?);
    case.expectations = expectations(kind);
    case.mutations = mutations(kind);
    Ok(case)
}

fn make_contour(segments: Vec<Seg2>, closed: bool) -> Result<Contour2, Error> {
    Contour2::new(segments, closed, 1e-9).map_err(|err| Error::Invalid(err.to_string()))
}

fn rectangle_points(half: Point2) -> [Point2; 4] {
    [
        Point2::new(half.x, -half.y),
        half,
        Point2::new(-half.x, half.y),
        -half,
    ]
}

fn rectangle(inset: f64) -> Result<Contour2, Error> {
    let half = POCKET_HALF - Point2::splat(inset);
    let seam = Point2::new(0.0, -half.y);
    let points = [seam]
        .into_iter()
        .chain(rectangle_points(half))
        .chain([seam])
        .collect::<Vec<_>>();
    make_contour(
        points
            .windows(2)
            .map(|pair| Seg2::Line {
                from: pair[0],
                to: pair[1],
            })
            .collect(),
        true,
    )
}

fn rounded_rectangle(inset: f64) -> Result<Contour2, Error> {
    let reach = POCKET_HALF - Point2::splat(POCKET_CORNER);
    let radius = POCKET_CORNER - inset;
    let centers = [
        Point2::new(reach.x, -reach.y),
        reach,
        Point2::new(-reach.x, reach.y),
        -reach,
    ];
    let cardinal = [-Point2::Y, Point2::X, Point2::Y, -Point2::X];
    let mut segments = Vec::new();
    for (i, center) in centers.into_iter().enumerate() {
        let j = (i + 1) % centers.len();
        let end = center + radius * cardinal[j];
        segments.push(Seg2::Arc {
            from: center + radius * cardinal[i],
            to: end,
            center,
            ccw: true,
        });
        segments.push(Seg2::Line {
            from: end,
            to: centers[j] + radius * cardinal[j],
        });
    }
    make_contour(segments, true)
}

fn circle(radius: f64) -> Result<Contour2, Error> {
    let right = Point2::X * radius;
    make_contour(
        vec![Seg2::Arc {
            from: right,
            to: right,
            center: Point2::ZERO,
            ccw: false,
        }],
        true,
    )
}

fn shoulder(x: f64, overrun: f64) -> Result<Contour2, Error> {
    let y = SHOULDER_HALF_Y + overrun;
    make_contour(
        vec![Seg2::Line {
            from: Point2::new(x, y),
            to: Point2::new(x, -y),
        }],
        false,
    )
}

fn pocket_mesh() -> Result<TriMesh, Error> {
    let mut mesh = MeshBuilder::default();
    let perimeter = rounded_rectangle(0.0)?;
    let outline = perimeter
        .segments()
        .iter()
        .flat_map(|segment| (0..32).map(move |i| segment.point_at(f64::from(i) / 32.0)))
        .collect::<Vec<_>>();
    let extent = POCKET_HALF + Point2::splat(2.0);
    for (i, &a) in outline.iter().enumerate() {
        let j = (i + 1) % outline.len();
        let b = outline[j];
        let ia = a.normalize() * ISLAND_RADIUS;
        let ib = b.normalize() * ISLAND_RADIUS;
        let square = |ix| {
            let signs = match ix / 64 {
                0 => Point2::new(1.0, -1.0),
                1 => Point2::ONE,
                2 => Point2::new(-1.0, 1.0),
                _ => -Point2::ONE,
            };
            extent * signs
        };
        let oa = square(i);
        let ob = square(j);
        mesh.quad(
            [
                at(a, POCKET_FLOOR),
                at(a, 0.0),
                at(b, 0.0),
                at(b, POCKET_FLOOR),
            ],
            0,
        );
        mesh.quad(
            [
                at(ia, POCKET_FLOOR),
                at(ib, POCKET_FLOOR),
                at(ib, 0.0),
                at(ia, 0.0),
            ],
            1,
        );
        mesh.quad(
            [
                at(ia, POCKET_FLOOR),
                at(a, POCKET_FLOOR),
                at(b, POCKET_FLOOR),
                at(ib, POCKET_FLOOR),
            ],
            2,
        );
        mesh.tri([Point3::ZERO, at(ia, 0.0), at(ib, 0.0)], 3);
        mesh.quad([at(a, 0.0), at(oa, 0.0), at(ob, 0.0), at(b, 0.0)], 3);
        mesh.quad(
            [at(oa, BOTTOM), at(ob, BOTTOM), at(ob, 0.0), at(oa, 0.0)],
            4,
        );
        mesh.tri([Point3::Z * BOTTOM, at(ob, BOTTOM), at(oa, BOTTOM)], 5);
    }
    mesh.build()
}

fn sharp_pocket_mesh() -> Result<TriMesh, Error> {
    let mut mesh = MeshBuilder::default();
    let pocket = rectangle_points(POCKET_HALF);
    let exterior = rectangle_points(POCKET_HALF + Point2::splat(2.0));
    for i in 0..pocket.len() {
        let j = (i + 1) % pocket.len();
        let (a, b, oa, ob) = (pocket[i], pocket[j], exterior[i], exterior[j]);
        mesh.quad(
            [
                at(a, POCKET_FLOOR),
                at(a, 0.0),
                at(b, 0.0),
                at(b, POCKET_FLOOR),
            ],
            0,
        );
        mesh.tri(
            [
                Point3::Z * POCKET_FLOOR,
                at(a, POCKET_FLOOR),
                at(b, POCKET_FLOOR),
            ],
            1,
        );
        mesh.quad([at(a, 0.0), at(oa, 0.0), at(ob, 0.0), at(b, 0.0)], 2);
        mesh.quad(
            [at(oa, BOTTOM), at(ob, BOTTOM), at(ob, 0.0), at(oa, 0.0)],
            3,
        );
        mesh.tri([Point3::Z * BOTTOM, at(ob, BOTTOM), at(oa, BOTTOM)], 4);
    }
    mesh.build()
}

fn shoulder_mesh() -> Result<TriMesh, Error> {
    let section = [
        [-6.0, 0.0],
        [UPPER_X, 0.0],
        [UPPER_X, UPPER_FLOOR],
        [LOWER_X, UPPER_FLOOR],
        [LOWER_X, LOWER_FLOOR],
        [6.0, LOWER_FLOOR],
        [6.0, BOTTOM],
        [-6.0, BOTTOM],
    ];
    let near = section.map(|[x, z]| Point3::new(x, -SHOULDER_HALF_Y, z));
    let far = section.map(|[x, z]| Point3::new(x, SHOULDER_HALF_Y, z));
    let mut mesh = MeshBuilder::default();
    for (i, face) in [2, 0, 3, 1, 4, 5, 6, 7].into_iter().enumerate() {
        let j = (i + 1) % section.len();
        mesh.quad([near[i], near[j], far[j], far[i]], face);
    }
    for i in 0..section.len() - 2 {
        mesh.tri([near[7], near[i + 1], near[i]], 8);
        mesh.tri([far[7], far[i], far[i + 1]], 9);
    }
    mesh.build()
}

fn at(point: Point2, z: f64) -> Point3 {
    Point3::new(point.x, point.y, z)
}

fn operation(id: &str, tool: &str) -> Operation {
    Operation {
        path: Toolpath {
            op: OpId(id.into()),
            tool: ToolId(tool.into()),
            spans: vec![Span::Event(MachineEvent::Spindle {
                rpm: 8500.0,
                direction: SpindleDirection::Cw,
            })],
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: Vec::new(),
    }
}

fn as_moves(contour: &Contour2, z: f64) -> Result<Vec<Move>, Error> {
    contour
        .segments()
        .iter()
        .map(|segment| {
            let from = at(segment.from(), z);
            let to = at(segment.to(), z);
            let feed = Feed::PerMinute(500.0);
            match *segment {
                Seg2::Line { .. } => line(from, to, MoveKind::Cut, feed),
                Seg2::Arc { center, ccw, .. } => arc(
                    from,
                    to,
                    at(center, z),
                    if ccw { Unit3::Z } else { -Unit3::Z },
                    MoveKind::Cut,
                ),
            }
        })
        .collect()
}

fn arc(
    from: Point3,
    to: Point3,
    center: Point3,
    axis: Unit3,
    kind: MoveKind,
) -> Result<Move, Error> {
    Ok(Move {
        curve: Curve3::arc_from_center(from, to, center, axis, 1e-9).map_err(geom_error)?,
        kind,
        feed: Feed::PerMinute(500.0),
        tag: Default::default(),
    })
}

fn add_band(op: &mut Operation, mut moves: Vec<Move>) -> Result<(), Error> {
    let first = moves[0].curve.start();
    let last = moves.last().expect("authored cut").curve.end();
    let safe = |point: Point3| Point3::new(point.x, point.y, SAFE_Z);
    let pose = |tip| Pose {
        tip,
        axis: Unit3::Z,
    };
    let before = op.path.spans.iter().rev().find_map(|span| match span {
        Span::ConstantAxis { moves, .. } => moves.last().map(|motion| motion.curve.end()),
        _ => None,
    });
    op.path.spans.push(Span::Reposition {
        from: pose(before.unwrap_or(Point3::Z * SAFE_Z)),
        to: pose(safe(first)),
        via: Clearance::Plane {
            point: Point3::Z * SAFE_Z,
            normal: Unit3::Z,
        },
        reason: RepositionReason::BetweenPasses,
    });
    moves.insert(
        0,
        line(safe(first), first, MoveKind::Plunge, Feed::PerMinute(140.0))?,
    );
    moves.push(line(last, safe(last), MoveKind::Retract, Feed::Rapid)?);
    op.path.spans.push(Span::ConstantAxis {
        axis: Unit3::Z,
        moves,
    });
    Ok(())
}

fn prepare(kind: Coupon) -> Result<Operation, Error> {
    let mut operation = operation(ROUGH, ROUGH);
    match kind {
        Coupon::SharpPocket => {
            let z = POCKET_FLOOR + FLOOR_CLEARANCE / 2.0;
            let mut moves: Vec<Move> = Vec::new();
            for inset in [4.0, 3.35, 2.70, 2.05, RADIUS + 0.40] {
                let mut cuts = as_moves(&rectangle(inset)?, z)?;
                if let Some(end) = moves.last().map(|motion| motion.curve.end()) {
                    moves.push(line(
                        end,
                        cuts[0].curve.start(),
                        MoveKind::Cut,
                        Feed::PerMinute(500.0),
                    )?);
                }
                moves.append(&mut cuts);
            }
            add_band(&mut operation, moves)?;
        }
        Coupon::PocketIsland => {
            let z = POCKET_FLOOR + FLOOR_CLEARANCE / 2.0;
            let outside = rounded_rectangle(RADIUS + STOCK)?;
            let inside_radius = ISLAND_RADIUS + RADIUS + STOCK;
            let edge = outside
                .segments()
                .iter()
                .flat_map(|segment| (0..12).map(move |i| segment.point_at(f64::from(i) / 12.0)))
                .collect::<Vec<_>>();
            let mut moves = as_moves(&circle(inside_radius)?, z)?;
            let cut = Feed::PerMinute(500.0);
            let mut cursor = moves[0].curve.end();
            // Clear the annulus from the island out. The authored roughing
            // loops interpolate between an analytic island and the offset rim.
            for pass in 1..=3 {
                let path = edge
                    .iter()
                    .map(|&point| {
                        at(
                            (point.normalize() * inside_radius).lerp(point, f64::from(pass) / 4.0),
                            z,
                        )
                    })
                    .collect::<Vec<_>>();
                for point in path.iter().chain(path.first()).copied() {
                    moves.push(line(cursor, point, MoveKind::Cut, cut)?);
                    cursor = point;
                }
            }
            let edge_moves = as_moves(&outside, z)?;
            moves.push(line(
                cursor,
                edge_moves[0].curve.start(),
                MoveKind::Cut,
                cut,
            )?);
            moves.extend(edge_moves);
            add_band(&mut operation, moves)?;
        }
        Coupon::SteppedShoulder => {
            for (lo, hi, floor) in [(UPPER_X, LOWER_X, UPPER_FLOOR), (LOWER_X, 6.0, LOWER_FLOOR)] {
                let z = floor + FLOOR_CLEARANCE / 2.0;
                let start_x = lo + RADIUS + STOCK;
                let tracks = ((hi - start_x) / 0.65).ceil() as u32;
                let mut moves: Vec<Move> = Vec::new();
                for track in 0..=tracks {
                    let x = start_x + (hi - start_x) * f64::from(track) / f64::from(tracks);
                    let path = shoulder(x, 0.5)?;
                    let path = if track % 2 == 0 {
                        path
                    } else {
                        path.reversed()
                    };
                    let mut cuts = as_moves(&path, z)?;
                    if let Some(end) = moves.last().map(|motion| motion.curve.end()) {
                        moves.push(line(
                            end,
                            cuts[0].curve.start(),
                            MoveKind::Cut,
                            Feed::PerMinute(500.0),
                        )?);
                    }
                    moves.append(&mut cuts);
                }
                add_band(&mut operation, moves)?;
            }
        }
    }
    Ok(operation)
}

fn reference(kind: Coupon, allowance: f64, skip_deeper_wall: bool) -> Result<Operation, Error> {
    let mut operation = operation(FINISH, TOOL);
    let mut finish = |path: Contour2, floor: f64, left: Point2, tangent: Point2| {
        let z = floor + FLOOR_CLEARANCE;
        let mut moves = as_moves(&path, z)?;
        let first = moves[0].curve.start();
        let last = moves.last().expect("authored cut").curve.end();
        let direction = at(tangent, 0.0);
        let clear = at(left, 0.0) * LEAD;
        let center = first + clear;
        moves.insert(
            0,
            arc(
                center - direction * LEAD,
                first,
                center,
                Unit3::Z,
                MoveKind::Lead,
            )?,
        );
        let center = last + clear;
        moves.push(arc(
            last,
            center + direction * LEAD,
            center,
            Unit3::Z,
            MoveKind::Lead,
        )?);
        add_band(&mut operation, moves)
    };
    match kind {
        Coupon::SharpPocket => {
            finish(
                rectangle(RADIUS + allowance)?,
                POCKET_FLOOR,
                Point2::Y,
                Point2::X,
            )?;
            // Use separate flat-wall and corner gauges because the wall face
            // includes the designed residual fillet at its ends.
        }
        Coupon::PocketIsland => {
            finish(
                rounded_rectangle(RADIUS + allowance)?,
                POCKET_FLOOR,
                Point2::Y,
                Point2::X,
            )?;
            finish(
                circle(ISLAND_RADIUS + RADIUS + allowance)?,
                POCKET_FLOOR,
                Point2::X,
                -Point2::Y,
            )?;
            operation.target_faces = [POCKET_WALL, ISLAND_WALL].map(str::to_owned).into();
        }
        Coupon::SteppedShoulder => {
            finish(
                shoulder(UPPER_X + RADIUS + allowance, 0.25)?,
                UPPER_FLOOR,
                Point2::X,
                -Point2::Y,
            )?;
            if !skip_deeper_wall {
                finish(
                    shoulder(LOWER_X + RADIUS + allowance, 0.25)?,
                    LOWER_FLOOR,
                    Point2::X,
                    -Point2::Y,
                )?;
            }
            operation.target_faces = [UPPER_WALL, LOWER_WALL].map(str::to_owned).into();
        }
    }
    Ok(operation)
}

fn probes(kind: Coupon) -> [(&'static str, &'static str, Point3, Unit3); 2] {
    match kind {
        Coupon::SharpPocket => [
            (
                "analytic/flat-wall",
                POCKET_WALL,
                Point3::new(0.0, -POCKET_HALF.y, -1.1),
                Unit3::Y,
            ),
            (
                "analytic/sharp-corner-fillet",
                POCKET_WALL,
                at(Point2::new(POCKET_HALF.x, -POCKET_HALF.y), -1.1),
                Unit3::new(Point3::new(-1.0, 1.0, 0.0)).unwrap(),
            ),
        ],
        Coupon::PocketIsland => {
            let corner = Point2::new(1.0, -1.0) * FRAC_1_SQRT_2;
            let p = Point2::new(4.0, -3.0) + corner * POCKET_CORNER;
            [
                (
                    "analytic/pocket-corner",
                    POCKET_WALL,
                    at(p, -1.1),
                    Unit3::new(at(-corner, 0.0)).unwrap(),
                ),
                (
                    "analytic/island-wall",
                    ISLAND_WALL,
                    Point3::new(ISLAND_RADIUS, 0.0, -1.1),
                    Unit3::X,
                ),
            ]
        }
        Coupon::SteppedShoulder => [
            (
                "analytic/upper-riser",
                UPPER_WALL,
                Point3::new(UPPER_X, 0.0, -0.6),
                Unit3::X,
            ),
            (
                "analytic/lower-riser",
                LOWER_WALL,
                Point3::new(LOWER_X, 0.0, -2.1),
                Unit3::X,
            ),
        ],
    }
}

fn expectations(kind: Coupon) -> Vec<Expected> {
    probes(kind)
        .into_iter()
        .map(|(name, surface, point, normal)| {
            Expected::surface(
                name,
                surface,
                point,
                normal,
                if name == "analytic/sharp-corner-fillet" {
                    (RADIUS + REFERENCE_ALLOWANCE) * 2.0_f64.sqrt() - RADIUS
                } else {
                    0.0
                },
                Threshold::with_spacing(0.045, 0.7),
            )
        })
        .collect()
}

fn mutations(kind: Coupon) -> Vec<Mutation> {
    let failure = |index: usize| {
        let (gate, face, point, _) = probes(kind)[index];
        let scoped_gate = if index == 0 {
            "gouge".to_owned()
        } else {
            format!("leftover/{FINISH}/{face}")
        };
        vec![
            ExpectedFailure {
                gate: gate.into(),
                window: LocationWindow {
                    min_mm: Some(point - Point3::splat(0.8)),
                    max_mm: Some(point + Point3::splat(0.8)),
                    ..Default::default()
                },
            },
            ExpectedFailure {
                gate: scoped_gate,
                window: LocationWindow {
                    op_id: Some(FINISH.into()),
                    ..Default::default()
                },
            },
        ]
    };
    let oversized = Mutation::new(
        MutationKind::Other,
        "ignore-cutter-radius",
        failure(0),
        |case| {
            // Replay the planned centre path with a larger radial extent.
            // The roughing tool and the stock entering the finish stay fixed.
            case.tools[1].definition.geometry.diameter = Some(2.0 * (RADIUS + 0.52));
            Ok(())
        },
    );
    let leftover = match kind {
        Coupon::SharpPocket => Mutation::new(
            MutationKind::Other,
            "excessive-wall-allowance",
            failure(0).into_iter().take(1).collect(),
            |case| {
                case.operations[1] = reference(Coupon::SharpPocket, STOCK, false)?;
                Ok(())
            },
        ),
        Coupon::PocketIsland => Mutation::new(
            MutationKind::Other,
            "excessive-wall-allowance",
            failure(1),
            |case| {
                case.operations[1] = reference(Coupon::PocketIsland, STOCK, false)?;
                Ok(())
            },
        ),
        Coupon::SteppedShoulder => {
            Mutation::new(MutationKind::Other, "skip-lower-wall", failure(1), |case| {
                case.operations[1] = reference(Coupon::SteppedShoulder, REFERENCE_ALLOWANCE, true)?;
                Ok(())
            })
        }
    };
    vec![oversized, leftover]
}
