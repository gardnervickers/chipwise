//! Fixed-fixture and part clearance certificates for the emitted sweep moves.

use chipwise_contact::{
    ContactError, ToolPose,
    clearance::{
        ClearanceScene, LinearMove, ObstacleKind, PoseCurve, SweepOptions, SweepStatus,
        swept_clearance_batch,
    },
};
use chipwise_cutter::{Assembly, BoundingCylinder, ComponentKind, SegmentRole};
use chipwise_geom::{Aabb3, Point3, Vec3};
use chipwise_sim::stock::PoseMove;
use chipwise_toolpath::Pose;
use serde::{Deserialize, Serialize};

use super::{CHORD_FRACTION, Motion};
use crate::{Case, Error};

/// A fixture collision witness or a failure to certify fixture clearance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixtureCollision {
    /// Simulator line, resolved through [Motion::origin].
    pub line: usize,
    /// Time of the witness, in seconds.
    pub time_s: f64,
    /// Fixture witness, or tip at an unresolved interval midpoint, in mm.
    pub point_mm: Point3,
    /// Name of the fixture, or scene name if no obstacle was identified.
    pub fixture: String,
    /// Tool component name, or "unresolved" when clearance lacks a certificate.
    pub component: String,
}

/// A non-cutting component collision with the finished part or an uncertified sweep.
#[derive(Debug, Clone, PartialEq)]
pub struct PartCollision {
    /// Simulator line, resolved through [Motion::origin].
    pub line: usize,
    /// Time of the witness in seconds.
    pub time_s: f64,
    /// Part witness, or tip at an unresolved interval midpoint, in mm.
    pub point_mm: Point3,
    /// Non-cutting component name, or "unresolved".
    pub component: String,
}

pub(super) fn collisions(case: &Case, motion: &Motion) -> Result<Vec<FixtureCollision>, Error> {
    if case.fixtures.is_empty() {
        return Ok(Vec::new());
    }
    let mut scene = ClearanceScene::new();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .map_err(oracle_error)?;
    }
    let bounds = case.benchmark.map(|_| {
        case.fixtures
            .iter()
            .map(|fixture| fixture.mesh.bounds())
            .collect::<Vec<_>>()
    });
    scene_collisions(
        case,
        motion,
        &scene,
        bounds
            .as_deref()
            .map(|bounds| (ObstacleKind::Fixture, bounds)),
    )
}

pub(super) fn part_collisions(case: &Case, motion: &Motion) -> Result<Vec<PartCollision>, Error> {
    let mut scene = ClearanceScene::new();
    // Part obstacles use only non-cutting assembly components for a
    // swept-clearance query. The stock oracle measures cutter penetration.
    scene
        .add_part("finished part", &case.part, 0.0, 0.0)
        .map_err(oracle_error)?;
    let bounds = [case.part.bounds()];
    Ok(
        scene_collisions(case, motion, &scene, Some((ObstacleKind::Part, &bounds)))?
            .into_iter()
            .map(|witness| PartCollision {
                line: witness.line,
                time_s: witness.time_s,
                point_mm: witness.point_mm,
                component: witness.component,
            })
            .collect(),
    )
}

fn scene_collisions(
    case: &Case,
    motion: &Motion,
    scene: &ClearanceScene<'_>,
    obstacles: Option<(ObstacleKind, &[Aabb3])>,
) -> Result<Vec<FixtureCollision>, Error> {
    let options = SweepOptions {
        tolerance: (case.tolerance_mm * CHORD_FRACTION).min(0.003),
        ..SweepOptions::default()
    };
    let mut found = Vec::new();
    for definition in &case.tools {
        let assembly = definition.assembly()?;
        let separation = obstacles.map(|(kind, bounds)| {
            (
                bounds,
                assembly
                    .bounding_cylinders()
                    .into_iter()
                    .filter(|band| {
                        kind != ObstacleKind::Part || band.role == SegmentRole::NonCutting
                    })
                    .collect::<Vec<_>>(),
            )
        });
        collect_collisions(
            scene,
            &assembly,
            motion,
            definition.number(),
            options,
            separation
                .as_ref()
                .map(|(bounds, bands)| (*bounds, bands.as_slice())),
            &mut found,
        )?;
    }
    found.sort_by_key(|collision| collision.line);
    Ok(found)
}

#[derive(Default)]
struct ClearanceBatch<'a> {
    moves: Vec<&'a PoseMove>,
    curves: Vec<LinearMove>,
    chord_bound_mm: f64,
}

pub(super) fn collect_collisions(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    motion: &Motion,
    tool: u32,
    options: SweepOptions,
    separation: Option<(&[Aabb3], &[BoundingCylinder])>,
    found: &mut Vec<FixtureCollision>,
) -> Result<(), Error> {
    let mut batches = [ClearanceBatch::default(), ClearanceBatch::default()];
    for (movement, source) in motion.moves.iter().zip(&motion.origins) {
        if movement.tool != Some(tool) {
            continue;
        }
        let tool_pose = |p: Pose| ToolPose {
            tip: p.tip,
            axis: p.axis,
        };
        let curve = LinearMove::new(tool_pose(source.from), tool_pose(source.to), assembly)
            .map_err(oracle_error)?;
        if separation.is_some_and(|(bounds, bands)| {
            swept_bounds_clear(
                &curve,
                bounds,
                bands,
                options.tolerance + options.required_margin + source.chord_bound_mm,
            )
        }) {
            continue;
        }
        let batch = &mut batches[usize::from(source.chord_bound_mm > 0.0)];
        batch.chord_bound_mm = batch.chord_bound_mm.max(source.chord_bound_mm);
        batch.curves.push(curve);
        batch.moves.push(movement);
    }
    for batch in batches.into_iter().filter(|batch| !batch.moves.is_empty()) {
        // A fixed tool axis makes the chord error a translation bound for
        // every point on the assembly. Reserve it in the clearance margin.
        let options = SweepOptions {
            required_margin: options.required_margin + batch.chord_bound_mm,
            ..options
        };
        let results = swept_clearance_batch(scene, assembly, &batch.curves, options);
        for ((movement, curve), report) in batch.moves.into_iter().zip(batch.curves).zip(results) {
            let unresolved = |s| {
                (
                    s,
                    curve.pose(s).tip,
                    "fixture scene".into(),
                    "unresolved".into(),
                )
            };
            let (s, point_mm, fixture, component) = match report.map_err(oracle_error)?.status {
                SweepStatus::Clear => continue,
                SweepStatus::Violation { s, report } => match report.worst {
                    Some(witness) => (
                        s,
                        witness.witness_part_point,
                        witness.obstacle_name,
                        component_name(witness.tool_component).into(),
                    ),
                    None => unresolved(s),
                },
                SweepStatus::Unknown { s_range: [a, b] } => unresolved(a.midpoint(b)),
            };
            found.push(FixtureCollision {
                line: movement.line,
                time_s: movement.t0 + s * (movement.t1 - movement.t0),
                point_mm,
                fixture,
                component,
            });
        }
    }
    Ok(())
}

fn swept_bounds_clear(
    curve: &LinearMove,
    obstacles: &[Aabb3],
    bands: &[BoundingCylinder],
    margin: f64,
) -> bool {
    let start = curve.pose(0.0);
    let end = curve.pose(1.0);
    let tips = Aabb3::from_points([start.tip, end.tip]);
    let axis = curve.pose(0.5).axis.get().normalize();
    let half_angle = start.axis.angle_to(&end.axis) * 0.5;
    let radial = Vec3::new(
        axis.y.hypot(axis.z),
        axis.x.hypot(axis.z),
        axis.x.hypot(axis.y),
    );
    bands.iter().all(|band| {
        let low = axis * band.z_low;
        let high = axis * band.z_high;
        let radial = radial * band.r_max;
        let radius = band.z_low.abs().max(band.z_high.abs()).hypot(band.r_max);
        // Tip translation is enclosed componentwise. From the midpoint,
        // angular travel displaces every band point by at most radius * angle.
        let roundoff = 128.0
            * f64::EPSILON
            * (tips.min.abs().max(tips.max.abs()).max_element() + radius + 1.0);
        let bounds = Aabb3 {
            min: tips.min + low.min(high) - radial,
            max: tips.max + low.max(high) + radial,
        }
        .expanded(margin + radius * half_angle + roundoff);
        !bounds.is_empty()
            && obstacles
                .iter()
                .all(|obstacle| !bounds.intersects(obstacle))
    })
}

fn oracle_error(error: ContactError) -> Error {
    Error::Oracle(error.to_string())
}

fn component_name(component: ComponentKind) -> &'static str {
    use ComponentKind::*;
    match component {
        Cutter => "cutter",
        Neck => "neck",
        Shank => "shank",
        Holder => "holder",
        SpindleNose => "spindle_nose",
    }
}
