//! Resolves native `edge_chamfer` operations from setup-local recognized edges.
//!
//! Maps the selected tool, feeds, width, axial tip offset, radial pass limit,
//! stock to leave, clearance and Selection. A modeled bevel uses its measured
//! legs. The operation orientation establishes the chart and fixed tool axis. Legacy
//! radial tip clearance is interpreted using the selected cone angle.
//!
//! Legacy diameter screens, pre-clipped machining paths, fixed edge stop
//! limits, cutter compensation, traversal direction, separate lead shapes,
//! retract/feed heights, and inferred bevels in place of fillets are unmapped.
//! Sharp edges authorize cutting within the bounded bevel on selected stock-ready edges.

use std::collections::BTreeSet;

use chipwise_camcore::{
    link::StandardLinker,
    pipeline::{
        self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, Projection,
        SplitReason, Stage,
    },
    select::{AvoidGeometry, Selection, Target},
};
use chipwise_geom::{FaceId, Point2, PointIn, plane2d::Seg2};
use chipwise_ops_prismatic::chamfer::{Bevel, Chamfer, Edge, Settings, SkipNote, SkipReason};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::spec::params::{self, Param};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, SettingMap};
use crate::{chain::PlanInput, intent::ChamferIntent};

/// The design mesh for clearance must fit inside the tessellation
/// share of this job's budget. A facet from the display mesh can extend
/// into a bore beyond the entire authorized bevel. Use the same bound
/// for planning and checking the emitted motion on the retained bodies.
pub(super) fn clearance_mesh(
    part: &crate::Part,
    tolerance: chipwise_geom::tolerance::ToleranceBudget,
) -> Result<std::sync::Arc<chipwise_geom::TriMesh>, String> {
    part.chamfer_mesh_at(tolerance.share(chipwise_geom::tolerance::ToleranceStage::Tessellation))
}

/// An inner wire of an incident planar face identifies a pocket or bore rim.
/// Such guides can retry with shorter analytic sweeps.
pub(super) fn interior(part: &crate::Part, geometry: &Value) -> bool {
    if geometry.get("chamfer_guides").is_none() {
        return false;
    }
    let regions = geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice);
    regions
        .iter()
        .flat_map(|r| r["chamfer_paths"].as_array().into_iter().flatten())
        .any(|path| {
            let Some(id) = path["edge_id"].as_str().and_then(|s| s.parse::<u64>().ok()) else {
                return false;
            };
            path["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .any(|face| {
                    let index = face as usize;
                    part.analysis["faces"][index]["kind"] == "plane"
                        && part.mesh["face_wires"][index]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .skip(1)
                            .flat_map(|wire| wire.as_array().into_iter().flatten())
                            .any(|edge| edge[0].as_u64() == Some(id))
                })
        })
}

pub(super) struct Planner;

/// The deepest modeled seat sets the pass count. With material on the
/// left, a clockwise circular guide is an inside edge. A mixed selection
/// keeps its ordinary pass policy, as do sharp or exterior edges.
pub(crate) fn inward_passes(geometry: &Value, op: super::PlanOperation<'_>) -> Option<u32> {
    if [
        &params::PASSES,
        &params::CHAMFER_WIDTH_STEP,
        &params::CHAMFER_MAX_PASS_WIDTH,
    ]
    .iter()
    .any(|setting| op.overrides().contains_key(setting.key()))
    {
        return None;
    }
    let mut depth = 0.0_f64;
    for region in geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice)
    {
        let paths = region["chamfer_paths"].as_array()?;
        if region["modeled"] != true
            || paths.is_empty()
            || !paths
                .iter()
                .all(|path| path["arc"][1].as_f64().is_some_and(|sweep| sweep < 0.0))
        {
            return None;
        }
        let slope = chipwise_trig::tan(region["angle"].as_f64()?.to_radians());
        depth = depth.max(region["width"].as_f64()? / slope);
    }
    let stepdown = params::STEPDOWN.decode(op.resolved(params::STEPDOWN.key()))?;
    // tan(45°) can round one ulp below one at an exact pass boundary.
    (depth > 0.0 && stepdown > 0.0).then(|| (depth / stepdown).next_down().ceil().max(1.) as u32)
}

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let origin: [f64; 3] =
            serde_json::from_value(input.operation_setup["origin_model"].clone())
                .map_err(|error| config(&input, None, format!("Setup origin: {error}")))?;
        let invalid = |message| config(&input, Some(origin), message);
        let resolved = input.frame.clone().map_err(invalid)?;
        let operation = input.operation;
        let overrides = operation.overrides();
        let selection = selection(&input, overrides).map_err(invalid)?;
        let settings = |params: &[&Param<f64>]| {
            params
                .iter()
                .find_map(|param| param.get(&overrides).map(|value| (param, value)))
                .map(|(param, value)| {
                    param
                        .decode(Some(value))
                        .ok_or_else(|| invalid(format!("{} must be a finite number", param.key())))
                })
                .transpose()
        };
        let width = settings(&[&params::CHAMFER_WIDTH])?.unwrap_or(0.25);
        if width <= 0.0 {
            return Err(invalid("Chamfer width must be positive".into()));
        }
        let mut edges = Vec::new();
        let mut receivers = std::collections::BTreeMap::new();
        let guides: Vec<Vec<[f64; 2]>> = input
            .geometry
            .get("chamfer_guides")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| invalid(format!("Chamfer guides: {e}")))?
            .unwrap_or_default();
        let mut guide_edges = std::collections::BTreeMap::new();
        for region in input.geometry["regions"]
            .as_array()
            .map_or(std::slice::from_ref(input.geometry), Vec::as_slice)
        {
            let selected = resolved_edges(region, &selection).map_err(invalid)?;
            if let Some(group) = region["guide_group"].as_u64() {
                let guide = guides
                    .get(group as usize)
                    .ok_or_else(|| invalid("Missing directed chamfer guide.".into()))?;
                for edge in &selected {
                    let at = edge.curve.point_at(0.5);
                    let segment = guide
                        .windows(2)
                        .map(|p| Seg2::Line {
                            from: Point2::from_array(p[0]),
                            to: Point2::from_array(p[1]),
                        })
                        .min_by(|a, b| {
                            a.closest_point(at)
                                .distance(at)
                                .total_cmp(&b.closest_point(at).distance(at))
                        })
                        .ok_or_else(|| invalid("Empty chamfer guide.".into()))?;
                    let tangent = edge
                        .curve
                        .tangent_at(0.5)
                        .map_err(|e| invalid(e.to_string()))?
                        .get();
                    guide_edges.insert(
                        edge.id.clone(),
                        (
                            group as usize,
                            tangent.dot(segment.to() - segment.from()) < 0.,
                        ),
                    );
                }
            }
            if let Some(value) = region.get("receiver") {
                let receiver = chipwise_ops_prismatic::chamfer::Receiver::deserialize(value)
                    .map_err(|err| invalid(format!("Chamfer receiver: {err}")))?;
                for edge in &selected {
                    receivers.insert(edge.id.clone(), receiver);
                }
            }
            edges.extend(selected);
        }
        if edges.is_empty() {
            return Ok(PlannedOperation::default());
        }
        let calculated = operation.calculated();
        // Without a tool, the cutting calculation's own note says why.
        let tool = input.require_tool("No chamfer mill or conical spot drill picked.")?;
        let id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("Chamfer tool has no ID".into()))?;
        let cutting = |param: &Param<f64>| {
            param
                .decode(param.get(&overrides).or_else(|| param.get(calculated)))
                .filter(|n| *n > 0.0)
                .ok_or_else(|| {
                    invalid(calculated["notes"][0].as_str().map_or_else(
                        || format!("{} must be a positive number", param.key()),
                        str::to_owned,
                    ))
                })
        };
        let feed = cutting(&params::FEED)?;
        let plunge = cutting(&params::PLUNGE)?;
        let rpm = cutting(&params::SPINDLE_RPM)?;
        // Cutting-data resolution shares these tip-offset and legacy clearance inputs.
        let tip_offset = crate::job::chamfer_tip_offset(&overrides, tool).map_err(invalid)?;
        let count = settings(&[&params::PASSES])?;
        if count.is_some_and(|n| n < 1.0 || n.fract() != 0.0 || n > 4096.0) {
            return Err(invalid(
                "Chamfer passes must be a whole number from 1 to 4096".into(),
            ));
        }
        let max_pass_width =
            settings(&[&params::CHAMFER_WIDTH_STEP, &params::CHAMFER_MAX_PASS_WIDTH])?;
        if max_pass_width.is_some_and(|n| n <= 0.0) {
            return Err(invalid("Chamfer pass width must be positive".into()));
        }
        let stock_to_leave = settings(&[
            &params::STOCK_TO_LEAVE,
            &params::LEAVE_WALLS,
            &params::LEAVE,
        ])?
        .unwrap_or(0.0);
        if stock_to_leave < 0.0 {
            return Err(invalid("Chamfer stock to leave must be nonnegative".into()));
        }
        let mesh_reserve = if edges.iter().all(|e| receivers.contains_key(&e.id)) {
            0.
        } else {
            input.part.mesh["deflection_mm"]
                .as_f64()
                .unwrap_or(0.0)
                .clamp(0.0, input.job().finish_tolerance_mm() * 0.4)
        };
        if tip_offset.is_some_and(|offset| !offset.is_finite()) {
            return Err(invalid("Chamfer tip offset must be finite.".into()));
        }
        let intent = ChamferIntent {
            frame: resolved,
            sources: crate::intent::CurveSources::resolve(input.geometry, operation.targets())
                .map_err(invalid)?,
            edges,
            receivers,
            selection,
            guide_edges,
            sharp_width_mm: width,
            tip_offset_mm: tip_offset,
            radial_allowance_mm: stock_to_leave,
            mesh_reserve_mm: mesh_reserve,
        };
        input.plan_intent(id, intent, chain, |target| {
            let chart = target.frame.chart();
            let max_width = target
                .edges
                .iter()
                .filter_map(|edge| edge.modeled.map(|bevel| bevel.width))
                .reduce(f64::max)
                .unwrap_or(target.sharp_width_mm);
            let mut link = match settings(&[&params::CHAMFER_LEAD_RADIUS])? {
                Some(radius) if radius < 0.0 => {
                    return Err(invalid("Chamfer lead radius must be nonnegative".into()));
                }
                Some(radius) => Chamfer::link_options(radius),
                None => Chamfer::default_link_options(max_width),
            };
            if !target.guide_edges.is_empty() {
                link.leads.side = chipwise_camcore::link::LeadSide::Auto;
                link.schedule.ordering = chipwise_camcore::link::OrderingMode::AsPrepared;
            }
            link.stock.local_clearance = true;
            // A wide seat may have no air entry through its original pilot at
            // full depth. Stage by the recipe's axial step unless the programmer
            // specified the passes. Every later entry must clear the actual
            // stock left by preceding cuts, including any skipped portions.
            if target
                .edges
                .iter()
                .all(|edge| edge.modeled.is_some() && edge.curve.sweep() < 0.)
            {
                link.stock.linking = chipwise_camcore::link::StockLinking::Rolling;
            }
            let count = count.or_else(|| inward_passes(input.geometry, operation).map(f64::from));
            let stock = crate::plan::stock_bounds(input.stock_bounds, input.operation_setup, false)
                .ok_or_else(|| invalid("Missing setup stock bounds".into()))?;
            if let Some(clearance) = settings(&[&params::CLEARANCE])? {
                if clearance <= stock.max[2] {
                    return Err(invalid(
                        "Chamfer clearance must be above the setup stock".into(),
                    ));
                }
                target.frame.raise_clearance(&mut link, clearance);
            }
            let pattern_settings = Settings {
                width: target.sharp_width_mm,
                tip_offset: target.tip_offset_mm,
                max_pass_width,
                stock_to_leave: target.radial_allowance_mm,
            };
            let policy = target.frame.policy();
            let run_as = |pattern: &Chamfer,
                          collision_response: CollisionResponse<'static>|
             -> Result<PlannedOperation, NextPlanError> {
                let mut planned = chain(
                    &OpInput {
                        op: OpId(operation.id().to_owned()),
                        tool: ToolId(id.into()),
                        chart: &chart,
                        region: None,
                        pattern,
                        policy: &policy,
                        projection: Projection::CheckOnly,
                        fit_located_arcs: false,
                        collision_response,
                        allowance: 0.0,
                        depth: stock.max[2],
                        feeds: MoveFeeds {
                            cut: feed,
                            lead: feed,
                            plunge,
                            ramp: super::ramp_feed::entry_ramp_feed(
                                calculated,
                                Some(rpm),
                                plunge,
                                feed,
                                input.machine.max_feed_mm_min,
                                3.0,
                            ),
                            link: feed,
                            retract: feed,
                            rapid: None,
                        },
                        clearance_margin: link.clearance.safe_distance,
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
                            detail: None,
                        });
                    }
                }
                let to_chart = target.frame.frame.inverse();
                for note in planned
                    .chamfer_notes
                    .iter_mut()
                    .filter(|n| n.edge.is_empty())
                {
                    let local = to_chart.apply_point(PointIn::new(note.at)).into_inner();
                    let xy = Point2::new(local.x, local.y);
                    let distance = |edge: &Edge| {
                        chipwise_trig::hypot(
                            edge.curve.closest_point(xy).distance(xy),
                            edge.top - local.z,
                        )
                    };
                    if let Some(closest) = target
                        .edges
                        .iter()
                        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                    {
                        note.edge.clone_from(&closest.id);
                    }
                }
                Ok(planned)
            };
            let run = |pattern: &Chamfer| run_as(pattern, CollisionResponse::Trim);
            // A chamfer that collisions leave with nothing to cut keeps its whole
            // path instead, each collision located, and posting stays blocked.
            // `None` when no collision reproduces on a complete route.
            let preview = |pattern: &Chamfer| match run_as(pattern, CollisionResponse::Fail) {
                Err(error) if input.chain.inputs.cancellation.is_cancelled() => Err(error),
                Ok(kept) if kept.path.is_some() && kept.collision_refusal.is_some() => {
                    Ok(Some(kept))
                }
                _ => Ok(None),
            };
            let build = |settings: Settings| {
                let mut settings = settings;
                if let Some(count) = count {
                    let step = (max_width - target.radial_allowance_mm).max(f64::EPSILON) / count;
                    settings.max_pass_width =
                        Some(settings.max_pass_width.map_or(step, |max| max.min(step)));
                }
                Chamfer::new(target.edges.clone(), settings, target.selection.clone())
                    .with_planar_reserve(target.mesh_reserve_mm)
                    .with_receivers(target.receivers.clone())
                    .protect_sharp_caps()
                    .with_guide_edges(target.guide_edges.clone())
            };
            let authored = build(pattern_settings.clone());
            let mut planned = match run(&authored) {
                Err(error) if collision_refusal(&error) => preview(&authored)?.ok_or(error)?,
                result => result?,
            };
            if interior(input.part, input.geometry)
                && planned
                    .chamfer_notes
                    .iter()
                    .any(|n| n.reason == SkipReason::Clearance)
            {
                match run(&build(pattern_settings.clone()).with_local_sweeps()) {
                    Err(error) if input.chain.inputs.cancellation.is_cancelled() => {
                        return Err(error);
                    }
                    Ok(refined)
                        if refined.path.is_some()
                            && (planned.path.is_none() || refined.chamfer_notes.is_empty()) =>
                    {
                        planned = refined;
                    }
                    _ => {}
                }
            }
            // A pinned tip offset stays as authored; its skipped intervals are
            // reported. Only an automatic contact falls back to the tip.
            if target.tip_offset_mm.is_none()
                && planned.path.is_none()
                && planned.chamfer_notes.iter().any(|note| {
                    matches!(
                        note.reason,
                        SkipReason::Clearance
                            | SkipReason::NoAirEntry
                            | SkipReason::CutterMismatch
                            | SkipReason::TooShort { .. }
                    )
                })
            {
                let shallower = build(Settings {
                    tip_offset: Some(0.0),
                    ..pattern_settings
                });
                let alternate = match run(&shallower) {
                    Err(error) if collision_refusal(&error) => None,
                    result => Some(result?),
                };
                if let Some(alternate) = alternate.filter(|alternate| {
                    alternate.path.is_some()
                        || alternate.chamfer_notes.len() < planned.chamfer_notes.len()
                }) {
                    planned = alternate;
                }
            }
            // The preview itself confirms a collision on a complete route.
            if planned.path.is_none()
                && let Some(kept) = preview(&authored)?
            {
                planned = kept;
            }
            planned.spindle_rpm = Some(rpm);
            Ok(planned)
        })
    }
}

pub(super) fn checked_path(
    op: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: chipwise_contact::ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let mut error = None;
    let chord_bound = chord_bound(&input);
    let result = chipwise_chain::with_authorized_removal_with_backend(
        op,
        input,
        backend,
        |job, env, linker| plan(job, env, linker).inspect_err(|err| error = Some(err.clone())),
    );
    let (mut planned, removal) = result.map_err(|failure| {
        let Some(error) = error else {
            return NextPlanError::Strategy {
                operation: op.op.0.clone(),
                stage: format!("{:?}", failure.stage),
                location: None,
                message: failure.detail,
            };
        };
        // A collision refusal stays typed, so the chain can preview the
        // whole path with each collision located.
        if error.kind == PlanErrorKind::CollisionUnresolved {
            return error.into();
        }
        NextPlanError::Strategy {
            operation: error.op.0,
            stage: format!("{:?}", error.stage),
            location: error.location.map(|at| at.to_array()),
            message: error.message,
        }
    })?;
    if planned.path.is_some() {
        planned.authorized_removal = removal;
    }
    record_chords(op, &mut planned, chord_bound)?;
    Ok(planned)
}

/// [checked_path] keeping the cuts a collision refuses, each collision
/// located, on the same authorized bevel.
pub(super) fn preview_path(
    op: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: chipwise_contact::ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let chord_bound = chord_bound(&input);
    let mut planned = crate::chain::preview_authorized_cuts(op, input, backend)?;
    record_chords(op, &mut planned, chord_bound)?;
    Ok(planned)
}

/// Chordal error of the tessellated bevel an authorized path cuts to.
fn chord_bound(input: &PlanInput<'_, '_>) -> f64 {
    input
        .tolerance
        .share(chipwise_geom::tolerance::ToleranceStage::Tessellation)
        / 4.0
}

fn record_chords(
    op: &OpInput<'_>,
    planned: &mut PlannedOperation,
    chord_bound: f64,
) -> Result<(), NextPlanError> {
    if let Some(path) = &mut planned.path
        && !planned.authorized_removal.is_empty()
    {
        path.tolerance
            .record(
                chipwise_geom::tolerance::ToleranceStage::Tessellation,
                chord_bound,
            )
            .map_err(|error| NextPlanError::Strategy {
                operation: op.op.0.clone(),
                stage: "Chamfer tessellation".into(),
                location: None,
                message: error.to_string(),
            })?;
    }
    Ok(())
}

fn collision_refusal(error: &NextPlanError) -> bool {
    matches!(error, NextPlanError::Pipeline { source, .. }
        if source.kind == PlanErrorKind::CollisionUnresolved)
}

fn plan(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &StandardLinker<'_>,
) -> Result<PlannedOperation, PlanError> {
    let mut notes = Vec::new();
    let result = {
        let _timer = crate::timing::stage("chamfer resolve");
        let options = pipeline::PlanOptions {
            local_stock_bounds: true,
            ..pipeline::PlanOptions::for_setup()
        };
        pipeline::CheckedPasses::resolve(job, env, &options)
    };
    // Each retry leaves pieces out with their evidence, so it sweeps no cut
    // again.
    let (mut passes, resolved) = match result {
        Ok(resolved) => resolved,
        Err(error)
            if matches!(
                error.kind,
                PlanErrorKind::RegionEmpty | PlanErrorKind::MotionRemoved
            ) && error.stage != Stage::Clearance =>
        {
            if let Some(at) = error.location {
                notes.push(SkipNote {
                    edge: String::new(),
                    at,
                    reason: SkipReason::Clearance,
                    detail: Some(error.message),
                });
            }
            return Ok(PlannedOperation {
                allowance: job.allowance,
                chamfer_notes: notes,
                ..Default::default()
            });
        }
        Err(error) => return Err(error),
    };
    for piece in passes.as_slice() {
        for (reason, sample) in [
            (piece.split_before, piece.samples.first()),
            (piece.split_after, piece.samples.last()),
        ] {
            let detail = match reason {
                Some(SplitReason::PoseCollision) => {
                    "Cut clearance could not be certified at this position."
                }
                Some(SplitReason::SweepCollision) => {
                    "Cut clearance could not be certified along this move."
                }
                _ => continue,
            };
            if let Some(sample) = sample {
                notes.push(SkipNote {
                    edge: String::new(),
                    at: sample.tip,
                    reason: SkipReason::Clearance,
                    detail: Some(detail.into()),
                });
            }
        }
    }
    while !passes.is_empty() {
        let linked = {
            let _timer = crate::timing::stage("chamfer link");
            passes.link(job, env, linker, resolved.tolerance)
        };
        match linked {
            Ok(linked) => {
                return Ok(PlannedOperation {
                    chamfer_notes: notes,
                    fixture_leftovers: resolved.fixture_leftovers,
                    avoidance: resolved.avoidance,
                    ..PlannedOperation::linked(linked, job.allowance)
                });
            }
            // Only a trimming chamfer leaves out a piece it cannot link.
            Err(error)
                if resolved.fixture_leftovers.is_empty()
                    && job.collision_response != CollisionResponse::Fail
                    && matches!(
                        error.kind,
                        PlanErrorKind::NoAdmissibleEntry | PlanErrorKind::CollisionUnresolved
                    ) =>
            {
                let Some(at) = error.location else {
                    return Err(error);
                };
                let before = passes.len();
                passes.retain(|piece| {
                    [piece.samples.first(), piece.samples.last()]
                        .into_iter()
                        .flatten()
                        .all(|sample| sample.tip.distance(at) > 1e-8)
                });
                if passes.len() == before {
                    return Err(error);
                }
                notes.push(SkipNote {
                    edge: String::new(),
                    at,
                    detail: Some(format!("Linking: {}", error.message)),
                    reason: if error.kind == PlanErrorKind::NoAdmissibleEntry {
                        SkipReason::NoAirEntry
                    } else {
                        SkipReason::Clearance
                    },
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(PlannedOperation {
        allowance: job.allowance,
        chamfer_notes: notes,
        ..Default::default()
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
    #[serde(default)]
    wall_draft: f64,
}

fn resolved_edges(region: &Value, selection: &Selection) -> Result<Vec<Edge>, String> {
    let Some(paths) = region.get("chamfer_paths") else {
        return Ok(Vec::new());
    };
    let top = required(region, "top_z")?;
    let modeled = if region["modeled"] == true {
        let width = required(region, "width")?;
        let angle = required(region, "angle")?.to_radians();
        if width <= 0.0 || !(0.0..std::f64::consts::FRAC_PI_2).contains(&angle) || angle == 0.0 {
            return Err("Invalid modeled chamfer width or angle".into());
        }
        let depth = width / angle.tan();
        if !depth.is_finite() {
            return Err("Invalid modeled chamfer depth".into());
        }
        Some(Bevel { width, depth })
    } else {
        None
    };
    let mut edges = Vec::new();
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
        edges.push(Edge {
            id: path.edge_id,
            curve,
            top,
            faces,
            modeled,
            wall_draft: path.wall_draft,
        });
    }
    Ok(edges)
}

fn selection(input: &NextPlanInput<'_>, overrides: SettingMap<'_>) -> Result<Selection, String> {
    let mut selection =
        crate::operation_settings::selection_limits(params::SELECTION.get(overrides))
            .map_err(|error| format!("Chamfer geometry selection: {error}"))?;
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
    let authored = input.operation.targets().filter(|targets| {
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

fn config(input: &NextPlanInput<'_>, location: Option<[f64; 3]>, message: String) -> NextPlanError {
    NextPlanError::Strategy {
        operation: input.operation.id().to_owned(),
        stage: "Chamfer setup".into(),
        location,
        message,
    }
}

pub(crate) fn notes_json(notes: &[SkipNote]) -> Value {
    Value::Array(notes.iter().map(|note| {
        let short;
        let (reason, message) = match note.reason {
            SkipReason::UnpreparedStock => ("unprepared_stock", "Prepare the wall and top at this edge before chamfering."),
            SkipReason::CutterMismatch => ("cutter_mismatch", "The selected tool cannot reach the bevel at its width and angle."),
            SkipReason::OffsetCollapse => ("offset_collapse", "The cutter cannot fit the compensated edge."),
            SkipReason::ProtectedEnd => ("protected_end", "Reserved for the cutter at the end of an open stroke."),
            SkipReason::TooShort { path_mm, end_mm } => {
                short = format!("The {path_mm:.2} mm chamfer path is too short. The cutter needs {end_mm:.2} mm at each end.");
                ("too_short", short.as_str())
            }
            SkipReason::Clearance => ("clearance", "The edge portion could not be certified within clearance and selection limits."),
            SkipReason::NoAirEntry => ("no_air_entry", "The edge portion has no certified air entry."),
        };
        json!({"edge": note.edge, "location": note.at.to_array(), "reason": reason, "message": note.detail.as_deref().unwrap_or(message)})
    }).collect())
}

#[cfg(test)]
mod tests;
