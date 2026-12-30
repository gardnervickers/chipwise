//! Finishing passes around the rotary axis that carries the part.

mod coverage;
mod cylinder;
mod sector;

use chipwise_camcore::{
    axis::ChartNormal,
    chart::ChartGeometry,
    pattern::{LineDirection, Pattern},
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_geom::{FaceId, Point2, Unit3, Vec3};
use chipwise_ops_rotary::{
    finish::{
        self, FinishStyle, HelicalFinish, OneWayLines, RotaryFinish, RowEntry, SectorRows, Stepover,
    },
    offset::{AlongTool, OffsetNormal},
    reach::{self, ReachMap, ReachOptions},
    rows,
    wrapped::WrapFrame,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use super::PlanOperation;
use super::spec::params::{
    BAND_END, BAND_END_FROM, BAND_START, BAND_START_FROM, CONTACT_OFFSET, FEED, LINKING,
    MAX_CUSP_HEIGHT, PLUNGE, Param, ROTARY_EXTENT, ROTARY_LAYOUT, SPINDLE_RPM, STEPOVER,
};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::intent::{RotaryBandIntent, RotaryBoundary, RotaryFinishIntent, RotaryFrame};
use crate::operation_targets::{ResolvedChains, picked_rotary_faces};

/// Angular tolerance for holding the tool radial, in radians.
const REACH_TOLERANCE_RAD: f64 = 1e-6;
/// Guides start this far inside the lowest point of the picked faces, in
/// millimetres, so the cutter is always dropped onto the surface.
const GUIDE_CLEARANCE_MM: f64 = 0.5;

pub(super) struct Planner;

/// The picked faces measured about the rotary that carries the part.
pub(super) struct PickedBand {
    /// The picked faces that run around the rotary axis.
    pub faces: Vec<u32>,
    /// Picked faces left out because they do not run around the axis, such
    /// as an end face across it or a bore through it.
    pub dropped: Vec<u32>,
    /// Picked faces around the axis that the tool cannot reach held radial
    /// to it, such as the walls of a slot along the bar.
    pub unreached: Vec<u32>,
    /// First and last position along the axis, after the band offsets.
    pub axial: [f64; 2],
    /// Nearest and farthest distance from the axis.
    pub radial: [f64; 2],
    /// The sector the faces span, as a start angle from the seam and a
    /// sweep in radians, or `None` when they go all the way around.
    pub sector: Option<[f64; 2]>,
    /// How the band stops short of the chuck, when it does.
    pub chuck_note: Option<String>,
}

/// Distance every part of the tool keeps from the chuck beyond the setup's
/// own fixture clearance, in mm, as Adaptive keeps off it.
const KEEP_OFF_MM: f64 = 1.0;

/// The widest radius of the assembly within `reach` of its tip, in mm.
fn holder_width(assembly: &chipwise_cutter::Assembly, reach: f64) -> f64 {
    if !(reach > 0.0) {
        return 0.0;
    }
    let steps = (reach / 0.25).ceil().min(4096.0) as usize;
    (0..=steps)
        .filter_map(|i| assembly.radius_at(reach * i as f64 / steps as f64))
        .fold(0.0, f64::max)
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
        let faces = picked_rotary_faces(input.geometry).map_err(invalid)?;
        if faces.is_empty() {
            return Err(invalid(format!(
                "Pick the faces around the rotary axis for {verb}"
            )));
        }
        Self::measure_faces(input, machine, mount, seam, verb, faces)
    }

    /// Measure these faces of the part about the rotary.
    pub fn measure_faces(
        input: &NextPlanInput<'_>,
        machine: &chipwise_kinematics::MachineModel,
        mount: &chipwise_kinematics::Setup,
        seam: Unit3,
        verb: &str,
        faces: Vec<u32>,
    ) -> Result<Self, NextPlanError> {
        let operation = input.operation;
        let invalid = |message: String| super::input_error(operation, message);
        let mesh = input.part_mesh().map_err(invalid)?;
        let probe = WrapFrame::about_part_rotary(machine, mount, 1.0, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let finishing = operation.kind() == super::spec::targets::ROTARY_FINISH;
        let (faces, dropped): (Vec<u32>, Vec<u32>) = faces.into_iter().partition(|&face| {
            if finishing {
                has_radial_surface(mesh, face, probe.axis())
            } else {
                runs_around(mesh, face, probe.axis())
            }
        });
        if finishing && explicitly_picked(input) && !dropped.is_empty() {
            return Err(invalid(format!(
                "Picked faces ({}) lie across this setup's rotary axis. Remove these faces from Rotary Finish and evaluate them in an indexed setup.",
                face_ids(&dropped)
            )));
        }
        if faces.is_empty() {
            return Err(invalid(format!(
                "None of the picked faces runs around the rotary axis for {verb}"
            )));
        }
        // Measure the picked faces about the rotary: where they lie along
        // it, how close to and far from it they come, and which way round.
        let (mut axial, mut radial) = ([f64::INFINITY, f64::NEG_INFINITY], [f64::INFINITY, 0.0]);
        let mut corners = Vec::new();
        let (u, v) = probe.axis().any_orthonormal_pair();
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
                let mut projected = [Point2::ZERO; 3];
                for (i, &vertex) in triangle.iter().enumerate() {
                    let point = mesh.vertices()[vertex as usize];
                    let (along, distance) = probe.cylindrical(point);
                    axial = [axial[0].min(along), axial[1].max(along)];
                    radial[1] = radial[1].max(distance);
                    let delta = point - probe.origin();
                    projected[i] = Point2::new(delta.dot(u.get()), delta.dot(v.get()));
                    // Arc at radius 1 is the angle from the seam.
                    angles[i] = probe
                        .chart()
                        .to_chart(point)
                        .map_err(|error| invalid(error.to_string()))?
                        .y;
                }
                radial[0] = radial[0].min(inner_radius(projected));
                corners.push(angles);
                any = true;
            }
            if !any {
                return Err(invalid(format!("A picked face has no surface for {verb}")));
            }
        }
        let offset = |param: &Param<f64>, name: &str| match parameter(operation, param) {
            None => Ok(0.0),
            value => param
                .decode(value)
                .ok_or_else(|| invalid(format!("The band {name} offset must be a length"))),
        };
        // Each end of the band is taken from the picked faces, the part or
        // the stock, as Fusion's Front and Back modes are.
        let mut ends = [axial; 2];
        for (index, param) in [&BAND_START_FROM, &BAND_END_FROM].into_iter().enumerate() {
            let from = match parameter(operation, param) {
                None => "picked",
                value => param.decode(value).ok_or_else(|| {
                    invalid("Choose picked faces, the part end or the stock end".into())
                })?,
            };
            ends[index] = match from {
                "model" => along_range(&probe, mesh.vertices().iter().copied()),
                "stock" => {
                    let stock = input.stock_bounds;
                    let corners = (0..8).map(|corner: usize| {
                        let pick = |i: usize| {
                            if corner >> i & 1 == 0 {
                                stock.min[i]
                            } else {
                                stock.max[i]
                            }
                        };
                        chipwise_geom::Point3::new(pick(0), pick(1), pick(2))
                    });
                    along_range(&probe, corners)
                }
                _ => axial,
            };
        }
        // Offsets follow the rotary axis: a positive start offset narrows
        // the band, a positive end offset widens it.
        let axial = [
            ends[0][0] + offset(&BAND_START, "start")?,
            ends[1][1] + offset(&BAND_END, "end")?,
        ];
        if !axial.into_iter().chain(radial).all(f64::is_finite) {
            return Err(invalid("The picked band must have finite extents".into()));
        }
        if axial[0] >= axial[1] {
            return Err(invalid(format!(
                "The band offsets leave no band: it would run from {:.3} to {:.3} mm along the axis",
                axial[0], axial[1]
            )));
        }
        Ok(Self {
            faces,
            dropped,
            unreached: Vec::new(),
            axial,
            radial,
            sector: finish::covered_sector(corners),
            chuck_note: None,
        })
    }
}

impl PickedBand {
    pub fn intent(
        &self,
        requested_axial_mm: [f64; 2],
        frame: &WrapFrame,
        input: &NextPlanInput<'_>,
    ) -> Result<RotaryBandIntent, String> {
        let boundary = ResolvedChains::read(input.geometry)?
            .map(|mut resolved| {
                resolved.project(input.part, frame, input.job().finish_tolerance_mm())?;
                let ResolvedChains { chains, paths } = resolved;
                if chains.iter().any(|chain| !chain.closed) {
                    return Err("Select closed chains for the rotary machining boundary.".into());
                }
                let (region, around) = frame
                    .project_loops(&paths)
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>(RotaryBoundary {
                    chains,
                    region,
                    around,
                })
            })
            .transpose()?;
        let ids = |faces: &[u32]| faces.iter().copied().map(FaceId).collect();
        Ok(RotaryBandIntent {
            faces: ids(&self.faces),
            across_axis: ids(&self.dropped),
            unreached: ids(&self.unreached),
            requested_axial_mm,
            axial_mm: self.axial,
            radial_mm: self.radial,
            face_sector_rad: self.sector,
            boundary,
        })
    }

    /// The notes naming faces left out, for the toolpath's readiness notes.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if !self.dropped.is_empty() {
            notes.push(format!(
                "Left out {}: not around the rotary axis",
                face_list(&self.dropped)
            ));
        }
        if !self.unreached.is_empty() {
            notes.push(format!(
                "Left out {}: this tool cannot reach them from around the axis; finish them at an index",
                face_list(&self.unreached)
            ));
        }
        notes.extend(self.chuck_note.clone());
        notes
    }

    /// The band of only the faces the tool reaches on a reach map, naming
    /// the others. Refuses when none is reached.
    pub fn keep_reached(
        self,
        reached: &[u32],
        input: &NextPlanInput<'_>,
        machine: &chipwise_kinematics::MachineModel,
        mount: &chipwise_kinematics::Setup,
        seam: Unit3,
        verb: &str,
    ) -> Result<Self, NextPlanError> {
        let (faces, unreached): (Vec<u32>, Vec<u32>) = self
            .faces
            .iter()
            .partition(|face| reached.binary_search(face).is_ok());
        if unreached.is_empty() {
            return Ok(self);
        }
        if explicitly_picked(input) {
            return Err(super::input_error(
                input.operation,
                format!(
                    "Rotary Finish could not find radial cutting contact with this tool on picked faces ({}). Try a smaller tool or evaluate these faces in an indexed setup.",
                    face_ids(&unreached)
                ),
            ));
        }
        if faces.is_empty() {
            return Err(super::input_error(
                input.operation,
                format!(
                    "This tool cannot reach any of the picked faces from around the rotary axis for {verb}. Finish them at an index or pick a smaller tool"
                ),
            ));
        }
        Ok(Self {
            dropped: self.dropped,
            unreached,
            ..Self::measure_faces(input, machine, mount, seam, verb, faces)?
        })
    }

    /// The band shortened so the tool, held radial to the axis, keeps off
    /// the chuck and tailstock holding the bar: an end of the band near one
    /// stops short of it by the widest part of the assembly that comes
    /// within its reach of the axis, and the fixture clearance (#343).
    /// Refuses when nothing of the band is left.
    pub fn clear_of_chuck(
        mut self,
        input: &NextPlanInput<'_>,
        machine: &chipwise_kinematics::MachineModel,
        mount: &chipwise_kinematics::Setup,
        seam: Unit3,
        assembly: &chipwise_cutter::Assembly,
        verb: &str,
    ) -> Result<Self, NextPlanError> {
        let invalid = |message: String| super::input_error(input.operation, message);
        let holders = environment::collect_fixture_meshes(input.resolved_setup, |item| {
            item["source"] == "chuck"
        })
        .map_err(invalid)?;
        if holders.is_empty() {
            return Ok(self);
        }
        let probe = WrapFrame::about_part_rotary(machine, mount, 1.0, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let [low, high] = self.axial;
        let mut axial = self.axial;
        let mut ends = ["chuck"; 2];
        let centre: Option<crate::fixtures::LiveCentre> = input.resolved_setup["fixtures"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|item| item.get("liveCentre"))
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()
            .map_err(|error| invalid(error.to_string()))?;
        for holder in &holders {
            let [start, end] = along_range(&probe, holder.mesh.vertices().iter().copied());
            let reach = holder
                .mesh
                .vertices()
                .iter()
                .map(|&point| probe.cylindrical(point).1)
                .fold(0.0, f64::max);
            // The tool points away from the axis from the band's nearest
            // radius, so only the part of it within the holder's reach of
            // the axis can meet it.
            let width = holder_width(assembly, reach - self.radial[0]);
            if width <= 0.0 {
                continue;
            }
            let margin = holder.clearance_mm.max(KEEP_OFF_MM);
            let tail = holder.name == "tailstock";
            let setback = centre
                .as_ref()
                .filter(|_| tail)
                .map_or(0., |centre| centre.setback(self.radial[0] - margin));
            let keep_off = width + margin - setback;
            let name = if tail { "tailstock" } else { "chuck" };
            if start + end < low + high {
                if end + keep_off > axial[0] {
                    axial[0] = end + keep_off;
                    ends[0] = name;
                }
            } else if start - keep_off < axial[1] {
                axial[1] = start - keep_off;
                ends[1] = name;
            }
        }
        if axial == self.axial {
            return Ok(self);
        }
        if axial[0] >= axial[1] {
            if ends.contains(&"tailstock") {
                return Err(invalid(format!(
                    "The tailstock leaves no room for {verb} on the picked faces. Check the support dimensions or choose a different tool."
                )));
            }
            return Err(invalid(format!(
                "The chuck leaves no room for {verb}. The tool would reach its jaws everywhere on the picked faces. Check the grip or choose a different tool."
            )));
        }
        self.chuck_note = Some(
            [axial[0] - low, high - axial[1]]
                .into_iter()
                .zip(ends)
                .filter(|(short, _)| *short > 0.)
                .map(|(short, fixture)| {
                    format!("Stops {} mm short of the {fixture}", crate::plan::r(short))
                })
                .collect::<Vec<_>>()
                .join(". "),
        );
        self.axial = axial;
        Ok(self)
    }

    /// The planned operation with the notes on faces left out, if any.
    pub fn annotate(&self, mut planned: PlannedOperation) -> PlannedOperation {
        for note in self.notes() {
            let limit_notes = super::contour::bands::LIMIT_NOTES;
            let execution = planned
                .execution
                .get_or_insert_with(|| super::OperationExecution {
                    readouts: serde_json::json!({}),
                    notes: Vec::new(),
                });
            let lines = &mut execution.readouts[limit_notes];
            match lines.as_array_mut() {
                Some(lines) => lines.push(note.clone().into()),
                None => *lines = serde_json::json!([note.clone()]),
            }
            execution.notes.push(note);
        }
        if let (Some(note), Some(execution)) = (&self.chuck_note, &mut planned.execution) {
            execution.readouts["rotaryStop"] = serde_json::json!(note);
        }
        planned
    }
}

/// Distance to the projected triangle. A flat parallel to the rotary can
/// project to just a segment with its nearest point between two corners.
fn inner_radius([a, b, c]: [Point2; 3]) -> f64 {
    let edges = [(a, b), (b, c), (c, a)];
    let sides = edges.map(|(p, q)| p.perp_dot(q));
    if sides.iter().all(|&side| side > 0.) || sides.iter().all(|&side| side < 0.) {
        return 0.;
    }
    edges
        .into_iter()
        .map(|(p, q)| {
            let edge = q - p;
            let squared = edge.length_squared();
            if squared == 0. {
                return p.length();
            }
            let t = (-p.dot(edge) / squared).clamp(0., 1.);
            (p + edge * t).length()
        })
        .fold(f64::INFINITY, f64::min)
}

/// First and last position of `points` along the rotary axis.
fn along_range(probe: &WrapFrame, points: impl Iterator<Item = chipwise_geom::Point3>) -> [f64; 2] {
    points.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], point| {
        let (along, _) = probe.cylindrical(point);
        [low.min(along), high.max(along)]
    })
}

/// Largest share of a face's surface normal along the axis for it to count
/// as running around the axis. Tessellation tilts normals a little.
const AROUND_AXIS_NORMAL: f64 = 0.3;

/// Whether every triangle of a face faces away from the axis rather than
/// along it.
fn runs_around(mesh: &chipwise_geom::TriMesh, face: u32, axis: Unit3) -> bool {
    let vertices = mesh.vertices();
    mesh.face_triangle_ranges(FaceId(face))
        .iter()
        .cloned()
        .flatten()
        .filter_map(|index| mesh.triangles().get(index as usize))
        .all(|&[a, b, c]| {
            let [a, b, c] = [a, b, c].map(|vertex| vertices[vertex as usize]);
            let normal = (b - a).cross(c - a);
            let length = normal.length();
            length <= 1e-12 || (normal.dot(axis.get()) / length).abs() <= AROUND_AXIS_NORMAL
        })
}

/// A transverse cap has no area facing a tool held radially, regardless
/// of the cap's position. Leave positive-area sloped or blended patches
/// to the reach map, which evaluates the actual cutter and occlusion.
fn has_radial_surface(mesh: &chipwise_geom::TriMesh, face: u32, axis: Unit3) -> bool {
    let vertices = mesh.vertices();
    mesh.face_triangle_ranges(FaceId(face))
        .iter()
        .cloned()
        .flatten()
        .filter_map(|index| mesh.triangles().get(index as usize))
        .any(|&[a, b, c]| {
            let [a, b, c] = [a, b, c].map(|vertex| vertices[vertex as usize]);
            let normal = (b - a).cross(c - a);
            let area2 = normal.length();
            area2 > 0.0 && normal.cross(axis.get()).length() > area2 * 1e-9
        })
}

fn explicitly_picked(input: &NextPlanInput<'_>) -> bool {
    input
        .operation
        .targets()
        .is_some_and(|targets| !targets.faces.is_empty())
        || input.geometry.get("target_key").is_none()
}

fn face_ids(faces: &[u32]) -> String {
    faces
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Which ends of a sector are open, so its arcs may run past them: beyond
/// the edge, within the cutter's radius and along the band, the part stands
/// no higher than the picked faces do at the edge. A wall rising past the
/// edge closes it.
fn open_edges(
    mesh: &chipwise_geom::TriMesh,
    frame: &WrapFrame,
    picked: &[u32],
    axial: [f64; 2],
    edges: [f64; 2],
    reach: f64,
    envelope: f64,
) -> Result<[bool; 2], String> {
    const RISE_MM: f64 = 0.05;
    let period = std::f64::consts::TAU * envelope;
    let vertices = mesh.vertices();
    // Per side: the picked faces' height at the edge and the part's height
    // just past it.
    let mut edge_height = [0.0_f64; 2];
    let mut past_height = [0.0_f64; 2];
    for (index, triangle) in mesh.triangles().iter().enumerate() {
        let face = mesh.face_of()[index].0;
        let mut corners = Vec::with_capacity(3);
        for &vertex in triangle {
            let point = vertices[vertex as usize];
            let (along, distance) = frame.cylindrical(point);
            let arc = frame
                .chart()
                .to_chart(point)
                .map_err(|error| error.to_string())?
                .y;
            corners.push((along, distance, arc));
        }
        // Long triangles of a round can span the whole band.
        if corners.iter().all(|&(along, ..)| along < axial[0])
            || corners.iter().all(|&(along, ..)| along > axial[1])
        {
            continue;
        }
        let own = picked.contains(&face);
        for side in 0..2 {
            // Arc measured outward from the edge, signed: before the start,
            // past the end.
            let outward = |arc: f64| {
                let delta = (arc - edges[side] + period / 2.0).rem_euclid(period) - period / 2.0;
                if side == 0 { -delta } else { delta }
            };
            let pasts: Vec<f64> = corners.iter().map(|&(_, _, arc)| outward(arc)).collect();
            let (low, high) = pasts
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &past| {
                    (low.min(past), high.max(past))
                });
            if high - low >= period / 2.0 {
                continue;
            }
            for (&(_, distance, _), &past) in corners.iter().zip(&pasts) {
                if own && past.abs() <= reach {
                    edge_height[side] = edge_height[side].max(distance);
                }
                if !own && past > -1e-6 && past <= reach {
                    past_height[side] = past_height[side].max(distance);
                }
            }
        }
    }
    Ok([0, 1].map(|side| past_height[side] <= edge_height[side] + RISE_MM))
}

/// Operation override that asks a rotary finish for its cost only, without
/// laying out a toolpath.
pub const ESTIMATE_ONLY: &str = "rotary_estimate_only";

/// Readout key for the finish's rows and time estimated from the reach map.
pub const ROTARY_ESTIMATE: &str = "rotaryEstimate";

/// Ridge left between rows when the operation gives none and the stepover
/// leaves a lower one on a plane, in millimetres.
const DEFAULT_RIDGE_MM: f64 = 0.01;
/// Largest step between rows when the operation gives no stepover, as a
/// share of the cutter's width.
const WIDEST_STEP_SHARE: f64 = 0.9;
/// Smallest step between rows, as a share of the largest.
const LEAST_STEP_SHARE: f64 = 0.05;

/// The farthest the part reaches from the rotary axis, in millimetres.
fn part_radius(input: &NextPlanInput<'_>, frame: &WrapFrame) -> Result<f64, String> {
    Ok(input
        .part_mesh()?
        .vertices()
        .iter()
        .map(|&point| frame.cylindrical(point).1)
        .fold(0.0, f64::max))
}

/// The farthest the part or its stock reaches from the rotary axis, in
/// millimetres: the bar's radius, or the corners of the stock's box.
fn travel_radius(
    input: &NextPlanInput<'_>,
    frame: &WrapFrame,
    bar: Option<f64>,
) -> Result<f64, String> {
    let [min, max] = [input.stock_bounds.min, input.stock_bounds.max];
    let stock = bar.unwrap_or_else(|| {
        (0..8)
            .map(|corner: usize| {
                let pick = |i: usize| if corner >> i & 1 == 0 { min[i] } else { max[i] };
                frame
                    .cylindrical(chipwise_geom::Point3::new(pick(0), pick(1), pick(2)))
                    .1
            })
            .fold(0.0, f64::max)
    });
    Ok(part_radius(input, frame)?.max(stock))
}

/// Chart level of the tool on the part where a row starts: the lowest
/// contact of the reach map's drop lines next to it, or `level` where the
/// tool meets nothing there.
fn surface_at(map: &ReachMap, along: f64, arc: f64, envelope: f64, level: f64) -> f64 {
    let [first, last] = map.axial;
    let rows = map.rows.saturating_sub(1).max(1) as f64;
    let row = ((along - first) / (last - first).max(f64::EPSILON) * rows)
        .round()
        .clamp(0.0, rows) as usize;
    let turn = std::f64::consts::TAU;
    let column = ((arc / envelope).rem_euclid(turn) / turn * map.columns as f64).round() as usize;
    let mut lowest = f64::INFINITY;
    for row in row.saturating_sub(1)..=(row + 1).min(map.rows - 1) {
        for step in 0..5 {
            let cell = map.at(row, column + map.columns + step - 2);
            if cell.face.is_some() {
                lowest = lowest.min(cell.radius - envelope);
            }
        }
    }
    if lowest.is_finite() {
        lowest.max(level)
    } else {
        level
    }
}

/// Height above the part and stock at which one-way lines travel back, mm.
const LINE_CLEARANCE_MM: f64 = 0.5;
/// Length along the axis over which one-way lines ramp in and rise out, mm.
const LINE_RAMP_MM: f64 = 2.0;

/// Distance between the reach map's drop lines, as a share of the cutter's
/// radius, and its finest and coarsest values in millimetres.
const REACH_SPACING: (f64, [f64; 2]) = (0.25, [0.1, 0.5]);

/// The tool's reach about the rotary over a band, with room for the cutter
/// beyond each end.
fn reach_map(
    input: &NextPlanInput<'_>,
    tool: &str,
    machine: &chipwise_kinematics::MachineModel,
    mount: &chipwise_kinematics::Setup,
    seam: Unit3,
    [first, last]: [f64; 2],
    offset: f64,
) -> Result<ReachMap, NextPlanError> {
    let invalid = |message: String| super::input_error(input.operation, message);
    let mesh = input.part_mesh().map_err(invalid)?;
    let assembly = input.assembly(tool).map_err(invalid)?;
    let frame = WrapFrame::about_part_rotary(machine, mount, 1.0, seam)
        .map_err(|error| invalid(error.to_string()))?;
    let radius = assembly.cutter().profile().max_radius();
    let outside = mesh
        .vertices()
        .iter()
        .map(|&point| frame.cylindrical(point).1)
        .fold(0.0, f64::max)
        + 1.0;
    let bvh = chipwise_geom::Bvh::new(mesh);
    let locator = chipwise_contact::Locator::from_profile(
        &bvh,
        assembly.profile(),
        0.0,
        &chipwise_geom::tolerance::ToleranceBudget::finishing(),
    )
    .map_err(|error| invalid(error.to_string()))?;
    let (share, [finest, coarsest]) = REACH_SPACING;
    ReachMap::build(
        &locator,
        mesh,
        &reach::Axis {
            origin: frame.origin(),
            direction: frame.axis(),
            seam,
        },
        &ReachOptions {
            axial: [first - radius, last + radius],
            spacing: (share * radius).clamp(finest, coarsest),
            outside,
            offset,
        },
    )
    .map_err(invalid)
}

/// The viewport shows which faces were picked; their native numbers mean
/// nothing to a machinist.
fn face_list(faces: &[u32]) -> String {
    match faces.len() {
        1 => "1 picked face".into(),
        n => format!("{n} picked faces"),
    }
}

fn parameter<'a, T: ?Sized>(operation: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params()))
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
        let along = match parameter(operation, &ROTARY_LAYOUT) {
            None => false,
            value => match ROTARY_LAYOUT.decode(value) {
                Some("around") => false,
                Some("along") => true,
                _ => return Err(invalid("Choose passes around or along the axis".into())),
            },
        };
        let one_way = match parameter(operation, &LINKING) {
            None => true,
            value => LINKING.decode(value) != Some("zigzag"),
        };
        let calculated = operation.calculated();
        // A suggested finish around the whole bar is a full turn unless the
        // operation says otherwise.
        let suggested = ROTARY_EXTENT
            .get(calculated)
            .filter(|value| !value.is_null());
        let extent = match parameter(operation, &ROTARY_EXTENT).or(suggested) {
            None => "picked",
            value => ROTARY_EXTENT
                .decode(value)
                .filter(|v| matches!(*v, "picked" | "full_turn" | "sector"))
                .ok_or_else(|| {
                    invalid("Choose picked faces, an angular sector or a full turn.".into())
                })?,
        };
        let contact_sector = (extent == "sector")
            .then(|| sector::request(operation))
            .transpose()
            .map_err(invalid)?;
        let can_clip_passes = along && !one_way && contact_sector.is_none();
        if !can_clip_passes
            && (input.geometry.get("resolved_chains").is_some()
                || input.geometry.get("part_chains").is_some())
        {
            if contact_sector.is_some() {
                return Err(invalid(
                    "Remove the separate machining boundary before choosing a contact sector."
                        .into(),
                ));
            }
            return Err(invalid(
                "This layout cannot follow a machining boundary. Choose passes along the axis with zig-zag linking, or remove the machining boundary."
                    .into(),
            ));
        }
        let tool = input.require_tool_id("Select a cutter for this rotary finish")?;
        let number = |param: &Param<f64>| {
            param.first_number([
                operation.overrides().get(param.key()),
                param.get_resolved(&operation.params()),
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
        let machine = input.job().machine_model().map_err(invalid)?;
        let mount = environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        // Arc zero faces the spindle at the setup's home orientation.
        let [x, y, z] = [8, 9, 10].map(|i| mount.work_from_part[i]);
        let seam = Unit3::new(Vec3::new(x, y, z))
            .ok_or_else(|| invalid("The setup has no spindle direction".into()))?;
        let picked = PickedBand::measure(&input, &machine, &mount, seam, "the finish")?;
        if contact_sector.is_some() && picked.faces.len() != 1 {
            return Err(invalid(sector::ONE_FACE.into()));
        }
        // Finish only the faces the tool reaches held radial to the axis;
        // the rest are named once for an indexed finish.
        // The tool's axis held beside the rotary axis, so a ball touches a
        // round off its centre; within the cutter's radius.
        let offset = number(&CONTACT_OFFSET).unwrap_or(0.0);
        let assembly = input.assembly(tool).map_err(invalid)?;
        let cutter = assembly.cutter().profile().max_radius();
        if !(offset.is_finite() && offset.abs() <= cutter) {
            return Err(invalid(format!(
                "The contact offset must be within the cutter's radius of {} mm",
                crate::plan::r(cutter)
            )));
        }
        let requested_axial = picked.axial;
        let map = reach_map(&input, tool, &machine, &mount, seam, picked.axial, offset)?;
        let picked = picked
            .keep_reached(
                &map.reached_faces(),
                &input,
                &machine,
                &mount,
                seam,
                "the finish",
            )?
            .clear_of_chuck(&input, &machine, &mount, seam, &assembly, "the finish")?;
        if contact_sector.is_some()
            && let Some(note) = &picked.chuck_note
        {
            return Err(invalid(format!(
                "The requested contact band is obstructed. {note}. Move the band ends clear."
            )));
        }
        // The reference cylinder is the smallest one around the picked faces.
        let envelope = picked.radial[1];
        let frame = WrapFrame::about_part_rotary(&machine, &mount, envelope, seam)
            .map_err(|error| invalid(error.to_string()))?;
        let band = picked
            .intent(requested_axial, &frame, &input)
            .map_err(invalid)?;
        let period = std::f64::consts::TAU * envelope;
        let full_turn_requested = extent == "full_turn";
        let sector = match contact_sector {
            Some(bounds) => Some(bounds.increasing(envelope)),
            None => finish_sector(&band, full_turn_requested, envelope),
        };
        if contact_sector.is_none() {
            // Radial guides turn with the chart. On an eccentric contact
            // sector an offset tool may need more or less rotation than the
            // polar angles. The chain checks the actual solved axes there.
            let [start_arc, sweep] = sector.unwrap_or([0.0, period]);
            frame
                .check_reachable(
                    &machine,
                    &mount,
                    start_arc..=start_arc + sweep,
                    REACH_TOLERANCE_RAD,
                )
                .map_err(|error| invalid(error.to_string()))?;
        }
        // Rows are placed from the cutter's own profile: each as far from
        // the last as the ridge limit allows where the tool sits on a face
        // being finished. A stepover the operation gives is the largest
        // step; otherwise the cutter's width bounds it.
        let bottom = rows::Bottom::of(assembly.cutter().profile()).map_err(invalid)?;
        let ridge = number(&MAX_CUSP_HEIGHT)
            .unwrap_or_else(|| bottom.ridge([0.0, 0.0], stepover).max(DEFAULT_RIDGE_MM));
        if !(ridge.is_finite() && ridge > 0.0) {
            return Err(invalid("The ridge height must be positive".into()));
        }
        let intent = RotaryFinishIntent {
            frame: RotaryFrame::resolved(&frame, seam),
            band,
            full_turn_requested,
            contact_sector,
            sector_mm: sector,
            contact_offset_mm: offset,
            ridge_mm: ridge,
        };
        input.plan_intent(tool, intent, chain, |target| {
            let frame = target
                .frame
                .wrap()
                .map_err(|err| invalid(err.to_string()))?;
            let envelope = frame.radius();
            let sector = target.sector_mm;
            let [start_arc, sweep] = sector.unwrap_or([0.0, std::f64::consts::TAU * envelope]);
            let support = target
                .contact_sector
                .map(|range| sector::Support::resolve(input.part, target, range))
                .transpose()
                .map_err(invalid)?;
            let axial = target.band.axial_mm;
            let offset = target.contact_offset_mm;
            let ridge = target.ridge_mm;
            // Prepared entries and returns can cross unselected surfaces.
            // Only independent axial passes can be split at a face or outline
            // without removing that prepared motion.
            let selection = if can_clip_passes {
                selection(&frame, &target.band).map_err(invalid)?
            } else {
                Default::default()
            };
            let selected: Vec<_> = target.band.faces.iter().map(|face| face.0).collect();
            // Picked arcs can run onto the next face by a cutter radius at
            // an open edge. Authored contact limits never gain that extension.
            let cutter_radius = input
                .tool
                .and_then(|tool| tool["diameter"].as_f64())
                .unwrap_or(0.0)
                / 2.0;
            let mut run_off = [0.0; 2];
            if support.is_none() && !along && sector.is_some() && cutter_radius > 0.0 {
                let mesh = input.part_mesh().map_err(invalid)?;
                let edges = [start_arc, start_arc + sweep];
                let open = open_edges(
                    mesh,
                    &frame,
                    &selected,
                    axial,
                    edges,
                    cutter_radius,
                    envelope,
                )
                .map_err(invalid)?;
                for side in 0..2 {
                    if open[side] {
                        run_off[side] = cutter_radius;
                    }
                }
            }
            let level = target.band.radial_mm[0] - envelope - GUIDE_CLEARANCE_MM;
            if envelope + level <= 0.0 {
                return Err(invalid(
                    "The picked faces reach the rotary axis; finish them at an index instead"
                        .into(),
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
                // Sector arcs and lines along the axis cut one way, with a
                // lifted return, unless the operation asks for both ways.
                direction: if one_way {
                    LineDirection::OneWay
                } else {
                    LineDirection::Zigzag
                },
                run_off,
            };
            // A full turn starts just above the bar's surface, or the envelope
            // without bar stock: a turn of ramp that takes off what a rough
            // left, then one helix the length of the band, turning one way, so
            // it leaves no seam and never enters that stock again. A sector
            // cuts arcs to and fro across it.
            let stock = input.stock.bar(input.part.bbox).map_err(invalid)?;
            let top_level = stock.map_or(0.0, |bar| (bar.radius - envelope).max(0.0));
            // A stepover the user gave, not one the calculator suggested.
            let given = operation
                .overrides()
                .get(STEPOVER.key())
                .or_else(|| {
                    STEPOVER
                        .get(&operation.params())
                        .filter(|param| param["source"] != "calc")
                        .and_then(|param| param.get("value"))
                })
                .and_then(|value| STEPOVER.decode(Some(value)));
            let most = match given {
                Some(given) => given,
                None => (WIDEST_STEP_SHARE * 2.0 * bottom.radius()).max(stepover),
            };
            let placed = rows::place_rows(
                &map,
                &bottom,
                &selected,
                axial,
                ridge,
                [LEAST_STEP_SHARE * most, most],
            )
            .map_err(invalid)?;
            // The cost of these rows, from the map alone: shown on the
            // toolpath so a poor tool for the surface is visible as such.
            let mut estimate = rows::estimate(&map, &placed, sector.map(|_| sweep / envelope));
            let sweep = support.map_or(sweep, sector::Support::length);
            if support.is_some() {
                estimate.cut_mm = sweep * placed.len() as f64;
            }
            // A full turn adds a ring at the far end. Arcs that cut one way
            // travel back across the sector. All at the cutting feed.
            let turn_mm = std::f64::consts::TAU * envelope;
            let mut minutes = match sector {
                Some(_) if one_way => (estimate.cut_mm + estimate.rows as f64 * sweep) / feed,
                Some(_) => estimate.cut_mm / feed,
                None => (estimate.cut_mm + turn_mm) / feed,
            };
            if along {
                // Lines along the axis, `stepover` apart on the envelope.
                let span = sector.map_or(std::f64::consts::TAU * envelope, |_| sweep);
                let lines =
                    (span / stepover).ceil().max(1.0) as usize + usize::from(sector.is_some());
                estimate = rows::Estimate {
                    rows: lines,
                    cut_mm: lines as f64 * (axial[1] - axial[0]),
                    steps: [stepover, stepover],
                };
                minutes = estimate.cut_mm / feed;
                if one_way {
                    // Each line ramps in at the plunge feed, rises out and
                    // travels back at the cutting feed.
                    let length = axial[1] - axial[0];
                    minutes += lines as f64
                        * (LINE_RAMP_MM / plunge + (length + 3.0 * LINE_RAMP_MM) / feed);
                }
            }
            let estimate_readout = serde_json::json!({
                "rows": estimate.rows,
                "minutes": crate::plan::r(minutes),
                "smallestStepMm": crate::plan::r(estimate.steps[0].min(most)),
                "largestStepMm": crate::plan::r(estimate.steps[1]),
                "ridgeMm": crate::plan::r(ridge),
            });
            // Asked only for the cost, as when comparing tools: no toolpath.
            if operation.overrides().get(ESTIMATE_ONLY) == Some(&Value::Bool(true)) {
                let mut planned = PlannedOperation::default();
                planned.execution = Some(super::OperationExecution {
                    readouts: serde_json::json!({ ROTARY_ESTIMATE: estimate_readout }),
                    notes: Vec::new(),
                });
                return Ok(picked.annotate(planned));
            }
            // Above the part, the stock box and the bar: where passes travel
            // back between rows or lines with the rotary turning, and above
            // which no stock stands.
            let clear = travel_radius(&input, &frame, stock.map(|bar| bar.radius))
                .map_err(invalid)?
                + LINE_CLEARANCE_MM
                - envelope;
            let sector_rows;
            let turning;
            let mut cylinder = None;
            let lines;
            let one_way_lines;
            let bounded;
            let pattern: &dyn Pattern = match (support, sector) {
                (Some(support), _) => {
                    bounded = sector::ContactRows {
                        support,
                        layout: RotaryFinish {
                            style: if along {
                                FinishStyle::Axial
                            } else {
                                FinishStyle::Rings
                            },
                            ..layout
                        },
                        rows: &placed,
                        offset,
                        clear_radius: clear + envelope,
                        feed,
                        plunge,
                    };
                    &bounded
                }
                // Lines along the axis both ways, each with the rotary still.
                _ if along && !one_way => {
                    lines = RotaryFinish {
                        style: FinishStyle::Axial,
                        ..layout
                    };
                    &lines
                }
                // One way: back above the part between lines, a little air
                // rather than a retract and a fresh entry each time.
                _ if along => {
                    one_way_lines = OneWayLines {
                        finish: layout,
                        clear_level: clear,
                        ramp_length: LINE_RAMP_MM,
                    };
                    &one_way_lines
                }
                // Arcs across the sector, each row entered by a ramp along it
                // from just above the stock.
                (_, Some(_)) => {
                    let start = start_arc - layout.run_off[0];
                    let entries = placed
                        .iter()
                        .map(|&row| RowEntry {
                            surface: surface_at(&map, row, start, envelope, level),
                            ceiling: clear,
                        })
                        .collect();
                    sector_rows = SectorRows {
                        finish: layout,
                        rows: placed,
                        entries,
                        clear_level: clear,
                    };
                    &sector_rows
                }
                // One continuous helix with a turn of ramp in: no seam.
                (_, None) => {
                    turning = HelicalFinish {
                        finish: layout,
                        top_level,
                        surface: surface_at(&map, axial[0], start_arc, envelope, level),
                        rows: Some(placed),
                    };
                    // An outer round supports a radial ball at its pole. A
                    // shoulder outside that radius can govern the drop even
                    // on the selected face, so retain normal projection then.
                    if offset == 0.0
                        && matches!(
                            input.assembly(tool).map_err(invalid)?.cutter().shape(),
                            chipwise_cutter::CutterShape::Ball { .. }
                        )
                        && part_radius(&input, &frame).map_err(invalid)? <= envelope
                    {
                        cylinder =
                            cylinder::OnCylinder::new(&turning, input.part, &frame, &selected);
                    }
                    match &cylinder {
                        Some(solved) => solved,
                        None => &turning,
                    }
                }
            };
            let offset_normal = OffsetNormal {
                origin: frame.origin(),
                direction: frame.axis(),
                offset,
            };
            let policy: &dyn chipwise_camcore::axis::AxisPolicy = if support.is_some() {
                &chipwise_camcore::axis::SolverAxes
            } else if cylinder.is_some() {
                &cylinder::Radial
            } else if offset == 0.0 {
                &ChartNormal
            } else {
                &offset_normal
            };
            // An offset tool is located along its own axis, not the chart normal.
            let along_tool = AlongTool(pattern);
            let pattern: &dyn Pattern = if support.is_some() || offset == 0.0 {
                pattern
            } else {
                &along_tool
            };
            let job = OpInput {
                op: OpId(operation.id().to_owned()),
                tool: ToolId(tool.into()),
                chart: frame.chart(),
                region: None,
                pattern,
                policy,
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.0,
                depth: level,
                feeds: MoveFeeds {
                    cut: feed,
                    lead: feed,
                    plunge,
                    // Explicit sectors approach a solved edge within the
                    // axial band. The short descent can be steep.
                    ramp: if support.is_some() { plunge } else { feed },
                    link: feed,
                    retract: feed,
                    rapid: None,
                },
                clearance_margin: 2.0,
                parameters: Default::default(),
            };
            let mut planned = chain(&job.with_selection(&selection).as_input(), {
                let mut policy = finish::link_options();
                // The rings ride up onto the part where it stands above the
                // level; the tool stays down across those changes.
                policy.transfers.join_contact_transitions = true;
                policy
            })?;
            planned.spindle_rpm = Some(rpm);
            let execution = planned
                .execution
                .get_or_insert_with(|| super::OperationExecution {
                    readouts: serde_json::json!({}),
                    notes: Vec::new(),
                });
            execution.readouts[ROTARY_ESTIMATE] = estimate_readout;
            // This finish cuts to the model. An offset surface would need
            // its own contact objective and protected envelope.
            if planned.path.is_some()
                && planned.allowance == 0.
                && planned.authorized_removal.is_empty()
                && explicitly_picked(&input)
            {
                planned.coverage_limit =
                    coverage::check(&input, target, &frame, assembly.cutter()).map(Box::new);
            }
            Ok(picked.annotate(planned))
        })
    }
}

/// Bound the search by the shorter angular span. Keep the actual projected
/// contours separately, including any gaps between components.
fn finish_sector(band: &RotaryBandIntent, full_turn: bool, radius: f64) -> Option<[f64; 2]> {
    let period = std::f64::consts::TAU * radius;
    let [start, sweep] = band.boundary.as_ref().map_or([0.0, period], |boundary| {
        let bounds = boundary.region.bounds();
        [bounds.min.y, bounds.max.y - bounds.min.y]
    });
    if !full_turn
        && let Some([angle, span]) = band.face_sector_rad
        && span * radius <= sweep
    {
        return Some([angle * radius, span * radius]);
    }
    (sweep < period).then_some([start, sweep])
}

/// Make the pattern's copy of the limits, including periodic neighbours.
fn selection(
    frame: &WrapFrame,
    band: &RotaryBandIntent,
) -> Result<chipwise_camcore::select::Selection, String> {
    use chipwise_camcore::select::{
        Boundary, BoundaryGeometry, Selection, Target, ToolContainment,
    };
    let Some(boundary) = &band.boundary else {
        return Ok(Selection {
            target: Target::Faces(band.faces.clone()),
            ..Selection::default()
        });
    };
    let mut region = &boundary.region;
    let copies;
    if boundary.around {
        let mut bounds = region.bounds();
        let period = std::f64::consts::TAU * frame.radius();
        // The seam between copies is not a material wall. Offset a continuous
        // band so cutter-footprint checks remain valid across that seam.
        bounds.min.y -= period / 2.0;
        bounds.max.y += period / 2.0;
        copies = chipwise_camcore::select::copy_to_bounds(
            frame.chart(),
            region,
            bounds,
            Default::default(),
        )
        .map_err(|error| error.to_string())?;
        region = &copies;
    }
    let loops = region
        .components()
        .iter()
        .flat_map(|component| {
            std::iter::once(component.outer.clone()).chain(component.holes.iter().cloned())
        })
        .collect();
    let selection = Selection {
        target: Target::Faces(band.faces.clone()),
        containment: vec![Boundary {
            geometry: BoundaryGeometry::ChartLoops(loops),
            tool: ToolContainment::Inside,
            offset: 0.0,
        }],
        ..Selection::default()
    };
    Ok(selection)
}

#[cfg(test)]
mod tests {
    use chipwise_geom::{FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};

    use super::*;

    /// A block along X, one face per side: bottom, top, front, right,
    /// back, left.
    fn block() -> TriMesh {
        let (min, max) = (
            Point3::new(-25.0, -10.0, -10.0),
            Point3::new(25.0, 10.0, 10.0),
        );
        let vertices = vec![
            min,
            Point3::new(max.x, min.y, min.z),
            Point3::new(max.x, max.y, min.z),
            Point3::new(min.x, max.y, min.z),
            Point3::new(min.x, min.y, max.z),
            Point3::new(max.x, min.y, max.z),
            max,
            Point3::new(min.x, max.y, max.z),
        ];
        let triangles = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let face_of = (0..12).map(|i| FaceId(i / 2)).collect();
        let faces = (0..6)
            .map(|id| FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Freeform,
            })
            .collect();
        TriMesh::new(
            vertices,
            triangles,
            face_of,
            faces,
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn only_wholly_transverse_faces_are_rejected_before_reach_on_a_tilted_axis() {
        // Three triangles in the rotated basis: a cap, a steep slope that the
        // roughing normal limit excludes, and a cap patch sharing the slope's
        // face ID. A partly radial blend still goes to the reach map.
        let axis = Unit3::new(Vec3::new(1., 2., 3.)).unwrap();
        let (u, v) = axis.any_orthonormal_pair();
        let u = u.get();
        let v = v.get();
        let root = Point3::new(2., 5., -1.);
        let vertices = vec![root, root + u, root + v, root + v + axis.get() * 0.25];
        let mesh = TriMesh::new(
            vertices,
            vec![[0, 1, 2], [0, 1, 3], [0, 2, 1]],
            vec![FaceId(0), FaceId(1), FaceId(1)],
            (0..2)
                .map(|id| FaceInfo {
                    id: FaceId(id),
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            MeshBuildOptions::default(),
        )
        .unwrap();
        assert!(!has_radial_surface(&mesh, 0, axis));
        assert!(has_radial_surface(&mesh, 1, axis));
        assert!(!runs_around(&mesh, 1, axis));
    }

    #[test]
    fn faces_across_the_axis_are_left_out_and_named() {
        let mesh = block();
        // About X the four long sides run around the axis; the two ends do not.
        let around: Vec<u32> = (0..6)
            .filter(|&face| runs_around(&mesh, face, Unit3::X))
            .collect();
        assert_eq!(around, [0, 1, 2, 4]);
        // About Y the ends and top and bottom do, the front and back do not.
        let around: Vec<u32> = (0..6)
            .filter(|&face| runs_around(&mesh, face, Unit3::Y))
            .collect();
        assert_eq!(around, [0, 1, 3, 5]);
        assert_eq!(face_list(&[3]), "1 picked face");
        assert_eq!(face_list(&[3, 5, 7]), "3 picked faces");
        let band = PickedBand {
            faces: vec![0],
            dropped: vec![3, 5],
            unreached: Vec::new(),
            axial: [0.0, 1.0],
            radial: [0.0, 1.0],
            sector: None,
            chuck_note: None,
        };
        assert_eq!(
            band.notes(),
            ["Left out 2 picked faces: not around the rotary axis"]
        );
        let planned = band.annotate(PlannedOperation::default());
        let execution = planned.execution.unwrap();
        assert_eq!(execution.notes, band.notes());
        assert_eq!(
            execution.readouts[super::super::contour::bands::LIMIT_NOTES],
            serde_json::json!(band.notes())
        );
    }
}

#[cfg(test)]
mod intent_tests;
