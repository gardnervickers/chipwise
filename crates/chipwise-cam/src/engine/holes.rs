//! Bridge the setup-local hole targets produced by STEP recognition into the
//! part-frame hole strategy. The operation uses the same incoming stock,
//! fixture assembly, clearance scene and linker as the other native strategies.
//!
//! Depth overrides are signed setup coordinates. The explicit tip override
//! takes precedence over a feature floor and drill-point, breakthrough or tap
//! lead compensation. Flat CAD bottoms cap pointed drill tips. A modeled
//! drill-point cone supplies a separate tip limit when recognized.
//!
//! Helix pitch uses the authored pitch or the calculated axial stepdown.
//! Stepover and surface finish are milling readouts and do not alter the
//! compensated bore orbit. Thread milling is a separate, unavailable strategy.

use std::collections::BTreeMap;

use chipwise_camcore::{
    axis::Fixed,
    chart::{ChartGeometry, PlaneChart},
    link::{ClearanceChoice, LinkOptions, OrderingMode},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError},
    select::{AvoidGeometry, Selection, Target, select_hole_mouths},
};
use chipwise_geom::{FaceId, Point2, Point3, Unit3, Vec3};
use chipwise_ops_prismatic::holes::{Hole, HoleKind, HoleNote, Holes};
use chipwise_toolpath::{CoolantMode, MachineEvent, OpId, Span, SpindleDirection, ToolId};
use serde_json::{Value, json};

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::{Operation, timing};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let prepare = timing::stage("hole target preparation");
        let invalid = |message| super::input_error(operation, message);
        let geometry = input.geometry;
        if regions(geometry).all(|group| group["centers"].as_array().is_none_or(Vec::is_empty)) {
            return Ok(PlannedOperation::default());
        }
        let (frame, axis) = environment::operation_frame(input.operation_setup).map_err(invalid)?;
        let chart = PlaneChart::new(frame);
        let tool = input.tool.ok_or_else(|| {
            invalid(
                operation
                    .calculated
                    .as_ref()
                    .and_then(|cut| cut["notes"][0].as_str())
                    .unwrap_or("Select a tool compatible with the hole geometry.")
                    .into(),
            )
        })?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The hole tool needs a catalog ID.".into()))?;
        let tool_diameter = tool["diameter"]
            .as_f64()
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or_else(|| invalid("The hole tool needs a positive diameter.".into()))?;
        let kind = kind(operation, tool).map_err(invalid)?;
        if matches!(kind, HoleKind::Tapping) && !input.job.rigid_tapping() {
            return Err(invalid(
                "Rigid tapping requires a machine with spindle synchronization enabled.".into(),
            ));
        }
        let selection = selection(operation).map_err(invalid)?;
        let number = |key: &str| optional_number(operation, key).map_err(invalid);
        let positive = |key| {
            number(key)?
                .filter(|value| *value > 0.0)
                .ok_or_else(|| invalid(format!("Supply a positive {key} for hole making.")))
        };
        let rpm = positive("spindle_rpm")?.round();
        if rpm <= 0.0 {
            return Err(invalid("Spindle speed rounds to zero RPM.".into()));
        }
        let feed = positive("feed_mm_min")?;
        let plunge = number("plunge_mm_min")?.unwrap_or(feed);
        let dwell = number("dwell_s")?
            .or(number("dwell")?)
            .filter(|seconds| *seconds != 0.0);
        let peck = number("peck_mm")?.filter(|distance| *distance != 0.0);
        let chip_break = number("chip_break_mm")?;
        let (peck, chip_break, dwell, bore_stop) =
            cycle_parameters(operation, kind, peck, chip_break, dwell).map_err(invalid)?;
        let helix_pitch = number("helix_pitch_mm")?.or(number("stepdown_mm")?);
        let clearance = number("clearance_z_mm")?;
        let point_angle = tool["point_angle"].as_f64().map(f64::to_radians);
        let stock_bottom = input.operation_setup["stock"]["min"][2]
            .as_f64()
            .ok_or_else(|| invalid("The setup stock has no bottom level.".into()))?;
        let features = hole_features(input.part);
        let mut candidates = Vec::new();
        let mut tap_pilot = None;
        let breakthrough = number("breakthrough_mm")?.unwrap_or(1.0);
        let axial_stock = number("bottom_allowance_mm")?
            .or(number("stock_to_leave_mm")?)
            .unwrap_or(0.0);
        let radial_stock = number("radial_allowance_mm")?
            .or(number("stock_to_leave_mm")?)
            .unwrap_or(0.0);
        for group in regions(geometry) {
            let Some(centers) = group["centers"].as_array() else {
                continue;
            };
            let dimensions = Dimensions::read(
                group,
                operation,
                kind,
                stock_bottom,
                tool_diameter,
                point_angle,
                breakthrough,
            )
            .map_err(invalid)?;
            if !(dimensions.compatible(kind, tool_diameter, input.job.finish_tolerance_mm)
                || kind == HoleKind::Drilling
                    && dimensions.diameter > tool_diameter
                    && number("pilot_diameter_mm")?
                        .is_some_and(|pilot| (pilot - tool_diameter).abs() <= 1e-6))
            {
                continue;
            }
            if kind == HoleKind::Tapping {
                let diameter = group["start_diameter"].as_f64();
                if group["finished_thread_diameter"] != true
                    && diameter
                        .is_some_and(|d| (tool_diameter - d) / 2.0 > input.job.finish_tolerance_mm)
                {
                    return Err(invalid("The STEP hole shows the tap-drill diameter. Select finished thread geometry to clear the tap's major diameter.".into()));
                }
                if let Some(diameter) = diameter {
                    tap_pilot =
                        Some(tap_pilot.map_or(diameter, |current: f64| current.max(diameter)));
                }
            }
            for (index, center) in centers.iter().enumerate() {
                let [x, y]: [f64; 2] = serde_json::from_value(center.clone())
                    .map_err(|error| invalid(format!("Invalid hole center: {error}")))?;
                let uv = Point2::new(x, y);
                let mouth = chart
                    .lift(uv, dimensions.top)
                    .map_err(|error| invalid(error.to_string()))?
                    .point;
                let feature_id = group["features"][index].as_str();
                let feature = feature_id.and_then(|id| features.get(id).copied());
                let hole_axis = feature_axis(feature, axis, mouth).map_err(invalid)?;
                if overlaps_avoid_faces(&selection, feature) {
                    continue;
                }
                let face_match = if let Target::Faces(faces) = &selection.target {
                    feature_id.is_some_and(|id| {
                        group["hole_faces"][id]
                            .as_array()
                            .is_some_and(|actual| matches_faces(faces, actual))
                            || operation.targets.as_ref().is_some_and(|targets| {
                                targets.features.iter().any(|target| target == id)
                            })
                    })
                } else {
                    false
                };
                candidates.push((
                    Hole {
                        mouth,
                        axis: hole_axis,
                        depth_mm: dimensions.depth,
                        diameter_mm: dimensions.diameter,
                        through: dimensions.through,
                        thread_pitch_mm: dimensions.thread_pitch,
                        tip_depth_mm: dimensions.tip_depth,
                    },
                    (uv, dimensions.diameter.max(tool_diameter) / 2.0, face_match),
                ));
            }
        }
        let mut strategy = Holes {
            holes: Vec::new(),
            axis,
            kind,
            tool_diameter_mm: tool_diameter,
            point_angle_rad: point_angle,
            spot_diameter_mm: number("spot_diameter_mm")?,
            peck_mm: peck,
            chip_break_mm: chip_break,
            dwell_s: dwell,
            bore_stop,
            tap_pitch_mm: tool["pitch_mm"].as_f64(),
            tap_pilot_diameter_mm: tap_pilot,
            tap_lead_mm: number("tap_lead_mm")?,
            helix_pitch_mm: helix_pitch,
            breakthrough_mm: breakthrough,
            axial_stock_mm: axial_stock,
            radial_stock_mm: radial_stock,
            retract_mm: number("retract_mm")?.unwrap_or(0.5),
            initial_clearance_mm: clearance,
        };
        let stock_top = input.operation_setup["stock"]["max"][2]
            .as_f64()
            .ok_or_else(|| invalid("The setup stock has no top level.".into()))?;
        let clearance_choice = clearance
            .map(|level| {
                chart.lift(Point2::ZERO, level).map(|p| {
                    ClearanceChoice::Explicit(chipwise_toolpath::Clearance::Plane {
                        point: p.point,
                        normal: axis,
                    })
                })
            })
            .transpose()
            .map_err(|error| invalid(error.to_string()))?
            .unwrap_or_default();
        // The final strategy receives physical avoid zones for swept validation.
        // The mouth query also applies the chart containment and exclusions.
        let mouth_coordinates: Vec<_> =
            candidates.iter().map(|(_, selection)| *selection).collect();
        let empty_pattern = strategy.clone();
        let op = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &empty_pattern,
            policy: &Fixed(axis),
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: stock_top,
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
        let selected = op.with_selection(&selection);
        let op = selected.as_input();
        let to_next_error = |error: PlanError| NextPlanError::Strategy {
            operation: error.op.0,
            stage: format!("{:?}", error.stage),
            location: error.location.map(|point| point.to_array()),
            message: error.message,
        };
        let link_options = LinkOptions {
            clearance: clearance_choice,
            ordering: OrderingMode::AsGiven,
            allow_rapids_inside_stock_bound: true,
            ..Default::default()
        };
        drop(prepare);
        let mut planned = input.chain.with_input(&op, link_options, |env_input| {
            let mut error = None;
            let result = chipwise_gate::chain::with_planning_environment_with_backend(
                &op,
                env_input,
                input.contact_backend,
                |op, env, linker| {
                    let selected = {
                        let _timer = timing::stage("hole mouth selection");
                        select_hole_mouths(op, env, &mouth_coordinates)
                    };
                    selected
                        .and_then(|selected| {
                            strategy.holes = candidates
                                .into_iter()
                                .zip(selected)
                                .filter_map(|((hole, _), selected)| selected.then_some(hole))
                                .collect();
                            let _timer = timing::stage("hole strategy");
                            strategy.plan(op, env, linker)
                        })
                        .inspect_err(|err| error = Some(err.clone()))
                },
            );
            result.map(|(planned, _)| planned).map_err(|failure| {
                error.map_or_else(
                    || NextPlanError::Strategy {
                        operation: operation.id.clone(),
                        stage: format!("{:?}", failure.stage),
                        location: None,
                        message: failure.detail,
                    },
                    to_next_error,
                )
            })
        })?;
        if let Some(path) = &mut planned.path {
            let coolant = match parameter(operation, "coolant").and_then(Value::as_str) {
                Some("flood") => CoolantMode::Flood,
                Some("mist") => CoolantMode::Mist,
                Some("air") => CoolantMode::Air,
                _ => CoolantMode::Off,
            };
            path.spans.splice(
                ..0,
                [
                    Span::Event(MachineEvent::Spindle {
                        rpm,
                        direction: SpindleDirection::Cw,
                    }),
                    Span::Event(MachineEvent::Coolant(coolant)),
                ],
            );
        }
        Ok(PlannedOperation {
            path: planned.path,
            hole_notes: planned.notes,
            ..Default::default()
        })
    }
}

pub(crate) fn hole_notes(notes: &[HoleNote]) -> Value {
    Value::Array(notes.iter().map(|note| match note {
        HoleNote::AxisMismatch { mouth } => json!({"kind":"axis_mismatch", "location":mouth.to_array(), "message":"Hole axis requires a different setup."}),
        HoleNote::AlreadyCleared { mouth } => json!({"kind":"already_cleared", "location":mouth.to_array(), "message":"Incoming stock is already clear at this hole."}),
    }).collect())
}

fn regions(geometry: &Value) -> impl Iterator<Item = &Value> {
    geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice)
        .iter()
}

fn kind(operation: &Operation, tool: &Value) -> Result<HoleKind, String> {
    Ok(match operation.kind.as_str() {
        "spot" | "spot_drill" => HoleKind::SpotDrill,
        "tap" | "tapping"
            if operation.overrides.get("tap_mode").and_then(Value::as_str)
                == Some("threadMill") =>
        {
            return Err("Thread milling has no native strategy yet.".into());
        }
        "tap" | "tapping" => HoleKind::Tapping,
        "counterbore" => HoleKind::Counterbore,
        "reaming" => HoleKind::Reaming,
        "bore" => HoleKind::Bore,
        "drilling" => HoleKind::Drilling,
        "holes" if matches!(tool["type"].as_str(), Some("end_mill" | "boring_bar")) => {
            HoleKind::Bore
        }
        "holes" => HoleKind::Drilling,
        _ => return Err(format!("Unsupported hole operation {}", operation.kind)),
    })
}

fn parameter<'a>(operation: &'a Operation, key: &str) -> Option<&'a Value> {
    operation
        .overrides
        .get(key)
        .or_else(|| operation.params[key].get("value"))
        .or_else(|| operation.calculated.as_ref()?.get(key))
        .filter(|value| !value.is_null())
}

fn optional_number(operation: &Operation, key: &str) -> Result<Option<f64>, String> {
    parameter(operation, key)
        .map(|value| {
            value
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("Supply a finite {key}."))
        })
        .transpose()
}

fn cycle_parameters(
    operation: &Operation,
    kind: HoleKind,
    peck: Option<f64>,
    chip_break: Option<f64>,
    dwell: Option<f64>,
) -> Result<(Option<f64>, Option<f64>, Option<f64>, bool), String> {
    let cycle = parameter(operation, "cycle").unwrap_or(&Value::Null);
    let name = if cycle.is_null() {
        "auto".into()
    } else {
        cycle
            .as_str()
            .ok_or("Supply a cycle name such as G81 or G83.")?
            .to_ascii_lowercase()
    };
    let drill = kind == HoleKind::Drilling;
    let drills = matches!(
        kind,
        HoleKind::SpotDrill | HoleKind::Drilling | HoleKind::Counterbore
    );
    let bores = matches!(kind, HoleKind::Reaming | HoleKind::Bore);
    let require =
        |value: Option<f64>, label| value.ok_or_else(|| format!("{cycle} requires {label}."));
    match name.as_str() {
        "auto" => Ok((
            peck.filter(|_| drill && dwell.is_none()),
            chip_break,
            dwell,
            false,
        )),
        "g81" | "drill" if drills => Ok((None, None, None, false)),
        "g82" | "dwell" if drills => {
            Ok((None, None, Some(require(dwell, "dwell seconds")?), false))
        }
        "g83" | "peck" if drill => Ok((Some(require(peck, "a peck distance")?), None, None, false)),
        "g73" | "chip_break" if drill => Ok((
            Some(require(peck, "a peck distance")?),
            Some(chip_break.unwrap_or(0.254)),
            None,
            false,
        )),
        "g85" | "bore" if bores => Ok((None, None, None, false)),
        "g86" | "bore_stop" if bores => Ok((None, None, None, true)),
        "g89" | "bore_dwell" if bores => {
            Ok((None, None, Some(require(dwell, "dwell seconds")?), false))
        }
        "g33.1" | "g84" | "rigid_tap" if matches!(kind, HoleKind::Tapping) => {
            Ok((None, None, None, false))
        }
        _ => Err(format!(
            "Cycle {cycle} does not apply to {}.",
            operation.kind
        )),
    }
}

struct Dimensions {
    top: f64,
    depth: f64,
    diameter: f64,
    through: bool,
    thread_pitch: Option<f64>,
    tip_depth: Option<f64>,
}

impl Dimensions {
    fn read(
        group: &Value,
        operation: &Operation,
        kind: HoleKind,
        stock_bottom: f64,
        tool_diameter: f64,
        point_angle: Option<f64>,
        breakthrough: f64,
    ) -> Result<Self, String> {
        let top = group["top_z"]
            .as_f64()
            .ok_or("Hole geometry needs a mouth level.")?;
        let spot = matches!(kind, HoleKind::SpotDrill);
        let drill = matches!(kind, HoleKind::Drilling);
        let feature_through = group["bottom"] == "through" || group["through"] == true;
        let diameter = group["major"]
            .as_f64()
            .or_else(|| group["diameter"].as_f64())
            .ok_or("Hole geometry needs a diameter.")?;
        let floor = group["bottom_z"]
            .as_f64()
            .or_else(|| group["floor_z"].as_f64());
        let depth = if spot {
            diameter
        } else {
            top - floor.ok_or("Hole geometry needs a bottom level.")?
        };
        let selected_floor = explicit_number(operation, "floor_z_mm")?;
        let through = feature_through
            && selected_floor
                .zip(floor)
                .is_none_or(|(selected, exit)| selected <= exit);
        let explicit_tip = explicit_number(operation, "depth_z_mm")?;
        let depth = selected_floor.map_or(depth, |floor| top - floor);
        let mut tip_depth = explicit_tip.map(|tip| top - tip);
        let tip_length = point_angle.map_or(0.0, |angle| tool_diameter / 2.0 / (angle / 2.0).tan());
        let mut depth = depth;
        if tip_depth.is_none() && drill && !through && selected_floor.is_none() {
            let limit = match group["bottom"].as_str() {
                Some("drill_point") => group["tip_limit_z"].as_f64(),
                Some("flat" | "unknown") | None => floor,
                _ => None,
            };
            if let Some(limit) = limit {
                tip_depth = Some((depth + tip_length).min(top - limit.max(stock_bottom)));
            }
        }
        if tip_depth.is_none()
            && through
            && !matches!(kind, HoleKind::SpotDrill | HoleKind::Tapping)
        {
            let end = top - depth;
            let tip = if drill { tip_length } else { 0.0 };
            if let Some(clear) = group["exit_clear_mm"].as_f64() {
                let safe = (clear - 0.2).max(0.0);
                let extra = (end - stock_bottom).max(breakthrough);
                tip_depth = Some(depth + (tip + extra).min(safe));
            } else if end > stock_bottom {
                depth += end - stock_bottom;
            }
        }
        Ok(Self {
            top,
            depth,
            diameter,
            through,
            thread_pitch: group["pitch"].as_f64(),
            tip_depth,
        })
    }

    fn compatible(&self, kind: HoleKind, tool: f64, tolerance: f64) -> bool {
        let gap = self.diameter - tool;
        match kind {
            HoleKind::SpotDrill => true,
            HoleKind::Drilling | HoleKind::Reaming => {
                (-1e-8..=0.05_f64.min(tolerance)).contains(&gap)
            }
            HoleKind::Tapping => gap.abs() <= 1e-6,
            HoleKind::Counterbore | HoleKind::Bore => gap >= -1e-8,
        }
    }
}

fn explicit_number(operation: &Operation, key: &str) -> Result<Option<f64>, String> {
    if operation.overrides.contains_key(key) {
        optional_number(operation, key)
    } else {
        Ok(None)
    }
}

fn selection(operation: &Operation) -> Result<Selection, String> {
    let mut select: Selection = operation
        .overrides
        .get("selection")
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()
        .map_err(|error| format!("Invalid hole selection: {error}"))?
        .unwrap_or_default();
    if matches!(select.target, Target::WholePart)
        && let Some(targets) = &operation.targets
        && !targets.faces.is_empty()
    {
        let faces = targets
            .faces
            .iter()
            .map(|&id| {
                u32::try_from(id)
                    .map(FaceId)
                    .map_err(|_| format!("Face {id} is outside the part."))
            })
            .collect::<Result<_, _>>()?;
        select.target = Target::Faces(faces);
    }
    Ok(select)
}

fn hole_features(part: &crate::Part) -> BTreeMap<&str, &Value> {
    part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == "holes")
        .filter_map(|feature| Some((feature["id"].as_str()?, feature)))
        .collect()
}

fn feature_axis(
    feature: Option<&Value>,
    setup_axis: Unit3,
    mouth: Point3,
) -> Result<Unit3, String> {
    let Some(feature) = feature else {
        return Ok(setup_axis);
    };
    let record = &feature["record"];
    let axis: [f64; 3] = serde_json::from_value(record["axis"].clone())
        .map_err(|error| format!("Invalid feature axis: {error}"))?;
    let axis = Unit3::new(-Vec3::from_array(axis)).ok_or("Invalid feature axis.")?;
    if record["bottom"] == "through" && axis.get().dot(setup_axis.get()) < -0.99999 {
        let entry: [f64; 3] = serde_json::from_value(record["location"].clone())
            .map_err(|error| format!("Invalid feature entry: {error}"))?;
        // The template resolver may choose the opposite mouth of a plain
        // through feature. Its chosen entry must lie on the far side.
        if (mouth - Point3::from_array(entry)).dot(axis.get()) < -0.001 {
            return Ok(Unit3::new(-axis.get()).ok_or("Invalid reversed feature axis.")?);
        }
    }
    Ok(axis)
}

fn overlaps_faces(faces: &[FaceId], feature: Option<&Value>) -> bool {
    feature
        .and_then(|feature| feature["faces"].as_array())
        .is_some_and(|feature_faces| matches_faces(faces, feature_faces))
}

fn matches_faces(faces: &[FaceId], actual: &[Value]) -> bool {
    faces.iter().any(|id| {
        actual
            .iter()
            .any(|face| face.as_u64() == Some(u64::from(id.0)))
    })
}

fn overlaps_avoid_faces(selection: &Selection, feature: Option<&Value>) -> bool {
    selection.avoid.iter().any(|zone| match &zone.geometry {
        AvoidGeometry::Faces(faces) => overlaps_faces(faces, feature),
        _ => false,
    })
}

#[cfg(test)]
mod tests;
