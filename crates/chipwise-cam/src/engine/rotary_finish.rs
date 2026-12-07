//! Finishing passes around the rotary axis that carries the part.

use chipwise_camcore::{
    axis::ChartNormal,
    link::LinkOptions,
    pattern::LineDirection,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{FaceId, Unit3, Vec3};
use chipwise_ops_rotary::{
    finish::{self, FinishStyle, RotaryFinish, RotaryRough, Stepover},
    wrapped::WrapFrame,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::spec::params::{FEED, PLUNGE, Param, SPINDLE_RPM, STEPOVER};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;
/// Guides start this far inside the lowest point of the picked faces, in
/// millimetres, so the cutter is always dropped onto the surface.
const GUIDE_CLEARANCE_MM: f64 = 0.5;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| invalid("Select a cutter for this rotary finish".into()))?;
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let number = |param: &Param<f64>| {
            param.first_number([
                operation.overrides.get(param.key()),
                param.get_resolved(&operation.params),
                param.get(calculated),
            ])
        };
        let required = |param: &Param<f64>| {
            number(param)
                .ok_or_else(|| invalid(format!("Rotary finish requires a finite {}", param.key())))
        };
        let feed = required(&FEED)?;
        let plunge = required(&PLUNGE)?;
        let rpm = required(&SPINDLE_RPM)?;
        let stepover = required(&STEPOVER)?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 || stepover <= 0.0 {
            return Err(invalid(
                "Rotary finish feeds, spindle speed and stepover must be positive".into(),
            ));
        }
        let geometry = input.geometry;
        // The finish turns about the rotary that carries the part, so the
        // machine model includes it even on a controller without TCP.
        let machine = crate::catalogs::job_machine_model(input.job).map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        // Arc zero faces the spindle at the setup's home orientation.
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        let faces: Vec<u32> = geometry["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|face| {
                face.as_u64()
                    .and_then(|face| u32::try_from(face).ok())
                    .ok_or_else(|| invalid(format!("Face {face} is not in the part")))
            })
            .collect::<Result<_, _>>()?;
        if faces.is_empty() {
            return Err(invalid(
                "Pick the faces around the rotary axis to finish".into(),
            ));
        }
        // Measure the picked faces about the rotary: where they lie along
        // it, and how close to and far from it they come.
        let mesh = input.part_mesh().map_err(invalid)?;
        let probe = WrapFrame::about_part_rotary(&machine, &mount, 1.0, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let (mut axial, mut radial) = ([f64::INFINITY, f64::NEG_INFINITY], [f64::INFINITY, 0.0]);
        for &face in &faces {
            let mut any = false;
            for index in mesh
                .face_triangle_ranges(FaceId(face))
                .iter()
                .cloned()
                .flatten()
            {
                let Some(triangle) = mesh.triangles().get(index as usize) else {
                    continue;
                };
                for &vertex in triangle {
                    let point = mesh.vertices()[vertex as usize];
                    let (along, distance) = probe.cylindrical(point);
                    axial = [axial[0].min(along), axial[1].max(along)];
                    radial = [radial[0].min(distance), radial[1].max(distance)];
                    any = true;
                }
            }
            if !any {
                return Err(invalid(format!("Face {face} has no surface to finish")));
            }
        }
        // The reference cylinder is the smallest one around the picked faces.
        let envelope = radial[1];
        let frame = WrapFrame::about_part_rotary(&machine, &mount, envelope, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let (selection, arc) =
            super::rotary_finish::selection(&frame, geometry, &faces).map_err(invalid)?;
        frame
            .check_reachable(&machine, &mount, arc.clone(), REACH_TOLERANCE_RAD)
            .map_err(|error| invalid(error.to_string()))?;
        let level = radial[0] - envelope - GUIDE_CLEARANCE_MM;
        if envelope + level <= 0.0 {
            return Err(invalid(
                "The picked faces reach the rotary axis; finish them at an index instead".into(),
            ));
        }
        // One level from the bar's surface, or the envelope without bar
        // stock: a turn of ramp that takes off what a rough left, then the
        // rings as one continuous pass, so no ring has to enter through that
        // stock on its own.
        let stock = input.stock.bar(input.part.bbox).map_err(invalid)?;
        let top_level = stock.map_or(0.0, |bar| (bar.radius - envelope).max(0.0));
        let pattern = RotaryRough {
            finish: RotaryFinish {
                style: FinishStyle::Rings,
                axial,
                start_arc: *arc.start(),
                level,
                envelope_radius: envelope,
                stepover: Stepover::Distance(stepover),
                // Alternating rings keep the rotary from winding up.
                direction: LineDirection::Zigzag,
            },
            top_level,
            stepdown: top_level - level,
        };
        let job = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool.into()),
            chart: frame.chart(),
            region: None,
            pattern: &pattern,
            policy: &ChartNormal,
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: level,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: 2.0,
            parameters: Default::default(),
        };
        let mut planned = chain(
            &job.with_selection(&selection).as_input(),
            LinkOptions {
                // The rings ride up onto the part where it stands above the
                // level; the tool stays down across those changes.
                join_contact_transitions: true,
                ..finish::link_options()
            },
        )?;
        planned.spindle_rpm = Some(rpm);
        Ok(planned)
    }
}

/// Apply the geometric limits in the same cylindrical coordinates as the
/// ring guides. A picked face remains the actual surface contact target.
pub(super) fn selection(
    frame: &WrapFrame,
    geometry: &Value,
    faces: &[u32],
) -> Result<
    (
        chipwise_camcore::select::Selection,
        std::ops::RangeInclusive<f64>,
    ),
    String,
> {
    use chipwise_camcore::select::{
        Boundary, BoundaryGeometry, Selection, Target, ToolContainment,
    };
    use chipwise_geom::Point3;
    let period = std::f64::consts::TAU * frame.radius();
    let Some(value) = geometry.get("part_chains") else {
        return Ok((Selection::default(), 0.0..=period));
    };
    let paths: Vec<Vec<Point3>> = serde_json::from_value(value.clone())
        .map_err(|error| format!("Invalid rotary chains: {error}"))?;
    let (mut region, around) = frame
        .project_loops(&paths)
        .map_err(|error| error.to_string())?;
    let mut bounds = region.bounds();
    let arc = bounds.min.y..=bounds.max.y;
    if around {
        // The seam between copies is not a material wall. Offset a continuous
        // band so cutter-footprint checks remain valid across that seam.
        bounds.min.y -= period / 2.0;
        bounds.max.y += period / 2.0;
        region = chipwise_camcore::select::copy_to_bounds(
            frame.chart(),
            &region,
            bounds,
            Default::default(),
        )
        .map_err(|error| error.to_string())?;
    }
    let loops = region
        .components()
        .iter()
        .flat_map(|component| {
            std::iter::once(component.outer.clone()).chain(component.holes.iter().cloned())
        })
        .collect();
    let selection = Selection {
        target: Target::Faces(faces.iter().copied().map(FaceId).collect()),
        containment: vec![Boundary {
            geometry: BoundaryGeometry::ChartLoops(loops),
            tool: ToolContainment::Inside,
            offset: 0.0,
        }],
        ..Selection::default()
    };
    Ok((selection, arc))
}
