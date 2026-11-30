//! Resolves native `edge_chamfer` operations from setup-local recognized edges.
//!
//! Maps the selected tool, feeds, width, axial tip offset, radial pass limit,
//! stock to leave, clearance and Selection. A modeled bevel uses its measured
//! legs. The setup mount establishes the chart and fixed tool axis. Legacy
//! radial tip clearance is interpreted using the selected cone angle.
//!
//! Legacy diameter screens, pre-clipped machining paths, fixed edge stop
//! limits, cutter compensation, traversal direction, separate lead shapes,
//! retract/feed heights, and inferred bevels in place of fillets are unmapped.
//! The retained part for contact is the imported mesh. A sharp edge is skipped
//! until the operation can supply a retained boundary that contains its bevel.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_camcore::{
    axis::Fixed,
    chart::{ChartGeometry, PlaneChart},
    link::StandardLinker,
    pipeline::{
        self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, Projection,
        SplitReason,
    },
    select::{AvoidGeometry, Selection, Target},
};
use chipwise_geom::{FaceId, Point2, Point3, Rigid, Unit3, Vec3, plane2d::Seg2};
use chipwise_ops_prismatic::chamfer::{Bevel, Chamfer, Edge, Settings, SkipNote, SkipReason};
use chipwise_toolpath::{MachineEvent, MoveKind, OpId, Span, SpindleDirection, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};
use crate::chain::PlanInput;

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let origin: [f64; 3] = serde_json::from_value(input.resolved_setup["origin_model"].clone())
            .map_err(|error| config(&input, None, format!("Setup origin: {error}")))?;
        let invalid = |message| config(&input, Some(origin), message);
        let mount = super::environment::setup_mount(input.resolved_setup).map_err(invalid)?;
        let [x, y, z] = [0, 4, 8].map(|i| {
            let r = mount.work_from_part;
            Unit3::new(Vec3::new(r[i], r[i + 1], r[i + 2]))
                .ok_or_else(|| invalid("Invalid setup axes".into()))
        });
        let chart = PlaneChart::new(
            Rigid::from_axes(Point3::from_array(origin), x?, y?, 1e-9)
                .map_err(|error| invalid(error.to_string()))?,
        );
        let operation = input.operation;
        let overrides = Value::Object(operation.overrides.clone());
        let selection = selection(&input, &overrides).map_err(invalid)?;
        let settings = |keys: &[&str]| optional_number(&overrides, keys).map_err(invalid);
        let width = settings(&["width_mm"])?.unwrap_or(0.25);
        if width <= 0.0 {
            return Err(invalid("Chamfer width must be positive".into()));
        }
        let mut notes = Vec::new();
        let mut edges = Vec::new();
        for region in input.geometry["regions"]
            .as_array()
            .map_or(std::slice::from_ref(input.geometry), Vec::as_slice)
        {
            let (region_edges, skipped) =
                resolved_edges(region, &chart, &selection).map_err(invalid)?;
            edges.extend(region_edges);
            notes.extend(skipped);
        }
        if edges.is_empty() {
            return Ok(PlannedOperation {
                path: None,
                allowance: 0.0,
                execution: None,
                chamfer_notes: notes,
            });
        }
        let tool = input
            .tool
            .ok_or_else(|| invalid("Select a chamfer mill or a conical spot drill".into()))?;
        let id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("Chamfer tool has no ID".into()))?;
        let calculated = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let cutting =
            |key| {
                let value = overrides.get(key).unwrap_or(&calculated[key]);
                value
                    .as_f64()
                    .filter(|n| n.is_finite() && *n > 0.0)
                    .ok_or_else(|| {
                        invalid(calculated["notes"][0].as_str().map_or_else(
                            || format!("{key} must be a positive number"),
                            str::to_owned,
                        ))
                    })
            };
        let feed = cutting("feed_mm_min")?;
        let plunge = cutting("plunge_mm_min")?;
        let rpm = cutting("spindle_rpm")?;
        let tip_offset = crate::job::chamfer_tip_offset(&overrides, tool).map_err(invalid)?;
        let count = settings(&["passes"])?;
        if count.is_some_and(|n| n < 1.0 || n.fract() != 0.0 || n > 4096.0) {
            return Err(invalid(
                "Chamfer passes must be a whole number from 1 to 4096".into(),
            ));
        }
        let max_pass_width = settings(&["width_step_mm", "max_pass_width_mm"])?;
        if max_pass_width.is_some_and(|n| n <= 0.0) {
            return Err(invalid("Chamfer pass width must be positive".into()));
        }
        let stock_to_leave =
            settings(&["stock_to_leave_mm", "radial_allowance_mm", "leave"])?.unwrap_or(0.0);
        if stock_to_leave < 0.0 {
            return Err(invalid("Chamfer stock to leave must be nonnegative".into()));
        }
        let max_width = edges
            .iter()
            .filter_map(|edge| edge.modeled.map(|bevel| bevel.width))
            .reduce(f64::max)
            .unwrap_or(width);
        let lead = settings(&["lead_radius_mm"])?.unwrap_or(max_width + 0.65);
        if lead < 0.0 {
            return Err(invalid("Chamfer lead radius must be nonnegative".into()));
        }
        let mut link = Chamfer::link_options(lead);
        // Disconnected edges can straddle the walls that split them. Link
        // at clearance instead of probing lateral shortcuts at cut height.
        link.max_stay_down_distance = 0.0;
        link.direct_link_max_length = 0.0;
        let stock = crate::plan::stock_bounds(input.stock_bounds, input.resolved_setup, false)
            .ok_or_else(|| invalid("Missing setup stock bounds".into()))?;
        if let Some(clearance) = settings(&["clearance_z_mm"])? {
            if clearance <= stock.max[2] {
                return Err(invalid(
                    "Chamfer clearance must be above the setup stock".into(),
                ));
            }
            link.safe_distance = clearance - stock.max[2];
        }
        let mesh_reserve = input.part.mesh["deflection_mm"]
            .as_f64()
            .unwrap_or(0.0)
            .clamp(0.0, input.job.finish_tolerance_mm * 0.4);
        let pattern_settings = Settings {
            width,
            tip_offset,
            max_pass_width,
            // Leave a small radial reserve for the authored mesh's chordal
            // error. This also keeps the sweeps off exact cone tangency.
            stock_to_leave: stock_to_leave + mesh_reserve,
        };
        let policy = Fixed(z?);
        let run = |pattern: &Chamfer| -> Result<PlannedOperation, NextPlanError> {
            let mut planned = chain(
                &OpInput {
                    op: OpId(operation.id.clone()),
                    tool: ToolId(id.into()),
                    chart: &chart,
                    region: None,
                    pattern,
                    policy: &policy,
                    projection: Projection::CheckOnly,
                    fit_located_arcs: false,
                    collision_response: CollisionResponse::Trim,
                    allowance: 0.0,
                    depth: stock.max[2],
                    feeds: MoveFeeds {
                        cut: feed,
                        lead: feed,
                        plunge,
                        ramp: plunge,
                        link: feed,
                        retract: feed,
                        rapid: None,
                    },
                    clearance_margin: link.safe_distance,
                    parameters: Default::default(),
                },
                link.clone(),
            )?;
            planned.chamfer_notes.extend(pattern.notes());
            let seen: BTreeSet<_> = planned
                .path
                .iter()
                .flat_map(|path| &path.spans)
                .filter_map(|span| match span {
                    Span::ConstantAxis { moves, .. } => Some(moves),
                    _ => None,
                })
                .flatten()
                .filter(|motion| motion.kind == MoveKind::Cut)
                .filter_map(|motion| motion.tag.pass)
                .collect();
            for (pass, at) in pattern.pass_starts().into_iter().enumerate() {
                if !seen.contains(&(pass as u32))
                    && !planned
                        .chamfer_notes
                        .iter()
                        .any(|note| note.at.distance(at) <= 1e-8)
                {
                    planned.chamfer_notes.push(SkipNote {
                        edge: String::new(),
                        at,
                        reason: SkipReason::Clearance,
                    });
                }
            }
            Ok(planned)
        };
        let build = |settings: Settings| {
            let mut settings = settings;
            if let Some(count) = count {
                let step = (max_width - stock_to_leave).max(f64::EPSILON) / count;
                settings.max_pass_width =
                    Some(settings.max_pass_width.map_or(step, |max| max.min(step)));
            }
            Chamfer::new(edges.clone(), settings, selection.clone())
        };
        let mut planned = run(&build(pattern_settings.clone()))?;
        if tip_offset != Some(0.0)
            && planned.chamfer_notes.iter().any(|note| {
                matches!(
                    note.reason,
                    SkipReason::Clearance | SkipReason::NoAirEntry | SkipReason::CutterMismatch
                )
            })
        {
            let shallower = build(Settings {
                tip_offset: Some(0.0),
                ..pattern_settings
            });
            let alternate = run(&shallower)?;
            if alternate.chamfer_notes.len() < planned.chamfer_notes.len() {
                planned = alternate;
            }
        }
        planned.chamfer_notes.extend(notes);
        if let Some(path) = &mut planned.path {
            path.spans.insert(
                0,
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }),
            );
        }
        Ok(planned)
    }
}

pub(super) fn checked_path(
    op: &OpInput<'_>,
    input: PlanInput<'_, '_>,
) -> Result<PlannedOperation, NextPlanError> {
    let mut error = None;
    let result = chipwise_gate::chain::with_planning_environment(op, input, |job, env, linker| {
        plan(job, env, linker).inspect_err(|err| error = Some(err.clone()))
    });
    result.map(|(plan, _)| plan).map_err(|failure| {
        let Some(error) = error else {
            return NextPlanError::Strategy {
                operation: op.op.0.clone(),
                stage: format!("{:?}", failure.stage),
                location: None,
                message: failure.detail,
            };
        };
        NextPlanError::Strategy {
            operation: error.op.0,
            stage: format!("{:?}", error.stage),
            location: error.location.map(|at| at.to_array()),
            message: error.message,
        }
    })
}

fn plan(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &StandardLinker<'_>,
) -> Result<PlannedOperation, PlanError> {
    let mut notes = Vec::new();
    let result = {
        let _timer = crate::timing::stage("chamfer resolve");
        pipeline::resolve(job, env)
    };
    let mut resolved = match result {
        Ok(resolved) => resolved,
        Err(error) if error.kind == PlanErrorKind::RegionEmpty => {
            return Ok(PlannedOperation {
                path: None,
                allowance: job.allowance,
                execution: None,
                chamfer_notes: notes,
            });
        }
        Err(error) => return Err(error),
    };
    for piece in &resolved.passes {
        for (reason, sample) in [
            (piece.split_before, piece.samples.first()),
            (piece.split_after, piece.samples.last()),
        ] {
            if matches!(
                reason,
                Some(SplitReason::PoseCollision | SplitReason::SweepCollision)
            ) && let Some(sample) = sample
            {
                notes.push(SkipNote {
                    edge: String::new(),
                    at: sample.tip,
                    reason: SkipReason::Clearance,
                });
            }
        }
    }
    while !resolved.passes.is_empty() {
        let linked = {
            let _timer = crate::timing::stage("chamfer link");
            pipeline::link_resolved(job, env, linker, &resolved)
        };
        match linked {
            Ok(path) => {
                return Ok(PlannedOperation {
                    path: Some(path),
                    allowance: job.allowance,
                    execution: None,
                    chamfer_notes: notes,
                });
            }
            Err(error) if error.kind == PlanErrorKind::NoAdmissibleEntry => {
                let Some(at) = error.location else {
                    return Err(error);
                };
                let before = resolved.passes.len();
                resolved.passes.retain(|piece| {
                    piece
                        .samples
                        .first()
                        .is_none_or(|sample| sample.tip.distance(at) > 1e-8)
                });
                if resolved.passes.len() == before {
                    return Err(error);
                }
                notes.push(SkipNote {
                    edge: String::new(),
                    at,
                    reason: SkipReason::NoAirEntry,
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(PlannedOperation {
        path: None,
        allowance: job.allowance,
        execution: None,
        chamfer_notes: notes,
    })
}

#[derive(Deserialize)]
struct RecognizedEdge {
    edge_id: String,
    start: [f64; 2],
    end: [f64; 2],
    arc: Option<([f64; 2], f64)>,
    #[serde(default)]
    faces: Vec<u32>,
}

fn resolved_edges(
    region: &Value,
    chart: &PlaneChart,
    selection: &Selection,
) -> Result<(Vec<Edge>, Vec<SkipNote>), String> {
    let Some(paths) = region.get("chamfer_paths") else {
        return Ok((Vec::new(), Vec::new()));
    };
    let top = required(region, "top_z")?;
    let modeled = if region["modeled"] == true {
        let width = required(region, "width")?;
        let angle = required(region, "angle")?.to_radians();
        if width <= 0.0 || !(0.0..std::f64::consts::FRAC_PI_2).contains(&angle) || angle == 0.0 {
            return Err("Invalid modeled chamfer width or angle".into());
        }
        Some(Bevel {
            width,
            depth: width / angle.tan(),
        })
    } else {
        None
    };
    let mut edges = Vec::new();
    let mut notes = Vec::new();
    let paths: Vec<RecognizedEdge> = serde_json::from_value(paths.clone())
        .map_err(|error| format!("Chamfer edge geometry: {error}"))?;
    for path in paths {
        let faces: Vec<_> = path.faces.into_iter().map(FaceId).collect();
        if let Target::Faces(target) = &selection.target
            && !target.iter().any(|face| faces.contains(face))
        {
            continue;
        }
        let from = Point2::from_array(path.start);
        let mut to = Point2::from_array(path.end);
        let curve = match path.arc {
            None => Seg2::Line { from, to },
            Some((center, sweep)) => {
                if (sweep.abs() - std::f64::consts::TAU).abs() <= 1e-6 {
                    to = from;
                }
                Seg2::Arc {
                    from,
                    to,
                    center: Point2::from_array(center),
                    ccw: sweep > 0.0,
                }
            }
        };
        if modeled.is_some() {
            edges.push(Edge {
                id: path.edge_id,
                curve,
                top,
                faces,
                modeled,
            });
        } else {
            let at = chart
                .lift(curve.point_at(0.5), top)
                .map_err(|error| error.to_string())?
                .point;
            notes.push(SkipNote {
                edge: path.edge_id,
                at,
                reason: SkipReason::MissingRetainedBevel,
            });
        }
    }
    Ok((edges, notes))
}

fn selection(input: &NextPlanInput<'_>, overrides: &Value) -> Result<Selection, String> {
    let mut selection: Selection = if let Some(raw) = overrides.get("selection") {
        serde_json::from_value(raw.clone())
            .map_err(|error| format!("Chamfer geometry selection: {error}"))?
    } else {
        Selection::default()
    };
    if let Some(zone) = selection
        .avoid
        .iter()
        .find(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
    {
        return Err(format!(
            "Use a physical avoid volume for '{}' so chamfer leads and links can be checked.",
            zone.name
        ));
    }
    let authored = input.operation.targets.as_ref().filter(|targets| {
        targets.filter.is_none()
            && targets.edges.is_empty()
            && targets.features.is_empty()
            && !targets.faces.is_empty()
    });
    if let Some(targets) = authored {
        let faces = targets
            .faces
            .iter()
            .map(|&face| {
                u32::try_from(face)
                    .map(FaceId)
                    .map_err(|_| format!("Invalid chamfer face ID {face}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        selection.target = Target::Faces(faces);
    }
    Ok(selection)
}

fn required(object: &Value, key: &str) -> Result<f64, String> {
    object[key]
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{key} must be a finite number"))
}

fn optional_number(object: &Value, keys: &[&str]) -> Result<Option<f64>, String> {
    keys.iter()
        .find(|&&key| object.get(key).is_some())
        .map(|key| required(object, key))
        .transpose()
}

fn config(input: &NextPlanInput<'_>, location: Option<[f64; 3]>, message: String) -> NextPlanError {
    NextPlanError::Strategy {
        operation: input.operation.id.clone(),
        stage: "Chamfer setup".into(),
        location,
        message,
    }
}

pub(crate) fn notes_json(notes: &[SkipNote]) -> Value {
    Value::Array(notes.iter().map(|note| {
        let (reason, message) = match note.reason {
            SkipReason::UnpreparedStock => ("unprepared_stock", "Prepare the wall and top at this edge before chamfering."),
            SkipReason::CutterMismatch => ("cutter_mismatch", "The selected tool cannot reach the bevel at its width and angle."),
            SkipReason::OffsetCollapse => ("offset_collapse", "The cutter cannot fit the compensated edge."),
            SkipReason::MissingRetainedBevel => ("missing_retained_bevel", "This sharp edge needs a bevel in the retained geometry for gouge checking."),
            SkipReason::Clearance => ("clearance", "The edge portion could not be certified within clearance and selection limits."),
            SkipReason::NoAirEntry => ("no_air_entry", "The edge portion has no certified air entry."),
        };
        json!({"edge": note.edge, "location": note.at.to_array(), "reason": reason, "message": message})
    }).collect())
}

/// Preserve incident B-rep face IDs in the compact order of the imported
/// edge display polylines. The importer omits seams and unresolved edges.
pub(crate) fn edge_faces(
    loaded: &specify_core::part::LoadedPart,
    polylines: &Value,
) -> Vec<Vec<usize>> {
    let key = |point: [f64; 3]| point.map(|v| (10_000.0 * v).round() as i64);
    let part = &loaded.part;
    let incidence = part.edge_faces();
    let mut by_endpoints = BTreeMap::<_, Vec<usize>>::new();
    for (i, edge) in part.edges.iter().enumerate() {
        if incidence.get(i).is_none_or(|faces| faces.len() != 2)
            || loaded.unresolved_edges.contains(&i)
            || part.unresolved_edges().contains(&i)
        {
            continue;
        }
        if let Some((first, last)) = edge.samples.first().zip(edge.samples.last()) {
            by_endpoints
                .entry((key(*first), key(*last)))
                .or_default()
                .push(i);
        }
    }
    polylines
        .as_array()
        .into_iter()
        .flatten()
        .map(|polyline| {
            let Some(coords) = polyline.as_array() else {
                return Vec::new();
            };
            let point = |p: &[Value]| -> Option<[i64; 3]> {
                let [a, b, c] = p else {
                    return None;
                };
                Some(key([a.as_f64()?, b.as_f64()?, c.as_f64()?]))
            };
            let Some(ends) = coords
                .first_chunk::<3>()
                .and_then(|first| Some((point(first)?, point(coords.last_chunk::<3>()?)?)))
            else {
                return Vec::new();
            };
            by_endpoints
                .get(&ends)
                .and_then(|candidates| {
                    candidates.iter().find(|&&i| {
                        let mut samples = part.edges[i].samples.iter().copied().map(key);
                        coords
                            .chunks_exact(3)
                            .all(|p| point(p).is_some_and(|p| samples.any(|q| q == p)))
                    })
                })
                .and_then(|&i| incidence.get(i))
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

#[cfg(test)]
mod tests;
