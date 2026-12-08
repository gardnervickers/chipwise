//! Closed swarf coupons with analytic walls and independent reference paths.

use std::{collections::BTreeMap, f64::consts::TAU};

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, FaceId, Point3, SurfaceHint, Unit3, Vec3};
use chipwise_toolpath::{
    Contact, Feed, InterpRule, MoveKind, MoveTag, OpId, PoseSample, Span, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, tool};
use crate::{
    Case, Error, Operation,
    case::geom_error,
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind, remove_feed},
};

const HALF_WIDTH: f64 = 4.0;
const BACK: f64 = -2.6;
const HEIGHT: f64 = 3.0;
const RADIUS: f64 = 3.0;
const TOOL_RADIUS: f64 = 0.75;
const STOCK: f64 = 0.24;
const TWIST: f64 = 0.05;
const WALL: u32 = 1;
const TOP: u32 = 2;
const BASE: u32 = 3;
const BACK_FACE: u32 = 4;
const RIGHT_FACE: u32 = 5;
const LEFT_FACE: u32 = 6;
const OPERATION: &str = "swarf";
const TOOL: &str = "flat1.5";
const CIRCLE_STEPS: usize = 192;

/// Conservative geometric deviation bound for the twisted reference wall.
///
/// The wall is `y = 0.05*x*(z - 3)` over `|x| <= 4` and `0 <= z <= 3`.
/// In a cutter cross-section the residual from the tangential linearization
/// is `0.05*dx*dz`. It stays below 0.012 mm at a wall station for the
/// reference cutter. The rotation away from the mid-height normal contributes
/// less than 0.006 mm.
/// The remainder covers wall facets and interpolation between stations.
pub const TWIST_MAX_ERROR_MM: f64 = 0.065;

/// A single outside plane tilted 12° from vertical on a closed solid.
pub fn tilted_plane() -> Result<Case, Error> {
    let slope = 12_f64.to_radians().tan();
    rectangular(
        "coupon/swarf-tilted-plane/flat1.5",
        "12 degree plane wall",
        0.0,
        slope,
        0.0,
    )
}

/// A closed boss with sidewalls drafted 8° and vertical end faces.
pub fn drafted_wall() -> Result<Case, Error> {
    let slope = 8_f64.to_radians().tan();
    rectangular(
        "coupon/swarf-drafted-boss/flat1.5",
        "8 degree drafted boss",
        slope,
        slope,
        0.0,
    )
}

/// An outside cylindrical wall bounded by two planar caps.
pub fn cylinder() -> Result<Case, Error> {
    circular("coupon/swarf-cylinder/flat1.5", "Cylindrical wall", 0.0)
}

/// An outside conical wall with 8° draft, bounded by two planar caps.
pub fn cone() -> Result<Case, Error> {
    circular(
        "coupon/swarf-cone/flat1.5",
        "8 degree conical wall",
        8_f64.to_radians().tan(),
    )
}

/// A closed solid with a bilinear twisted front wall and straight rulings.
pub fn twisted() -> Result<Case, Error> {
    rectangular(
        "coupon/swarf-twisted-wall/flat1.5",
        "Twisted bilinear wall",
        0.0,
        0.0,
        TWIST,
    )
}

/// Analytic upper and lower guides of the twisted wall, both directed +X.
pub fn twisted_guides() -> Result<(Curve3, Curve3), Error> {
    let line_at = |z| {
        Curve3::line(
            Point3::new(-HALF_WIDTH, -TWIST * HALF_WIDTH * (z - HEIGHT), z),
            Point3::new(HALF_WIDTH, TWIST * HALF_WIDTH * (z - HEIGHT), z),
        )
        .map_err(geom_error)
    };
    Ok((line_at(HEIGHT)?, line_at(0.0)?))
}

fn unit(v: Vec3) -> Result<Unit3, Error> {
    Unit3::new(v).ok_or_else(|| Error::Invalid("degenerate swarf coupon direction".into()))
}

fn plane(normal: Unit3, point: Point3) -> SurfaceHint {
    SurfaceHint::Plane {
        normal,
        offset_mm: normal.get().dot(point),
    }
}

fn rectangular(
    id: &str,
    title: &str,
    back_slope: f64,
    wall_slope: f64,
    twist: f64,
) -> Result<Case, Error> {
    let mut hints = BTreeMap::from([
        (FaceId(TOP), plane(Unit3::Z, Point3::Z * HEIGHT)),
        (FaceId(BASE), plane(Unit3::NEG_Z, Point3::ZERO)),
        (
            FaceId(BACK_FACE),
            plane(unit(Vec3::new(0.0, -1.0, back_slope))?, Point3::Y * BACK),
        ),
        (FaceId(RIGHT_FACE), plane(Unit3::X, Point3::X * HALF_WIDTH)),
        (
            FaceId(LEFT_FACE),
            plane(Unit3::NEG_X, Point3::X * -HALF_WIDTH),
        ),
    ]);
    if twist == 0.0 {
        hints.insert(
            FaceId(WALL),
            plane(unit(Vec3::new(0.0, 1.0, wall_slope))?, Point3::ZERO),
        );
    }
    let count = if twist == 0.0 { 1 } else { 32 };
    let layers = if twist == 0.0 { 1 } else { 12 };
    let section = |z: f64| {
        let front = (0..=count).map(|i| {
            let x = HALF_WIDTH * (1.0 - 2.0 * i as f64 / count as f64);
            Point3::new(x, twist * x * (z - HEIGHT) - wall_slope * z, z)
        });
        [
            Point3::new(-HALF_WIDTH, BACK + back_slope * z, z),
            Point3::new(HALF_WIDTH, BACK + back_slope * z, z),
        ]
        .into_iter()
        .chain(front)
        .collect::<Vec<_>>()
    };
    let face_at = |side| match side {
        0 => BACK_FACE,
        1 => RIGHT_FACE,
        side if side == count + 2 => LEFT_FACE,
        _ => WALL,
    };
    let stock_margin = if twist == 0.0 { STOCK } else { 0.15 };
    let stock = StockShape::Box {
        min: [-HALF_WIDTH, BACK, 0.0],
        max: [
            HALF_WIDTH,
            stock_margin + twist * HALF_WIDTH * HEIGHT,
            HEIGHT,
        ],
    };
    let mesh = mesh(layers, section, face_at).build_with_hints(hints)?;
    let mut case = make_case(
        id,
        title,
        mesh,
        stock,
        [TOP, BASE, BACK_FACE, RIGHT_FACE, LEFT_FACE],
    );
    if twist != 0.0 {
        case.tolerance_mm = TWIST_MAX_ERROR_MM;
    }
    let extension = HALF_WIDTH + TOOL_RADIUS;
    case.operations.push(reference(64, |u| {
        let x = (2.0 * u - 1.0) * extension;
        let axis = unit(Vec3::new(0.0, twist * x - wall_slope, 1.0))?;
        let normal = unit(Vec3::new(twist * HEIGHT / 2.0, 1.0, wall_slope - twist * x))?;
        Ok((Point3::new(x, -twist * x * HEIGHT, 0.0), axis, normal))
    })?);
    Ok(case)
}

fn circular(id: &str, title: &str, slope: f64) -> Result<Case, Error> {
    let radial = |u: f64| {
        let (sin, cos) = (TAU * u).sin_cos();
        Vec3::new(cos, sin, 0.0)
    };
    let section = |z| {
        (0..CIRCLE_STEPS)
            .map(|i| radial(i as f64 / CIRCLE_STEPS as f64) * (RADIUS - slope * z) + Vec3::Z * z)
            .collect::<Vec<_>>()
    };
    let hint = if slope == 0.0 {
        SurfaceHint::Cylinder {
            axis_point: Point3::ZERO,
            axis: Unit3::Z,
            radius_mm: RADIUS,
        }
    } else {
        SurfaceHint::Cone {
            apex: Point3::Z * (RADIUS / slope),
            axis: Unit3::NEG_Z,
            half_angle: slope.atan(),
        }
    };
    let hints = BTreeMap::from([
        (FaceId(WALL), hint),
        (FaceId(TOP), plane(Unit3::Z, Point3::Z * HEIGHT)),
        (FaceId(BASE), plane(Unit3::NEG_Z, Point3::ZERO)),
    ]);
    let stock = StockShape::Cylinder {
        start: [0.0, 0.0, 0.0],
        end: [0.0, 0.0, HEIGHT],
        radius: RADIUS + STOCK,
    };
    let mesh = mesh(1, section, |_| WALL).build_with_hints(hints)?;
    let mut case = make_case(id, title, mesh, stock, [TOP, BASE]);
    case.operations.push(reference(CIRCLE_STEPS, |u| {
        let r = radial(u);
        Ok((
            r * RADIUS,
            unit(Vec3::Z - r * slope)?,
            unit(r + Vec3::Z * slope)?,
        ))
    })?);
    Ok(case)
}

fn mesh(
    layers: usize,
    section: impl Fn(f64) -> Vec<Point3>,
    face_at: impl Fn(usize) -> u32,
) -> MeshBuilder {
    let mut mesh = MeshBuilder::default();
    let mut lower = section(0.0);
    cap(&mut mesh, &lower, BASE);
    for i in 1..=layers {
        let upper = section(HEIGHT * i as f64 / layers as f64);
        for (k, &point) in lower.iter().enumerate() {
            let next = (k + 1) % lower.len();
            mesh.quad([point, lower[next], upper[next], upper[k]], face_at(k));
        }
        lower = upper;
    }
    cap(&mut mesh, &lower, TOP);
    mesh
}

fn cap(mesh: &mut MeshBuilder, perimeter: &[Point3], face: u32) {
    let center = perimeter.iter().copied().sum::<Vec3>() / perimeter.len() as f64;
    for (i, &start) in perimeter.iter().enumerate() {
        let end = perimeter[(i + 1) % perimeter.len()];
        let (start, end) = if face == TOP {
            (start, end)
        } else {
            (end, start)
        };
        mesh.tri([center, start, end], face);
    }
}

fn make_case(
    id: &str,
    title: &str,
    mesh: chipwise_geom::TriMesh,
    stock: StockShape,
    neighbours: impl IntoIterator<Item = u32>,
) -> Case {
    let mut case = Case::from_mesh(id, title, mesh, stock);
    case.tags = ["5-axis", "swarf", "flat"].map(str::to_owned).into();
    case.tolerance_mm = 0.055;
    case.face_sets.insert("wall".into(), [FaceId(WALL)].into());
    case.face_sets.insert(
        "neighbours".into(),
        neighbours.into_iter().map(FaceId).collect(),
    );
    case.tools.push(tool(
        TOOL,
        1,
        ToolKind::FlatEndmill,
        2.0 * TOOL_RADIUS,
        4.0,
        6.0,
        None,
    ));
    case.mutations = vec![
        shifted(
            "outward-normal-reversed",
            -2.0 * TOOL_RADIUS,
            "gouge".into(),
        ),
        Mutation::new(
            MutationKind::FeedMissing,
            "first-cut-feed-missing",
            vec![ExpectedFailure {
                gate: "validation".into(),
                window: LocationWindow {
                    op_id: Some(OPERATION.into()),
                    spans: Some(1..=1),
                    items: Some(1..=1),
                    ..LocationWindow::default()
                },
            }],
            |case| remove_feed(case, OPERATION, 1, 1),
        ),
    ];
    case
}

fn reference(
    count: usize,
    ruling: impl Fn(f64) -> Result<(Point3, Unit3, Unit3), Error>,
) -> Result<Operation, Error> {
    let samples = (0..=count)
        .map(|i| {
            let (point, axis, normal) = ruling(i as f64 / count as f64)?;
            Ok(PoseSample {
                // This independent reference can overrun the open bottom
                // slightly to sweep the stock below the inclined end disk.
                tip: point + normal.get() * (TOOL_RADIUS + 0.004) - axis.get() * 0.08,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(240.0),
                contact: Some(Contact { point, normal }),
                tag: MoveTag {
                    pass: Some(0),
                    source: vec![WALL],
                    ..MoveTag::default()
                },
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let lead = |pose: &PoseSample, lift| PoseSample {
        tip: pose.tip + pose.axis.get() * lift,
        kind: MoveKind::Lead,
        ..pose.clone()
    };
    let entry = vec![lead(&samples[0], HEIGHT + 1.0), lead(&samples[0], 0.0)];
    let end = &samples[count];
    let exit = vec![lead(end, 0.0), lead(end, HEIGHT + 1.0)];
    let spans = [entry, samples, exit]
        .map(|samples| Span::Simultaneous {
            samples,
            rule: InterpRule::TipLinearAxisSlerp,
        })
        .into();
    Ok(Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(TOOL.into()),
            tolerance: Default::default(),
            spans,
        },
        allowance_mm: 0.0,
        target_faces: vec!["wall".into()],
    })
}

fn shifted(name: &str, offset: f64, gate: String) -> Mutation {
    Mutation::new(
        MutationKind::Other,
        name,
        vec![ExpectedFailure {
            gate,
            window: LocationWindow {
                op_id: Some(OPERATION.into()),
                ..LocationWindow::default()
            },
        }],
        move |case| {
            let operation = case
                .operations
                .iter_mut()
                .find(|operation| operation.path.op.0 == OPERATION)
                .ok_or_else(|| Error::Invalid("swarf mutation needs the reference path".into()))?;
            for span in &mut operation.path.spans {
                if let Span::Simultaneous { samples, .. } = span {
                    for sample in samples {
                        if let Some(contact) = &sample.contact {
                            sample.tip += contact.normal.get() * offset;
                        }
                    }
                }
            }
            Ok(())
        },
    )
}
