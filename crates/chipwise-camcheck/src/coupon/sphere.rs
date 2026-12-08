//! Ball raster on a spherical cap and surrounding circular plate.

use std::{collections::BTreeSet, f64::consts::TAU};

use chipwise_dexel::stock::StockShape;
use chipwise_geom::glam::DQuat;
use chipwise_geom::tolerance::{ToleranceStage, ToleranceUse};
use chipwise_geom::{FaceId, Part, Point3, Rigid, TriMesh, Unit3, Vec3};
use chipwise_toolpath::{
    Clearance, Feed, MoveKind, OpId, RepositionReason, Span, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::case::{NamedTransform, Operation, geom_error};
use crate::cusp::{CuspSpec, CuspTarget};
use crate::gate::{Expected, Threshold};
use crate::mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind, remove_feed};
use crate::{Case, Error};

const OPERATION: &str = "finish";
const TOOL: &str = "ball6";
const CAP_FACE: u32 = 1;
const PLATE_FACE: u32 = 2;
const RIDGE_FACE: u32 = 3;
const SIDE_FACE: u32 = 4;
const BOTTOM_FACE: u32 = 5;
const PLATE_EDGE_FACE: u32 = 6;
const PLATE_RADIUS: f64 = 12.0;
const STOCK_TOP: f64 = 2.5;
const BOTTOM: f64 = -2.0;
const SPHERE_RADIUS: f64 = 9.0;
const CENTER_Z: f64 = -7.0;
const CAP_SCOPE_RADIUS: f64 = 4.5;
const PLATE_SCOPE_START: f64 = 7.6;
// Keep surface-normal crest rays inside the vertical stock silhouette by
// more than the maximum transverse projection at the coarse pitch.
const PLATE_SCOPE_END: f64 = 11.8;
const BALL_RADIUS: f64 = 3.0;
const STEPOVER: f64 = 2.0;
const TIP_X: f64 = 16.0;
const SAFE_X: f64 = 17.5;
const SAFE_Z: f64 = 8.0;
const PASS_ZERO_SPAN: usize = 12;

fn radial(radius: f64, z: f64, i: usize) -> Point3 {
    let angle = TAU * i as f64 / 144.0;
    let (sin, cos) = angle.sin_cos();
    Point3::new(radius * cos, radius * sin, z)
}

fn cap_z(radius: f64) -> f64 {
    CENTER_Z + (SPHERE_RADIUS.powi(2) - radius.powi(2)).sqrt()
}

fn part() -> Result<TriMesh, Error> {
    let rim = (SPHERE_RADIUS.powi(2) - CENTER_Z.powi(2)).sqrt();
    let mut meridian = Vec::new();
    for ring in 1..=16 {
        let r = CAP_SCOPE_RADIUS * ring as f64 / 16.0;
        meridian.push((r, cap_z(r), CAP_FACE));
    }
    for ring in 1..=6 {
        let r = CAP_SCOPE_RADIUS + (rim - CAP_SCOPE_RADIUS) * ring as f64 / 6.0;
        meridian.push((r, cap_z(r), RIDGE_FACE));
    }
    meridian.push((PLATE_SCOPE_START, 0.0, RIDGE_FACE));
    meridian.push((PLATE_SCOPE_END, 0.0, PLATE_FACE));
    meridian.push((PLATE_RADIUS, 0.0, PLATE_EDGE_FACE));

    let mut mesh = MeshBuilder::default();
    for i in 0..144 {
        let j = (i + 1) % 144;
        let (r, z, _) = meridian[0];
        mesh.tri(
            [
                Point3::new(0.0, 0.0, cap_z(0.0)),
                radial(r, z, i),
                radial(r, z, j),
            ],
            CAP_FACE,
        );
        for pair in meridian.windows(2) {
            let [(a, za, _), (b, zb, face)] = [pair[0], pair[1]];
            mesh.quad(
                [
                    radial(a, za, i),
                    radial(b, zb, i),
                    radial(b, zb, j),
                    radial(a, za, j),
                ],
                face,
            );
        }
        let lower = radial(PLATE_RADIUS, BOTTOM, i);
        let lower_next = radial(PLATE_RADIUS, BOTTOM, j);
        mesh.quad(
            [
                lower,
                lower_next,
                radial(PLATE_RADIUS, 0.0, j),
                radial(PLATE_RADIUS, 0.0, i),
            ],
            SIDE_FACE,
        );
        mesh.tri(
            [Point3::new(0.0, 0.0, BOTTOM), lower_next, lower],
            BOTTOM_FACE,
        );
    }
    mesh.build()
}

fn tip_z(x: f64, y: f64) -> f64 {
    let extended_r2 = (SPHERE_RADIUS + BALL_RADIUS).powi(2);
    // Contact both the spherical cap and the infinite plane. Taking the
    // upper envelope leaves the actual sharp rim to a separate face set.
    (CENTER_Z + (extended_r2 - x * x - y * y).max(0.0).sqrt() - BALL_RADIUS).max(0.0)
}

fn reference_centers(passes: &[f64]) -> Vec<Vec<Point3>> {
    // Independent polylines for the distance oracle. Finer uniform spacing
    // and a different construction from the programmed cap chords.
    passes
        .iter()
        .map(|&y| {
            let mut centers = vec![Point3::new(-TIP_X, y, BALL_RADIUS)];
            for sample in -160..=160 {
                let x = sample as f64 * 0.05;
                let distance = x.hypot(y);
                let cap = ((SPHERE_RADIUS + BALL_RADIUS).powi(2) - distance.powi(2))
                    .max(0.0)
                    .sqrt()
                    + CENTER_Z;
                centers.push(Point3::new(x, y, cap.max(BALL_RADIUS)));
            }
            centers.push(Point3::new(TIP_X, y, BALL_RADIUS));
            centers
        })
        .collect()
}

fn pass_span(y: f64, idx: usize, tip_offset: f64) -> Result<Span, Error> {
    let sign = if idx.is_multiple_of(2) { 1.0 } else { -1.0 };
    let mut path = vec![Point3::new(-TIP_X, y, tip_offset)];
    let cap_x2 = (SPHERE_RADIUS + BALL_RADIUS).powi(2) - (BALL_RADIUS - CENTER_Z).powi(2) - y * y;
    if cap_x2 > 0.0 {
        let half = cap_x2.sqrt();
        let count = (2.0 * half / 0.15).ceil() as usize;
        path.extend((0..=count).map(|i| {
            let x = -half + 2.0 * half * i as f64 / count as f64;
            Point3::new(x, y, tip_offset + tip_z(x, y))
        }));
    }
    path.push(Point3::new(TIP_X, y, tip_offset));
    if sign < 0.0 {
        path.reverse();
    }
    let feed = Feed::PerMinute(540.0);
    let mut moves = vec![line(
        Point3::new(-sign * SAFE_X, y, SAFE_Z),
        path[0],
        MoveKind::Lead,
        feed,
    )?];
    for pair in path.windows(2) {
        let mut cut = line(pair[0], pair[1], MoveKind::Cut, feed)?;
        cut.tag.pass = Some(idx as u32);
        cut.tag.source = vec![CAP_FACE, PLATE_FACE, RIDGE_FACE];
        moves.push(cut);
    }
    let last = path
        .last()
        .copied()
        .ok_or_else(|| Error::Invalid("empty sphere pass".into()))?;
    moves.push(line(
        last,
        Point3::new(sign * SAFE_X, y, SAFE_Z),
        MoveKind::Lead,
        feed,
    )?);
    Ok(Span::ConstantAxis {
        axis: Unit3::Z,
        moves,
    })
}

fn raster(passes: &[f64]) -> Result<Vec<Span>, Error> {
    let mut spans = Vec::new();
    let mut previous = None;
    for (i, &y) in passes.iter().enumerate() {
        let pass = pass_span(y, i, 0.0)?;
        if let Some(from) = previous {
            let to = pass
                .start_pose()
                .ok_or_else(|| Error::Invalid("empty sphere pass".into()))?;
            spans.push(Span::Reposition {
                from,
                to,
                via: Clearance::Plane {
                    point: Point3::new(0.0, 0.0, SAFE_Z),
                    normal: Unit3::Z,
                },
                reason: RepositionReason::BetweenPasses,
            });
        }
        previous = pass.end_pose();
        spans.push(pass);
    }
    Ok(spans)
}

fn mutations() -> Vec<Mutation> {
    let radius = Mutation::new(
        MutationKind::CutterRadiusIgnored,
        "omit-ball-radius",
        vec![ExpectedFailure {
            gate: "gouge".into(),
            window: LocationWindow {
                op_id: Some(OPERATION.into()),
                spans: Some(PASS_ZERO_SPAN..=PASS_ZERO_SPAN),
                min_mm: Some(Point3::new(-12.0, -3.05, BOTTOM)),
                max_mm: Some(Point3::new(12.0, 3.05, 2.0)),
                ..Default::default()
            },
        }],
        |case| {
            let Some(Span::ConstantAxis { axis, moves }) = case
                .operations
                .first_mut()
                .and_then(|op| op.path.spans.get_mut(PASS_ZERO_SPAN))
            else {
                return Err(Error::Invalid(
                    "sphere radius mutation needs the center pass".into(),
                ));
            };
            let toward: Rigid<Part, Part> =
                Rigid::from_rotation_translation(DQuat::IDENTITY, axis.get() * -BALL_RADIUS)
                    .map_err(geom_error)?;
            let count = moves.len();
            for (i, motion) in moves.iter_mut().enumerate() {
                motion.curve = if i == 0 {
                    chipwise_geom::Curve3::line(
                        motion.curve.start(),
                        motion.curve.end() - axis.get() * BALL_RADIUS,
                    )
                    .map_err(geom_error)?
                } else if i + 1 == count {
                    chipwise_geom::Curve3::line(
                        motion.curve.start() - axis.get() * BALL_RADIUS,
                        motion.curve.end(),
                    )
                    .map_err(geom_error)?
                } else {
                    motion.curve.transformed(&toward)
                };
            }
            Ok(())
        },
    );
    let feed = Mutation::new(
        MutationKind::FeedMissing,
        "omit-ball-feed",
        vec![ExpectedFailure {
            gate: "validation".into(),
            window: LocationWindow {
                op_id: Some(OPERATION.into()),
                spans: Some(PASS_ZERO_SPAN..=PASS_ZERO_SPAN),
                items: Some(1..=1),
                min_mm: Some(Point3::new(-TIP_X - 0.01, -0.01, -0.01)),
                max_mm: Some(Point3::new(-TIP_X + 0.01, 0.01, 0.01)),
            },
        }],
        |case| remove_feed(case, OPERATION, PASS_ZERO_SPAN, 1),
    );
    vec![radius, feed]
}

pub(super) fn build() -> Result<Case, Error> {
    let stock = StockShape::Cylinder {
        start: [0.0, 0.0, BOTTOM],
        end: [0.0, 0.0, STOCK_TOP],
        radius: PLATE_RADIUS,
    };
    let passes: Vec<_> = (-6..=6).map(|i| i as f64 * STEPOVER).collect();
    let mut tolerance = ToleranceUse::default();
    // Bound the inscribed mesh sagitta and the sphere-offset line chords.
    for (stage, bound) in [
        (ToleranceStage::Tessellation, 0.004),
        (ToleranceStage::Contact, 0.0005),
    ] {
        tolerance
            .record(stage, bound)
            .map_err(|e| Error::Invalid(e.to_string()))?;
    }
    let operation = Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(TOOL.into()),
            spans: raster(&passes)?,
            tolerance,
        },
        allowance_mm: 0.0,
        target_faces: vec!["cap".into(), "plate".into()],
    };
    let plate = CuspSpec {
        operation: OPERATION.into(),
        face_set: "plate".into(),
        origin_mm: Point3::ZERO,
        along_hint: Unit3::X,
        chart_axis: Unit3::Z,
        stations_mm: vec![-9.2, -8.0, 8.0, 9.2],
        max_gap_mm: 2.05,
        reach_mm: 1.05,
        probe_mm: 1.0,
        min_coverage: 0.99,
        spacing_factor: 1.5,
        target: CuspTarget::FlatBall {
            radius_mm: BALL_RADIUS,
            stepover_mm: STEPOVER,
        },
    };
    let cap = CuspSpec {
        face_set: "cap".into(),
        stations_mm: vec![-2.1, -0.35, 1.4],
        max_gap_mm: 1.60,
        reach_mm: 0.84,
        target: CuspTarget::SphereBall {
            center_mm: Point3::new(0.0, 0.0, CENTER_Z),
            surface_radius_mm: SPHERE_RADIUS,
            ball_radius_mm: BALL_RADIUS,
            centers_mm: reference_centers(&passes),
        },
        ..plate.clone()
    };
    let mut case = Case::from_mesh(
        "coupon/sphere-cap/ball6",
        "Spherical cap on a circular plate",
        part()?,
        stock,
    );
    case.tags = ["3d", "ball", "parallel"].map(String::from).to_vec();
    case.face_sets = [
        ("cap", CAP_FACE),
        ("plate", PLATE_FACE),
        ("ridge", RIDGE_FACE),
        ("side", SIDE_FACE),
        ("bottom", BOTTOM_FACE),
        ("plate-edge", PLATE_EDGE_FACE),
    ]
    .into_iter()
    .map(|(name, face)| (name.into(), BTreeSet::from([FaceId(face)])))
    .collect();
    case.tools.push(tool(
        TOOL,
        1,
        ToolKind::BallEndmill,
        6.0,
        7.0,
        10.0,
        Some((10.0, 4.0)),
    ));
    case.operations.push(operation);
    // The crest penetration gate uses this absolute limit. At 0.18 mm
    // dexel pitch, a normal probe on this convex cap can read a sampled
    // recess near a contact line even though the analytic envelope is tangent.
    case.tolerance_mm = 0.1;
    case.expectations.push(Expected::surface(
        "cap-apex",
        "cap",
        Point3::new(0.0, 0.0, SPHERE_RADIUS + CENTER_Z),
        Unit3::Z,
        0.0,
        Threshold::with_spacing(0.02, 1.5),
    ));
    case.cusp = vec![cap, plate];
    case.mutations = mutations();
    case.transforms.push(NamedTransform {
        name: "oblique-30".into(),
        rigid: Rigid::from_rotation_translation(
            DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 1.0).normalize(), 30.0_f64.to_radians()),
            Vec3::ZERO,
        )
        .map_err(geom_error)?,
    });
    Ok(case)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cusp, sweep};

    #[test]
    fn doubling_stepover_localizes_two_crest_intervals() {
        let mut case = build().unwrap();
        let spacing = 0.18;
        let original = sweep::sweep(&case, sweep::Level::L3, spacing).unwrap();
        let standard = cusp::measure(&case, &original.simulation, spacing).unwrap();
        for spec in &case.cusp {
            let crests = &standard[&spec.face_set].crests;
            assert!(!crests.is_empty());
            for crest in crests {
                assert!(
                    (crest.height_mm - crest.target_mm.unwrap()).abs()
                        <= spec.spacing_factor * spacing,
                    "{crest:?}",
                );
            }
        }

        case.cusp.retain(|spec| spec.face_set == "plate");
        let passes: Vec<_> = (-6_i32..=6)
            .filter(|i| i.abs() != 2)
            .map(|i| f64::from(i) * STEPOVER)
            .collect();
        case.operations[0].path.spans = raster(&passes).unwrap();
        let sweep = sweep::sweep(&case, sweep::Level::L3, spacing).unwrap();
        let edited = cusp::measure(&case, &sweep.simulation, spacing).unwrap();
        let original = &standard["plate"].crests;
        let edited = &edited["plate"].crests;
        let mut raised = 0;
        for crest in edited {
            let [a, b] = crest.interval_mm;
            if b - a > STEPOVER + 0.1 {
                assert!((a == -6.0 && b == -2.0) || (a == 2.0 && b == 6.0));
                assert!(crest.height_mm > 0.55, "{crest:?}");
                raised += 1;
            } else {
                let reference = original
                    .iter()
                    .find(|c| c.transect == crest.transect && c.interval_mm == crest.interval_mm)
                    .unwrap();
                assert!(
                    (crest.height_mm - reference.height_mm).abs() <= 1e-8,
                    "{crest:?} vs {reference:?}"
                );
            }
        }
        assert_eq!(raised, 2 * case.cusp[0].stations_mm.len());
        assert_eq!(edited.len() + raised, original.len());
    }
}
