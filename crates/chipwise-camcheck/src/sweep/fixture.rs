//! Fixed-fixture and part clearance certificates for the emitted sweep moves.

use chipwise_contact::{
    ContactError, ToolPose,
    clearance::{
        ClearanceScene, LinearMove, ObstacleKind, PoseCurve, SweepOptions, SweepStatus,
        swept_clearance_batch,
    },
};
use chipwise_cutter::{Assembly, ComponentKind};
use chipwise_geom::Point3;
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
    scene_collisions(case, motion, &scene)
}

pub(super) fn part_collisions(case: &Case, motion: &Motion) -> Result<Vec<PartCollision>, Error> {
    let mut scene = ClearanceScene::new();
    // Part obstacles use only non-cutting assembly components for a
    // swept-clearance query. The stock oracle measures cutter penetration.
    scene
        .add_part("finished part", &case.part, 0.0, 0.0)
        .map_err(oracle_error)?;
    Ok(scene_collisions(case, motion, &scene)?
        .into_iter()
        .map(|witness| PartCollision {
            line: witness.line,
            time_s: witness.time_s,
            point_mm: witness.point_mm,
            component: witness.component,
        })
        .collect())
}

fn scene_collisions(
    case: &Case,
    motion: &Motion,
    scene: &ClearanceScene<'_>,
) -> Result<Vec<FixtureCollision>, Error> {
    let options = SweepOptions {
        tolerance: (case.tolerance_mm * CHORD_FRACTION).min(0.003),
        ..SweepOptions::default()
    };
    let mut found = Vec::new();
    for definition in &case.tools {
        collect_collisions(
            scene,
            &definition.assembly()?,
            motion,
            definition.number(),
            options,
            &mut found,
        )?;
    }
    found.sort_by_key(|collision| collision.line);
    Ok(found)
}

pub(super) fn collect_collisions(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    motion: &Motion,
    tool: u32,
    options: SweepOptions,
    found: &mut Vec<FixtureCollision>,
) -> Result<(), Error> {
    let mut moves = Vec::new();
    let mut curves = Vec::new();
    for (movement, source) in motion.moves.iter().zip(&motion.origins) {
        if movement.tool != Some(tool) {
            continue;
        }
        let tool_pose = |p: Pose| ToolPose {
            tip: p.tip,
            axis: p.axis,
        };
        curves.push(
            LinearMove::new(tool_pose(source.from), tool_pose(source.to), assembly)
                .map_err(oracle_error)?,
        );
        moves.push(movement);
    }
    let results = swept_clearance_batch(scene, assembly, &curves, options);
    for ((movement, curve), report) in moves.into_iter().zip(curves).zip(results) {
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
