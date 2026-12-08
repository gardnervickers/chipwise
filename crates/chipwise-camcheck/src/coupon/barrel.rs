//! Analytic coupons for validating the local barrel scallop model against stock.

use std::collections::BTreeMap;

use chipwise_camcore::axis::{CurvatureMatched, LeadLean};
use chipwise_cutter::Cutter;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    FaceId, Point3, PointIn, SurfaceCurvature, SurfaceHint, Unit3, UnitIn, Vec3, VecIn,
};
use chipwise_toolpath::{
    Contact, Feed, InterpRule, MoveKind, MoveTag, OpId, PoseSample, Span, ToolId, Toolpath,
};

use super::{MeshBuilder, taper_barrel};
use crate::{
    Case, Error, Operation,
    cusp::normal_height,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
};

/// Requested crest height in millimetres on each coupon.
pub const CUSP_MM: f64 = 0.040;
/// Fine stock pitch needed to resolve the requested crest.
pub const SPACING_MM: f64 = 0.020;
/// Name of the operation shared by the coupon gates.
pub const OPERATION: &str = "barrel-finish";
const FACE: &str = "working-surface";
const TOOL: &str = "taper-barrel";
const CREST_GATE: &str = "barrel/inter-pass-crest";
const GOUGE_GATE: &str = "barrel/gouge";
const CONTACT_FRACTION: f64 = 0.50;
const BARREL_RADIUS_MM: f64 = 20.0;
const CYLINDER_RADIUS_MM: f64 = 50.0;
const SPHERE_RADIUS_MM: f64 = 60.0;
const HALF_LENGTH: f64 = 1.0;
const BASE_Z: f64 = -0.4;

/// Signed-curvature specimens, each checked against its independent solid mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// Flat coupon.
    Plane,
    /// Concave cylindrical coupon with axial passes.
    Cylinder,
    /// Convex doubly curved spherical coupon.
    Sphere,
}

impl Surface {
    /// Stable Camcheck case identifier.
    pub fn id(self) -> &'static str {
        match self {
            Self::Plane => "coupon/barrel-plane/taper-barrel",
            Self::Cylinder => "coupon/barrel-cylinder/taper-barrel",
            Self::Sphere => "coupon/barrel-sphere/taper-barrel",
        }
    }

    fn sample(self, x: f64, y: f64) -> (Point3, Unit3) {
        let sagitta = |radius: f64, r2: f64| r2 / (radius + (radius * radius - r2).sqrt());
        let (z, n) = match self {
            Self::Plane => (0.0, Unit3::Z),
            Self::Cylinder => {
                let z = sagitta(CYLINDER_RADIUS_MM, x * x);
                let n = Vec3::new(-x, 0.0, CYLINDER_RADIUS_MM - z);
                (z, Unit3::new(n).unwrap_or(Unit3::Z))
            }
            Self::Sphere => {
                let z = -sagitta(SPHERE_RADIUS_MM, x * x + y * y);
                let n = Vec3::new(x, y, SPHERE_RADIUS_MM + z);
                (z, Unit3::new(n).unwrap_or(Unit3::Z))
            }
        };
        (Point3::new(x, y, z), n)
    }

    fn hint(self) -> SurfaceHint {
        match self {
            Self::Plane => SurfaceHint::Plane {
                normal: Unit3::Z,
                offset_mm: 0.0,
            },
            Self::Cylinder => SurfaceHint::Cylinder {
                axis: Unit3::Y,
                axis_point: CYLINDER_RADIUS_MM * Vec3::Z,
                radius_mm: CYLINDER_RADIUS_MM,
            },
            Self::Sphere => SurfaceHint::Sphere {
                center: -SPHERE_RADIUS_MM * Vec3::Z,
                radius_mm: SPHERE_RADIUS_MM,
            },
        }
    }

    fn ball_stepover(self) -> f64 {
        const BALL_RADIUS: f64 = super::blade::BALL_RADIUS_MM;
        let (radius, sign) = match self {
            Self::Plane => return 2.0 * (CUSP_MM * (2.0 * BALL_RADIUS - CUSP_MM)).sqrt(),
            Self::Cylinder => (CYLINDER_RADIUS_MM, -1.0),
            Self::Sphere => (SPHERE_RADIUS_MM, 1.0),
        };
        let center = radius + sign * BALL_RADIUS;
        let crest = radius + sign * CUSP_MM;
        // Law of cosines expressed as sin² of the half angle, so the small
        // height survives cancellation for a nearly planar workpiece.
        let half = (CUSP_MM * (2.0 * BALL_RADIUS - CUSP_MM) / (4.0 * center * crest)).sqrt();
        2.0 * radius * (2.0 * half.asin()).sin()
    }
}

/// Companion ball and barrel stepovers for the same cusp target, in millimetres.
#[derive(Debug, Clone, Copy)]
pub struct Stepovers {
    /// Barrel stepover from the curvature-matched pose.
    pub barrel_mm: f64,
    /// Ball4 stepover from the exact cross-section circles at the same height.
    pub ball_mm: f64,
}

/// Construct a closed coupon, curvature-matched path, and stock oracle probes.
pub fn build(surface: Surface) -> Result<(Case, Stepovers), Error> {
    let tool = taper_barrel(TOOL, 3.4, BARREL_RADIUS_MM, 6.0, 5.8);
    let cutter = Cutter::from_tool(&tool.definition)
        .map_err(|error| Error::Invalid(format!("{}: {error}", surface.id())))?
        .cutter;
    let policy = policy(CONTACT_FRACTION)?;
    let center = curvature(surface, Point3::ZERO, Unit3::Z, false)?;
    let matching = policy
        .sample(&cutter, center, Unit3::Y, None)
        .map_err(policy_error)?;
    let step = matching.stepover_mm(CUSP_MM).map_err(policy_error)?;
    let half_x = step + 0.15;
    let part = mesh(surface, half_x)?;
    let top = part.bounds().max.z + 0.10;
    let mut case = Case::from_mesh(
        surface.id(),
        "Curvature-matched barrel scallop coupon",
        part,
        StockShape::Box {
            min: [-half_x, -HALF_LENGTH, BASE_Z],
            max: [half_x, HALF_LENGTH, top],
        },
    );
    case.tolerance_mm = 0.035;
    case.fast_replay_spacing_mm = Some(SPACING_MM);
    case.full_replay_spacing_mm = Some(SPACING_MM);
    case.face_sets.insert(FACE.into(), [FaceId(1)].into());
    case.tags = ["barrel", "5-axis", "scallop"].map(String::from).into();
    case.tools.push(tool);
    case.operations
        .push(operation(surface, &cutter, &policy, step, false, false)?);
    case.expectations = expectations(surface, step);
    case.mutations = mutations(surface, step);
    Ok((
        case,
        Stepovers {
            barrel_mm: step,
            ball_mm: surface.ball_stepover(),
        },
    ))
}

fn policy(fraction: f64) -> Result<CurvatureMatched, Error> {
    CurvatureMatched::new(
        fraction,
        LeadLean {
            lead: 0.0,
            lean: 0.0,
        },
    )
    .map_err(policy_error)
}

fn policy_error(error: chipwise_camcore::axis::AxisPolicyError) -> Error {
    Error::Invalid(format!("{OPERATION}: {error}"))
}

fn curvature(
    surface: Surface,
    point: Point3,
    normal: Unit3,
    flat: bool,
) -> Result<SurfaceCurvature, Error> {
    let hint = if flat {
        SurfaceHint::Plane {
            normal,
            offset_mm: normal.get().dot(point),
        }
    } else {
        surface.hint()
    };
    SurfaceCurvature::analytic(hint, point, normal).ok_or_else(|| {
        Error::Invalid(format!(
            "{} curvature unavailable at {point:?}",
            surface.id()
        ))
    })
}

fn mesh(surface: Surface, half_x: f64) -> Result<chipwise_geom::TriMesh, Error> {
    const X_STEPS: usize = 32;
    const Y_STEPS: usize = 12;
    let vertex = |x: usize, y: usize| {
        let x = -half_x + 2.0 * half_x * x as f64 / X_STEPS as f64;
        let y = -HALF_LENGTH + 2.0 * HALF_LENGTH * y as f64 / Y_STEPS as f64;
        surface.sample(x, y).0
    };
    let base = |p: Point3| p.with_z(BASE_Z);
    let mut mesh = MeshBuilder::default();
    for i in 0..X_STEPS {
        for j in 0..Y_STEPS {
            let p = [
                vertex(i, j),
                vertex(i + 1, j),
                vertex(i + 1, j + 1),
                vertex(i, j + 1),
            ];
            mesh.quad(p, 1);
            mesh.quad([p[0], p[3], p[2], p[1]].map(base), 3);
        }
        for (a, b) in [
            (vertex(i, 0), vertex(i + 1, 0)),
            (vertex(i + 1, Y_STEPS), vertex(i, Y_STEPS)),
        ] {
            mesh.quad([b, a, base(a), base(b)], 2);
        }
    }
    for i in 0..Y_STEPS {
        for (a, b) in [
            (vertex(X_STEPS, i), vertex(X_STEPS, i + 1)),
            (vertex(0, i + 1), vertex(0, i)),
        ] {
            mesh.quad([b, a, base(a), base(b)], 2);
        }
    }
    mesh.build_with_hints(BTreeMap::from([(FaceId(1), surface.hint())]))
}

fn operation(
    surface: Surface,
    cutter: &Cutter,
    policy: &CurvatureMatched,
    step: f64,
    wrong_direction: bool,
    flat: bool,
) -> Result<Operation, Error> {
    let feed = if wrong_direction { Unit3::X } else { Unit3::Y };
    let mut spans = Vec::new();
    let mut prior_safe: Option<PoseSample> = None;
    for pass in 0..3 {
        let x = step * f64::from(pass - 1);
        let mut samples = Vec::new();
        // Extend both ends past the stock. This also covers the center of the
        // cross section when the spindle is steered into the pass direction.
        for i in 0..=24 {
            let y = -4.0 + 8.0 * f64::from(i) / 24.0;
            let (point, normal) = surface.sample(x, y);
            let matching = policy
                .sample(cutter, curvature(surface, point, normal, flat)?, feed, None)
                .map_err(|error| {
                    Error::Invalid(format!("{} pass {pass}, point {i}: {error}", surface.id()))
                })?;
            samples.push(PoseSample {
                tip: matching.tip(point + 0.002 * normal.get()),
                axis: matching.axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(200.0),
                contact: Some(Contact { point, normal }),
                tag: MoveTag {
                    pass: Some(pass as u32),
                    source: vec![1],
                    ..Default::default()
                },
            });
        }
        if pass % 2 != 0 {
            samples.reverse();
        }
        let lead = |sample: &PoseSample| PoseSample {
            kind: MoveKind::Lead,
            ..sample.clone()
        };
        let clear = |sample: &PoseSample| PoseSample {
            tip: sample.tip + 3.0 * Vec3::Z,
            contact: None,
            tag: MoveTag::default(),
            ..sample.clone()
        };
        let first = lead(&samples[0]);
        let last = lead(&samples[24]);
        let entry = clear(&first);
        let exit = clear(&last);
        let rapid = |pose: &PoseSample| PoseSample {
            kind: MoveKind::Rapid,
            feed: Feed::Rapid,
            ..pose.clone()
        };
        if let Some(prior) = prior_safe {
            spans.push(span(vec![rapid(&prior), rapid(&entry)]));
        }
        spans.push(span(vec![entry, first]));
        spans.push(span(samples));
        spans.push(span(vec![last, exit.clone()]));
        prior_safe = Some(exit);
    }
    Ok(Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(TOOL.into()),
            spans,
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: vec![FACE.into()],
    })
}

fn span(samples: Vec<PoseSample>) -> Span {
    Span::Simultaneous {
        samples,
        rule: InterpRule::TipLinearAxisSlerp,
    }
}

fn expectations(surface: Surface, step: f64) -> Vec<Expected> {
    let crest = Expected::custom(
        CREST_GATE,
        Some(FACE.into()),
        CUSP_MM,
        Comparison::WithinPct {
            fraction: 0.20,
            threshold: Threshold::with_spacing(0.0, 0.60),
        },
        move |_, _, sweep, frame| {
            let mut highest = Measurement {
                value: -0.30,
                location: None,
            };
            for y in [-0.5, 0.0, 0.5] {
                for i in -12..=12 {
                    let (point, normal) = surface.sample(step * f64::from(i) / 12.0, y);
                    let point = frame.apply_point(PointIn::new(point)).into_inner();
                    let normal = frame.apply_unit(UnitIn::new(normal)).into_inner();
                    let height = normal_height(&sweep.simulation, point, normal, 0.30)?;
                    if height > highest.value {
                        highest = Measurement {
                            value: height,
                            location: Some(Location::at(point).with_operation(OPERATION)),
                        };
                    }
                }
            }
            Ok(highest)
        },
    );
    let gouge = Expected::custom(
        GOUGE_GATE,
        Some(FACE.into()),
        0.0,
        Comparison::EqualsWithin(Threshold::with_spacing(0.0, 0.65)),
        |_, metrics, _, _| {
            Ok(Measurement {
                value: metrics.gouge_max_mm,
                location: metrics.gouge_location.clone(),
            })
        },
    );
    vec![crest, gouge]
}

fn mutations(surface: Surface, step: f64) -> Vec<Mutation> {
    let window = |gate: &str| {
        vec![ExpectedFailure {
            gate: gate.into(),
            window: LocationWindow {
                op_id: Some(OPERATION.into()),
                ..Default::default()
            },
        }]
    };
    let wrong_direction = Mutation::new(
        MutationKind::Other,
        "swap-pass-and-cross-directions",
        window(CREST_GATE),
        move |case| {
            let cutter = Cutter::from_tool(&case.tools[0].definition)
                .map_err(|error| Error::Invalid(error.to_string()))?;
            case.operations[0] = operation(
                surface,
                &cutter.cutter,
                &policy(CONTACT_FRACTION)?,
                step,
                true,
                false,
            )?;
            Ok(())
        },
    );
    let missing_track = Mutation::new_in_frame(
        MutationKind::Other,
        "raise-middle-track",
        window(CREST_GATE),
        |case, frame| {
            let offset = frame.apply_vec(VecIn::new(0.25 * Vec3::Z)).into_inner();
            for span in &mut case.operations[0].path.spans {
                if let Span::Simultaneous { samples, .. } = span {
                    for sample in samples
                        .iter_mut()
                        .filter(|sample| sample.tag.pass == Some(1))
                    {
                        sample.tip += offset;
                    }
                }
            }
            Ok(())
        },
    );
    let mut mutations = vec![wrong_direction, missing_track];
    if surface == Surface::Cylinder {
        mutations.push(Mutation::new(
            MutationKind::Other,
            "use-a-barrel-flatter-than-the-concavity",
            window(GOUGE_GATE),
            move |case| {
                let tool = taper_barrel(TOOL, 3.4, 120.0, 6.0, 5.8);
                let cutter = Cutter::from_tool(&tool.definition)
                    .map_err(|error| Error::Invalid(error.to_string()))?;
                case.tools[0] = tool;
                case.operations[0] = operation(
                    surface,
                    &cutter.cutter,
                    &policy(CONTACT_FRACTION)?,
                    step,
                    false,
                    true,
                )?;
                Ok(())
            },
        ));
    }
    mutations
}
