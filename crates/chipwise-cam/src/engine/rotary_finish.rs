//! Finishing passes around the rotary axis that carries the part.

use chipwise_camcore::{
    axis::ChartNormal,
    chart::ChartGeometry,
    link::LinkOptions,
    pattern::{LineDirection, Pattern},
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{FaceId, Unit3, Vec3};
use chipwise_ops_rotary::{
    finish::{self, FinishStyle, RotaryFinish, RotaryRough, Stepover},
    wrapped::WrapFrame,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::spec::params::{
    BAND_END, BAND_START, FEED, PLUNGE, Param, ROTARY_EXTENT, SPINDLE_RPM, STEPOVER,
};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};

/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;
/// Guides start this far inside the lowest point of the picked faces, in
/// millimetres, so the cutter is always dropped onto the surface.
const GUIDE_CLEARANCE_MM: f64 = 0.5;

pub(super) struct Planner;

/// The picked faces measured about the rotary that carries the part.
pub(super) struct PickedBand {
    pub faces: Vec<u32>,
    /// First and last position along the axis, after the band offsets.
    pub axial: [f64; 2],
    /// Nearest and farthest distance from the axis.
    pub radial: [f64; 2],
    /// The sector the faces span, as a start angle from the seam and a
    /// sweep in radians, or `None` when they go all the way around.
    pub sector: Option<[f64; 2]>,
}

impl PickedBand {
    pub fn measure(
        input: &NextPlanInput<'_>,
        machine: &chipwise_kinematics::MachineModel,
        mount: &chipwise_kinematics::Setup,
        seam: Unit3,
        verb: &str,
    ) -> Result<Self, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let faces: Vec<u32> = input.geometry["faces"]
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
            return Err(invalid(format!(
                "Pick the faces around the rotary axis for {verb}"
            )));
        }
        // Measure the picked faces about the rotary: where they lie along
        // it, how close to and far from it they come, and which way round.
        let mesh = input.part_mesh().map_err(invalid)?;
        let probe = WrapFrame::about_part_rotary(machine, mount, 1.0, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let (mut axial, mut radial) = ([f64::INFINITY, f64::NEG_INFINITY], [f64::INFINITY, 0.0]);
        let mut corners = Vec::new();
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
                let mut angles = [0.0; 3];
                for (angle, &vertex) in angles.iter_mut().zip(triangle) {
                    let point = mesh.vertices()[vertex as usize];
                    let (along, distance) = probe.cylindrical(point);
                    axial = [axial[0].min(along), axial[1].max(along)];
                    radial = [radial[0].min(distance), radial[1].max(distance)];
                    // Arc at radius 1 is the angle from the seam.
                    *angle = probe
                        .chart()
                        .to_chart(point)
                        .map_err(|error| invalid(error.to_string()))?
                        .y;
                }
                corners.push(angles);
                any = true;
            }
            if !any {
                return Err(invalid(format!("Face {face} has no surface for {verb}")));
            }
        }
        let offset = |param: &Param<f64>, name: &str| match parameter(operation, param) {
            None => Ok(0.0),
            value => param
                .decode(value)
                .ok_or_else(|| invalid(format!("The band {name} offset must be a length"))),
        };
        // Offsets follow the rotary axis: a positive start offset narrows
        // the band, a positive end offset widens it.
        let axial = [
            axial[0] + offset(&BAND_START, "start")?,
            axial[1] + offset(&BAND_END, "end")?,
        ];
        if axial[0] >= axial[1] {
            return Err(invalid(format!(
                "The band offsets leave no band: it would run from {:.3} to {:.3} mm along the axis",
                axial[0], axial[1]
            )));
        }
        Ok(Self {
            faces,
            axial,
            radial,
            sector: finish::covered_sector(corners),
        })
    }
}

fn parameter<'a, T: ?Sized>(
    operation: &'a crate::Operation,
    param: &Param<T>,
) -> Option<&'a Value> {
    operation
        .overrides
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params))
        .filter(|value| !value.is_null())
}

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
        // The finish turns about the rotary that carries the part, so the
        // machine model includes it even on a controller without TCP.
        let machine = crate::catalogs::job_machine_model(input.job).map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        // Arc zero faces the spindle at the setup's home orientation.
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        let picked = PickedBand::measure(&input, &machine, &mount, seam, "the finish")?;
        // A suggested finish around the whole bar is a full turn unless the
        // operation says otherwise.
        let suggested = ROTARY_EXTENT
            .get(calculated)
            .filter(|value| !value.is_null());
        let extent = match parameter(operation, &ROTARY_EXTENT).or(suggested) {
            None => "picked",
            value => ROTARY_EXTENT
                .decode(value)
                .ok_or_else(|| invalid("Choose picked faces or a full turn".into()))?,
        };
        // Picked faces finish only the sector they span; a full turn is
        // chosen, never widened to from a partial pick.
        let sector = match extent {
            "full_turn" => None,
            _ => picked.sector,
        };
        let (axial, radial) = (picked.axial, picked.radial);
        // The reference cylinder is the smallest one around the picked faces.
        let envelope = radial[1];
        let frame = WrapFrame::about_part_rotary(&machine, &mount, envelope, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let (selection, arc) = selection(&frame, input.geometry, &picked.faces).map_err(invalid)?;
        let boundary_sweep = arc.end() - arc.start();
        let period = std::f64::consts::TAU * envelope;
        // Start within the shorter angular range. The contact target and the
        // projected boundary still clip every pass to their intersection.
        let sector = match sector {
            Some([start, sweep]) if sweep * envelope <= boundary_sweep => {
                Some([start * envelope, sweep * envelope])
            }
            _ if boundary_sweep < period => Some([*arc.start(), boundary_sweep]),
            _ => None,
        };
        let [start_arc, sweep] = sector.unwrap_or([0.0, period]);
        frame
            .check_reachable(
                &machine,
                &mount,
                start_arc..=start_arc + sweep,
                REACH_TOLERANCE_RAD,
            )
            .map_err(|error| invalid(error.to_string()))?;
        let level = radial[0] - envelope - GUIDE_CLEARANCE_MM;
        if envelope + level <= 0.0 {
            return Err(invalid(
                "The picked faces reach the rotary axis; finish them at an index instead".into(),
            ));
        }
        let layout = RotaryFinish {
            style: FinishStyle::Rings,
            axial,
            start_arc,
            sweep: sector.map(|_| sweep),
            level,
            envelope_radius: envelope,
            stepover: Stepover::Distance(stepover),
            // Alternating rings keep the rotary from winding up.
            direction: LineDirection::Zigzag,
        };
        // A full turn starts one level from the bar's surface, or the
        // envelope without bar stock: a turn of ramp that takes off what a
        // rough left, then the rings as one continuous pass, so no ring has
        // to enter through that stock on its own. A sector cuts arcs to and
        // fro across it.
        let stock = input.stock.bar(input.part.bbox).map_err(invalid)?;
        let top_level = stock.map_or(0.0, |bar| (bar.radius - envelope).max(0.0));
        let turning;
        let pattern: &dyn Pattern = match sector {
            Some(_) => &layout,
            None => {
                turning = RotaryRough {
                    finish: layout,
                    top_level,
                    stepdown: top_level - level,
                };
                &turning
            }
        };
        let job = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool.into()),
            chart: frame.chart(),
            region: None,
            pattern,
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
