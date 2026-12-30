//! Map setup-local finishing parameters onto the shared strategy chain.

use chipwise_camcore::{
    link::{EntryProbe, EntryStyle, LinkOptions, OrderingMode, StockLinking, TimingLog},
    pattern::{GuideFootprint, Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection},
    select::{
        Avoid, AvoidGeometry, Boundary, BoundaryGeometry, Selection, Target, ToolContainment,
    },
};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, Point2, Point3, PointIn, Rigid,
    plane2d::Region2,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish},
    ridge::{self, RidgeOptions, RidgeProbe, RidgeReport, TuneOutcome, Tuned},
    scallop::{Scallop, Source},
    steep_shallow::{self, Bands, InvalidSplit, JoinError, Slope, SlopeSplit},
    waterline::Waterline,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use crate::finish_selection::{
    AvoidSpec, BoundarySource, BoundarySpec, ContainmentSpec, FlatProtection, contact_target,
    height_range, surface_contact,
};
use crate::intent::{ParallelRows, SurfaceFinish, SurfaceIntent, WaterlineLevels};

use super::spec::params::{
    AVOID, BOUNDARY, CONTAINMENT, CROSSOVER, CROSSOVER_SLOPE, CUT_DIRECTION, FEED,
    FINISH_OPERATION_KIND, FLOOR_Z, HEIGHT, LINK_ORDER, LINKING, MAX_CUSP_HEIGHT, PASS_ANGLE,
    PATTERN, PLUNGE, Param, RAMP, RAMP_ANGLE, SCALLOP_HEIGHT, SCALLOP_SEEDS, SCALLOP_SPIRAL,
    SLOPE_MAX, SLOPE_MIN, SLOPE_OVERLAP, SPINDLE_RPM, SPLINE_STAY_DOWN, STEPDOWN, STEPOVER,
    STOCK_TO_LEAVE, ramp_angle_deg,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    leads::{LeadRecord, Leads},
};

mod access;
mod guided;
mod openings;
mod trims;

/// Applied only after the operator enables material-removing ramps.
pub(super) const FINISH_ENTRY_RAMP_DEG: f64 = 3.0;

/// Descend at `angle` radians in every ramped entry style.
fn set_entry_ramp_angle(entry: &mut [EntryStyle], angle: f64) {
    for style in entry {
        match style {
            EntryStyle::Helix { ramp_angle, .. }
            | EntryStyle::RampAlongPass { ramp_angle }
            | EntryStyle::RampBeforePass { ramp_angle }
            | EntryStyle::RampZigzag { ramp_angle }
            | EntryStyle::RampThroughSkin { ramp_angle }
            | EntryStyle::RampFollowingPass { ramp_angle } => *ramp_angle = angle,
            _ => {}
        }
    }
}

/// The piece order the operation asks for: `nearest`, which stays on the
/// feature it is cutting, or `pattern`, the rows or levels in turn across
/// the part.
fn link_order(preserve_order: bool, nearest: OrderingMode, pattern: OrderingMode) -> OrderingMode {
    if preserve_order { pattern } else { nearest }
}

pub(super) struct FinishingPlanner;

#[derive(Clone, Copy, PartialEq)]
enum FinishKind {
    Guided,
    Parallel,
    Scallop,
    Waterline,
    /// Waterline levels on the steep band, then parallel rows on the
    /// shallow band, as one toolpath.
    SteepShallow,
}

/// Precision for this operation's contact and linking. The job's ordinary
/// geometry, stock and posted-motion checks keep their original budgets.
#[derive(Clone, Copy)]
pub(super) struct CrestPlanning {
    target_mm: f64,
    radius_mm: f64,
    pub(super) tolerance: ToleranceBudget,
}

impl CrestPlanning {
    pub(super) fn authored(operation: super::PlanOperation<'_>) -> Option<&Value> {
        use crate::spec::OpKind::{GuidedFinish, ParallelFinish, WaterlineFinish};
        if !matches!(
            operation.kind(),
            GuidedFinish | ParallelFinish | WaterlineFinish
        ) {
            return None;
        }
        let overrides = operation.overrides();
        overrides
            .get(SCALLOP_HEIGHT.key())
            .or_else(|| overrides.get(crate::spec::settings::SCALLOP_HEIGHT.client))
            .filter(|value| !value.is_null())
    }

    pub(super) fn read(
        operation: super::PlanOperation<'_>,
        tool: Option<&Value>,
        finish_tolerance_mm: f64,
    ) -> Result<Option<Self>, String> {
        let Some(value) = Self::authored(operation) else {
            return Ok(None);
        };
        let target_mm = value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or("Enter a positive Scallop height in millimetres, or clear the field.")?;
        let radius_mm = tool
            .filter(|tool| tool["type"] == "ball_mill")
            .and_then(|tool| tool["diameter"].as_f64())
            .map(|diameter| diameter * 0.5)
            .filter(|radius| radius.is_finite() && *radius > 0.0)
            .ok_or("Scallop height requires a ball-nose cutter. Select one or clear Scallop height to use fixed spacing.")?;
        if target_mm >= radius_mm {
            return Err(format!(
                "Enter a Scallop height below the ball radius of {radius_mm} mm, or clear the field."
            ));
        }

        // Use the import pipeline's coordinate precision as the smallest
        // contact allowance. A finer request requires unavailable geometry.
        const MIN_CONTACT_MM: f64 = 0.0001;
        let budget = ToleranceBudget::finishing();
        let crest_tolerance = budget
            .scaled_to(target_mm * 0.5)
            .ok()
            .filter(|tolerance| tolerance.share(ToleranceStage::Contact) >= MIN_CONTACT_MM)
            .ok_or("Scallop height is below the supported resolution. Try 0.001 mm or clear the field to use fixed spacing.")?;
        let tolerance = if finish_tolerance_mm < crest_tolerance.total() {
            budget
                .scaled_to(finish_tolerance_mm)
                .map_err(|err| err.to_string())?
        } else {
            crest_tolerance
        };
        Ok(Some(Self {
            target_mm,
            radius_mm,
            tolerance,
        }))
    }
}

const RASTER_ENTRY_PROBE_ROWS: usize = 32;
const WATERLINE_ENTRY_PROBE_PASSES: usize = 128;
/// Plans per scallop operation, including the first. Each replan reuses the
/// same inputs with a new cusp target, so the cost is bounded by count.
const SCALLOP_TUNE_PLANS: usize = 3;

impl NextPlanner for FinishingPlanner {
    fn supports_group_overrides(&self) -> bool {
        true
    }

    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let geometry = input.geometry;
        let error = |message: String| input_error(operation, message);
        let cut = operation.calculated();
        let advice =
            "Select a finishing cutter that fits this machine and can reach the requested floor.";
        let tool = input.require_tool_id(advice)?;

        let kind = match FINISH_OPERATION_KIND.decode(FINISH_OPERATION_KIND.get(cut)) {
            _ if operation.kind() == super::spec::OpKind::GuidedFinish => FinishKind::Guided,
            _ if operation.kind() == super::spec::targets::STEEP_SHALLOW_FINISH => {
                FinishKind::SteepShallow
            }
            Some("parallel") => FinishKind::Parallel,
            Some("scallop") => FinishKind::Scallop,
            Some("waterline") => FinishKind::Waterline,
            _ => {
                return Err(error(
                    "Select parallel, scallop or waterline finishing".into(),
                ));
            }
        };
        let wanted = |param: &Param<f64>| authored_number(operation, param).map_err(error);
        let machine = input.machine.max_feed_mm_min;
        // The rates are only written out and compared in link choices, so a
        // feed edit reuses the plan while those choices hold.
        let (feeds, rpm, timing_log) = super::ramp_feed::stamped(
            operation,
            move |op| finish_rates(op, machine).ok(),
            || finish_rates(operation, machine).map_err(error),
        )?;
        let allowance = wanted(&STOCK_TO_LEAVE)?
            .or_else(|| STOCK_TO_LEAVE.decode(STOCK_TO_LEAVE.get(geometry)))
            .unwrap_or(0.0);
        let spline_stay_down =
            operation
                .overrides()
                .get(SPLINE_STAY_DOWN.key())
                .map_or(Ok(false), |value| {
                    SPLINE_STAY_DOWN.decode(Some(value)).ok_or_else(|| {
                        error("Spline stay-down linking must be true or false.".into())
                    })
                })?;
        let SurfaceSelection {
            mut selection,
            expanded_target,
            opening_groups,
        } = selection_with_rows(&input, allowance)?;
        let patches = openings::resolve(&input, opening_groups)?;

        let resolved = input.frame.clone().map_err(error)?;
        let frame = resolved.frame;
        let bounds = bounds_in_chart(input.part.bbox, frame);
        let clearance = super::heights::clearance(operation).map_err(error)?;
        let authored_floor = wanted(&FLOOR_Z)?;
        let depth = if expanded_target {
            // The base selection's calculated extent says nothing about
            // added Machine faces. The operation's actual limits still apply.
            authored_floor.unwrap_or(bounds.min.z)
        } else {
            FLOOR_Z
                .decode(FLOOR_Z.get_resolved(operation.calculated_params()))
                .or(authored_floor)
                .or_else(|| geometry["floor_z"].as_f64())
                .or_else(|| geometry["bottom_z"].as_f64())
                .unwrap_or(bounds.min.z)
        };
        if kind == FinishKind::Scallop {
            selection.slope.get_or_insert((0.0, 90.0_f64.to_radians()));
            selection.height = Some(
                selection
                    .height
                    .map_or((depth, f64::MAX), |(min, max)| (min.max(depth), max)),
            );
        }
        // A surface finish keeps the passes it can enter and
        // reports the pieces it cannot, rather than refusing the whole
        // surface over one corner the roughing did not reach. The suggested
        // ball rest pass still refuses: on its own it would repeat the first
        // parallel pass with the same cutter.
        let partial_coverage = kind != FinishKind::Guided
            && (geometry["ball_rest"] != true
                || geometry["cross_finish"] == true
                    && geometry.get("flat_finish_protection").is_some());
        let mut domain = Aabb2 {
            min: bounds.min.truncate(),
            max: bounds.max.truncate(),
        };
        if matches!(kind, FinishKind::Parallel | FinishKind::SteepShallow)
            && matches!(selection.target, Target::WholePart)
            && selection.containment.is_empty()
        {
            // Only the nominal cutting profile contributes to this
            // envelope. Mounting and reach remain chain concerns.
            let profile = input.require_tool(advice)?;
            let radius = profile["diameter"]
                .as_f64()
                .filter(|diameter| diameter.is_finite() && *diameter > 0.0)
                .ok_or_else(|| error("A surface finish needs a positive tool diameter.".into()))?
                / 2.0;
            domain = chipwise_camcore::select::model_contact_domain(
                domain,
                input.part_mesh().map_err(error)?,
                frame,
                radius,
                crate::job::mill_corner_radius(profile).unwrap_or(0.0),
                allowance,
            );
        }
        let finish = resolve_finish(&input, kind, selection, frame)?;
        let access =
            access::FinishAccess::read(operation, input.require_tool(advice)?).map_err(error)?;
        let preserve_order = kind != FinishKind::Scallop
            && LINK_ORDER.decode(operation.overrides().get(LINK_ORDER.key())) == Some("pattern");
        let ball = input
            .tool
            .filter(|tool| kind == FinishKind::Scallop && tool["type"] == "ball_mill")
            .and_then(|tool| tool["diameter"].as_f64())
            .map(|diameter| diameter / 2.0)
            .filter(|radius| radius.is_finite() && *radius > 0.0);
        let crest = input.chain.crest;
        let intent = SurfaceIntent {
            frame: resolved,
            domain,
            floor_z: depth,
            normal_offset_mm: allowance,
            finish_tolerance_mm: crest.map_or(input.job().finish_tolerance_mm(), |crest| {
                crest.tolerance.total()
            }),
            scallop_height_mm: crest.map(|crest| crest.target_mm),
            patches,
            finish,
        };
        let controls = Controls {
            feeds,
            rpm,
            timing_log,
            access,
            clearance,
            partial_coverage,
            spline_stay_down,
            preserve_order,
            ball,
        };
        input.plan_intent(tool, intent, chain, |goal| {
            controls.generate(goal, &input, chain, tool)
        })
    }
}

/// Resolve only the spacing requests for bands the selection actually covers.
fn resolve_finish(
    input: &NextPlanInput<'_>,
    kind: FinishKind,
    selection: Selection,
    frame: Rigid<chipwise_geom::Chart, chipwise_geom::Part>,
) -> Result<SurfaceFinish, NextPlanError> {
    let operation = input.operation;
    let geometry = input.geometry;
    let error = |message: String| input_error(operation, message);
    let wanted = |param: &Param<f64>| authored_number(operation, param).map_err(error);
    let positive = |param: &Param<f64>| positive_number(operation, param).map_err(error);
    let direction = || {
        // Rows cut both ways unless one-way rows are asked for, so the
        // cutter stays on the surface from one row to the next.
        if !matches!(
            LINKING.decode(operation.overrides().get(LINKING.key())),
            Some("oneWay" | "one-way")
        ) || PATTERN.decode(operation.overrides().get(PATTERN.key())) == Some("zigzag")
        {
            CuttingDirection::Zigzag
        } else if CUT_DIRECTION.decode(CUT_DIRECTION.get_resolved(operation.calculated_params()))
            == Some("conventional")
        {
            CuttingDirection::Conventional
        } else {
            CuttingDirection::Climb
        }
    };
    let parallel_rows = || -> Result<ParallelRows, NextPlanError> {
        let direction = direction();
        let angle = wanted(&PASS_ANGLE)?
            .or_else(|| geometry[PASS_ANGLE.key()].as_f64())
            .unwrap_or(if geometry["cross_finish"] == true {
                90.0
            } else {
                0.0
            });
        let stepover = positive(&STEPOVER)?;

        let crossover_mm = if kind == FinishKind::Parallel {
            wanted(&CROSSOVER)?.filter(|&width| width != 0.)
        } else {
            None
        };
        if let Some(width) = crossover_mm {
            if !width.is_finite() || width < 0. {
                return Err(error(
                    "Enter a positive Crossover in millimetres or clear the distance.".into(),
                ));
            }
            if !wanted(&SLOPE_MAX)?.is_some_and(|limit| limit < 90.) {
                return Err(error(
                    "Set “Slope to” below 90 degrees to start the crossover into Waterline.".into(),
                ));
            }
        }
        Ok(ParallelRows {
            crossover_mm,
            angle_rad: angle.to_radians(),
            stepover_mm: stepover,
            direction,
        })
    };
    Ok(match kind {
        FinishKind::Guided => SurfaceFinish::Guided {
            selection,
            rows: guided::rows(input, positive(&STEPOVER)?, direction()).map_err(error)?,
        },
        FinishKind::Parallel => SurfaceFinish::Parallel {
            selection,
            rows: parallel_rows()?,
        },
        FinishKind::Waterline => SurfaceFinish::Waterline {
            selection,
            levels: WaterlineLevels {
                stepdown_mm: positive(&STEPDOWN)?,
                flat_stepover_mm: positive(&STEPOVER)?,
            },
        },
        FinishKind::SteepShallow => {
            let cut = operation.calculated();
            let crossover = wanted(&CROSSOVER_SLOPE)?
                .or_else(|| CROSSOVER_SLOPE.decode(CROSSOVER_SLOPE.get(cut)))
                .unwrap_or(45.0);
            let overlap = wanted(&SLOPE_OVERLAP)?
                .or_else(|| SLOPE_OVERLAP.decode(SLOPE_OVERLAP.get(cut)))
                .unwrap_or(5.0);
            let bands = SlopeSplit::from_degrees(crossover, overlap)
                .and_then(|split| split.bands(&selection))
                .map_err(|invalid| {
                    error(match invalid {
                        InvalidSplit::Angle => {
                            "Steep from and overlap must be between 0 and 90 degrees.".into()
                        }
                        InvalidSplit::Selection => {
                            "Select a slope range within 0 to 180 degrees that intersects 0 to 90 degrees.".into()
                        }
                    })
                })?;

            let steep = if let Some(band) = bands.steep() {
                // Absent an authored stepdown, match the cusp of the rows
                // on the shallowest selected steep slope, subject to the
                // cutting data's lower bound on the level spacing.
                let specified = wanted(&STEPDOWN)?;
                let stepover = positive(&STEPOVER)?;
                let stepdown = match specified {
                    Some(stepdown) if stepdown > 0.0 => stepdown,
                    _ => {
                        let shallowest = band.slope.map_or(0.0, |(low, _)| low);
                        (stepover * chipwise_trig::sin(shallowest)).max(positive(&STEPDOWN)?)
                    }
                };
                Some(WaterlineLevels {
                    stepdown_mm: stepdown,
                    flat_stepover_mm: stepover,
                })
            } else {
                None
            };
            let shallow = bands.shallow().map(|_| parallel_rows()).transpose()?;
            SurfaceFinish::SteepShallow {
                bands: Box::new(bands),
                steep,
                shallow,
            }
        }
        FinishKind::Scallop => {
            let cusp = match wanted(&MAX_CUSP_HEIGHT)? {
                Some(cusp) if cusp > 0.0 => cusp,
                Some(_) => {
                    return Err(error(
                        "Enter a positive scallop cusp height in millimetres.".into(),
                    ));
                }
                None => {
                    // Existing finishing jobs author stepover. Interpret it
                    // as the equivalent cusp on a plane with this cutter.
                    let tool = input.tool.expect("the finishing tool was resolved above");
                    let radius = if tool["type"] == "bull_mill" {
                        tool["corner_radius"].as_f64()
                    } else {
                        tool["diameter"].as_f64().map(|diameter| diameter / 2.0)
                    };
                    let radius = radius
                        .filter(|&radius| radius.is_finite() && radius > 0.0)
                        .ok_or_else(|| {
                            error(
                                "Select a ball or bull-nose cutter with a known corner radius."
                                    .into(),
                            )
                        })?;
                    positive(&STEPOVER)?.powi(2) / (8.0 * radius)
                }
            };
            let source = match operation.overrides().get(SCALLOP_SEEDS.key()) {
                Some(value) => {
                    let seeds: Vec<[f64; 3]> =
                        serde_json::from_value(value.clone()).map_err(|err| {
                            error(format!("Scallop needs setup-local XYZ seed points. {err}"))
                        })?;
                    Source::InsideOut(
                        seeds
                            .into_iter()
                            .map(|point| {
                                frame
                                    .apply_point(PointIn::new(Point3::from_array(point)))
                                    .into_inner()
                            })
                            .collect(),
                    )
                }
                None => Source::OutsideIn,
            };
            let spiral = operation
                .overrides()
                .get(SCALLOP_SPIRAL.key())
                .map(|value| {
                    SCALLOP_SPIRAL
                        .decode(Some(value))
                        .ok_or_else(|| error("Scallop spiral must be true or false.".into()))
                })
                .transpose()?;

            if !cusp.is_finite() || cusp <= 0.0 {
                return Err(error(
                    "Scallop spacing must yield a finite positive cusp height.".into(),
                ));
            }
            SurfaceFinish::Scallop {
                selection,
                cusp_mm: cusp,
                source,
                spiral: spiral.unwrap_or(false),
            }
        }
    })
}

/// Link and measurement settings separate from the requested surface.
struct Controls {
    feeds: MoveFeeds,
    rpm: f64,
    timing_log: Option<TimingLog>,
    access: access::FinishAccess,
    clearance: Option<f64>,
    partial_coverage: bool,
    spline_stay_down: bool,
    preserve_order: bool,
    ball: Option<f64>,
}

impl Controls {
    fn generate(
        self,
        goal: &SurfaceIntent,
        input: &NextPlanInput<'_>,
        chain: &PlanChain<'_>,
        tool: &str,
    ) -> Result<PlannedOperation, NextPlanError> {
        let Self {
            feeds,
            rpm,
            timing_log,
            access,
            clearance,
            partial_coverage,
            spline_stay_down,
            preserve_order,
            ball,
        } = self;
        let operation = input.operation;
        let error = |message: String| input_error(operation, message);
        let kind = match &goal.finish {
            SurfaceFinish::Guided { .. } => FinishKind::Guided,
            SurfaceFinish::Parallel { .. } => FinishKind::Parallel,
            SurfaceFinish::Waterline { .. } => FinishKind::Waterline,
            SurfaceFinish::SteepShallow { .. } => FinishKind::SteepShallow,
            SurfaceFinish::Scallop { .. } => FinishKind::Scallop,
        };
        let chart = goal
            .frame
            .chart()
            .with_domain(goal.domain)
            .map_err(|err| error(err.to_string()))?;
        let axis = goal.frame.policy();
        let feed = feeds.cut;
        let allowance = goal.normal_offset_mm;
        let drive = if goal.patches.is_empty() {
            None
        } else {
            Some(
                crate::intent::SurfacePatch::drive_mesh(
                    &goal.patches,
                    input.part_mesh().map_err(error)?,
                )
                .map_err(error)?,
            )
        };
        let drive_bvh = drive.as_ref().map(|mesh| {
            Bvh::new(mesh).with_simd_candidates(
                input.contact_backend == chipwise_contact::ContactBackend::Simd,
            )
        });
        let crossover = match &goal.finish {
            SurfaceFinish::Parallel { rows, .. } => rows.crossover_mm,
            _ => None,
        };
        let domain = std::sync::OnceLock::new();
        let run = |pattern: &dyn Pattern, mut options: LinkOptions, selection: &Selection| {
            if let Some(z) = clearance {
                goal.frame.raise_clearance(&mut options, z);
            }
            options.transfers.spline_stay_down = spline_stay_down;
            options.schedule.allow_partial_coverage = partial_coverage;
            // A piece it cannot connect is left out and reported, not the
            // whole finish refused.
            options.schedule.skip_unlinkable = partial_coverage;
            // Every band, probe and tuning plan records its link choices
            // in the one log the stamped rates are checked against.
            options.runtime.timing_log = timing_log.clone();
            let record = access.configure(&mut options, &goal.finish);
            let job = OpInput {
                op: OpId(operation.id().to_owned()),
                tool: ToolId(tool.into()),
                chart: &chart,
                region: None,
                pattern,
                policy: &axis,
                projection: Projection::ToolAxis,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance,
                depth: goal.floor_z,
                feeds,
                clearance_margin: options.clearance.safe_distance
                    + options.clearance.retract_distance,
                parameters: Default::default(),
            };
            let mut selected = job.with_selection(selection);
            if matches!(selection.target, Target::Faces(_))
                || selection.slope.is_some()
                || selection.height.is_some()
                || !selection.avoid.is_empty()
            {
                let physical = input.part_mesh().map_err(error)?;
                let trims = domain
                    .get_or_init(|| {
                        trims::build(
                            input.part,
                            drive.as_ref().unwrap_or(physical),
                            physical.triangles().len(),
                            || input.cancellation().is_cancelled(),
                        )
                        .map(|d| d.with_crossover(crossover.unwrap_or_default()))
                    })
                    .as_ref()
                    .map_err(|e| error(e.clone()))?;
                selected = selected.with_contact_domain(trims);
            }
            if let Some(surface) = &drive_bvh {
                selected = selected.with_drive_surface(surface);
            }
            let mut result = chain(&selected.as_input(), options)?;
            if let Some(execution) = &mut result.execution
                && let Some(count) = execution.readouts["trimmed"]["uncertain_tracks"].as_u64()
            {
                execution.notes.push(format!("Skipped {count} intervals without a verified continuous contact track. Check the selected faces and trim boundaries."));
            }
            result
                .record
                .leads
                .extend(record.iter().flat_map(LeadRecord::outcomes));
            Ok(result)
        };
        let submit = |pattern: &dyn Pattern,
                      prefix: &dyn Pattern,
                      limit,
                      options: LinkOptions,
                      selection: &Selection| {
            if partial_coverage {
                return run(pattern, options, selection).map_err(|err| {
                    finishing_error(err, input.stock_bounds, kind, input.resolved_setup)
                });
            }
            let probe = EntryProbe::default();
            let attempt = run(
                &EntryPrefix {
                    pattern: prefix,
                    limit,
                },
                {
                    let mut policy = options.clone();
                    policy.runtime.entry_probe = Some(probe.clone());
                    policy
                },
                selection,
            );
            #[cfg(test)]
            if probe.refused() {
                tests::ENTRY_PROBE_REFUSALS.set(tests::ENTRY_PROBE_REFUSALS.get() + 1);
            }
            let result = after_entry_probe(attempt, probe.refused(), || {
                run(pattern, options, selection)
            });
            result.map_err(|error| {
                finishing_error(error, input.stock_bounds, kind, input.resolved_setup)
            })
        };

        let parallel = |selection: &Selection,
                        rows: ParallelRows|
         -> Result<PlannedOperation, NextPlanError> {
            let ParallelRows {
                crossover_mm: _,
                angle_rad,
                stepover_mm: stepover,
                direction,
            } = rows;
            let mut options = LinkOptions {
                schedule: chipwise_camcore::link::ScheduleOptions {
                    allow_reverse: !preserve_order && direction == CuttingDirection::Zigzag,
                    ordering: link_order(
                        preserve_order,
                        if direction == CuttingDirection::Zigzag {
                            OrderingMode::ContinuousRows
                        } else {
                            OrderingMode::ShortestLink
                        },
                        OrderingMode::AsGiven,
                    ),
                    ..Default::default()
                },
                stock: chipwise_camcore::link::StockOptions {
                    linking: StockLinking::Incoming,
                    local_clearance: true,
                    ..Default::default()
                },
                transfers: chipwise_camcore::link::TransferOptions {
                    // Rows that cut both ways step across to the next row on
                    // the surface. Twice the row spacing covers neighbours
                    // whose ends do not line up.
                    cutting_step_max_length: if direction == CuttingDirection::Zigzag {
                        2.0 * stepover
                    } else {
                        0.0
                    },
                    // A neighbouring row can stop short of its partner at
                    // an opening. Permit up to one tool radius of tangential
                    // alignment, independently of the transverse step.
                    row_turn_extension: (direction == CuttingDirection::Zigzag).then(|| {
                        input
                            .tool
                            .and_then(|t| t["diameter"].as_f64())
                            .unwrap_or(0.)
                            * 0.5
                    }),
                    ..Default::default()
                },
                ..Default::default()
            };
            // A straight raster can usually enter across the blank edge.
            options.entry.local_ramp_starts = direction == CuttingDirection::Zigzag;
            options.entry.styles.sort_by_key(|style| match style {
                EntryStyle::FromOutsideStock { .. } => 0,
                EntryStyle::RampAlongPass { .. } => 1,
                _ => 2,
            });
            let pattern = ParallelFinish {
                angle: angle_rad,
                stepover,
                direction,
            };
            if let Some(target_mm) = goal.scallop_height_mm {
                let mesh = drive.as_ref().unwrap_or(input.part_mesh().map_err(error)?);
                let adaptive = pattern.with_crest(mesh, allowance, target_mm);
                submit(
                    &adaptive,
                    &adaptive,
                    RASTER_ENTRY_PROBE_ROWS,
                    options,
                    selection,
                )
            } else {
                submit(
                    &pattern,
                    &pattern,
                    RASTER_ENTRY_PROBE_ROWS,
                    options,
                    selection,
                )
            }
        };
        let waterline = |selection: &Selection,
                         levels: WaterlineLevels|
         -> Result<PlannedOperation, NextPlanError> {
            let WaterlineLevels {
                stepdown_mm: stepdown,
                flat_stepover_mm: stepover,
            } = levels;
            let primary;
            let part = if let Some(drive) = &drive_bvh {
                drive
            } else {
                primary = Bvh::new(input.part_mesh().map_err(error)?).with_simd_candidates(
                    input.contact_backend == chipwise_contact::ContactBackend::Simd,
                );
                &primary
            };
            let pattern = Waterline {
                part,
                allowance,
                stepdown,
                detect_flats: true,
                flat_angle_tolerance: 0.1_f64.to_radians(),
                stepover,
                max_scallop: None,
            };
            let options = LinkOptions {
                schedule: chipwise_camcore::link::ScheduleOptions {
                    // Levels finish area by area, each through all its levels,
                    // as Fusion orders contours by area (#183).
                    ordering: link_order(
                        preserve_order,
                        OrderingMode::ByRegion,
                        OrderingMode::ByDepth,
                    ),
                    ..Default::default()
                },
                stock: chipwise_camcore::link::StockOptions {
                    linking: StockLinking::Incoming,
                    local_clearance: true,
                    ..Default::default()
                },
                transfers: chipwise_camcore::link::TransferOptions {
                    // A level steps down the wall to the next one, and
                    // a flat's row steps across to the next, where the
                    // two are within twice their spacing.
                    cutting_step_max_length: 2.0 * stepover.max(stepdown),
                    ..Default::default()
                },
                ..Default::default()
            };
            let fixed = || pattern.fixed(axis.0, feed);
            let fixed = || match goal.scallop_height_mm {
                Some(target_mm) => fixed().with_crest(target_mm),
                None => fixed(),
            };
            submit(
                &fixed(),
                &fixed().prefix(WATERLINE_ENTRY_PROBE_PASSES),
                WATERLINE_ENTRY_PROBE_PASSES,
                options,
                selection,
            )
        };

        let mut planned = match &goal.finish {
            SurfaceFinish::Scallop {
                selection,
                cusp_mm,
                source,
                spiral,
            } => {
                let cusp = *cusp_mm;
                let mesh = drive.as_ref().unwrap_or(input.part_mesh().map_err(error)?);
                let surface = std::sync::OnceLock::new();
                let plan = |target: f64| {
                    let mut pattern = Scallop::new(mesh, target).with_cusp_metric(&axis, None);
                    pattern.source = source.clone();
                    pattern = pattern.with_spiral(*spiral);
                    let mut links = LinkOptions {
                        schedule: chipwise_camcore::link::ScheduleOptions {
                            // The march can meet disconnected arcs on opposite sides
                            // of a dome in succession. Keep explicit seeds and spirals
                            // in pattern order, but route independent pieces locally.
                            ordering: if matches!(source, Source::OutsideIn) && !*spiral {
                                OrderingMode::ShortestLink
                            } else {
                                OrderingMode::AsGiven
                            },
                            ..Default::default()
                        },
                        stock: chipwise_camcore::link::StockOptions {
                            linking: StockLinking::Incoming,
                            local_clearance: true,
                            ..Default::default()
                        },
                        transfers: chipwise_camcore::link::TransferOptions {
                            rapid_air_links: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    // Try the checked open edge before cutting a helix.
                    links
                        .entry
                        .styles
                        .sort_by_key(|style| !matches!(style, EntryStyle::FromOutsideStock { .. }));
                    let planned = run(&pattern, links, selection).map_err(|err| {
                        finishing_error(err, input.stock_bounds, kind, input.resolved_setup)
                    })?;
                    let ridge = ball.zip(planned.path.as_ref()).and_then(|(radius, path)| {
                        let surface = surface.get_or_init(|| Bvh::new(mesh));
                        RidgeProbe::new(surface, path, RidgeOptions::new(radius, allowance, cusp))?
                            .measure()
                    });
                    Ok::<_, NextPlanError>(((planned, pattern.diagnostics()), ridge))
                };
                // The cusp is a nominal target. Measure the crests the plan
                // leaves, and widen a conservative plan toward the target.
                let plans = if ball.is_some() {
                    SCALLOP_TUNE_PLANS
                } else {
                    1
                };
                let tuned = ridge::tune(cusp, cusp, 1.0, plans, plan)?;
                let Tuned {
                    plan: (mut planned, diagnostics),
                    chosen,
                    attempts,
                    outcome,
                } = tuned;
                let attempt = &attempts[chosen];
                let execution = planned.execution.get_or_insert_with(|| OperationExecution {
                    readouts: json!({}),
                    notes: Vec::new(),
                });
                let readout = &mut execution.readouts["scallop"];
                if let Some(diagnostics) = diagnostics {
                    *readout = json!({
                        "requestedCuspMm": cusp,
                        "guideCoverage": diagnostics.coverage,
                        "workingTriangles": diagnostics.triangles,
                    });
                    execution.notes.extend(diagnostics.notes());
                }
                if let Some(ridge) = &attempt.ridge {
                    readout["autoTune"] = json!({
                        "targetCuspMm": attempt.parameter,
                        "worstRidgeMm": ridge.worst_mm,
                        "maxRidgeMm": ridge.max_mm,
                        "meanRidgeMm": ridge.mean_mm,
                        "crests": ridge.crests,
                        "plans": attempts.len(),
                        "inBand": outcome == TuneOutcome::InBand,
                    });
                    execution.notes.extend(tune_note(
                        cusp,
                        attempt.parameter,
                        ridge,
                        attempts.len(),
                    ));
                }
                planned
            }
            SurfaceFinish::Guided { selection, rows } => {
                let pattern = guided::prepare(rows, selection, goal, input).map_err(error)?;
                let mut planned =
                    run(&pattern, guided::links(rows, &pattern), selection).map_err(|err| {
                        finishing_error(err, input.stock_bounds, kind, input.resolved_setup)
                    })?;
                guided::check(input, &pattern, &mut planned).map_err(error)?;
                planned
            }
            SurfaceFinish::Parallel { selection, rows } => parallel(selection, *rows)?,
            SurfaceFinish::Waterline { selection, levels } => waterline(selection, *levels)?,
            SurfaceFinish::SteepShallow {
                bands,
                steep,
                shallow,
            } => {
                let planned = steep_shallow::plan_bands(
                    bands,
                    |slope, band| match slope {
                        Slope::Steep => waterline(band, steep.expect("selected steep spacing")),
                        Slope::Shallow => {
                            parallel(band, shallow.expect("selected shallow spacing"))
                        }
                    },
                    plan_cause,
                )?;
                match planned {
                    Bands::Both { steep, shallow } => {
                        followed_by(steep, shallow).map_err(|join| join_error(operation, join))?
                    }
                    Bands::Steep(planned) | Bands::Shallow(planned) => planned,
                }
            }
        };
        if let Some(width) = crossover {
            let execution = planned.execution_mut();
            execution.notes.push(format!("Parallel may extend up to {width} mm along the selected mesh past “Slope to”. Check the Waterline slope, spacing and skipped cuts. Coverage is unverified."));
        }
        if let Some(crest) = input.chain.crest
            && let Some(path) = planned.path.as_ref()
        {
            let mesh = drive.as_ref().unwrap_or(input.part_mesh().map_err(error)?);
            let physical;
            let surface = if let Some(drive) = &drive_bvh {
                drive
            } else {
                physical = Bvh::new(mesh);
                &physical
            };
            if input.cancellation().is_cancelled() {
                return Err(error(crate::PLAN_CANCELED.into()));
            }
            let mut options = RidgeOptions::new(crest.radius_mm, allowance, crest.target_mm);
            options.max_stations = 512;
            let survey = RidgeProbe::new(surface, path, options).map(|probe| probe.survey_crest());
            if input.cancellation().is_cancelled() {
                return Err(error(crate::PLAN_CANCELED.into()));
            }
            let execution = planned.execution.get_or_insert_with(|| OperationExecution {
                readouts: json!({}),
                notes: Vec::new(),
            });
            let deflection_mm = input.part.mesh["deflection_mm"].as_f64();
            execution.readouts["scallopHeight"] = json!({
                "targetMm": crest.target_mm,
                "planningToleranceMm": crest.tolerance.total(),
                "nominalMeshDeflectionMm": deflection_mm,
                "sampled": survey.map(|s| {
                    let interior = s.interior.as_ref();
                    json!({
                        "maxMm": interior.map(|r| r.max_mm),
                        "p95Mm": interior.map(|r| r.p95_mm),
                        "crests": s.crests,
                        "edgeMaxMm": s.edge_max_mm,
                        "edgeSamples": s.edge_samples,
                        "unbracketed": s.stations - s.crests - s.edge_samples,
                        "stations": s.stations,
                        "unsampledRuns": s.unsampled_runs,
                        "exceededTarget": interior.map(|r| r.max_mm > crest.target_mm),
                    })
                }),
            });
        }
        if planned.path.is_some()
            && let Some(note) = crate::coverage_warning(&planned.omitted)
        {
            planned
                .execution
                .get_or_insert_with(|| OperationExecution {
                    readouts: json!({}),
                    notes: Vec::new(),
                })
                .notes
                .push(note);
        }
        planned.spindle_rpm = Some(rpm);
        Ok(planned)
    }
}

/// A number set on the toolpath, which must be one.
fn authored_number(
    op: super::PlanOperation<'_>,
    param: &Param<f64>,
) -> Result<Option<f64>, String> {
    op.overrides()
        .get(param.key())
        .map(|value| {
            param
                .decode(Some(value))
                .ok_or_else(|| format!("{} must be a number", param.key()))
        })
        .transpose()
}

/// The toolpath's number, else the cutting data's, which must be positive.
fn positive_number(op: super::PlanOperation<'_>, param: &Param<f64>) -> Result<f64, String> {
    authored_number(op, param)?
        .or_else(|| param.decode(param.get(op.calculated())))
        .filter(|&value| value > 0.0)
        .ok_or_else(|| format!("{} must be positive", param.key()))
}

fn entry_ramp_angle(op: super::PlanOperation<'_>) -> Result<f64, String> {
    let angle = ramp_angle_deg(
        op.overrides()
            .get(RAMP_ANGLE.key())
            .or_else(|| RAMP_ANGLE.get(op.calculated())),
    )?;
    Ok(angle.unwrap_or(FINISH_ENTRY_RAMP_DEG))
}

/// A surface finish's rates. A positive ramp feed set on the toolpath wins;
/// otherwise entries at the ramp angle take the slot-based ramp feed.
fn finish_rates(
    op: super::PlanOperation<'_>,
    machine: f64,
) -> Result<super::ramp_feed::Rates, String> {
    let feed = positive_number(op, &FEED)?;
    let plunge = positive_number(op, &PLUNGE)?;
    let rpm = positive_number(op, &SPINDLE_RPM)?;
    let ramp = if access::ramps_enabled(op)? {
        let angle = entry_ramp_angle(op)?;
        match authored_number(op, &RAMP)?.filter(|&value| value > 0.0) {
            Some(ramp) => ramp,
            None => super::ramp_feed::entry_ramp_feed(
                op.calculated(),
                Some(rpm),
                plunge,
                feed,
                machine,
                angle,
            ),
        }
    } else {
        // Any lateral approach in air uses the ordinary cutting rate.
        feed
    };
    Ok(super::ramp_feed::Rates {
        feed,
        plunge,
        ramp,
        rpm,
    })
}

/// The planning error behind a finishing failure, when planning raised it.
fn plan_cause(error: &NextPlanError) -> Option<&PlanError> {
    match error {
        NextPlanError::Pipeline { source, .. } => Some(source),
        _ => None,
    }
}

fn join_error(operation: super::PlanOperation<'_>, join: JoinError) -> NextPlanError {
    NextPlanError::Strategy {
        operation: operation.id().to_owned(),
        stage: "Linking".into(),
        location: None,
        message: format!("The steep and shallow passes cannot run as one toolpath ({join:?})."),
    }
}

/// One operation that runs `first`, then `then`, with the same cutter, as
/// [`steep_shallow::join`] composes their drafts. The second operation's
/// diagnostics keep pointing at its own spans and passes in the joined path,
/// including passes no move is tagged with; one that cannot is refused. The
/// joined operation starts its spindle once, so parts asking for different
/// speeds are refused; a part that asks none takes the other's.
fn followed_by(
    mut first: PlannedOperation,
    mut then: PlannedOperation,
) -> Result<PlannedOperation, JoinError> {
    first.spindle_rpm = match (first.spindle_rpm, then.spindle_rpm) {
        (Some(rpm), Some(other)) if rpm != other => return Err(JoinError::ProcessState),
        (rpm, other) => rpm.or(other),
    };
    first.path = match (first.path.take(), then.path.take()) {
        (Some(path), Some(next)) => {
            let named = first
                .avoidance
                .iter()
                .map(|avoidance| avoidance.pass)
                .chain(first.record.leads.iter().map(|lead| lead.pass));
            let (path, shift) = steep_shallow::join(path, next, named)?;
            for collision in &mut then.collisions {
                collision.span = shift.span(collision.span)?;
            }
            for avoidance in &mut then.avoidance {
                avoidance.pass = shift.pass(avoidance.pass)?;
            }
            for lead in &mut then.record.leads {
                lead.pass = shift.pass(lead.pass)?;
            }
            Some(path)
        }
        (path, next) => path.or(next),
    };
    first.chamfer_notes.extend(then.chamfer_notes);
    first.fixture_leftovers.extend(then.fixture_leftovers);
    first.avoidance.extend(then.avoidance);
    // Each band keeps its own counts, reason and place; none names a span.
    first.omitted.extend(then.omitted);
    first.preview_diagnostic = first.preview_diagnostic.or(then.preview_diagnostic);
    first.collisions.extend(then.collisions);
    first.collisions_kept |= then.collisions_kept;
    first.collision_refusal = first.collision_refusal.or(then.collision_refusal);
    first.authorized_removal.extend(then.authorized_removal);
    first.adaptive_gaps.extend(then.adaptive_gaps);
    first.hole_notes.extend(then.hole_notes);
    first.record.leads.extend(then.record.leads);
    match (&mut first.execution, then.execution) {
        (Some(execution), Some(next)) => {
            merge_readouts(&mut execution.readouts, next.readouts);
            execution.notes.extend(next.notes);
        }
        (execution @ None, next) => *execution = next,
        _ => {}
    }
    Ok(first)
}

/// Add `next` to `readouts`: lists run on, objects merge by key, and where
/// both give a plain value the first one stands.
fn merge_readouts(readouts: &mut Value, next: Value) {
    match (readouts, next) {
        (Value::Object(readouts), Value::Object(next)) => {
            for (key, value) in next {
                match readouts.get_mut(&key) {
                    Some(existing) => merge_readouts(existing, value),
                    None => {
                        readouts.insert(key, value);
                    }
                }
            }
        }
        (Value::Array(readouts), Value::Array(next)) => readouts.extend(next),
        (readouts @ Value::Null, next) => *readouts = next,
        _ => {}
    }
}

fn tune_note(nominal: f64, target: f64, ridge: &RidgeReport, plans: usize) -> Option<String> {
    let measured = format!(
        "measured 99th-percentile ridge {:.4} mm against the {nominal:.4} mm target ({} crests checked)",
        ridge.worst_mm, ridge.crests
    );
    if ridge.worst_mm > 1.5 * nominal {
        Some(format!("Scallop {measured}."))
    } else if target == nominal {
        None
    } else {
        Some(format!(
            "Scallop spacing widened over {plans} plans: {measured}."
        ))
    }
}

struct EntryPrefix<'a> {
    pattern: &'a dyn Pattern,
    limit: usize,
}

impl Pattern for EntryPrefix<'_> {
    fn guide_footprint(&self) -> GuideFootprint {
        self.pattern.guide_footprint()
    }

    fn requires_containment_overlap(&self) -> bool {
        self.pattern.requires_containment_overlap()
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.prefix(ctx, || self.pattern.generate(ctx))
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        self.prefix(ctx, || {
            self.pattern.generate_selected(ctx, selection, region)
        })
    }
}

impl EntryPrefix<'_> {
    fn prefix(
        &self,
        ctx: &PatternCtx<'_>,
        generate: impl FnOnce() -> Result<Vec<Pass>, PlanError>,
    ) -> Result<Vec<Pass>, PlanError> {
        // Probe the case where a prior operation has already changed the
        // stock. Standalone strategies can go directly through the full run.
        if ctx.stock.and_then(|stock| stock.last_commit()).is_none() {
            return Ok(Vec::new());
        }
        let mut passes = generate()?;
        passes.truncate(self.limit);
        Ok(passes)
    }
}

// A prefix can prove a blocked entry or encounter the same exhausted
// boundary needed by the full path. Other prefix failures are inconclusive.
fn after_entry_probe<T>(
    attempt: Result<T, NextPlanError>,
    refused: bool,
    full: impl FnOnce() -> Result<T, NextPlanError>,
) -> Result<T, NextPlanError> {
    if refused
        || matches!(&attempt, Err(NextPlanError::Pipeline { source, .. })
        if source.boundary_budget().is_some())
    {
        attempt
    } else {
        full()
    }
}

fn finishing_error(
    mut error: NextPlanError,
    stock: crate::Bounds,
    kind: FinishKind,
    setup: &Value,
) -> NextPlanError {
    let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
    else {
        return error;
    };
    let advice = if let Some(budget) = source.boundary_budget() {
        let tolerance = match budget {
            chipwise_geom::BoundaryBudget::LatticePoints { limit } => {
                boundary_tolerance(stock, limit)
            }
            _ => None,
        };
        let adjustment = tolerance.map_or_else(
            || "increase the job finish tolerance".to_owned(),
            |mm| format!("increase the job finish tolerance to about {mm:.3} mm or larger"),
        );
        format!(
            "The remaining stock is too large to check at this job finish tolerance. Use stock closer to the finished size, or {adjustment} if the drawing allows it."
        )
    } else if let Some((entry, known_blocker)) = NextPlanError::entry_detail(source.link_refusal) {
        let alternative = match kind {
            FinishKind::Guided => {
                "Check the full strip, including the ends, or change the tool direction."
            }
            FinishKind::Parallel => {
                "Change the pass angle to approach from an open edge, or raise Floor Z."
            }
            FinishKind::Scallop => "Raise Floor Z or select a region with a clear approach.",
            FinishKind::Waterline => "Raise Floor Z to finish a shallower band.",
            FinishKind::SteepShallow => {
                "Change the pass angle or the steep-from slope, or raise Floor Z."
            }
        };
        if known_blocker {
            entry.trim().to_owned()
        } else {
            format!(
                "The cutter cannot reach a finishing pass with a clear approach or withdrawal.{entry} Rough an entry opening before finishing and check clearance around the cutter and holder. {alternative}"
            )
        }
    } else {
        return error;
    };
    *message = if let Some(point) = source.location
        && let Ok(transform) = crate::plan::setup_transform(setup)
    {
        let [x, y, z] = transform(point.to_array());
        format!("{advice} Check near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm.")
    } else {
        advice
    };
    error
}

fn boundary_tolerance(stock: crate::Bounds, limit: usize) -> Option<f64> {
    let [x, y, z] = std::array::from_fn(|axis| stock.max[axis] - stock.min[axis]);
    // Estimate the stock grid pitch needed to fit the reported point limit.
    // Job stock uses a nominal pitch of sqrt(2) times the finish tolerance.
    let mut high = x.max(y).max(z) / 128.0;
    let fits = |pitch: f64| {
        [x, y, z]
            .into_iter()
            .map(|length| ((length / pitch).ceil() as usize).max(1))
            .try_fold(1_usize, usize::checked_mul)
            .is_some_and(|cells| cells <= limit)
    };
    if !fits(high) {
        return None;
    }
    let mut low: f64 = 0.0;
    for _ in 0..24 {
        let mid = low.midpoint(high);
        if fits(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    Some((high / std::f64::consts::SQRT_2 * 1000.0).ceil() / 1000.0)
}

pub(super) fn selection(input: &NextPlanInput<'_>) -> Result<Selection, NextPlanError> {
    selection_with_rows(input, 0.0).map(|selected| selected.selection)
}

struct SurfaceSelection {
    selection: Selection,
    expanded_target: bool,
    opening_groups: Vec<(Option<bool>, Vec<chipwise_geom::FaceId>)>,
}

fn selection_with_rows(
    input: &NextPlanInput<'_>,
    allowance: f64,
) -> Result<SurfaceSelection, NextPlanError> {
    let error = |message| input_error(input.operation, message);
    let kind = input.operation.kind();
    let target = contact_target(input.geometry).map_err(error)?;
    let rows = input.operation.group_overrides();
    let available = if rows.is_empty() {
        Default::default()
    } else {
        crate::feature_groups::surface_faces(input.part).map_err(error)?
    };
    let contact = surface_contact(kind, target, &available, rows, allowance).map_err(error)?;
    let mut flat_protection = input
        .geometry
        .get("flat_finish_protection")
        .map(|value| serde_json::from_value::<Vec<FlatProtection>>(value.clone()))
        .transpose()
        .map_err(|err| input_error(input.operation, format!("Flat finish faces: {err}")))?
        .unwrap_or_default();
    // Protection keeps automatic surface finishes off flats that a flat
    // finish owns. Faces the operator explicitly selects for this operation
    // are an intended refinish, so they stay cuttable.
    if !contact.refinish.is_empty() {
        for zone in &mut flat_protection {
            zone.faces.retain(|id| !contact.refinish.contains(id));
        }
        flat_protection.retain(|zone| !zone.faces.is_empty());
    }
    let mut selection = selection_for_target(input, contact.target)?;
    selection.avoid.extend(contact.avoid);
    if !flat_protection.is_empty() {
        let post_deviation = ToleranceBudget::finishing()
            .scaled_to(input.job().finish_tolerance_mm())
            .map_err(|err| input_error(input.operation, err.to_string()))?
            .share(ToleranceStage::Post);
        // Ownership is shared only between operations in the same frame.
        let axis = input
            .frame
            .clone()
            .map_err(|err| input_error(input.operation, err))?
            .axis;
        for FlatProtection {
            faces,
            allowance_mm,
        } in flat_protection
        {
            selection.avoid.push(Avoid {
                name: "Flat finish faces".into(),
                geometry: AvoidGeometry::ProtectedFlat {
                    faces,
                    axis,
                    allowance_mm,
                },
                clearance: post_deviation,
            });
        }
    }
    Ok(SurfaceSelection {
        selection,
        expanded_target: contact.expanded,
        opening_groups: contact.opening_groups,
    })
}

pub(super) fn selection_for_target(
    input: &NextPlanInput<'_>,
    target: Target,
) -> Result<Selection, NextPlanError> {
    let error = |message| input_error(input.operation, message);
    let overrides = &input.operation.overrides();
    let value = |param: &Param<Value>| overrides.get(param.key()).filter(|v| !v.is_null());
    let containment = match (value(&BOUNDARY), value(&CONTAINMENT)) {
        (Some(_), Some(_)) => {
            return Err(error("Only one finishing boundary is supported.".into()));
        }
        (Some(boundary), None) => Some(
            authored_boundary(
                boundary,
                input.part,
                &input.frame,
                input.job().finish_tolerance_mm(),
            )
            .map_err(error)?,
        ),
        (None, Some(value)) => Some(
            containment_boundary(
                value,
                input.part,
                &input.frame,
                input.job().finish_tolerance_mm(),
            )
            .map_err(error)?,
        ),
        (None, None) => None,
    };
    let mut containment: Vec<_> = containment.into_iter().collect();
    if let Some(area) = input.geometry.get("area_region") {
        let region: Region2 = serde_json::from_value(area.clone())
            .map_err(|e| error(format!("Invalid resolved chain area: {e}")))?;
        let rings = region
            .components()
            .iter()
            .flat_map(|component| {
                std::iter::once(&component.outer)
                    .chain(&component.holes)
                    .cloned()
            })
            .collect();
        containment.push(Boundary {
            geometry: BoundaryGeometry::ChartLoops(rings),
            tool: ToolContainment::Inside,
            offset: 0.0,
        });
    }
    let avoid = value(&AVOID)
        .map(|v| serde_json::from_value::<Vec<AvoidSpec>>(v.clone()))
        .transpose()
        .map_err(|err| error(format!("Finishing avoid zones: {err}")))?
        .unwrap_or_default()
        .into_iter()
        .map(|zone| zone.resolve(input.part))
        .collect::<Result<_, _>>()
        .map_err(error)?;
    let height = value(&HEIGHT)
        .map(|height| height_range(input.operation.kind().as_str(), height))
        .transpose()
        .map_err(error)?;
    Ok(Selection {
        target,
        containment,
        avoid,
        slope: slope_range(input)?,
        height,
    })
}

fn authored_boundary(
    value: &Value,
    part: &crate::Part,
    frame: &Result<super::frame::OperationFrame, String>,
    finish_mm: f64,
) -> Result<Boundary, String> {
    let spec: BoundarySpec = serde_json::from_value(value.clone())
        .map_err(|err| format!("Invalid finishing boundary: {err}"))?;
    spec.validate()?;
    let geometry = match spec.source {
        BoundarySource::Silhouette {} => BoundaryGeometry::TargetSilhouette,
        BoundarySource::Rectangle {
            min_x,
            max_x,
            min_y,
            max_y,
        } => rectangle(min_x, max_x, min_y, max_y)?,
        BoundarySource::EdgeLoop { edges } => BoundaryGeometry::Chart(part.machining_loop(
            &edges,
            *frame.as_ref().map_err(Clone::clone)?,
            finish_mm,
        )?),
        BoundarySource::ParallelLimits { .. } => {
            return Err("Parallel limits require Adaptive Roughing.".into());
        }
    };
    Ok(Boundary {
        geometry,
        tool: spec.mode,
        offset: spec.offset,
    })
}

fn containment_boundary(
    value: &Value,
    part: &crate::Part,
    frame: &Result<super::frame::OperationFrame, String>,
    finish_mm: f64,
) -> Result<Boundary, String> {
    let spec = ContainmentSpec::parse(value)?;
    spec.validate(None)?;
    let geometry = match spec {
        ContainmentSpec::Rectangle {
            min_x,
            max_x,
            min_y,
            max_y,
        } => rectangle(min_x, max_x, min_y, max_y)?,
        ContainmentSpec::PickedEdges { edges } => {
            let to_chart = frame.as_ref().map_err(Clone::clone)?.frame.inverse();
            let mut projected = Vec::new();
            let source = part
                .model
                .as_ref()
                .map(|_| crate::region::Source::new(part))
                .transpose()?;
            let projection = crate::region::Projection::new(None, finish_mm)?;
            for edge in &edges {
                let (chain, mut points) = part.native_edge_curve(edge)?;
                if let Some(source) = &source {
                    points = source
                        .route(&chain, None)?
                        .bounded(projection)?
                        .into_iter()
                        .map(|p| p.to_array())
                        .collect();
                }
                projected.extend(points.into_iter().map(|p| {
                    let p = to_chart
                        .apply_point(PointIn::new(Point3::from_array(p)))
                        .into_inner();
                    Point2::new(p.x, p.y)
                }));
            }
            // A diagonal edge-on projection can span both chart axes and still
            // enclose no area. Require a witness away from the projected line.
            let origin = projected[0];
            let axis = projected
                .iter()
                .map(|p| *p - origin)
                .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
                .expect("resolved edges have vertices");
            let length = axis.length();
            if !projected
                .iter()
                .any(|p| axis.perp_dot(*p - origin).abs() > length * 1e-6)
            {
                return Err("Picked containment has no area in the operation plane.".into());
            }
            let bounds = Aabb2::from_points(projected);
            rectangle(bounds.min.x, bounds.max.x, bounds.min.y, bounds.max.y)?
        }
    };
    Ok(Boundary {
        geometry,
        tool: ToolContainment::Center,
        offset: 0.0,
    })
}

fn rectangle(x0: f64, x1: f64, y0: f64, y1: f64) -> Result<BoundaryGeometry, String> {
    let region = Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1))
        .map_err(|err| format!("Finishing containment: {err}"))?;
    Ok(BoundaryGeometry::Chart(
        region.components()[0].outer.clone(),
    ))
}

fn slope_range(input: &NextPlanInput<'_>) -> Result<Option<(f64, f64)>, NextPlanError> {
    let read = |param: &Param<f64>| {
        input
            .operation
            .overrides()
            .get(param.key())
            .or_else(|| param.get(input.geometry))
            .filter(|value| !value.is_null())
            .map(|value| {
                param
                    .decode(Some(value))
                    .filter(|angle| (0.0..=90.0).contains(angle))
                    .ok_or_else(|| {
                        input_error(
                            input.operation,
                            format!("{} must be in [0, 90] degrees", param.key()),
                        )
                    })
            })
            .transpose()
    };
    let (min, max) = (read(&SLOPE_MIN)?, read(&SLOPE_MAX)?);
    if min.is_none() && max.is_none() {
        return Ok(None);
    }
    let (min, max) = (min.unwrap_or(0.0), max.unwrap_or(90.0));
    if min > max {
        return Err(input_error(
            input.operation,
            "The minimum finishing slope exceeds the maximum",
        ));
    }
    Ok(Some((min.to_radians(), max.to_radians())))
}

pub(super) fn bounds_in_chart(
    bounds: crate::Bounds,
    frame: Rigid<chipwise_geom::Chart, chipwise_geom::Part>,
) -> Aabb3 {
    let inverse = frame.inverse();
    let mut result = Aabb3::empty();
    for x in [bounds.min[0], bounds.max[0]] {
        for y in [bounds.min[1], bounds.max[1]] {
            for z in [bounds.min[2], bounds.max[2]] {
                result.include_point(
                    inverse
                        .apply_point(PointIn::new(Point3::new(x, y, z)))
                        .into_inner(),
                );
            }
        }
    }
    result
}

#[cfg(test)]
mod params_tests;

#[cfg(test)]
mod reuse_tests;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use crate::analyse_step;

    thread_local! {
        pub(super) static ENTRY_PROBE_REFUSALS: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn boundary_budget_controls_prefix_retry_independently_of_words() {
        use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, Stage};
        use chipwise_contact::ContactError;
        use chipwise_geom::{BoundaryBudget, Point3};
        use chipwise_toolpath::OpId;
        use serde_json::json;
        use std::cell::Cell;

        let calls = Cell::new(0);
        let full = || {
            calls.set(calls.get() + 1);
            Ok(7)
        };
        let failure = |error, message: &str| {
            super::NextPlanError::from(PlanError::new(
                &OpId("finish".into()),
                Stage::Linking,
                None,
                PlanErrorKind::Contact(Box::new(error)),
                message,
            ))
        };
        let wording = "Incoming stock at the job tolerance exceeds the planning boundary budget of 100000 triangles";
        let unrelated = || {
            failure(
                ContactError::Clearance {
                    location: Point3::new(1., 2., 3.),
                    message: wording.into(),
                },
                wording,
            )
        };
        assert_eq!(
            super::after_entry_probe(Err(unrelated()), false, full).unwrap(),
            7
        );
        assert!(super::after_entry_probe(Err(unrelated()), true, full).is_err());
        assert_eq!(super::after_entry_probe(Ok(0), false, full).unwrap(), 7);
        for (budget, unit) in [
            (BoundaryBudget::Triangles { limit: 4_000_000 }, "triangles"),
            (
                BoundaryBudget::LatticePoints { limit: 4_000_000 },
                "lattice_points",
            ),
        ] {
            let error = failure(
                ContactError::BoundaryBudget {
                    location: Some(Point3::new(1., 2., 3.)),
                    budget,
                },
                "Reworded",
            );
            let rejected = super::after_entry_probe(Err(error), false, full).unwrap_err();
            let finding = rejected.finding();
            assert_eq!(finding.code.as_str(), format!("plan.stock_boundary_{unit}"));
            assert_eq!(finding.limit, Some(4_000_000.));
            assert_eq!(finding.at.unwrap().xyz, [1., 2., 3.]);
            let setup = json!({"origin_model":[0.,0.,0.],"rotation":[[1,0,0],[0,1,0],[0,0,1]]});
            let described = super::finishing_error(
                rejected,
                crate::Bounds {
                    min: [0.; 3],
                    max: [10.; 3],
                },
                super::FinishKind::Parallel,
                &setup,
            );
            let diagnostic = described.diagnostic(&setup);
            assert_eq!(diagnostic["code"], "stock_too_large");
            assert_eq!(
                diagnostic["boundaryBudget"],
                json!({"unit":unit,"limit":4_000_000})
            );
            let super::NextPlanError::Pipeline { message, .. } = described else {
                unreachable!()
            };
            assert_eq!(
                message.contains("to about"),
                unit == "lattice_points",
                "{message}"
            );
        }
        assert_eq!(calls.get(), 2);
    }

    /// A band refusal as resolution reports it: with nothing to cut there is
    /// no witness; anything else is located.
    fn pipeline_error(kind: chipwise_camcore::pipeline::PlanErrorKind) -> super::NextPlanError {
        let location = (kind != chipwise_camcore::pipeline::PlanErrorKind::RegionEmpty)
            .then(|| chipwise_geom::Point3::new(1.0, 2.0, 3.0));
        band_error(kind, chipwise_camcore::pipeline::Stage::Pattern, location)
    }

    fn band_error(
        kind: chipwise_camcore::pipeline::PlanErrorKind,
        stage: chipwise_camcore::pipeline::Stage,
        location: Option<chipwise_geom::Point3>,
    ) -> super::NextPlanError {
        super::NextPlanError::from(chipwise_camcore::pipeline::PlanError::new(
            &chipwise_toolpath::OpId("finish".into()),
            stage,
            location,
            kind,
            "No continuous cutting motion remains in the selected region.",
        ))
    }

    /// Each band of a steep and shallow finish is planned through the host's
    /// errors. Only a band with nothing to cut leaves the other to finish;
    /// motion removed by clearance or fixtures, a collision, a blocked entry,
    /// a cancellation or an input error in either band fails the finish, as
    /// the host words it, and the steep band's failure comes first.
    #[test]
    fn only_a_band_with_no_motion_leaves_the_other_band_to_finish() {
        use chipwise_camcore::{pipeline::PlanErrorKind as Kind, select::Selection};
        use chipwise_ops_surface::steep_shallow::{Bands, Slope, SlopeSplit, plan_bands};

        let bands = SlopeSplit::from_degrees(45.0, 5.0)
            .unwrap()
            .bands(&Selection::default())
            .unwrap();
        let worded = |error| {
            super::finishing_error(
                error,
                crate::Bounds {
                    min: [0.0; 3],
                    max: [10.0; 3],
                },
                super::FinishKind::SteepShallow,
                &serde_json::json!({}),
            )
        };
        let plan = |steep: Result<f64, super::NextPlanError>,
                    shallow: Result<f64, super::NextPlanError>| {
            let mut results = [Some(steep), Some(shallow)];
            plan_bands(
                &bands,
                |slope, _| {
                    let index = usize::from(slope == Slope::Shallow);
                    let result = results[index].take().expect("each band plans once");
                    result
                        .map(|allowance| super::PlannedOperation {
                            allowance,
                            ..Default::default()
                        })
                        .map_err(worded)
                },
                super::plan_cause,
            )
        };
        let allowances = |planned: Bands<super::PlannedOperation>| match planned {
            Bands::Both { steep, shallow } => (Some(steep.allowance), Some(shallow.allowance)),
            Bands::Steep(steep) => (Some(steep.allowance), None),
            Bands::Shallow(shallow) => (None, Some(shallow.allowance)),
        };
        let kind = |result: Result<_, super::NextPlanError>| match result {
            Err(super::NextPlanError::Pipeline { source, .. }) => Some(source.kind),
            _ => None,
        };
        let empty = || Err(pipeline_error(Kind::RegionEmpty));
        assert_eq!(
            plan(empty(), Ok(2.0)).ok().map(allowances),
            Some((None, Some(2.0)))
        );
        assert_eq!(
            plan(Ok(1.0), empty()).ok().map(allowances),
            Some((Some(1.0), None))
        );
        assert_eq!(kind(plan(empty(), empty())), Some(Kind::RegionEmpty));
        // Levels resolution proves outside the band's slopes leave the other
        // band to finish. Removed motion without that proof is refused from
        // either band, though nothing locates what removed it, as is motion
        // that fixtures removed.
        let stage = chipwise_camcore::pipeline::Stage::Pattern;
        let removed = |proven: bool| {
            let mut error = chipwise_camcore::pipeline::PlanError::new(
                &chipwise_toolpath::OpId("finish".into()),
                stage,
                None,
                Kind::MotionRemoved,
                "No continuous cutting motion remains in the selected region.",
            );
            error.outside_selection = proven.then_some(chipwise_camcore::pipeline::SelectionTrim {
                slope: 9,
                ..Default::default()
            });
            Err(super::NextPlanError::from(error))
        };
        assert_eq!(
            plan(removed(true), Ok(2.0)).ok().map(allowances),
            Some((None, Some(2.0)))
        );
        assert_eq!(
            plan(Ok(1.0), removed(true)).ok().map(allowances),
            Some((Some(1.0), None))
        );
        assert_eq!(
            kind(plan(removed(false), Ok(2.0))),
            Some(Kind::MotionRemoved)
        );
        assert_eq!(
            kind(plan(Ok(1.0), removed(false))),
            Some(Kind::MotionRemoved)
        );
        assert_eq!(
            kind(plan(removed(true), removed(false))),
            Some(Kind::MotionRemoved)
        );
        assert_eq!(
            kind(plan(empty(), removed(false))),
            Some(Kind::MotionRemoved)
        );
        let fixtures = chipwise_camcore::pipeline::Stage::Clearance;
        let held = || Err(band_error(Kind::MotionRemoved, fixtures, None));
        assert_eq!(kind(plan(held(), Ok(2.0))), Some(Kind::MotionRemoved));
        assert_eq!(kind(plan(Ok(1.0), held())), Some(Kind::MotionRemoved));
        for failure in [
            Kind::MotionRemoved,
            Kind::CollisionUnresolved,
            Kind::NoAdmissibleEntry,
            Kind::Cancelled,
        ] {
            let failed = || Err(pipeline_error(failure.clone()));
            assert_eq!(kind(plan(failed(), Ok(2.0))), Some(failure.clone()));
            assert_eq!(kind(plan(Ok(1.0), failed())), Some(failure.clone()));
            assert_eq!(kind(plan(empty(), failed())), Some(failure.clone()));
        }
        assert_eq!(
            kind(plan(
                Err(pipeline_error(Kind::Cancelled)),
                Err(pipeline_error(Kind::MotionRemoved))
            )),
            Some(Kind::Cancelled)
        );
        let input = || {
            Err(super::NextPlanError::Input {
                operation: "finish".into(),
                message: "stepdown_mm must be positive".into(),
            })
        };
        assert!(matches!(
            plan(input(), Ok(2.0)),
            Err(super::NextPlanError::Input { .. })
        ));
        assert!(matches!(
            plan(Ok(1.0), input()),
            Err(super::NextPlanError::Input { .. })
        ));
    }

    /// A band as the finishing chain returns it: two cut spans along X at
    /// height `z` from `x`, passes `pass` and `pass + 1`, a collision on the
    /// second span, the first pass's lead and avoidance records, the cuts it
    /// left out, a note and a readout.
    fn band(x: f64, z: f64, pass: u32, name: &str) -> super::PlannedOperation {
        use chipwise_camcore::{
            link::{LeadBlock, LeadSelection},
            pipeline::{Avoidance, AvoidanceAction, PathCollision},
        };
        use chipwise_geom::{Curve3, Point3, Unit3};
        use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath};

        let point = |dx: f64| Point3::new(x + dx, 0.0, z);
        let span = |from: f64, to: f64, pass: u32| Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(point(from), point(to)).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.0),
                tag: MoveTag {
                    pass: Some(pass),
                    ..MoveTag::default()
                },
            }],
        };
        super::PlannedOperation {
            path: Some(Toolpath {
                op: OpId("finish".into()),
                tool: ToolId("ball".into()),
                spans: vec![span(0.0, 1.0, pass), span(1.0, 2.0, pass + 1)],
                tolerance: Default::default(),
            }),
            collisions: vec![PathCollision::new(
                1,
                0,
                0.5,
                point(1.5),
                format!("{name} holder"),
                PathCollision::stock_contact(chipwise_stockview::Component::Holder),
            )],
            avoidance: vec![Avoidance {
                pass,
                action: AvoidanceAction::Lifted,
                obstacle: None,
                obstacle_name: String::new(),
                machine_body: String::new(),
                component: None,
                start: point(0.2),
                end: point(0.4),
                samples: 2,
                length_mm: 0.2,
                max_tilt_rad: 0.0,
                max_lift_mm: 0.1,
            }],
            record: super::super::PlanningRecord {
                leads: vec![super::super::leads::LeadOutcome {
                    pass,
                    end: super::super::leads::LeadEnd::In,
                    used: LeadSelection::Axial,
                    blocked: LeadBlock::Path,
                    obstacle: None,
                    at: Some(point(0.0)),
                }],
            },
            omitted: vec![crate::problems::tests::band(
                crate::problems::tests::no_entry(
                    Some(point(0.5).to_array()),
                    None,
                    Some(1.0),
                    &format!("{name} stock"),
                ),
                3,
                10,
            )],
            execution: Some(super::OperationExecution {
                readouts: serde_json::json!({"limits": [name], (name): true}),
                notes: vec![format!("{name} note")],
            }),
            ..Default::default()
        }
    }

    fn pass_at(path: &chipwise_toolpath::Toolpath, span: usize) -> Option<u32> {
        match &path.spans[span] {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves[0].tag.pass,
            other => panic!("{other:?}"),
        }
    }

    /// Joining the bands keeps each band's collisions on the span they were
    /// found on and its lead and avoidance records on its own passes, with
    /// and without a crossing between the bands, and keeps every record,
    /// note and readout of both.
    #[test]
    fn joined_bands_keep_each_diagnostic_on_its_own_span_and_pass() {
        // The shallow band starts away from where the steep band ends, then
        // exactly there.
        for (shallow_x, crossing) in [(6.0, true), (2.0, false)] {
            let steep = band(0.0, 5.0, 0, "steep");
            let mut shallow = band(shallow_x, 5.0, 0, "shallow");
            shallow.preview_diagnostic = Some(serde_json::json!({"code": "kept"}));
            let joined = super::followed_by(steep.clone(), shallow.clone()).unwrap();
            let path = joined.path.as_ref().unwrap();
            let offset = 2 + usize::from(crossing);
            assert_eq!(path.spans.len(), 2 + offset, "crossing {crossing}");
            assert_eq!(
                matches!(path.spans[2], chipwise_toolpath::Span::Reposition { .. }),
                crossing
            );
            // Each collision still names the motion it was found on.
            let originals = [(&steep, 0), (&shallow, 1)];
            assert_eq!(joined.collisions.len(), 2);
            for ((band, index), collision) in originals.iter().zip(&joined.collisions) {
                let original = &band.collisions[0];
                assert_eq!(collision.text, original.text);
                let at = |path: &chipwise_toolpath::Toolpath, span: usize| match &path.spans[span] {
                    chipwise_toolpath::Span::ConstantAxis { moves, .. } => {
                        moves[collision.item].curve.clone()
                    }
                    other => panic!("{other:?}"),
                };
                assert_eq!(
                    at(path, collision.span),
                    at(band.path.as_ref().unwrap(), original.span),
                    "band {index}"
                );
                // Its cause and witness are as found; only its span moves.
                let (found, kept) = (original.finding(), collision.finding());
                assert_eq!(kept.at, found.at);
                assert_eq!(kept.move_fraction, found.move_fraction);
                assert_eq!(kept.tool_part, found.tool_part);
                assert_eq!(kept.source.unwrap().span as usize, collision.span);
            }
            // Both bands' holders meet stock half way along their second
            // cut. On the joined path those are two contacts.
            let [steep_hit, shallow_hit] = [0, 1].map(|index| joined.collisions[index].finding());
            assert_ne!(steep_hit.id(), shallow_hit.id());
            // Pass IDs stay unique, and each record names its own band's pass.
            let shallow_first = offset;
            let shifted = pass_at(path, shallow_first).unwrap();
            assert_eq!(pass_at(path, 0), Some(0));
            assert!(shifted > pass_at(path, 1).unwrap(), "{shifted}");
            assert_eq!(
                joined
                    .record
                    .leads
                    .iter()
                    .map(|lead| lead.pass)
                    .collect::<Vec<_>>(),
                [0, shifted]
            );
            assert_eq!(
                joined
                    .avoidance
                    .iter()
                    .map(|avoidance| avoidance.pass)
                    .collect::<Vec<_>>(),
                [0, shifted]
            );
            let execution = joined.execution.as_ref().unwrap();
            assert_eq!(
                execution.readouts,
                serde_json::json!({"limits": ["steep", "shallow"], "steep": true, "shallow": true})
            );
            assert_eq!(execution.notes, ["steep note", "shallow note"]);
            assert_eq!(joined.preview_diagnostic, shallow.preview_diagnostic);
            // Each band's omission keeps its own counts, cause and place, and
            // the warning counts both bands.
            assert_eq!(
                joined.omitted,
                [steep.omitted.clone(), shallow.omitted.clone()].concat()
            );
            assert_eq!(
                crate::coverage_warning(&joined.omitted).as_deref(),
                Some("Skipped 6 of 20 cut sections because no clear entry was found.")
            );
        }
        // A record may name a pass no move is tagged with. It moves with its
        // band's passes, and one that cannot is refused rather than wrapped.
        let mut untagged = band(6.0, 5.0, 0, "shallow");
        untagged.record.leads[0].pass = 7;
        let joined = super::followed_by(band(0.0, 5.0, 0, "steep"), untagged.clone()).unwrap();
        let shifted = pass_at(joined.path.as_ref().unwrap(), 3).unwrap();
        assert_eq!(joined.record.leads[1].pass, shifted + 7);
        untagged.avoidance[0].pass = u32::MAX;
        assert!(matches!(
            super::followed_by(band(0.0, 5.0, 0, "steep"), untagged),
            Err(super::JoinError::PassIds)
        ));
        // Bands planned with different cutters cannot be one toolpath.
        let mut other = band(6.0, 5.0, 0, "shallow");
        other.path.as_mut().unwrap().tool = chipwise_toolpath::ToolId("flat".into());
        assert!(matches!(
            super::followed_by(band(0.0, 5.0, 0, "steep"), other),
            Err(super::JoinError::Tool)
        ));
    }

    /// The joined bands start the spindle once: a speed either band asks
    /// for is kept, equal speeds are one, and different speeds are refused.
    /// Finishing the joined draft puts the one startup ahead of both bands,
    /// and each band's collision moves past it onto its own motion.
    #[test]
    fn joined_bands_start_once_and_refuse_differing_compound_spindle_speeds() {
        use chipwise_chain::{OperationStart, finalize_operation};
        use chipwise_toolpath::{MachineEvent, Span, SpindleDirection, ValidateOptions};

        let with = |rpm: Option<f64>, x: f64, name: &str| super::PlannedOperation {
            spindle_rpm: rpm,
            ..band(x, 5.0, 0, name)
        };
        for (steep, shallow, expected) in [
            (None, None, Ok(None)),
            (Some(8_000.0), None, Ok(Some(8_000.0))),
            (None, Some(6_000.0), Ok(Some(6_000.0))),
            (Some(8_000.0), Some(8_000.0), Ok(Some(8_000.0))),
            (Some(8_000.0), Some(6_000.0), Err(())),
        ] {
            let joined =
                super::followed_by(with(steep, 0.0, "steep"), with(shallow, 6.0, "shallow"));
            match expected {
                Ok(rpm) => assert_eq!(joined.unwrap().spindle_rpm, rpm),
                Err(()) => assert!(
                    matches!(joined, Err(super::JoinError::ProcessState)),
                    "{steep:?} {shallow:?}"
                ),
            }
        }

        let steep = band(0.0, 5.0, 0, "steep");
        let shallow = band(6.0, 5.0, 0, "shallow");
        let joined = super::followed_by(steep, shallow).unwrap();
        let draft = joined.path.clone().unwrap();
        let start = OperationStart {
            rpm: 8_000.0,
            direction: SpindleDirection::Cw,
            coolant: None,
        };
        let finished =
            finalize_operation(draft.clone(), Some(start), &ValidateOptions::default()).unwrap();
        let spindles = finished
            .spans
            .iter()
            .enumerate()
            .filter(|(_, span)| matches!(span, Span::Event(MachineEvent::Spindle { .. })))
            .map(|(at, _)| at)
            .collect::<Vec<_>>();
        assert_eq!(spindles, [0]);
        for collision in &joined.collisions {
            let published = finished.published_span(collision.span).unwrap();
            assert_eq!(finished.spans[published], draft.spans[collision.span]);
        }
        // A band carrying its own startup is not a draft, and is not joined.
        let mut started = band(6.0, 5.0, 0, "shallow");
        started.path.as_mut().unwrap().spans.insert(
            0,
            Span::Event(MachineEvent::Spindle {
                rpm: 8_000.0,
                direction: SpindleDirection::Cw,
            }),
        );
        assert!(matches!(
            super::followed_by(band(0.0, 5.0, 0, "steep"), started),
            Err(super::JoinError::ProcessState)
        ));
    }

    #[test]
    fn a_finish_refusal_keeps_what_the_linker_says_blocks_it() {
        use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, Stage};
        use chipwise_toolpath::OpId;
        use serde_json::json;

        let refused = |block, stock_above_tip_mm| {
            let mut source = PlanError::new(
                &OpId("op".into()),
                Stage::Linking,
                None,
                PlanErrorKind::NoAdmissibleEntry,
                "Changed explanation",
            );
            source.link_refusal = Some(chipwise_camcore::pipeline::LinkRefusal::Entry {
                block,
                stock_above_tip_mm,
            });
            let error = super::finishing_error(
                super::NextPlanError::Pipeline {
                    linear_lead_proven: false,
                    message: source.to_string(),
                    source: Box::new(source),
                    stage: "Link".into(),
                },
                crate::Bounds {
                    min: [0.0; 3],
                    max: [10.0; 3],
                },
                super::FinishKind::Parallel,
                &json!({}),
            );
            let super::NextPlanError::Pipeline { message, .. } = error else {
                unreachable!()
            };
            message
        };
        let holder = refused(
            Some(chipwise_camcore::pipeline::EntryBlock::Holder),
            Some(1.),
        );
        assert!(holder.contains("shank or holder clearance"), "{holder}");
        assert!(holder.contains("Incoming stock stands 1.0 mm"), "{holder}");
        assert!(!holder.contains("Rough an entry opening"), "{holder}");
        let plain = refused(None, None);
        assert!(plain.contains("Rough an entry opening"), "{plain}");
    }

    #[test]
    fn picked_containment_uses_the_current_operation_chart() {
        use chipwise_geom::Unit3;

        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let face_edges = |normal: [f64; 3]| {
            let face = part.analysis["faces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["direction"] == serde_json::json!(normal))
                .unwrap();
            let id = face["id"].as_u64().unwrap() as usize;
            part.face_chains(id).unwrap().remove(0).edges
        };
        let make_frame = |origin: [f64; 3], x: [f64; 3], y: [f64; 3]| {
            let x = Unit3::new(super::Point3::from_array(x)).unwrap();
            let y = Unit3::new(super::Point3::from_array(y)).unwrap();
            Ok(super::super::frame::OperationFrame {
                frame: super::Rigid::from_axes(super::Point3::from_array(origin), x, y, 1e-9)
                    .unwrap(),
                axis: Unit3::new(x.get().cross(y.get())).unwrap(),
            })
        };
        let bounds = |value, frame| {
            let boundary = super::containment_boundary(&value, &part, frame, 0.01).unwrap();
            assert_eq!(boundary.tool, super::ToolContainment::Center);
            let super::BoundaryGeometry::Chart(outline) = boundary.geometry else {
                panic!("expected an operation-chart rectangle");
            };
            [
                outline.bounds().min.to_array(),
                outline.bounds().max.to_array(),
            ]
        };
        // Index the side of the plate towards the tool and use a shifted XYZ datum.
        let side = serde_json::json!({"edges": face_edges([0., 1., 0.])});
        let indexed = make_frame([2., 15., 1.], [1., 0., 0.], [0., 0., 1.]);
        let check = |got: [[f64; 2]; 2], expected: [[f64; 2]; 2]| {
            assert!(
                got.into_iter()
                    .flatten()
                    .zip(expected.into_iter().flatten())
                    .all(|(a, b)| (a - b).abs() < 1e-8),
                "{got:?} != {expected:?}"
            );
        };
        check(bounds(side.clone(), &indexed), [[-22., -1.], [18., 11.]]);

        // The same side goes edge-on in a setup with an in-plane rotation.
        // Both XY extents are still positive.
        let t = std::f64::consts::FRAC_1_SQRT_2;
        let edge_on = make_frame([0.; 3], [t, t, 0.], [-t, t, 0.]);
        let reason = super::containment_boundary(&side, &part, &edge_on, 0.01).unwrap_err();
        assert!(reason.contains("no area"), "{reason}");

        // A tilted setup uses the top's own height when projecting its edges.
        let top = serde_json::json!({"edges": face_edges([0., 0., 1.])});
        let tilted = make_frame([0., 0., 2.], [1., 0., 0.], [0., 0.6, 0.8]);
        check(bounds(top, &tilted), [[-20., -1.], [20., 17.]]);

        let manual = serde_json::json!({"minX":1, "maxX":3, "minY":-4, "maxY":5});
        assert_eq!(bounds(manual.clone(), &indexed), bounds(manual, &tilted));
    }

    #[test]
    fn boundary_sources_keep_their_geometry_mode_and_signed_offset() {
        use chipwise_camcore::select::{BoundaryGeometry, ToolContainment};
        use serde_json::json;
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        // The back of the cube is an edge-on line in setup XY. Flattening
        // the picks before the engine sees the indexed chart loses the loop.
        let back_edges: Vec<_> = part.mesh["edges"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                edge.as_array()
                    .unwrap()
                    .iter()
                    .skip(1)
                    .step_by(3)
                    .all(|y| (y.as_f64().unwrap() - part.bbox.max[1]).abs() < 1e-6)
            })
            .map(|(i, _)| format!("edge-{i}"))
            .collect();
        let indexed = Ok(super::super::frame::OperationFrame {
            frame: super::Rigid::from_axes(
                super::Point3::new(0., part.bbox.max[1], 0.),
                chipwise_geom::Unit3::X,
                chipwise_geom::Unit3::Z,
                1e-9,
            )
            .unwrap(),
            axis: -chipwise_geom::Unit3::Y,
        });
        assert_eq!(back_edges.len(), 4);
        for (word, mode) in [
            ("inside", ToolContainment::Inside),
            ("center", ToolContainment::Center),
            ("on", ToolContainment::On),
            ("outside", ToolContainment::Outside),
            ("exterior_only", ToolContainment::Outside),
            ("overhang", ToolContainment::Overhang),
        ] {
            for offset in [-0.4, 0.5] {
                for source in [
                    json!({"kind":"rectangle","minX":2,"maxX":5,"minY":3,"maxY":9}),
                    json!({"kind":"edgeLoop","edges":back_edges}),
                    json!({"kind":"silhouette"}),
                ] {
                    let boundary = super::authored_boundary(
                        &json!({"source":source,"mode":word,"offset":offset}),
                        &part,
                        &indexed,
                        0.01,
                    )
                    .unwrap();
                    assert_eq!(boundary.tool, mode);
                    assert_eq!(boundary.offset, offset);
                    match boundary.geometry {
                        BoundaryGeometry::Chart(contour) if source["kind"] == "edgeLoop" => {
                            let bounds = contour.bounds();
                            assert!(
                                bounds.min.distance(super::Point2::new(
                                    part.bbox.min[0],
                                    part.bbox.min[2]
                                )) < 1e-10
                            );
                            assert!(
                                bounds.max.distance(super::Point2::new(
                                    part.bbox.max[0],
                                    part.bbox.max[2]
                                )) < 1e-10
                            );
                        }
                        BoundaryGeometry::Chart(contour) => {
                            assert_eq!(source["kind"], "rectangle");
                            assert_eq!(contour.bounds().min.to_array(), [2., 3.]);
                            assert_eq!(contour.bounds().max.to_array(), [5., 9.]);
                        }
                        BoundaryGeometry::TargetSilhouette => {
                            assert_eq!(source["kind"], "silhouette")
                        }
                        _ => panic!("unexpected boundary source"),
                    }
                }
            }
        }
    }
}
