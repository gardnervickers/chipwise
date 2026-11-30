use crate::{
    SetupProgram, fixtures, job,
    operation_chamfer::Allowance,
    problems::{defer_operation, detail, problem},
    timing,
};
use camlib::{
    limits::LinkGuard,
    material::{Assessment, Options as MaterialOptions, Report, SurfaceEnclosure, SurfaceTarget},
    motion::{Curve, Event, Motion, MoveKind},
    operation::OperationPlan,
    pocket::Operation,
    stock::{Stock, StockSpec},
    stock_contact,
    stream::{DEFAULT_FRAME_LIMIT, MillingCheckpoint, StreamManifest, StreamProducer},
    stream_verification::{Binding, Check},
    surface::SurfaceMesh,
    tool::PreparedAssembly,
    verification::{Finding, FindingKind, PreparedScene, Scene, Status, ToolPart},
};
use chipwise_post::{OperationRange, Program};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, OnceLock, atomic::AtomicBool},
};

mod evidence;
mod parallel_entry;
mod residual;
mod thread_stock;

pub(crate) use evidence::Evidence;
pub(crate) use residual::OppositeStock;

const MAX_MOTIONS: u64 = 350_000;

pub(crate) struct RunResult {
    pub program: Option<SetupProgram>,
    pub outcomes: Vec<(String, (&'static str, Option<String>))>,
    pub cutting_operations: Vec<String>,
    pub adaptive_coverage: BTreeMap<String, Value>,
    pub simulation: Simulation,
    pub clear_prefix: Vec<OperationPrefix>,
    pub checkpoints: VecDeque<(usize, Arc<MillingCheckpoint>)>,
    pub timeline: Arc<Vec<u64>>,
    #[cfg(test)]
    pub replayed: usize,
    #[cfg(test)]
    pub restored: usize,
}

pub(crate) struct OperationPrefix {
    events: usize,
    motions: u64,
    timeline: usize,
    faced_stock_top: Option<f64>,
}

pub(crate) fn run(
    job: &job::Job,
    setup: &Value,
    work_offset: String,
    surface: Result<SurfaceMesh, String>,
    prefix: Option<(&RunResult, usize)>,
    evidence: Evidence<'_>,
) -> Result<RunResult, String> {
    let manifest: StreamManifest = serde_json::from_value(job.manifest.clone())
        .map_err(|error| format!("setup {}: invalid CAM manifest: {error}", job.setup))?;
    let initial_position = manifest.initial_position_mm;
    let binding = Binding::new(&manifest)?;
    let resume = prefix
        .and_then(|(previous, length)| {
            previous
                .checkpoints
                .iter()
                .rev()
                .find(|(count, _)| *count <= length)
        })
        .and_then(|(count, prior)| {
            StreamProducer::from_milling_prefix(manifest.clone(), prior)
                .ok()
                .map(|producer| (*count, producer))
        });
    let (restored, mut producer) = match resume {
        Some((count, producer)) => (count, producer),
        None => (0, StreamProducer::new(manifest.clone())?),
    };
    let mut checkpoints = prefix.map_or_else(VecDeque::new, |(prior, _)| {
        prior
            .checkpoints
            .iter()
            .take_while(|(count, _)| *count <= restored)
            .cloned()
            .collect()
    });
    // Bound retained dense grids per setup variant. Newer boundaries are
    // preferred because a suffix edit can reuse the most work there.
    let grid_bytes =
        std::mem::size_of::<camlib::stock::HeightBounds>() * producer.stock()?.cells().len();
    let checkpoint_limit = (12 * 1024 * 1024 / grid_bytes).min(8);
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let mut motions = Vec::new();
    let mut operations: Vec<OperationRange> = Vec::new();
    let mut outcomes = Vec::new();
    let mut cutting_operations = Vec::new();
    let mut adaptive_coverage = BTreeMap::new();
    let mut timeline = Vec::new();
    let mut problems = Vec::new();
    let mut active_tool: Option<&str> = None;
    let mut clear_prefix = Vec::new();
    let mut allowances = Vec::new();
    let mut stock_intent = residual::Intent::new(setup, evidence.calculated);
    let mut verified_rough_floor: Option<f64> = None;
    let mut faced_stock_top = None;
    let mut header = evidence::Header::new(evidence, &manifest);

    let native_operations = job.manifest["operations"]
        .as_array()
        .ok_or("missing operations")?;
    for (index, (operation, source)) in manifest
        .operations
        .iter()
        .zip(native_operations)
        .enumerate()
    {
        let op_id = job.operation_id(operation.id());
        let design = setup["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|op| op["id"] == op_id);
        if index >= restored
            && let Some(top) = evidence.calculated.get(operation.id())
                .and_then(|details| details["precedingFacingTop"].as_f64())
            && producer.stock()?.cells().iter().any(|cell| {
                cell.upper_mm > top + 16. * manifest.sweep.tolerance_mm
            })
        {
            outcomes.push((operation.id().into(), ("refused", Some(format!(
                "This cut was planned after facing the blank to Z {top:.3} mm. Complete the preceding facing pass before cutting at this tool reach."
            )))));
            continue;
        }
        let needs_roughing = design.is_some_and(|op| op["needs_roughing"] == true);
        if needs_roughing
            && let Operation::Contour(contour) = operation
            && verified_rough_floor.is_none_or(|floor| floor > contour.floor_z_mm + 1e-6)
        {
            outcomes.push((
                operation.id().into(),
                (
                    "refused",
                    Some("outside finish needs a verified preceding roughing cut".into()),
                ),
            ));
            continue;
        }
        let prior = prefix.map(|(prior, _)| prior);
        let start = if index < restored {
            index.checked_sub(1).map_or(0, |index| {
                prior.expect("retained execution").clear_prefix[index].motions
            })
        } else {
            producer.completed()
        };
        let scoped: Vec<_> = fixtures::applicable(setup, op_id).collect();
        let avoid_fixtures = || {
            scoped.iter().filter(|fixture| {
                source["limits"]["avoid"].as_array().is_some_and(|areas| {
                    areas
                        .iter()
                        .any(|area| area["region"]["name"] == fixture["avoid"]["region"]["name"])
                })
            })
        };
        let scene = if index < restored || scoped.is_empty() {
            None
        } else {
            let scene: Scene = serde_json::from_value(fixtures::scene(
                scoped.iter().map(|f| &f["body"]).collect(),
            ))
            .map_err(|e| e.to_string())?;
            Some(scene.prepare(Default::default())?)
        };
        let mut attempt = Attempt {
            parallel_entry: parallel_entry::Guard::for_operation(operation, &manifest)?,
            ..Default::default()
        };
        let mut checkpoint = None;
        let mut end = None;
        let outcome = if index < restored {
            let prior = prior.expect("retained execution");
            let cached_events = prior
                .operation_events(index)
                .expect("retained operation events");
            let boundary = &prior.clear_prefix[index];
            let from = index
                .checked_sub(1)
                .map_or(0, |index| prior.clear_prefix[index].timeline);
            attempt.events = cached_events.to_vec();
            attempt.timeline = prior.timeline[from..boundary.timeline].to_vec();
            attempt.motions = cached_events
                .iter()
                .filter_map(|event| match event {
                    Event::Motion { motion } => Some(motion.clone()),
                    _ => None,
                })
                .collect();
            end = Some(boundary.motions);
            timing::reused(operation.id());
            Ok(())
        } else if let Some(cached_events) = prefix.and_then(|(result, length)| {
            (index < length)
                .then(|| result.operation_events(index))
                .flatten()
        }) {
            timing::reused(operation.id());
            let outcome = attempt.replay(
                operation,
                cached_events,
                &mut producer,
                &manifest,
                &binding,
                scene.as_ref(),
                &cancel,
                active_tool,
            );
            if outcome.is_err() || attempt.uncertain {
                // Rechecking is authoritative. If the retained prefix no longer
                // reproduces clear motions, regenerate from the original stock.
                return run(job, setup, work_offset, surface, None, evidence);
            }
            outcome
        } else {
            let _timing = timing::stage(operation.id());
            checkpoint = Some(producer.checkpoint(DEFAULT_FRAME_LIMIT)?);
            attempt.generate(
                index,
                operation,
                &mut producer,
                &manifest,
                &binding,
                scene.as_ref(),
                &cancel,
                active_tool,
            )
        };
        if let Some((prior, length)) = prefix
            && index < length
        {
            attempt.entry_note = prior.outcomes.get(index).and_then(|(_, (_, note))| note.clone());
            attempt.adaptive_coverage = prior.adaptive_coverage.get(operation.id()).cloned();
        }
        if outcome.is_ok()
            && let Some(coverage) = attempt.adaptive_coverage.take()
        {
            adaptive_coverage.insert(operation.id().to_owned(), coverage);
        }
        let end = end.unwrap_or_else(|| producer.completed());
        match outcome {
            Ok(()) if end == start => {
                // A tool change without any motion is outside the checked
                // trajectory. Rewind it before planning the next operation.
                let Some(checkpoint) = checkpoint else {
                    return run(job, setup, work_offset, surface, None, evidence);
                };
                producer = StreamProducer::from_checkpoint(
                    manifest.clone(),
                    &checkpoint,
                    DEFAULT_FRAME_LIMIT,
                )?;
                outcomes.push((operation.id().into(), ("generated", attempt.entry_note)));
            }
            Ok(()) => {
                if let Operation::Roughing(roughing) = operation
                    && !attempt.uncertain
                {
                    verified_rough_floor = Some(roughing.floor_z_mm);
                }
                if !attempt.uncertain {
                    if problems.is_empty() && matches!(operation, Operation::Facing(_)) {
                        faced_stock_top = if index < restored {
                            prior.expect("retained execution").clear_prefix[index].faced_stock_top
                        } else {
                            Some(producer.stock()?.cells().iter()
                                .map(|cell| cell.upper_mm).fold(f64::NEG_INFINITY, f64::max))
                        };
                    }
                    stock_intent.checked_operation(
                        operation,
                        design,
                        &manifest,
                        manifest.stock.height()?.min_mm[2],
                        &attempt.motions,
                        evidence.calculated,
                        setup["opposite_profile"] == true,
                    );
                    header.checked_cut(
                        operation,
                        source,
                        &attempt.motions,
                        design.is_some_and(|op| op["user_authored"] != true),
                    );
                }
                active_tool = Some(operation.tool());
                for event in &mut attempt.events {
                    if let Event::Motion { motion } = event {
                        motion.operation = op_id.into();
                    }
                }
                for motion in &mut attempt.motions {
                    motion.operation = op_id.into();
                }
                if !attempt.uncertain
                    && attempt.motions.iter().any(|motion| {
                        matches!(
                            motion.kind,
                            MoveKind::Cut
                                | MoveKind::Plunge
                                | MoveKind::Lead
                                | MoveKind::Tap
                                | MoveKind::Thread
                        )
                    })
                {
                    cutting_operations.push(operation.id().into());
                }
                events.extend(attempt.events);
                motions.extend(attempt.motions);
                timeline.extend(attempt.timeline);
                problems.extend(attempt.problems);
                if let Some(previous) = operations
                    .last_mut()
                    .filter(|previous| previous.id == op_id)
                {
                    previous.end = end;
                } else {
                    operations.push(OperationRange {
                        id: op_id.into(),
                        start,
                        end,
                    });
                }
                let (status, reason) = if attempt.uncertain {
                    (
                        "uncertain",
                        Some("camlib could not clear all stock or fixture contacts".into()),
                    )
                } else {
                    if let Some(allowance) = job.chamfer_allowances.get(operation.id()) {
                        allowances.push(allowance.clone());
                    }
                    ("generated", attempt.entry_note)
                };
                if !attempt.uncertain && clear_prefix.len() == index {
                    clear_prefix.push(OperationPrefix {
                        events: events.len(),
                        motions: end,
                        timeline: timeline.len(),
                        faced_stock_top,
                    });
                    if index >= restored
                        && checkpoint_limit > 0
                        && index + 1 < manifest.operations.len()
                        && let Ok(checkpoint) = producer.retain_milling_prefix(index + 1)
                    {
                        checkpoints.push_back((index + 1, Arc::new(checkpoint)));
                        if checkpoints.len() > checkpoint_limit {
                            checkpoints.pop_front();
                        }
                    }
                }
                outcomes.push((operation.id().into(), (status, reason)));
            }
            Err(reason) => {
                // The failed operation may have emitted a prefix and removed material. Return
                // stock and machine state to the last complete operation before trying the next.
                producer = StreamProducer::from_checkpoint(
                    manifest.clone(),
                    &checkpoint.expect("generated operation checkpoint"),
                    DEFAULT_FRAME_LIMIT,
                )?;
                if attempt.problems.is_empty()
                    && design.is_some_and(|op| op["ball_rest"] == true)
                    && reason
                        == "rest finishing found no stock above the target by more than the threshold"
                {
                    outcomes.push((operation.id().into(), ("skipped", Some(reason))));
                    continue;
                }
                if attempt.problems.is_empty() {
                    let contact = if reason.contains("avoid")
                        || (!scoped.is_empty() && reason.contains("limits"))
                    {
                        Some(("fixture", "tool"))
                    } else if reason.contains("holder") {
                        Some(("holder", "holder"))
                    } else if reason.contains("shank") {
                        Some(("holder", "shank"))
                    } else if reason.contains("gouge") {
                        Some(("gouge", "cutter"))
                    } else if reason.contains("collision") {
                        Some(("collision", "tool"))
                    } else {
                        None
                    };
                    if let Some((kind, tool_part)) = contact {
                        let mut issue = problem(kind, operation.id(), None, None, None, &reason);
                        issue["what"] = json!(tool_part);
                        if kind == "fixture" {
                            let labels: Vec<_> = avoid_fixtures()
                                .filter_map(|fixture| fixture["label"].as_str())
                                .collect();
                            issue["with"] = json!(if labels.is_empty() {
                                "avoid area".into()
                            } else {
                                labels.join(", ")
                            });
                        } else if kind == "gouge" {
                            issue["with"] = json!("part");
                        }
                        defer_operation(&mut issue);
                        attempt.problems.push(issue);
                    }
                }
                for issue in &mut attempt.problems {
                    if issue["moveIndex"].is_number() {
                        issue["attemptedMoveIndex"] = issue["moveIndex"].take();
                    }
                }
                problems.extend(attempt.problems);
                let chamfer_edges = design
                    .filter(|op| op["kind"] == "edge_chamfer")
                    .map(|op| {
                        operation.id()
                            .strip_prefix(op_id)
                            .and_then(|suffix| suffix.strip_prefix('-'))
                            .and_then(|index| index.parse::<usize>().ok())
                            .and_then(|index| op["regions"].get(index))
                            .unwrap_or(op)
                    })
                    .map(crate::operation_chamfer::edge_ids)
                    .filter(|ids| !ids.is_empty());
                let reason = if let Some(edges) = chamfer_edges {
                    format!("Chamfer edge IDs {edges}: {}", detail(&reason))
                } else if op_id == operation.id() {
                    detail(&reason)
                } else {
                    let region = operation.id().rsplit('-').next().unwrap_or("");
                    format!("selected region {region}: {}", detail(&reason))
                };
                outcomes.push((operation.id().into(), ("refused", Some(reason))));
            }
        }
    }
    // A disabled, rejected or uncertain owner cannot discharge a rougher's
    // obligation. Recompute from the original stock and keep the normal errors.
    // The full-setup result is cacheable, but its undeferred prefix is not a
    // source of deferred events for later edits.
    let missing_owner = manifest.operations.iter().any(|op| match op {
        Operation::Roughing(r) if !r.defer_to_bores.is_empty() => {
            !outcomes
                .iter()
                .any(|(id, (status, _))| id == &r.id && *status == "generated")
                || r.defer_to_bores.iter().any(|id| {
                    !cutting_operations.contains(id)
                        || !outcomes
                            .iter()
                            .any(|(oid, (status, _))| oid == id && *status == "generated")
                })
        }
        _ => false,
    });
    if missing_owner {
        let mut fallback = job.clone();
        for op in fallback.manifest["operations"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if let Some(fields) = op.as_object_mut() {
                fields.remove("defer_to_bores");
            }
        }
        let mut result = run(&fallback, setup, work_offset, surface, None, evidence)?;
        result.clear_prefix.clear();
        result.checkpoints.clear();
        return Ok(result);
    }
    producer.finish(DEFAULT_FRAME_LIMIT)?;
    for issue in &mut problems {
        if let Some(id) = issue["op_id"].as_str() {
            issue["op_id"] = json!(job.operation_id(id));
        }
        if let Some(label) = issue
            .get("object_id")
            .and_then(Value::as_str)
            .and_then(|id| {
                setup["fixtures"]
                    .as_array()?
                    .iter()
                    .find(|item| item["body"]["id"] == id)
            })
            .and_then(|item| item["label"].as_str())
        {
            issue["object_label"] = json!(label);
            issue["with"] = json!(label);
            issue["message"] = json!(format!(
                "{label}: {}",
                issue["message"].as_str().unwrap_or("fixture contact")
            ));
        }
    }
    let timeline = Arc::new(timeline);
    let mut simulation = Simulation::new(
        setup,
        Stock::from_snapshot(producer.stock()?.snapshot())?,
        surface,
        timeline.clone(),
        problems,
        !motions.is_empty(),
        allowances,
        stock_intent,
    );
    simulation.faced_stock_top = faced_stock_top;
    let program = (!motions.is_empty()).then(|| SetupProgram {
        setup: job.setup.clone(),
        work_offset,
        motions,
        operations: operations.clone(),
        posted: None,
        transition_bounds: Default::default(),
        program: Program {
            force_limited: Default::default(),
            force_stock_prefix: false,
            initial_position_mm: initial_position,
            machine: job.machine.clone(),
            header_comments: header.comments(),
            events,
            operation_names: Default::default(),
            operations,
            tool_comments: job.tool_comments.clone(),
            notes: job.program_notes.clone(),
        },
    });
    Ok(RunResult {
        program,
        outcomes,
        cutting_operations,
        adaptive_coverage,
        simulation,
        clear_prefix,
        checkpoints,
        timeline,
        #[cfg(test)]
        replayed: prefix.map_or(0, |(_, length)| length),
        #[cfg(test)]
        restored,
    })
}

impl RunResult {
    fn operation_events(&self, index: usize) -> Option<&[Event]> {
        let end = self.clear_prefix.get(index)?.events;
        let start = index
            .checked_sub(1)
            .map_or(0, |prior| self.clear_prefix[prior].events);
        self.program.as_ref()?.program.events.get(start..end)
    }
}

#[derive(Default)]
struct Attempt {
    parallel_entry: Option<parallel_entry::Guard>,
    motions: Vec<Motion>,
    events: Vec<Event>,
    timeline: Vec<u64>,
    problems: Vec<Value>,
    uncertain: bool,
    adaptive_coverage: Option<Value>,
    entry_note: Option<String>,
}

fn profile_floor(operation: &Operation) -> Option<f64> {
    match operation {
        Operation::Contour(contour) if contour.profile_entry.is_some() => {
            Some(contour.floor_z_mm + contour.bottom_allowance_mm)
        }
        _ => None,
    }
}

fn full_depth_profile_plunge(
    stock: &Stock,
    assembly: &PreparedAssembly,
    motion: &Motion,
    floor: f64,
    cancel: &AtomicBool,
) -> Result<Option<Value>, String> {
    let options = stock_contact::Options::default();
    let Curve::Line { start, end } = motion.curve else {
        return Ok(None);
    };
    if motion.kind != MoveKind::Plunge
        || start[..2] != end[..2]
        || start[2] < stock.spec().max_mm[2] - options.tolerance_mm
        || end[2] > floor + options.tolerance_mm
        || end[2] >= start[2]
    {
        return Ok(None);
    }
    // Ask the stock verifier to test cutter contact as it would for a rapid,
    // while preserving the actual feed motion and its operation attribution.
    let probe = Motion {
        kind: MoveKind::Rapid,
        feed_mm_min: None,
        ..motion.clone()
    };
    let report = stock_contact::check(stock, assembly, &probe, options, cancel)?;
    let witness = report.findings.iter().find(|finding| {
        finding.finding.part == Some(ToolPart::Cutter)
            && finding.finding.status == Status::Violation
    });
    Ok(witness.map(|witness| {
        let mut issue = problem(
            "plunge_into_stock",
            &motion.operation,
            Some(motion.id),
            witness.contact_point_mm.or(Some(end)),
            None,
            "Outside profile plunges to full cutting depth through stock. Change the lead-in or start point so the cutter enters from clear stock.",
        );
        issue["with"] = json!("stock");
        issue["what"] = json!("cutter");
        defer_operation(&mut issue);
        issue
    }))
}

impl Attempt {
    fn generate(
        &mut self,
        index: usize,
        operation: &Operation,
        producer: &mut StreamProducer,
        manifest: &StreamManifest,
        binding: &Binding,
        scene: Option<&PreparedScene>,
        cancel: &AtomicBool,
        active_tool: Option<&str>,
    ) -> Result<(), String> {
        if active_tool != Some(operation.tool()) {
            producer.change_tool(operation.tool())?;
        }
        let tool = manifest
            .tools
            .iter()
            .find(|tool| tool.id == operation.tool())
            .ok_or("operation tool missing")?;
        let first_id = producer
            .completed()
            .checked_add(1)
            .ok_or("motion ID overflow")?;
        let mut operation_plan = if matches!(operation, Operation::Roughing(r) if !r.defer_to_bores.is_empty())
        {
            OperationPlan::prepare_in_run(
                manifest,
                index,
                producer.stock()?,
                producer.position(),
                first_id,
                cancel,
            )?
        } else {
            OperationPlan::prepare_with_stock(
                operation.clone(),
                tool,
                producer.stock()?,
                producer.position(),
                first_id,
                cancel,
            )?
        };
        let profile_floor = profile_floor(operation);
        let assembly = (scene.is_some() || profile_floor.is_some())
            .then(|| tool.prepare())
            .transpose()?;
        let guard = LinkGuard::new(operation.limits(), tool, manifest.sweep.tolerance_mm)?;
        self.events.extend(operation_plan.prefix_events());
        self.events.extend(operation_plan.take_events());
        while let Some(motion) = operation_plan.next_motion_with_stock(producer.stock()?, cancel)? {
            let motion = manifest.retract_policy(
                motion,
                producer.stock()?,
                operation.declares_retract_feed(),
            );
            self.record_motion(
                motion,
                producer,
                binding,
                guard.as_ref(),
                scene.zip(assembly.as_ref()),
                profile_floor.zip(assembly.as_ref()),
                cancel,
            )?;
            self.events.extend(operation_plan.take_events());
        }
        operation_plan.finish_report(cancel)?;
        if let OperationPlan::Roughing(roughing) = &operation_plan
            && roughing.report().clearing == "adaptive"
        {
            let layers: Vec<_> = roughing.report().layers.iter().map(|level| {
                let c = &level.clearing;
                let unentered: Vec<_> = c["unentered_areas"].as_array().into_iter().flatten()
                    .map(|a| json!({"reason":a["reason"],"atMm":a["at_mm"]})).collect();
                json!({
                    "tipZMm":level.tip_z_mm,"radialWidthMm":c["target_radial_engagement_mm"],
                    "ordinaryLimitDeg":c["engagement_limit_deg"], "ordinaryMaxDeg":c["proven_max_engagement_deg"],
                    "confinedStrokes":c["confined_strokes"].as_u64().unwrap_or(0),
                    "confinedLengthMm":c["confined_stroke_mm"].as_f64().unwrap_or(0.),
                    "confinedMaxDeg":c["confined_max_engagement_deg"],
                    "reachableResidualMm2":c["residual_reachable_area_mm2"],
                    "unresolvedResidualMm2":c["residual_unresolved_area_mm2"],
                    "unreachableResidualMm2":c["residual_unreachable_area_mm2"],
                    "unenteredAreas":unentered
                })
            }).collect();
            self.adaptive_coverage = Some(json!({"layers":layers}));
        }
        let omitted = match operation_plan.report() {
            camlib::operation::OperationReport::Trace(report) => report.skipped_entries,
            camlib::operation::OperationReport::Contour(report) => {
                if report.open_paths > 0 {
                    let omitted = if report.omitted_open_paths > 0 {
                        format!(
                            " {} segments had no clear entry or exit. Change leads or region to recover their coverage.",
                            report.omitted_open_paths
                        )
                    } else {
                        String::new()
                    };
                    self.entry_note = Some(format!(
                        "Cut {} open profile segments with clearance from the operation limits. Finish the protected spans in another setup.{omitted}",
                        report.open_paths,
                    ));
                }
                report.skipped_entries
            }
            _ => 0,
        };
        if omitted > 0 {
            self.entry_note = Some(format!(
                "Some finish paths ({omitted}) have insufficient room for a checked ramp. Review remaining stock for a follow-up operation."
            ));
        }
        self.events.extend(operation_plan.suffix_events());
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn replay(
        &mut self,
        operation: &Operation,
        events: &[Event],
        producer: &mut StreamProducer,
        manifest: &StreamManifest,
        binding: &Binding,
        scene: Option<&PreparedScene>,
        cancel: &AtomicBool,
        active_tool: Option<&str>,
    ) -> Result<(), String> {
        if active_tool != Some(operation.tool()) {
            producer.change_tool(operation.tool())?;
        }
        let tool = manifest
            .tools
            .iter()
            .find(|tool| tool.id == operation.tool())
            .ok_or("operation tool missing")?;
        let guard = LinkGuard::new(operation.limits(), tool, manifest.sweep.tolerance_mm)?;
        let profile_floor = profile_floor(operation);
        let assembly = (scene.is_some() || profile_floor.is_some())
            .then(|| tool.prepare())
            .transpose()?;
        for event in events {
            if let Event::Motion { motion } = event {
                let mut motion = motion.clone();
                // Cached motions use the published parent ID. The stream
                // verifier binds each checked motion to its native region.
                motion.operation = operation.id().into();
                self.record_motion(
                    motion,
                    producer,
                    binding,
                    guard.as_ref(),
                    scene.zip(assembly.as_ref()),
                    profile_floor.zip(assembly.as_ref()),
                    cancel,
                )?;
            } else {
                self.events.push(event.clone());
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn record_motion(
        &mut self,
        motion: Motion,
        producer: &mut StreamProducer,
        binding: &Binding,
        guard: Option<&LinkGuard>,
        fixture_check: Option<(&PreparedScene, &PreparedAssembly)>,
        profile_entry_check: Option<(f64, &PreparedAssembly)>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        if producer.completed() >= MAX_MOTIONS {
            return Err("setup exceeded the maximum checked motion count".into());
        }
        if let Some(entry) = &self.parallel_entry {
            entry.check(&motion, producer.stock()?, cancel)?;
        }
        if let Some((floor, assembly)) = profile_entry_check
            && let Some(issue) =
                full_depth_profile_plunge(producer.stock()?, assembly, &motion, floor, cancel)?
        {
            let reason = issue["message"]
                .as_str()
                .expect("plunge problem message")
                .to_owned();
            self.problems.push(issue);
            return Err(reason);
        }
        if let Some((scene, assembly)) = fixture_check {
            let report = scene.verify_motion(assembly, &motion, cancel)?;
            if report.status != Status::Clear {
                for finding in report.findings {
                    self.add_finding(&finding, &motion, None);
                }
                if report.status == Status::Violation {
                    return Err(format!("fixture contact at motion {}", motion.id));
                }
                self.uncertain = true;
            }
        }
        if let Some(guard) = guard
            && let Err(reason) = guard.check(&motion)
        {
            let mut issue = problem(
                "fixture",
                &motion.operation,
                Some(motion.id),
                Some(motion.curve.end()),
                None,
                &reason,
            );
            issue["what"] = json!("cutter");
            issue["with"] = json!("avoid area");
            defer_operation(&mut issue);
            self.problems.push(issue);
            return Err(reason);
        }
        let (_, report, delta) = producer
            .push_recorded_motion(motion.clone(), None, DEFAULT_FRAME_LIMIT, cancel)
            .map_err(|error| {
                format!(
                    "{error} at motion {} ({:?} to {:?})",
                    motion.id,
                    motion.curve.start(),
                    motion.curve.end()
                )
            })?;
        if let Some(raw) = report {
            let check = binding
                .decode(&raw, producer.completed(), Some(&motion))?
                .check;
            let status = check.motion_status();
            if !matches!(status, None | Some(Status::Clear)) {
                self.add_findings(check, &motion);
            }
            match status {
                Some(Status::Violation) => {
                    return Err(format!(
                        "camlib found a contact violation at motion {}",
                        motion.id
                    ));
                }
                Some(Status::Uncertain) => self.uncertain = true,
                _ => {}
            }
        }
        if !delta.changes().is_empty() {
            self.timeline.push(motion.id);
        }
        self.events.push(Event::Motion {
            motion: motion.clone(),
        });
        self.motions.push(motion);
        Ok(())
    }

    fn add_findings(&mut self, check: Check, motion: &Motion) {
        let Check::Motion {
            report,
            stock_contact,
        } = check
        else {
            return;
        };
        if let Some(report) = report {
            for finding in report.findings {
                self.add_finding(&finding, motion, None);
            }
        }
        if let Some(report) = stock_contact {
            for contact in report.findings {
                self.add_finding(&contact.finding, motion, contact.contact_point_mm);
            }
        }
        if self.problems.is_empty() {
            let mut issue = problem(
                "collision",
                &motion.operation,
                Some(motion.id),
                Some(motion.curve.end()),
                None,
                "stock or fixture contact proof exhausted its search budget",
            );
            defer_operation(&mut issue);
            self.problems.push(issue);
        }
    }

    fn add_finding(&mut self, finding: &Finding, motion: &Motion, contact: Option<[f64; 3]>) {
        // An uncertain run can contain many similar intervals; retain enough detail to localize it.
        if self.problems.len() >= 128 {
            return;
        }
        let noncutter = matches!(
            finding.part,
            Some(ToolPart::Holder | ToolPart::Shank | ToolPart::Neck)
        );
        let kind = match finding.kind {
            FindingKind::Gouge if noncutter => "holder",
            FindingKind::Gouge => "gouge",
            FindingKind::FixtureContact if noncutter => "holder",
            FindingKind::FixtureContact => "fixture",
            FindingKind::StockContact
                if motion.kind.is_rapid() && finding.part == Some(ToolPart::Cutter) =>
            {
                "rapid_into_stock"
            }
            FindingKind::StockContact if noncutter => "holder",
            FindingKind::MachineTravel
            | FindingKind::FeedLimit
            | FindingKind::NormalAccelerationLimit
            | FindingKind::AxisFeedLimit => "limit",
            _ => "collision",
        };
        let body = match finding.kind {
            FindingKind::FixtureContact => "fixture",
            FindingKind::Gouge => "part",
            FindingKind::StockContact => "stock",
            _ => "machine",
        };
        let xyz = contact
            .or_else(|| finding.witness.as_ref().map(|witness| witness.tip_mm))
            .or_else(|| Some(motion.curve.end()));
        let depth = finding
            .witness
            .as_ref()
            .map(|witness| witness.margin_lower_mm);
        let mut issue = problem(
            kind,
            &motion.operation,
            Some(motion.id),
            xyz,
            depth,
            &finding.detail,
        );
        issue["status"] = json!(finding.status);
        issue["what"] = json!(match finding.part {
            Some(ToolPart::Holder) => "holder",
            Some(ToolPart::Shank) => "shank",
            Some(ToolPart::Neck) => "neck",
            Some(ToolPart::Cutter)
                if motion.kind.is_rapid() && finding.kind == FindingKind::StockContact =>
                "rapid into stock",
            _ => "cutter",
        });
        issue["with"] = json!(finding.object_id);
        if matches!(
            finding.kind,
            FindingKind::Gouge | FindingKind::FixtureContact | FindingKind::StockContact
        ) {
            defer_operation(&mut issue);
        }
        issue["object_id"] = json!(finding.object_id);
        issue["tool_part"] = json!(finding.part);
        issue["contact_body"] = json!(body);
        self.problems.push(issue);
    }
}

pub(crate) fn uncut(
    setup: &Value,
    surface: Result<SurfaceMesh, String>,
) -> Result<Simulation, String> {
    let mut spec: StockSpec = serde_json::from_value(json!({
        "version":1, "units":"mm", "min_mm":setup["stock"]["min"], "max_mm":setup["stock"]["max"],
        "cell_size_mm":1., "max_cells":160000,
    }))
    .map_err(|error| error.to_string())?;
    spec.cell_size_mm = (spec.max_mm[0] - spec.min_mm[0])
        .max(spec.max_mm[1] - spec.min_mm[1])
        .max(1.)
        / 100.;
    let stock = Stock::new(spec)?;
    Ok(Simulation::new(
        setup,
        stock,
        surface,
        Arc::default(),
        Vec::new(),
        false,
        Vec::new(),
        residual::Intent::new(setup, &Default::default()),
    ))
}

/// A final stock state and target from a checked execution. Geometry comparison
/// is independent of path generation and can run after publication of the plan.
pub(crate) struct Simulation {
    comparison: OnceLock<StockComparison>,
    input: std::sync::Mutex<Option<SimulationInput>>,
    setup: Value,
    stock: Stock,
    stock_intent: residual::Intent,
    pub(crate) frame: Option<residual::Frame>,
    pub(crate) checked_stock: bool,
    faced_stock_top: Option<f64>,
}

struct SimulationInput {
    surface: Result<SurfaceMesh, String>,
    timeline: Arc<Vec<u64>>,
    problems: Vec<Value>,
    has_program: bool,
    allowances: Vec<Allowance>,
}

struct StockComparison {
    report: Value,
    residual: Option<(residual::Review, Report)>,
}

impl Simulation {
    fn new(
        setup: &Value,
        stock: Stock,
        surface: Result<SurfaceMesh, String>,
        timeline: Arc<Vec<u64>>,
        problems: Vec<Value>,
        has_program: bool,
        allowances: Vec<Allowance>,
        stock_intent: residual::Intent,
    ) -> Self {
        let checked_stock = has_program && problems.is_empty();
        Self {
            comparison: OnceLock::new(),
            input: std::sync::Mutex::new(Some(SimulationInput {
                surface,
                timeline,
                problems,
                has_program,
                allowances,
            })),
            setup: setup["id"].clone(),
            frame: residual::Frame::from_setup(setup),
            stock,
            stock_intent,
            checked_stock,
            faced_stock_top: None,
        }
    }

    pub(crate) fn preview(&self) -> Value {
        json!({"setup":self.setup, "stock":sample_stock(&self.stock)})
    }

    pub(crate) fn remaining_stock(&self) -> Option<crate::Bounds> {
        let spec = self.stock.spec();
        if !self.checked_stock {
            // Later refused or unresolved operations cannot invalidate a
            // verified facing pass. Carry only that proven reduction.
            let mut max = spec.max_mm;
            max[2] = self.faced_stock_top?;
            return Some(crate::Bounds { min: spec.min_mm, max });
        }
        let [dx, dy] = self.stock.cell_widths_mm();
        let [nx, _] = self.stock.dimensions();
        let mut lo = [f64::INFINITY, f64::INFINITY, spec.min_mm[2]];
        let mut hi = [f64::NEG_INFINITY; 3];
        for (index, cell) in self.stock.cells().iter().enumerate() {
            if cell.upper_mm <= spec.min_mm[2] + 1e-6 {
                continue;
            }
            let x = (index % nx) as f64;
            let y = (index / nx) as f64;
            lo[0] = lo[0].min(spec.min_mm[0] + x * dx);
            lo[1] = lo[1].min(spec.min_mm[1] + y * dy);
            hi[0] = hi[0].max(spec.min_mm[0] + (x + 1.) * dx);
            hi[1] = hi[1].max(spec.min_mm[1] + (y + 1.) * dy);
            hi[2] = hi[2].max(cell.upper_mm);
        }
        hi[2].is_finite().then_some(crate::Bounds { min: lo, max: hi })
    }

    pub(crate) fn report(&self, opposite: &[OppositeStock<'_>]) -> Value {
        let comparison = self.comparison.get_or_init(|| {
            let _timing = timing::stage("final stock verification");
            let input = self
                .input
                .lock()
                .expect("simulation input")
                .take()
                .expect("first stock comparison");
            stock_summary(
                &self.setup,
                &self.stock,
                input.surface,
                &input.timeline,
                input.problems,
                input.has_program,
                &input.allowances,
                &self.stock_intent,
                &AtomicBool::new(false),
            )
        });
        let mut report = comparison.report.clone();
        if let Some((review, target)) = &comparison.residual {
            let mut review = review.clone();
            review.exclude_cleared_margin(&self.stock, opposite);
            report["leftover"]["stock_review"] = review.summary();
            let problems = report["problems"].as_array_mut().expect("stock problems");
            review.append_problems(
                &self.setup,
                target,
                &self.stock,
                self.frame,
                problems,
                &self.stock_intent,
            );
        }
        report
    }

    pub(crate) fn opposite_stock<'a>(&self, other: &'a Self) -> Option<OppositeStock<'a>> {
        if !other.checked_stock {
            return None;
        }
        OppositeStock::new(self.frame?, other.frame?, &other.stock)
    }
}

fn sample_stock(stock: &Stock) -> Value {
    let spec = stock.spec();
    let [nx, ny] = stock.dimensions();
    let width = nx.min(100);
    let height = ny.min(100);
    let mut heights = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let sample_x = (2 * x + 1) * nx / (2 * width);
            let sample_y = (2 * y + 1) * ny / (2 * height);
            heights.push(stock.cells()[sample_y * nx + sample_x].upper_mm);
        }
    }
    json!({"min":spec.min_mm, "max":spec.max_mm,
        "width":width, "height":height, "heights_mm":heights})
}

fn stock_summary(
    setup: &Value,
    stock: &Stock,
    surface: Result<SurfaceMesh, String>,
    timeline: &[u64],
    mut problems: Vec<Value>,
    has_program: bool,
    allowances: &[Allowance],
    stock_intent: &residual::Intent,
    cancel: &AtomicBool,
) -> StockComparison {
    let spec = stock.spec();
    let [dx, dy] = stock.cell_widths_mm();
    let mut removed = [0., 0.];
    for cell in stock.cells() {
        removed[0] += (spec.max_mm[2] - cell.upper_mm) * dx * dy;
        removed[1] += (spec.max_mm[2] - cell.lower_mm) * dx * dy;
    }
    let mut stock_review = residual::Review::default();
    let target = surface.and_then(|surface| {
        let base_z_mm = surface
            .triangles
            .iter()
            .flatten()
            .fold(spec.min_mm[2], |base, point| base.min(point[2]));
        let target = SurfaceTarget {
            version: 1,
            units: "mm".into(),
            id: "part-target".into(),
            revision: "1".into(),
            surface,
            base_z_mm,
            source_enclosure: SurfaceEnclosure::Bounded,
            contact_witnesses: None,
            inner_patches: Vec::new(),
            finishing: None,
        }
        .prepare(MaterialOptions {
            comparison_tolerance_mm: 0.1,
            max_findings: 32,
            ..Default::default()
        })?;
        let threads = stock_intent.thread_allowances(stock, cancel)?;
        let authorized = if threads.is_empty() {
            serde_json::to_vec(allowances)
        } else {
            serde_json::to_vec(&(allowances, &threads))
        }.map_err(|error| error.to_string())?;
        let ceiling_sha256 = format!("{:x}", Sha256::digest(authorized));
        let [nx, _] = stock.dimensions();
        let ceiling = |xy: [f64; 4], original| {
            let x = ((xy[0] - spec.min_mm[0]) / dx).round() as usize;
            let y = ((xy[1] - spec.min_mm[1]) / dy).round() as usize;
            allowances
                .iter()
                .filter_map(|allowance| allowance.ceiling(xy, original))
                .chain(threads.iter().filter_map(|thread| thread.ceiling((y * nx + x) as u32, original)))
                .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])])
        };
        target.check_stock_observing_residual(
            stock,
            (!allowances.is_empty() || !threads.is_empty())
                .then_some((ceiling_sha256.as_str(), &ceiling as &dyn Fn(_, _) -> _)),
            Some(&mut |finding| stock_review.observe(stock_intent, finding)),
            cancel,
        )
    });
    let (leftover, residual) = match target {
        Ok(report) => {
            let summary_start = problems.len();
            for finding in &report.findings {
                let [x0, y0, x1, y1] = finding.xy_mm;
                let xyz = [(x0 + x1) / 2., (y0 + y1) / 2., finding.actual_height_mm[1]];
                if matches!(finding.gouge, Assessment::DefiniteExcess) {
                    problems.push(problem(
                        "gouge",
                        "",
                        None,
                        Some(xyz),
                        Some(finding.gouge_height_mm[0]),
                        "stock is below the part mesh target surface",
                    ));
                }
            }
            // The detailed list can fill with earlier or uncertain cells of either kind.
            if report.gouge.definite_cells > 0
                && !problems[summary_start..]
                    .iter()
                    .any(|issue| issue["kind"] == "gouge")
            {
                problems.push(problem(
                    "gouge",
                    "",
                    None,
                    None,
                    None,
                    "stock is below the part mesh target surface",
                ));
            }
            if !report.complete {
                problems.push(part_comparison_problem(
                    "Part comparison did not finish",
                    has_program,
                ));
            }
            (
                json!({
                    "status":if report.complete {"compared"} else {"partial"}, "removed_mm3":removed,
                    "residual":report.residual,"gouge":report.gouge,
                    "tolerance_mm":report.comparison_tolerance_mm,
                    "target_sha256":report.target_sha256,
                    "authorized_chamfer_groups":allowances.len(),
                }),
                Some((stock_review, report)),
            )
        }
        Err(reason) => {
            problems.push(part_comparison_problem(
                &format!("Part comparison unavailable: {reason}"),
                has_program,
            ));
            (
                json!({"status":"unavailable", "removed_mm3": removed, "reason":reason}),
                None,
            )
        }
    };
    let report = json!({
        "setup":setup, "stock":sample_stock(stock),
        "removed_material_timeline":timeline, "problems":problems, "leftover":leftover,
    });
    StockComparison { report, residual }
}

fn part_comparison_problem(reason: &str, has_program: bool) -> Value {
    let mut issue = problem("limit", "", None, None, None, reason);
    issue["severity"] = json!(if has_program { "error" } else { "note" });
    issue["what"] = json!("stock comparison");
    issue["with"] = json!("part");
    issue
}

#[cfg(test)]
mod tests {
    use super::*;
    use camlib::{
        motion::{Curve, MoveKind},
        stock_contact,
        tool::{Cutter, CutterShape, HolderSection, ToolAssembly},
        verification::Witness,
    };

    #[test]
    fn full_depth_profile_plunge_is_flagged_only_when_the_cutter_hits_stock() {
        let cancel = AtomicBool::new(false);
        let mut stock = Stock::new(StockSpec {
            version: 1,
            units: "mm".into(),
            min_mm: [0., 0., 0.],
            max_mm: [10., 10., 5.],
            cell_size_mm: 0.25,
            max_cells: 10_000,
        })
        .unwrap();
        stock.enable_contact_queries(&cancel).unwrap();
        let tool = ToolAssembly {
            id: "mill".into(),
            cutter: Cutter {
                id: "mill".into(),
                name: "Test flat mill".into(),
                shape: CutterShape::Flat,
                diameter_mm: 2.,
                cutting_length_mm: 8.,
                overall_length_mm: 15.,
                shank_diameter_mm: 2.,
                flutes: 2,
                center_cutting: true,
                material: "carbide".into(),
                neck: None,
            },
            stickout_mm: 10.,
            gauge_length_mm: 15.,
            holders: vec![HolderSection {
                z_min_mm: 10.,
                z_max_mm: 15.,
                radius_min_mm: 2.,
                radius_max_mm: 2.,
            }],
        }
        .prepare()
        .unwrap();
        let plunge = |x| Motion {
            id: 1,
            operation: "outside-profile".into(),
            tool: "mill".into(),
            kind: MoveKind::Plunge,
            curve: Curve::Line {
                start: [x, 5., 7.],
                end: [x, 5., 0.],
            },
            feed_mm_min: Some(50.),
        };
        let blocked = full_depth_profile_plunge(&stock, &tool, &plunge(5.), 0., &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(blocked["kind"], "plunge_into_stock");
        assert_eq!(blocked["severity"], "error");
        assert!(
            full_depth_profile_plunge(&stock, &tool, &plunge(-4.), 0., &cancel)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn short_stickout_holder_hit_names_stock_and_keeps_its_witness() {
        let cancel = AtomicBool::new(false);
        let mut stock = Stock::new(StockSpec {
            version: 1,
            units: "mm".into(),
            min_mm: [0., 0., 0.],
            max_mm: [20., 20., 10.],
            cell_size_mm: 0.25,
            max_cells: 10_000,
        })
        .unwrap();
        stock.enable_contact_queries(&cancel).unwrap();
        let motion = Motion {
            id: 1,
            operation: "side-cut".into(),
            tool: "mill".into(),
            kind: MoveKind::Cut,
            curve: Curve::Line {
                start: [-1.5, 5., 6.],
                end: [-1.5, 12., 6.],
            },
            feed_mm_min: Some(100.),
        };
        let assembly = |stickout: f64| {
            ToolAssembly {
                id: "mill".into(),
                cutter: Cutter {
                    id: "mill".into(),
                    name: "Test flat mill".into(),
                    shape: CutterShape::Flat,
                    diameter_mm: 2.,
                    cutting_length_mm: 2.,
                    overall_length_mm: 15.,
                    shank_diameter_mm: 2.,
                    flutes: 2,
                    center_cutting: true,
                    material: "carbide".into(),
                    neck: None,
                },
                stickout_mm: stickout,
                gauge_length_mm: stickout + 10.,
                holders: vec![HolderSection {
                    z_min_mm: stickout,
                    z_max_mm: stickout + 10.,
                    radius_min_mm: 3.,
                    radius_max_mm: 3.,
                }],
            }
            .prepare()
            .unwrap()
        };
        let check = |stickout| {
            stock_contact::check(
                &stock,
                &assembly(stickout),
                &motion,
                stock_contact::Options::default(),
                &cancel,
            )
            .unwrap()
        };
        assert_eq!(check(6.).status, Status::Clear);
        let report = check(3.);
        assert_eq!(report.status, Status::Violation);
        let mut attempt = Attempt::default();
        attempt.add_findings(
            Check::Motion {
                report: None,
                stock_contact: Some(Box::new(report)),
            },
            &motion,
        );
        assert!(
            attempt.problems.iter().any(|problem| {
                problem["contact_body"] == "stock"
                    && problem["tool_part"] == "holder"
                    && problem["status"] == "violation"
                    && problem["xyz"].is_array()
            }),
            "{:?}",
            attempt.problems
        );
    }

    #[test]
    fn attributable_contact_errors_offer_a_replan_with_the_operation_deferred() {
        let cases = [
            (
                FindingKind::Gouge,
                ToolPart::Cutter,
                MoveKind::Cut,
                "gouge",
                "cutter",
            ),
            (
                FindingKind::FixtureContact,
                ToolPart::Cutter,
                MoveKind::Plunge,
                "fixture",
                "cutter",
            ),
            (
                FindingKind::StockContact,
                ToolPart::Holder,
                MoveKind::Cut,
                "holder",
                "holder",
            ),
            (
                FindingKind::StockContact,
                ToolPart::Cutter,
                MoveKind::Rapid,
                "rapid_into_stock",
                "rapid into stock",
            ),
        ];
        for (kind, part, move_kind, expected_kind, expected_part) in cases {
            let motion = Motion {
                id: 3,
                operation: "test-op".into(),
                tool: "test-tool".into(),
                kind: move_kind,
                curve: Curve::Line {
                    start: [0., 0., 3.],
                    end: [0., 0., -0.3333333],
                },
                feed_mm_min: None,
            };
            let finding = Finding {
                status: Status::Violation,
                kind,
                object_id: "obstruction".into(),
                part: Some(part),
                holder_section: None,
                fraction_interval: [0., 1.],
                witness: Some(Witness {
                    fraction: 1.,
                    tip_mm: motion.curve.end(),
                    section_height_mm: None,
                    margin_lower_mm: 0.1111111,
                }),
                detail: "Contact at Z -0.3333333, overlap 0.1111111 mm.".into(),
            };
            let mut attempt = Attempt::default();
            attempt.add_finding(&finding, &motion, None);
            let issue = &attempt.problems[0];
            assert_eq!(issue["kind"], expected_kind);
            assert_eq!(issue["what"], expected_part);
            assert_eq!(
                issue["fix"]["patch"],
                json!({"op":"test-op","enabled":false})
            );
            assert_eq!(issue["xyz"][2], -0.333);
            assert_eq!(issue["depth"], 0.111);
            assert_eq!(issue["message"], "Contact at Z -0.333, overlap 0.111 mm.");
        }
    }
}
