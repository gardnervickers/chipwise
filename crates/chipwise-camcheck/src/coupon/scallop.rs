//! Analytic circular patches and reference rings for constant-cusp finishing.

use std::f64::consts::{FRAC_PI_4, TAU};

use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3, Vec3, glam::DQuat,
};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{Feed, MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::{Case, Error, Operation, case::geom_error};

/// Requested inter-pass crest height in millimetres.
pub const CUSP_MM: f64 = 0.025;
/// Radius of the ball cutter in millimetres.
pub const BALL_RADIUS_MM: f64 = 1.0;
/// Radius of the circular work patch in its own plane.
pub const RIM_MM: f64 = 1.48;
/// Scope covering the whole machinable patch.
pub const FACE: &str = "working-surface";

const SPHERE_RADIUS_MM: f64 = 3.0;
const BASE_MM: f64 = -0.48;
const SIDES: usize = 120;
const MESH_RINGS: usize = 24;
const TOOL: &str = "ball2";

/// Analytic controls for scallop finishing.
#[derive(Clone, Copy)]
pub enum Surface {
    /// Flat disk inclined at 45 degrees to the spindle axis.
    Plane,
    /// Convex spherical disk.
    Sphere,
}

impl Surface {
    /// Stable Camcheck and Lab case identifier.
    pub fn id(self) -> &'static str {
        match self {
            Self::Plane => "coupon/scallop-plane/ball2",
            Self::Sphere => "coupon/scallop-sphere/ball2",
        }
    }

    fn rotation(self) -> DQuat {
        match self {
            Self::Plane => DQuat::from_rotation_x(FRAC_PI_4),
            Self::Sphere => DQuat::IDENTITY,
        }
    }

    /// Point and unit outward normal at a radius and azimuth in part coordinates.
    pub fn point_normal(self, radius: f64, angle: f64) -> (Point3, Unit3) {
        let (sin, cos) = angle.sin_cos();
        let z = match self {
            Self::Plane => 0.0,
            Self::Sphere => (SPHERE_RADIUS_MM.powi(2) - radius.powi(2)).sqrt() - SPHERE_RADIUS_MM,
        };
        let point = self.rotation() * Point3::new(radius * cos, radius * sin, z);
        let normal = match self {
            Self::Plane => self.rotation() * Vec3::Z,
            Self::Sphere => (point + SPHERE_RADIUS_MM * Vec3::Z) / SPHERE_RADIUS_MM,
        };
        (point, Unit3::new(normal).unwrap())
    }

    /// Radius in the plane of the disk at a given intrinsic meridian length.
    pub fn radius_at_distance(self, distance: f64) -> f64 {
        match self {
            Self::Plane => distance,
            Self::Sphere => SPHERE_RADIUS_MM * (distance / SPHERE_RADIUS_MM).sin(),
        }
    }

    /// Intrinsic center-to-rim distance in millimetres.
    pub fn rim_distance(self) -> f64 {
        match self {
            Self::Plane => RIM_MM,
            Self::Sphere => SPHERE_RADIUS_MM * (RIM_MM / SPHERE_RADIUS_MM).asin(),
        }
    }

    fn hint(self) -> SurfaceHint {
        match self {
            Self::Plane => SurfaceHint::Plane {
                normal: self.point_normal(0.0, 0.0).1,
                offset_mm: 0.0,
            },
            Self::Sphere => SurfaceHint::Sphere {
                center: -SPHERE_RADIUS_MM * Vec3::Z,
                radius_mm: SPHERE_RADIUS_MM,
            },
        }
    }

    // Exact contact geometry for the analytic reference rings. The normal
    // through an inter-pass crest meets the balls at their common boundary.
    fn reference_step(self) -> f64 {
        match self {
            Self::Plane => 2.0 * (CUSP_MM * (2.0 * BALL_RADIUS_MM - CUSP_MM)).sqrt(),
            Self::Sphere => {
                let center = SPHERE_RADIUS_MM + BALL_RADIUS_MM;
                let crest = SPHERE_RADIUS_MM + CUSP_MM;
                let cosine = (crest.powi(2) + center.powi(2) - BALL_RADIUS_MM.powi(2))
                    / (2.0 * crest * center);
                2.0 * SPHERE_RADIUS_MM * cosine.acos()
            }
        }
    }
}

/// Build a closed coupon with analytic CAD hints and independent reference cuts.
pub fn build(surface: Surface) -> Result<Case, Error> {
    let angle = |index: usize| TAU * (index % SIDES) as f64 / SIDES as f64;
    let top = |ring: usize, i| {
        surface
            .point_normal(RIM_MM * ring as f64 / MESH_RINGS as f64, angle(i))
            .0
    };
    let bottom = |i| {
        let (sin, cos) = angle(i).sin_cos();
        surface.rotation() * Point3::new(RIM_MM * cos, RIM_MM * sin, BASE_MM)
    };
    let base = surface.rotation() * (BASE_MM * Vec3::Z);
    let mut mesh = MeshBuilder::default();
    for i in 0..SIDES {
        let j = i + 1;
        mesh.tri([Point3::ZERO, top(1, i), top(1, j)], 1);
        for ring in 1..MESH_RINGS {
            mesh.quad(
                [
                    top(ring, i),
                    top(ring + 1, i),
                    top(ring + 1, j),
                    top(ring, j),
                ],
                1,
            );
        }
        mesh.quad(
            [bottom(i), bottom(j), top(MESH_RINGS, j), top(MESH_RINGS, i)],
            2,
        );
        mesh.tri([base, bottom(j), bottom(i)], 3);
    }
    let mesh = mesh.build()?;
    let part = TriMesh::new(
        mesh.vertices().to_vec(),
        mesh.triangles().to_vec(),
        mesh.face_of().to_vec(),
        [surface.hint(), SurfaceHint::Freeform, SurfaceHint::Freeform]
            .into_iter()
            .enumerate()
            .map(|(i, hint)| FaceInfo {
                id: FaceId(i as u32 + 1),
                hint,
            })
            .collect(),
        MeshBuildOptions::default(),
    )
    .map_err(geom_error)?;
    let title = match surface {
        Surface::Plane => "Scallop finishing on a 45-degree plane",
        Surface::Sphere => "Scallop finishing on a sphere cap",
    };
    let mut case = Case::from_mesh(
        surface.id(),
        title,
        part,
        StockShape::Cylinder {
            start: base.to_array(),
            end: (surface.rotation() * (0.08 * Vec3::Z)).to_array(),
            radius: RIM_MM,
        },
    );
    case.tags = ["3d", "scallop", "ball"].map(str::to_owned).into();
    case.tolerance_mm = 0.035;
    case.face_sets.insert(FACE.into(), [FaceId(1)].into());
    case.tools.push(tool(
        TOOL,
        1,
        ToolKind::BallEndmill,
        2.0 * BALL_RADIUS_MM,
        2.4,
        3.4,
        None,
    ));
    case.operations.push(reference(surface)?);
    Ok(case)
}

fn reference(surface: Surface) -> Result<Operation, Error> {
    let feed = Feed::PerMinute(180.0);
    let step = surface.reference_step();
    let mut spans = Vec::new();
    let mut prior_safe = None;
    for id in 0.. {
        let station = surface.rim_distance() - (f64::from(id) + 0.5) * step;
        if station <= 0.0 {
            break;
        }
        let radius = surface.radius_at_distance(station);
        let tip = |i: usize| {
            let (surface, normal) = surface.point_normal(radius, TAU * i as f64 / SIDES as f64);
            surface + (BALL_RADIUS_MM + 0.001) * normal.get() - BALL_RADIUS_MM * Vec3::Z
        };
        let start = tip(0);
        let safe = Point3::new(start.x, start.y, 2.0);
        let mut moves = Vec::new();
        if let Some(prior) = prior_safe {
            moves.push(line(prior, safe, MoveKind::Rapid, Feed::Rapid)?);
        }
        moves.push(line(safe, start, MoveKind::Lead, feed)?);
        for i in 0..SIDES {
            let end = if i + 1 == SIDES { start } else { tip(i + 1) };
            let mut cut = line(tip(i), end, MoveKind::Cut, feed)?;
            cut.tag.pass = Some(id);
            cut.tag.source = vec![1];
            moves.push(cut);
        }
        moves.push(line(start, safe, MoveKind::Lead, feed)?);
        spans.push(Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        });
        prior_safe = Some(safe);
    }
    Ok(Operation {
        path: Toolpath {
            op: OpId("scallop".into()),
            tool: ToolId(TOOL.into()),
            tolerance: Default::default(),
            spans,
        },
        allowance_mm: 0.0,
        target_faces: vec![FACE.into()],
    })
}
