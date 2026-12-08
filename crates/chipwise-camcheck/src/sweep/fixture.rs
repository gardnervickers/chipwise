//! Fixed-fixture and part clearance certificates for the emitted sweep moves.

use chipwise_contact::{
    ContactError, ToolPose,
    clearance::{ClearanceScene, ObstacleKind, SweepOptions},
};
use chipwise_cutter::{Assembly, BoundingCylinder, ComponentKind, SegmentRole};
use chipwise_geom::{Aabb3, Point3};
use chipwise_toolpath::Pose;
use chipwise_verify::clearance::{Chord, sweep_scene};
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

/// Sweep one tool's moves through the shared replay check
/// ([chipwise_verify::clearance::sweep_scene]), which the product runs on its
/// own posted programs, and record each contact against its move.
pub(super) fn collect_collisions(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    motion: &Motion,
    tool: u32,
    options: SweepOptions,
    separation: Option<(&[Aabb3], &[BoundingCylinder])>,
    found: &mut Vec<FixtureCollision>,
) -> Result<(), Error> {
    let tool_pose = |p: Pose| ToolPose {
        tip: p.tip,
        axis: p.axis,
    };
    let chords: Vec<_> = motion
        .moves
        .iter()
        .zip(&motion.origins)
        .filter(|(movement, _)| movement.tool == Some(tool))
        .map(|(movement, source)| Chord {
            from: tool_pose(source.from),
            to: tool_pose(source.to),
            bound_mm: source.chord_bound_mm,
            t0: movement.t0,
            t1: movement.t1,
            line: movement.line,
            op: movement.op,
            source: None,
        })
        .collect();
    let contacts =
        sweep_scene(scene, assembly, &chords, options, separation).map_err(oracle_error)?;
    found.extend(contacts.into_iter().map(|contact| {
        let chord = &chords[contact.chord];
        let (fixture, component) = match &contact.witness {
            Some((obstacle, component)) => (obstacle.clone(), component_name(*component).into()),
            None => ("fixture scene".into(), "unresolved".into()),
        };
        FixtureCollision {
            line: chord.line,
            time_s: contact.time(chord),
            point_mm: contact.point,
            fixture,
            component,
        }
    }));
    Ok(())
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
