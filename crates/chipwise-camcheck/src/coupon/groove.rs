//! A ball-nose groove on an X-axis bar, including the open ends of the cut.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use chipwise_dexel::stock::StockShape;
use chipwise_geom::tolerance::{ToleranceStage, ToleranceUse};
use chipwise_geom::{FaceId, InFrame, Part, Point3, Rigid, Unit3, Vec3};
use chipwise_sim::verdict::Simulation;
use chipwise_toolpath::{
    Contact, Feed, InterpRule, MoveKind, MoveTag, OpId, PoseSample, Span, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, tool};
use crate::gate::{Comparison, Expected, Location, Measurement, Threshold};
use crate::mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind};
use crate::{Case, Error, Operation};

const OP: &str = "mill-helix";
const TOOL: &str = "ball4";
const RADIUS: f64 = 4.0;
const DEPTH: f64 = 1.2;
const BALL: f64 = 2.0;
const FLOOR: f64 = RADIUS - DEPTH;
const BALL_CENTER: f64 = FLOOR + BALL;
const LEAD: f64 = 10.0;
const TWIST: f64 = TAU / LEAD;
const LENGTH: f64 = 15.0;
const FIRST_PROBE: f64 = LEAD / 4.0;
const PATH_START: f64 = -2.4;
const PATH_STEP: f64 = 0.04;
const PATH_SEGMENTS: u32 = 495;
const STEPS_PER_TURN: usize = 250;
const OUTER_FACE: u32 = 1;
const FLOOR_FACE: u32 = 2;
const FLANK_FACE: u32 = 3;
const END_FACE: u32 = 4;

pub(super) fn build() -> Result<Case, Error> {
    let samples = (0..=PATH_SEGMENTS)
        .map(|i| {
            let x = PATH_START + f64::from(i) * PATH_STEP;
            let direction = radial(TWIST * x);
            let axis = Unit3::new(direction)
                .ok_or_else(|| Error::Invalid("Invalid helical coupon axis".into()))?;
            let tip = Vec3::new(x, 0.0, 0.0) + FLOOR * direction;
            Ok(PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(540.0),
                contact: Some(Contact {
                    point: tip,
                    normal: axis,
                }),
                tag: MoveTag {
                    pass: Some(0),
                    source: vec![FLOOR_FACE],
                    ..MoveTag::default()
                },
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let face_sets = BTreeMap::from([
        ("end-caps".into(), [FaceId(END_FACE)].into()),
        ("groove-floor".into(), [FaceId(FLOOR_FACE)].into()),
        ("groove-flanks".into(), [FaceId(FLANK_FACE)].into()),
        (
            "groove".into(),
            [FaceId(FLOOR_FACE), FaceId(FLANK_FACE)].into(),
        ),
        ("outer".into(), [FaceId(OUTER_FACE)].into()),
    ]);
    let mut tolerance = ToleranceUse::default();
    tolerance
        .record(
            ToleranceStage::Contact,
            FLOOR * (1.0 - (TWIST * PATH_STEP / 2.0).cos()),
        )
        .map_err(|error| Error::Invalid(error.to_string()))?;
    Ok(Case {
        id: "coupon/helical-groove/ball4".into(),
        title: "X-axis bar with a 1.5-turn helical groove".into(),
        tags: vec!["rotary".into(), "simultaneous".into(), "ball".into()],
        part: part_mesh()?,
        face_sets,
        stock: StockShape::Cylinder {
            start: [0.0; 3],
            end: [LENGTH, 0.0, 0.0],
            radius: RADIUS,
        },
        fixtures: vec![],
        tools: vec![tool(
            TOOL,
            1,
            ToolKind::BallEndmill,
            2.0 * BALL,
            3.0,
            6.5,
            Some((8.0, 4.0)),
        )],
        authorized_removal: Default::default(),
        operations: vec![Operation {
            path: Toolpath {
                op: OpId(OP.into()),
                tool: ToolId(TOOL.into()),
                // Enter and leave beyond the two ends of the stock. There
                // are no mid-cut re-entries or angular rapid traverses.
                spans: vec![Span::Simultaneous {
                    samples,
                    rule: InterpRule::TipLinearAxisSlerp,
                }],
                tolerance,
            },
            allowance_mm: 0.0,
            target_faces: vec!["groove".into()],
        }],
        tolerance_mm: 0.05,
        fast_replay_spacing_mm: None,
        full_replay_spacing_mm: None,
        validation_budget: None,
        expectations: expectations(),
        mutations: mutations(),
        transforms: vec![],
        cusp: vec![],
        benchmark: None,
    })
}

fn radial(theta: f64) -> Vec3 {
    let (s, c) = theta.sin_cos();
    Vec3::new(0.0, c, s)
}

// A sphere intersects the radial line only for |phase - TWIST*w| <= asin(BALL/C),
// where w is the axial offset from the test station. On that interval the
// squared distance is strictly convex in w. This analytic construction is
// independent of the pose tessellation and the stock simulator.
fn centre_distance_squared(radius: f64, phase: f64) -> f64 {
    let aperture = (BALL / BALL_CENTER).asin();
    let mut lo = (-BALL).max((phase - aperture) / TWIST);
    let mut hi = BALL.min((phase + aperture) / TWIST);
    if lo > hi {
        return f64::INFINITY;
    }
    for _ in 0..30 {
        let w = lo.midpoint(hi);
        let delta = phase - TWIST * w;
        if w - radius * BALL_CENTER * TWIST * delta.sin() < 0.0 {
            lo = w;
        } else {
            hi = w;
        }
    }
    let w = lo.midpoint(hi);
    let sin = ((phase - TWIST * w) / 2.0).sin();
    w * w + (radius - BALL_CENTER).powi(2) + 4.0 * radius * BALL_CENTER * sin * sin
}

fn shoulder_phase() -> f64 {
    let (mut lo, mut hi) = (0.0_f64, PI);
    for _ in 0..40 {
        let phase = lo.midpoint(hi);
        if centre_distance_squared(RADIUS, phase) <= BALL * BALL {
            lo = phase;
        } else {
            hi = phase;
        }
    }
    lo.midpoint(hi)
}

fn radial_profile(phase: f64) -> f64 {
    let mut lo = FLOOR;
    let mut hi = RADIUS;
    // C cos(delta) > RADIUS throughout the admissible aperture, hence the
    // minimum distance is monotone in radius on the entire search interval.
    for _ in 0..34 {
        let rho = lo.midpoint(hi);
        if centre_distance_squared(rho, phase) <= BALL * BALL {
            hi = rho;
        } else {
            lo = rho;
        }
    }
    lo.midpoint(hi)
}

fn part_mesh() -> Result<chipwise_geom::TriMesh, Error> {
    let shoulder = shoulder_phase();
    // Shoulder arc width is 2 * RADIUS * shoulder, measured at fixed X.
    // Preserve a real edge at the shoulder and split out a central floor strip.
    let floor_edge = 0.18;
    let zones = [
        (-PI, -shoulder, 36, OUTER_FACE),
        (-shoulder, -floor_edge, 10, FLANK_FACE),
        (-floor_edge, floor_edge, 12, FLOOR_FACE),
        (floor_edge, shoulder, 10, FLANK_FACE),
        (shoulder, PI, 36, OUTER_FACE),
    ];
    let profile: Vec<_> = zones
        .into_iter()
        .flat_map(|(start, end, count, face)| {
            (0..count).map(move |index| {
                let phase = start + (end - start) * f64::from(index) / f64::from(count);
                let rho = if phase.abs() >= shoulder - 1e-10 {
                    RADIUS
                } else {
                    radial_profile(phase)
                };
                (phase, rho, face)
            })
        })
        .collect();
    let ring = |x: f64| -> Vec<Point3> {
        profile
            .iter()
            .map(|&(phase, rho, _)| Vec3::new(x, 0.0, 0.0) + rho * radial(TWIST * x + phase))
            .collect()
    };
    let mut mesh = MeshBuilder::default();
    let mut previous = ring(0.0);
    for j in 0..profile.len() {
        let k = (j + 1) % profile.len();
        mesh.tri([Vec3::ZERO, previous[k], previous[j]], END_FACE);
    }
    for i in 1..=120 {
        let next = ring(LENGTH * f64::from(i) / 120.0);
        for (j, &(_, _, face)) in profile.iter().enumerate() {
            let k = (j + 1) % profile.len();
            mesh.quad([previous[j], previous[k], next[k], next[j]], face);
        }
        previous = next;
    }
    for j in 0..profile.len() {
        let k = (j + 1) % profile.len();
        mesh.tri(
            [Vec3::new(LENGTH, 0.0, 0.0), previous[j], previous[k]],
            END_FACE,
        );
    }
    mesh.build()
}

fn axial_point(rigid: &Rigid<Part, Part>, x: f64, theta: f64, rho: f64) -> Point3 {
    rigid
        .apply_point(InFrame::new(Vec3::new(x, 0.0, 0.0) + rho * radial(theta)))
        .into_inner()
}

fn measured_radius(
    sim: &Simulation,
    rigid: &Rigid<Part, Part>,
    x: f64,
    theta: f64,
) -> Result<f64, Error> {
    let origin = axial_point(rigid, x, theta, 0.0);
    let axis = rigid.apply_vec(InFrame::new(radial(theta))).into_inner();
    Ok(sim
        .ray_intervals(origin.to_array(), axis.to_array())
        .map_err(Error::Oracle)?
        .iter()
        .map(|&[_, end]| end)
        .fold(0.0, f64::max))
}

// The first circular moment of groove depth measures the groove position
// without choosing the minimum of two adjacent noisy dexel directions. The
// shape is symmetric around its centre in a cross-section normal to X.
fn groove_angle(sim: &Simulation, rigid: &Rigid<Part, Part>, x: f64) -> Result<Option<f64>, Error> {
    let (mut y, mut z) = (0.0, 0.0);
    let mut deepest = 0.0_f64;
    for j in 0..96 {
        let theta = TAU * f64::from(j) / 96.0;
        let depth = RADIUS - measured_radius(sim, rigid, x, theta)?;
        deepest = deepest.max(depth);
        let weight = (depth - 0.15 * DEPTH).max(0.0);
        let (sin, cos) = theta.sin_cos();
        y += weight * cos;
        z += weight * sin;
    }
    Ok((deepest >= 0.5 * DEPTH && y.hypot(z) > 0.0).then(|| z.atan2(y)))
}

fn wrap(angle: f64) -> f64 {
    let (sin, cos) = angle.sin_cos();
    sin.atan2(cos)
}

fn probe_location(rigid: &Rigid<Part, Part>, x: f64, theta: f64, rho: f64) -> Location {
    // An uncut floor has an authored target operation but no cutting move
    // responsible for the missing motion.
    Location {
        op_id: Some(OP.into()),
        ..Location::at(axial_point(rigid, x, theta, rho))
    }
}

fn expectations() -> Vec<Expected> {
    let floor_threshold = Comparison::EqualsWithin(Threshold::with_spacing(0.05, 1.5));
    let angular_threshold = Comparison::EqualsWithin(Threshold::with_spacing(0.05, 2.0));
    vec![
        Expected::custom(
            "groove_floor_radius_mm",
            Some("groove-floor".into()),
            FLOOR,
            floor_threshold,
            |_, _, sweep, rigid| {
                let theta = TWIST * FIRST_PROBE;
                let value = measured_radius(&sweep.simulation, rigid, FIRST_PROBE, theta)?;
                Ok(Measurement {
                    value,
                    location: Some(probe_location(rigid, FIRST_PROBE, theta, value)),
                })
            },
        ),
        Expected::custom_optional(
            "groove_centre_position_mm",
            Some("groove-floor".into()),
            0.0,
            angular_threshold,
            |_, _, sweep, rigid| {
                let expected = TWIST * FIRST_PROBE;
                Ok(
                    groove_angle(&sweep.simulation, rigid, FIRST_PROBE)?.map(|theta| Measurement {
                        value: RADIUS * wrap(theta - expected).abs(),
                        location: Some(probe_location(rigid, FIRST_PROBE, theta, FLOOR)),
                    }),
                )
            },
        )
        .with_missing_location(probe_location(
            &Rigid::identity(),
            FIRST_PROBE,
            TWIST * FIRST_PROBE,
            FLOOR,
        )),
        Expected::custom_optional(
            "groove_lead_mm",
            Some("groove-floor".into()),
            LEAD,
            angular_threshold,
            |_, _, sweep, rigid| {
                let mut excursion = 0.0;
                let mut previous = None;
                for i in 0..=4 {
                    let x = FIRST_PROBE + f64::from(i) * (LEAD / 4.0);
                    let Some(theta) = groove_angle(&sweep.simulation, rigid, x)? else {
                        return Ok(None);
                    };
                    if let Some(prev) = previous {
                        excursion += wrap(theta - prev);
                    }
                    previous = Some(theta);
                }
                Ok((excursion.abs() > 1e-6).then(|| Measurement {
                    value: TAU * LEAD / excursion,
                    location: Some(probe_location(
                        rigid,
                        FIRST_PROBE + LEAD,
                        previous.unwrap_or_default(),
                        FLOOR,
                    )),
                }))
            },
        ),
    ]
}

fn samples_mut(case: &mut Case) -> Result<&mut Vec<PoseSample>, Error> {
    let span = case
        .operations
        .first_mut()
        .and_then(|op| op.path.spans.first_mut());
    if let Some(Span::Simultaneous { samples, .. }) = span {
        Ok(samples)
    } else {
        Err(Error::Invalid(
            "Helical mutation requires the authored simultaneous span".into(),
        ))
    }
}

fn mutations() -> Vec<Mutation> {
    vec![
        Mutation::new(
            MutationKind::TurnDropped,
            "drop-first-turn",
            vec![ExpectedFailure {
                gate: "groove_floor_radius_mm".into(),
                window: LocationWindow {
                    op_id: Some(OP.into()),
                    min_mm: Some(Vec3::new(FIRST_PROBE - 0.01, -0.01, RADIUS - 0.45)),
                    max_mm: Some(Vec3::new(FIRST_PROBE + 0.01, 0.01, RADIUS + 0.05)),
                    ..LocationWindow::default()
                },
            }],
            |case| {
                let samples = samples_mut(case)?;
                if samples.len() <= STEPS_PER_TURN + 1 {
                    return Err(Error::Invalid(
                        "No full helical turn followed by a remainder".into(),
                    ));
                }
                samples.drain(..STEPS_PER_TURN);
                Ok(())
            },
        ),
        Mutation::new(
            MutationKind::AxisSignFlipped,
            "reverse-radial-tool-axis",
            vec![ExpectedFailure {
                gate: "collisions".into(),
                window: LocationWindow {
                    op_id: Some(OP.into()),
                    spans: Some(0..=0),
                    items: Some(1..=16),
                    // The reversed holder reaches the far side of the first end.
                    min_mm: Some(Vec3::new(0.0, -3.0, 2.5)),
                    max_mm: Some(Vec3::new(1.8, 3.0, RADIUS)),
                },
            }],
            |case| {
                for sample in samples_mut(case)? {
                    sample.axis = Unit3::new(-sample.axis.get())
                        .ok_or_else(|| Error::Invalid("Invalid reversed coupon axis".into()))?;
                }
                Ok(())
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytic_profile_meets_depth_and_shoulder() {
        let shoulder = shoulder_phase();
        assert!((radial_profile(0.0) - FLOOR).abs() < 1e-8);
        assert!((radial_profile(shoulder) - RADIUS).abs() < 1e-8);
        assert!((2.0 * RADIUS * shoulder - 9.803_751_114).abs() < 1e-8);
        assert!((radial_profile(0.4) - radial_profile(-0.4)).abs() < 1e-8);
        assert!(radial_profile(0.4) > FLOOR && radial_profile(0.4) < RADIUS);
        assert!(part_mesh().unwrap().is_closed());
    }
}
