//! Analytic circular patches and reference rings for constant-cusp finishing.

use std::f64::consts::{FRAC_PI_4, PI, TAU};

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Curve3, FaceId, FaceInfo, MeshBuildOptions, Point3, PointIn, SurfaceHint, TriMesh, Unit3,
    UnitIn, Vec3, glam::DQuat,
};
use chipwise_toolpath::{Feed, MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::cusp::ball_envelope_height;
use crate::gate::{Comparison, Expected, Location, Measurement, Threshold};
use crate::mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind};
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
const OP: &str = "scallop";
const TOOL: &str = "ball2";
const GOUGE_GATE: &str = "gouge/scallop";
const CREST_GATE: &str = "scallop/inter-pass-crest";
const DROPPED_RING: usize = 1;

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
/// The registry adds checks specific to the authored rings to this geometry.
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

pub(super) fn acceptance_case(surface: Surface) -> Result<Case, Error> {
    let mut case = build(surface)?;
    let ring_count = case.operations[0].path.spans.len();
    // The coarse default gouge budget exceeds the distance to the nearest
    // boundary even when the cutter penetrates this thin coupon completely.
    case.expectations.push(Expected::custom(
        GOUGE_GATE,
        None,
        0.0,
        Comparison::EqualsWithin(Threshold::with_spacing(case.tolerance_mm, 0.5)),
        |_, metrics, _, _| {
            Ok(Measurement {
                value: metrics.gouge_max_mm,
                location: metrics.gouge_location.clone(),
            })
        },
    ));
    case.expectations
        .push(crest_expectation(surface, ring_count));
    case.mutations = mutations(surface, ring_count - 1);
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
            op: OpId(OP.into()),
            tool: ToolId(TOOL.into()),
            tolerance: Default::default(),
            spans,
        },
        allowance_mm: 0.0,
        target_faces: vec![FACE.into()],
    })
}

fn crest_expectation(surface: Surface, ring_count: usize) -> Expected {
    let step = surface.reference_step();
    // Probe midway between rings and at interior rings along the meridian
    // opposite the leads. An omitted ring puts the doubled interval's crest
    // at the former contact station. The dexel pitch cannot resolve this cusp.
    let probes: Vec<_> = (1..2 * (ring_count - 1))
        .map(|i| {
            let station = surface.rim_distance() - (i + 1) as f64 * step / 2.0;
            surface.point_normal(surface.radius_at_distance(station), PI)
        })
        .collect();
    Expected::custom_optional(
        CREST_GATE,
        Some(FACE.into()),
        CUSP_MM,
        Comparison::WithinPct {
            fraction: 0.20,
            threshold: Threshold::with_spacing(0.0, 0.0),
        },
        move |_, _, sweep, frame| {
            let centers: Vec<_> = sweep
                .motion
                .origins
                .iter()
                .filter(|source| source.op_id == OP && source.kind == MoveKind::Cut)
                .map(|source| {
                    [source.from, source.to]
                        .map(|pose| pose.tip + BALL_RADIUS_MM * pose.axis.get())
                        .to_vec()
                })
                .collect();
            let mut highest: Option<Measurement> = None;
            for &(point, normal) in &probes {
                let point = frame.apply_point(PointIn::new(point)).into_inner();
                let normal = frame.apply_unit(UnitIn::new(normal)).into_inner();
                let Some(value) = ball_envelope_height(point, normal, BALL_RADIUS_MM, &centers)
                else {
                    return Ok(None);
                };
                if highest.as_ref().is_none_or(|prior| value > prior.value) {
                    highest = Some(Measurement {
                        value,
                        location: Some(Location::at(point).with_operation(OP)),
                    });
                }
            }
            Ok(highest)
        },
    )
}

fn mutations(surface: Surface, inner_ring: usize) -> Vec<Mutation> {
    // The innermost cut gouges the cap interior. On the inclined plane its
    // sweep is biased downslope by the axial shift. Allow the deepest voxel
    // to move around the ring as the replay grid changes.
    let (gouge_min, gouge_max) = match surface {
        Surface::Plane => (Point3::new(-1.0, -1.2, -1.25), Point3::new(1.0, 0.1, 0.0)),
        Surface::Sphere => (
            Point3::new(-0.85, -0.85, -0.42),
            Point3::new(0.85, 0.85, -0.08),
        ),
    };
    let radius = Mutation::new(
        MutationKind::CutterRadiusIgnored,
        "omit-ball-radius",
        vec![ExpectedFailure {
            gate: GOUGE_GATE.into(),
            window: LocationWindow {
                op_id: Some(OP.into()),
                spans: Some(inner_ring..=inner_ring),
                items: Some(1..=SIDES + 2),
                min_mm: Some(gouge_min),
                max_mm: Some(gouge_max),
            },
        }],
        move |case| {
            let Some(Span::ConstantAxis { axis, moves }) = spans(case)?.get_mut(inner_ring) else {
                return Err(Error::Invalid(
                    "Scallop radius mutation needs the inner ring".into(),
                ));
            };
            let [_, entry, cuts @ .., exit] = moves.as_mut_slice() else {
                return Err(Error::Invalid(
                    "Scallop ring needs entry and exit moves".into(),
                ));
            };
            // As when the radius is omitted from the axial height calculation,
            // lower the cut by one radius and keep the safe link endpoints.
            let offset = -BALL_RADIUS_MM * axis.get();
            entry.curve = Curve3::line(entry.curve.start(), entry.curve.end() + offset)
                .map_err(geom_error)?;
            for cut in cuts {
                cut.curve = Curve3::line(cut.curve.start() + offset, cut.curve.end() + offset)
                    .map_err(geom_error)?;
            }
            exit.curve =
                Curve3::line(exit.curve.start() + offset, exit.curve.end()).map_err(geom_error)?;
            Ok(())
        },
    );
    let station = surface.rim_distance() - (DROPPED_RING as f64 + 0.5) * surface.reference_step();
    let crest = surface
        .point_normal(surface.radius_at_distance(station), PI)
        .0;
    let pad = Vec3::splat(0.02);
    let drop_ring = Mutation::new(
        MutationKind::Other,
        "drop-middle-ring",
        vec![ExpectedFailure {
            gate: CREST_GATE.into(),
            window: LocationWindow {
                op_id: Some(OP.into()),
                min_mm: Some(crest - pad),
                max_mm: Some(crest + pad),
                ..Default::default()
            },
        }],
        |case| {
            let spans = spans(case)?;
            let Some(start) = spans.get(DROPPED_RING).and_then(Span::start_pose) else {
                return Err(Error::Invalid(
                    "Scallop drop mutation needs the middle ring".into(),
                ));
            };
            let Some(Span::ConstantAxis { moves, .. }) = spans.get_mut(DROPPED_RING + 1) else {
                return Err(Error::Invalid(
                    "Scallop drop mutation needs the following ring".into(),
                ));
            };
            let rapid = moves
                .first_mut()
                .filter(|motion| motion.kind == MoveKind::Rapid)
                .ok_or_else(|| Error::Invalid("Scallop ring needs an incoming rapid".into()))?;
            rapid.curve = Curve3::line(start.tip, rapid.curve.end()).map_err(geom_error)?;
            spans.remove(DROPPED_RING);
            Ok(())
        },
    );
    vec![radius, drop_ring]
}

fn spans(case: &mut Case) -> Result<&mut Vec<Span>, Error> {
    case.operations
        .iter_mut()
        .find(|operation| operation.path.op.0 == OP)
        .map(|operation| &mut operation.path.spans)
        .ok_or_else(|| Error::Invalid("Scallop mutation needs the reference operation".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RunOptions, Tier, run_case};

    #[test]
    fn scallop_mutations_localize_gouge_and_doubled_stepover_at_full_pitch() {
        let options = RunOptions {
            tier: Tier::Full,
            ..RunOptions::default()
        };
        for surface in [Surface::Plane, Surface::Sphere] {
            let case = acceptance_case(surface).unwrap();
            let report = run_case(&case, &options).unwrap();
            assert!(report.passed, "{}: {:?}", case.id, report.mutations);
            let dropped = report
                .mutations
                .iter()
                .find(|mutation| mutation.name == "drop-middle-ring")
                .unwrap();
            let [crest] = dropped.failed_gates.as_slice() else {
                panic!("{}: {:?}", case.id, dropped.failed_gates);
            };
            assert_eq!(crest.name, CREST_GATE);
            // The doubled stepover leaves about four times the nominal cusp.
            let error = crest.value.unwrap();
            assert!(
                (3.0 * CUSP_MM..=3.5 * CUSP_MM).contains(&error),
                "{crest:?}"
            );
        }
    }
}
