//! Closed floor coupons with independent helical and circular references.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, FaceId, Point3, Rigid, TriMesh, Unit3, glam::DQuat};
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

/// Stably ordered fixtures for horizontal finishing.
#[derive(Clone, Copy)]
pub enum Coupon {
    /// Bullnose cutter on a pocket floor bounded by two tangent fillets.
    FilletedIsland,
    /// Flat cutter on adjacent concentric floors at different depths.
    TwoLevels,
}

const FINISH: &str = "finish-floor";
const ROUGH: &str = "roughing-reference";
const STOCK: f64 = 0.40;
const BOTTOM: f64 = -2.7;
const CLEARANCE: f64 = 4.0;
const CHORD_STEPS: usize = 64;
const FLOOR_TOLERANCE: f64 = 0.035;
const FINISH_FACE: u32 = 10;
const DEEP_FACE: u32 = 11;
const RIM_FACE: u32 = 20;
const WALL_FACE: u32 = 21;
const BOTTOM_FACE: u32 = 22;

impl Coupon {
    /// Both fixtures for use by the focused verification test.
    pub const ALL: [Self; 2] = [Self::FilletedIsland, Self::TwoLevels];

    fn id(self) -> &'static str {
        match self {
            Self::FilletedIsland => "coupon/floor-filleted-island/bull2.5",
            Self::TwoLevels => "coupon/floor-two-levels/flat1.8",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::FilletedIsland => "Annular pocket with tangent floor fillets and an island",
            Self::TwoLevels => "Concentric two-level pocket with an island",
        }
    }

    fn tool(self) -> &'static str {
        match self {
            Self::FilletedIsland => "bull2.5",
            Self::TwoLevels => "flat1.8",
        }
    }

    fn radius(self) -> f64 {
        match self {
            Self::FilletedIsland => 1.25,
            Self::TwoLevels => 0.9,
        }
    }

    fn corner(self) -> f64 {
        match self {
            Self::FilletedIsland => 0.65,
            Self::TwoLevels => 0.0,
        }
    }

    fn rim(self) -> f64 {
        match self {
            Self::FilletedIsland => 7.0,
            Self::TwoLevels => 8.3,
        }
    }

    fn levels(self) -> &'static [Level] {
        match self {
            Self::FilletedIsland => &[Level {
                inner: 1.6,
                inner_open: false,
                outer: 6.2,
                height: -1.5,
                face: FINISH_FACE,
                scope: "floor",
            }],
            Self::TwoLevels => &[
                Level {
                    inner: 4.6,
                    inner_open: true,
                    outer: 7.5,
                    height: -0.85,
                    face: FINISH_FACE,
                    scope: "upper-floor",
                },
                Level {
                    inner: 1.0,
                    inner_open: false,
                    outer: 4.6,
                    height: -1.9,
                    face: DEEP_FACE,
                    scope: "lower-floor",
                },
            ],
        }
    }
}

#[derive(Clone, Copy)]
struct Level {
    inner: f64,
    inner_open: bool,
    outer: f64,
    height: f64,
    face: u32,
    scope: &'static str,
}

/// Construct a registered coupon with independently authored canonical paths.
pub fn coupon(kind: Coupon) -> Result<Case, Error> {
    let mut case = Case::from_mesh(
        kind.id(),
        kind.title(),
        mesh(kind)?,
        StockShape::Cylinder {
            start: [0.0, 0.0, BOTTOM],
            end: [0.0, 0.0, 0.0],
            radius: kind.rim(),
        },
    );
    case.tags = ["prismatic", "floor", "roughed-stock"]
        .map(str::to_owned)
        .into();
    case.tolerance_mm = FLOOR_TOLERANCE;
    for level in kind.levels() {
        case.face_sets
            .insert(level.scope.into(), [FaceId(level.face)].into());
    }
    case.face_sets
        .insert("walls".into(), [FaceId(WALL_FACE)].into());
    case.fixtures.push(Fixture::box_from_bounds(
        "soft-jaw",
        Point3::new(-2.0, kind.rim() + 0.20, BOTTOM),
        Point3::new(2.0, kind.rim() + 2.0, 0.75),
    )?);
    let tool_kind = if kind.corner() > 0.0 {
        ToolKind::BullnoseEndmill
    } else {
        ToolKind::FlatEndmill
    };
    let mut finish = tool(
        kind.tool(),
        2,
        tool_kind,
        2.0 * kind.radius(),
        3.5,
        6.5,
        Some((4.0, 2.0)),
    );
    finish.definition.geometry.corner_radius = Some(kind.corner());
    let mut rough = finish.clone();
    rough.definition.id = ROUGH.into();
    rough.definition.number = Some(1);
    rough.tool_number = 1;
    case.tools = vec![rough, finish];
    case.operations
        .push(rings(kind, kind.levels(), ROUGH, ROUGH, STOCK, 0.035)?);
    case.operations
        .push(reference_finish(kind, kind.levels(), 0.02)?);
    case.expectations = expectations(kind);
    case.mutations = mutations(kind);
    Ok(case)
}

fn spindle() -> Span {
    Span::Event(MachineEvent::Spindle {
        rpm: 8500.0,
        direction: SpindleDirection::Cw,
    })
}

fn reference_finish(kind: Coupon, levels: &[Level], radial: f64) -> Result<Operation, Error> {
    let mut operation = rings(kind, levels, FINISH, kind.tool(), 0.0, radial)?;
    operation.target_faces = kind
        .levels()
        .iter()
        .map(|level| level.scope.into())
        .collect();
    Ok(operation)
}

fn rings(
    kind: Coupon,
    levels: &[Level],
    op: &str,
    tool: &str,
    axial: f64,
    radial: f64,
) -> Result<Operation, Error> {
    let mut spans = vec![spindle()];
    let mut last = Point3::Z * CLEARANCE;
    let pose = |tip| Pose {
        tip,
        axis: Unit3::Z,
    };
    let cut = Feed::PerMinute(300.0);
    let ramp = Feed::PerMinute(120.0);
    for level in levels {
        // Keep the preparation independent of the finish pattern. Interior
        // annuli leave a uniform axial skin and approach the uncut walls from
        // a helix centred on the pocket. The inner edge of the upper floor
        // can be overrun over the lower floor.
        let lo = if level.inner_open {
            level.inner
        } else {
            level.inner + kind.radius() + radial
        };
        let hi = level.outer - kind.radius() - radial;
        let z = level.height + axial;
        let center = Point3::Z * z;
        let at = |radius: f64| center + Point3::X * radius;
        let entry_radius = lo.midpoint(hi);
        let bottom = at(entry_radius);
        let start = Point3::new(entry_radius, 0.0, CLEARANCE);
        spans.push(Span::Reposition {
            from: pose(last),
            to: pose(start),
            via: Clearance::Plane {
                point: Point3::Z * CLEARANCE,
                normal: Unit3::Z,
            },
            reason: RepositionReason::BetweenPasses,
        });
        let ramp_start = Point3::new(entry_radius, 0.0, 0.10);
        let mut moves = vec![
            line(start, ramp_start, MoveKind::Plunge, ramp)?,
            Move {
                curve: Curve3::helix(
                    ramp_start,
                    bottom,
                    Point3::Z * ramp_start.z,
                    Unit3::Z,
                    1,
                    1e-9,
                )
                .map_err(geom_error)?,
                kind: MoveKind::Ramp,
                feed: ramp,
                tag: Default::default(),
            },
        ];
        let mut cursor = bottom;
        let step = 2.0 * (kind.radius() - kind.corner()) * 0.7;
        let rings = ((hi - lo) / step).ceil() as usize;
        for i in 0..=rings {
            let radius = lo + (hi - lo) * i as f64 / rings as f64;
            let point = at(radius);
            moves.push(line(cursor, point, MoveKind::Cut, cut)?);
            moves.push(Move {
                curve: Curve3::arc_from_center(point, point, center, Unit3::Z, 1e-9)
                    .map_err(geom_error)?,
                kind: MoveKind::Cut,
                feed: cut,
                tag: Default::default(),
            });
            cursor = point;
        }
        last = Point3::new(cursor.x, cursor.y, CLEARANCE);
        moves.push(line(cursor, last, MoveKind::Retract, Feed::Rapid)?);
        spans.push(Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        });
    }
    Ok(Operation {
        path: Toolpath {
            op: OpId(op.into()),
            tool: ToolId(tool.into()),
            spans,
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: Vec::new(),
    })
}

fn mesh(kind: Coupon) -> Result<TriMesh, Error> {
    // Radial section from the top of the island to the outer rim. The face ID
    // on each station describes the preceding segment in that section.
    let mut section = vec![(0.0, 0.0, RIM_FACE)];
    match kind {
        Coupon::FilletedIsland => {
            let level = kind.levels()[0];
            let r = kind.corner();
            let z = level.height;
            section.extend([
                (level.inner, 0.0, RIM_FACE),
                (level.inner, z + r, WALL_FACE),
            ]);
            for i in 1..8 {
                let (sin, cos) = (FRAC_PI_2 * f64::from(i) / 8.0).sin_cos();
                section.push((
                    level.inner + r * (1.0 - cos),
                    z + r * (1.0 - sin),
                    WALL_FACE,
                ));
            }
            section.extend([
                (level.inner + r, z, WALL_FACE),
                (level.outer - r, z, level.face),
            ]);
            for i in 1..8 {
                let (sin, cos) = (FRAC_PI_2 * f64::from(i) / 8.0).sin_cos();
                section.push((
                    level.outer - r * (1.0 - sin),
                    z + r * (1.0 - cos),
                    WALL_FACE,
                ));
            }
            section.extend([
                (level.outer, z + r, WALL_FACE),
                (level.outer, 0.0, WALL_FACE),
            ]);
        }
        Coupon::TwoLevels => {
            let [upper, lower] = kind.levels() else {
                unreachable!()
            };
            section.extend([
                (lower.inner, 0.0, RIM_FACE),
                (lower.inner, lower.height, WALL_FACE),
                (lower.outer, lower.height, lower.face),
                (lower.outer, upper.height, WALL_FACE),
                (upper.outer, upper.height, upper.face),
                (upper.outer, 0.0, WALL_FACE),
            ]);
        }
    }
    section.extend([
        (kind.rim(), 0.0, RIM_FACE),
        (kind.rim(), BOTTOM, WALL_FACE),
        (0.0, BOTTOM, BOTTOM_FACE),
    ]);
    let mut mesh = MeshBuilder::default();
    let vertex = |r: f64, z: f64, i: usize| {
        let theta = TAU * (i % CHORD_STEPS) as f64 / CHORD_STEPS as f64;
        let (sin, cos) = theta.sin_cos();
        Point3::new(r * cos, r * sin, z)
    };
    for ring in section.windows(2) {
        let [(r0, z0, _), (r1, z1, face)] = [ring[0], ring[1]];
        for i in 0..CHORD_STEPS {
            mesh.quad(
                [
                    vertex(r0, z0, i),
                    vertex(r1, z1, i),
                    vertex(r1, z1, i + 1),
                    vertex(r0, z0, i + 1),
                ],
                face,
            );
        }
    }
    mesh.build()
}

fn mutations(kind: Coupon) -> Vec<Mutation> {
    let mutation = |name, gate: &str, apply: fn(&mut Case) -> Result<(), Error>| {
        Mutation::new(
            MutationKind::Other,
            name,
            vec![ExpectedFailure {
                gate: gate.into(),
                window: LocationWindow::default(),
            }],
            apply,
        )
    };
    match kind {
        Coupon::FilletedIsland => vec![
            mutation("ignore-corner-radius", "analytic/inner-fillet", |case| {
                // Apply to replay of the finish only, leaving its input stock
                // unchanged. A flat bottom invades the tangent fillets.
                case.tools[1].definition.kind = ToolKind::FlatEndmill;
                case.tools[1].definition.geometry.corner_radius = None;
                Ok(())
            }),
            mutation(
                "excessive-wall-offset",
                "analytic/floor-near-island",
                |case| {
                    let kind = Coupon::FilletedIsland;
                    case.operations[1] = reference_finish(kind, kind.levels(), 0.85)?;
                    Ok(())
                },
            ),
        ],
        Coupon::TwoLevels => vec![
            mutation("omit-lower-floor", "analytic/lower-floor", |case| {
                let kind = Coupon::TwoLevels;
                case.operations[1] = reference_finish(kind, &kind.levels()[..1], 0.02)?;
                Ok(())
            }),
            mutation("cut-below-floors", "analytic/upper-floor", |case| {
                let rigid = Rigid::from_rotation_translation(DQuat::IDENTITY, -Point3::Z * 0.45)
                    .map_err(geom_error)?;
                case.operations[1] = case.transformed(&rigid)?.operations.remove(1);
                Ok(())
            }),
        ],
    }
}

fn expectations(kind: Coupon) -> Vec<Expected> {
    let threshold = Threshold::with_spacing(0.035, 0.7);
    let floor = |name, scope, radius, height| {
        Expected::surface(
            name,
            scope,
            Point3::new(radius, 0.0, height),
            Unit3::Z,
            0.0,
            threshold,
        )
    };
    match kind {
        Coupon::FilletedIsland => {
            let level = kind.levels()[0];
            let at_45 = kind.corner() * (1.0 - FRAC_1_SQRT_2);
            vec![
                Expected::surface(
                    "analytic/inner-fillet",
                    "walls",
                    Point3::new(level.inner + at_45, 0.0, level.height + at_45),
                    Unit3::new(Point3::new(1.0, 0.0, 1.0)).unwrap(),
                    0.0,
                    threshold,
                ),
                floor(
                    "analytic/floor-near-island",
                    level.scope,
                    level.inner + kind.corner() + 0.3,
                    level.height,
                ),
            ]
        }
        Coupon::TwoLevels => kind
            .levels()
            .iter()
            .zip(["analytic/upper-floor", "analytic/lower-floor"])
            .map(|(level, name)| {
                floor(
                    name,
                    level.scope,
                    level.inner.midpoint(level.outer),
                    level.height,
                )
            })
            .collect(),
    }
}
