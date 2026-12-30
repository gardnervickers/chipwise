//! Adapt the three rest machining patterns to workbench operations.

use crate::{
    intent::{RestIntent, RestMode},
    spec::OpKind,
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use chipwise_camcore::{
    link::{EntryStyle, LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection},
    select::Selection,
};
use chipwise_geom::{
    Aabb2, Bvh,
    plane2d::{Contour2, Region2},
};
use chipwise_ops_surface::{
    pencil::Pencil,
    rest::{
        FinishPattern, ReferenceTool, RestFinish, RestNote, RestNoteKind, RestSettings, RestSource,
    },
    rest_rough::RestRough,
};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use super::spec::params::{
    CLEARANCE, FEED, FINISH_STRATEGY, FLOOR_Z, MIN_REST_VOLUME, OFFSET_PASSES, PASS_ANGLE, PLUNGE,
    Param, REFERENCE_ALLOWANCE, REFERENCE_CORNER_RADIUS, REFERENCE_DIAMETER, REST_OVERLAP,
    REST_SLOPE, REST_SOURCE, REST_TOLERANCE, SPINDLE_RPM, STEPDOWN, STEPOVER, STOCK_TO_LEAVE,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    next_surface::{bounds_in_chart, selection},
};

pub(super) struct RestPlanner;

/// The built-in rest recipe permits ramps and chooses their style.
/// A clipped roughing offset can start with an arc, leaving no straight
/// runway and no room for a helix. Follow the pass at the same grade
/// before considering a different order. Never move the cleanup wall
/// ahead of its stock front just to create an entry.
pub(super) fn entry_styles(ramp_angle: f64, roughing: bool) -> Vec<EntryStyle> {
    let mut styles = vec![
        EntryStyle::RampAlongPass { ramp_angle },
        EntryStyle::RampZigzag { ramp_angle },
        EntryStyle::Helix {
            radius_fraction: 0.2,
            ramp_angle,
        },
    ];
    if roughing {
        styles.push(EntryStyle::RampFollowingPass { ramp_angle });
    }
    styles
}

impl NextPlanner for RestPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message| input_error(op, message);
        let cut = op.calculated();
        let tool = input.require_tool_id("Select a cutter for this rest operation.")?;
        let number = |param: &Param<f64>| {
            op.overrides()
                .get(param.key())
                .filter(|value| !value.is_null())
                .map(|value| {
                    param
                        .decode(Some(value))
                        .ok_or_else(|| invalid(format!("{} must be a finite number", param.key())))
                })
                .transpose()
        };
        let size = |param: &Param<f64>, fallback| -> Result<f64, NextPlanError> {
            let value = number(param)?
                .or_else(|| param.decode(param.get(cut)))
                .unwrap_or(fallback);
            if !value.is_finite() || value <= 0.0 {
                return Err(invalid(format!("{} must be positive", param.key())));
            }
            Ok(value)
        };
        let source_value = op.resolved(REST_SOURCE.key());
        let source = match REST_SOURCE.decode(source_value) {
            None if source_value.is_none_or(Value::is_null) => RestSource::InProcess,
            Some("in_process") => RestSource::InProcess,
            Some("reference_tool") => {
                let reference = |param: &Param<f64>| {
                    number(param).map(|value| {
                        value.or_else(|| param.decode(param.get_resolved(op.params())))
                    })
                };
                let diameter = reference(&REFERENCE_DIAMETER)?
                    .ok_or_else(|| invalid("Enter the previous cutter diameter.".into()))?;
                if input
                    .tool
                    .and_then(|tool| tool["diameter"].as_f64())
                    .is_some_and(|d| d >= diameter)
                {
                    return Err(invalid(
                        if op.overrides().get(REST_SOURCE.key()).is_none() {
                            format!(
                                "The previous finish used a {diameter} mm cutter. Select a smaller rest cutter or choose In-process stock."
                            )
                        } else {
                            "The rest cutter must be smaller than the reference cutter.".into()
                        },
                    ));
                }
                RestSource::Reference(ReferenceTool {
                    diameter_mm: diameter,
                    corner_radius_mm: reference(&REFERENCE_CORNER_RADIUS)?.unwrap_or(0.0),
                    allowance_mm: reference(&REFERENCE_ALLOWANCE)?.unwrap_or(0.0),
                })
            }
            _ => {
                return Err(invalid(
                    "Choose in-process stock or a reference tool.".into(),
                ));
            }
        };
        let settings = RestSettings {
            source,
            allowance_mm: number(&STOCK_TO_LEAVE)?.unwrap_or(0.0),
            tolerance_mm: number(&REST_TOLERANCE)?.unwrap_or(input.job().finish_tolerance_mm()),
            min_volume_mm3: number(&MIN_REST_VOLUME)?.unwrap_or(0.0),
            overlap_mm: number(&REST_OVERLAP)?.unwrap_or(0.0),
        };

        let resolved =
            if op.kind() == OpKind::RestRough && input.geometry.get("area_region").is_some() {
                // Rest roughing normally recomputes the setup frame. Its authored
                // chains instead use the resolved setup including the shifted zero.
                let (frame, axis) =
                    super::environment::operation_frame(input.operation_setup).map_err(invalid)?;
                super::frame::OperationFrame { frame, axis }
            } else {
                input.frame.clone().map_err(invalid)?
            };
        let frame = resolved.frame;
        let bounds = bounds_in_chart(input.part.bbox, frame);
        let blank = bounds_in_chart(input.stock_bounds, frame);
        let domain = Aabb2 {
            min: blank.min.truncate(),
            max: blank.max.truncate(),
        };
        let depth = FLOOR_Z
            .decode(FLOOR_Z.get_resolved(op.calculated_params()))
            .or(number(&FLOOR_Z)?)
            .unwrap_or(bounds.min.z);
        let feed = size(&FEED, f64::NAN).map_err(|error| {
            cut["notes"][0]
                .as_str()
                .map_or(error, |reason| invalid(reason.into()))
        })?;
        let plunge = size(&PLUNGE, feed)?;
        let diameter = input
            .tool
            .and_then(|tool| tool["diameter"].as_f64())
            .unwrap_or(1.0);
        let stepover = size(&STEPOVER, diameter * 0.1)?;
        let mode = match op.kind() {
            OpKind::RestRough => RestMode::Rough {
                stepdown_mm: size(&STEPDOWN, diameter * 0.25)?,
            },
            OpKind::Rest => RestMode::Finish {
                pattern: match FINISH_STRATEGY.decode(op.overrides().get(FINISH_STRATEGY.key())) {
                    None | Some("automatic") => FinishPattern::Automatic {
                        slope: number(&REST_SLOPE)?.unwrap_or(45.0).to_radians(),
                    },
                    Some("parallel") => FinishPattern::Parallel,
                    Some("waterline") => FinishPattern::Waterline,
                    _ => {
                        return Err(invalid(
                            "Choose automatic, parallel or waterline rest finishing.".into(),
                        ));
                    }
                },
                stepdown_mm: size(&STEPDOWN, stepover)?,
                angle_rad: number(&PASS_ANGLE)?.unwrap_or(0.0).to_radians(),
            },
            OpKind::Pencil => RestMode::Pencil {
                offset_passes: match op.overrides().get(OFFSET_PASSES.key()) {
                    None => 0,
                    Some(value) => OFFSET_PASSES
                        .decode(Some(value))
                        .filter(|&v| v <= 64)
                        .ok_or_else(|| {
                            invalid("Choose zero to 64 pencil offsets per side.".into())
                        })? as u32,
                },
            },
            other => return Err(NextPlanError::UnsupportedKind { kind: other.into() }),
        };
        let objective = RestIntent {
            frame: resolved,
            domain,
            selection: selection(&input)?,
            floor_z: depth,
            settings,
            stepover_mm: stepover,
            mode,
        };
        input.plan_intent(tool, objective, chain, |goal| {
            let chart = goal
                .frame
                .chart()
                .with_domain(goal.domain)
                .map_err(|error| invalid(error.to_string()))?;
            let part = input.part_mesh().map_err(invalid)?;
            let bvh = Bvh::new(part).with_simd_candidates(
                input.contact_backend == chipwise_contact::ContactBackend::Simd,
            );
            let notes = Mutex::new(Vec::new());
            let strategy: Box<dyn Pattern + '_> = match goal.mode {
                RestMode::Rough { stepdown_mm } => Box::new(RestRough {
                    part: &bvh,
                    settings: goal.settings,
                    stepdown_mm,
                    stepover_mm: goal.stepover_mm,
                    cut_feed: feed,
                    notes: &notes,
                }),
                RestMode::Finish {
                    pattern,
                    stepdown_mm,
                    angle_rad,
                } => Box::new(RestFinish {
                    part: &bvh,
                    settings: goal.settings,
                    pattern,
                    stepdown_mm,
                    stepover_mm: goal.stepover_mm,
                    angle: angle_rad,
                    cut_feed: feed,
                    notes: &notes,
                }),
                RestMode::Pencil { offset_passes } => Box::new(Pencil {
                    part: &bvh,
                    settings: goal.settings,
                    offset_passes,
                    stepover_mm: goal.stepover_mm,
                    cut_feed: feed,
                    notes: &notes,
                }),
            };
            let pattern = RestPasses {
                strategy: &*strategy,
                empty: AtomicBool::new(false),
            };
            let ramp_angle = 8.0_f64.to_radians();
            let access_leads = vec![
                LeadStyle::Ramp {
                    length: diameter,
                    angle: ramp_angle,
                },
                LeadStyle::PerpendicularLine { length: diameter },
                LeadStyle::None,
            ];
            let finishing = !matches!(goal.mode, RestMode::Rough { .. });
            let mut links = LinkOptions {
                schedule: chipwise_camcore::link::ScheduleOptions {
                    ordering: OrderingMode::ByRegion,
                    allow_reverse: finishing,
                    // A finishing crease or region the holder cannot reach is left
                    // out and reported, not the whole operation.
                    skip_unlinkable: finishing,
                    ..Default::default()
                },
                stock: chipwise_camcore::link::StockOptions {
                    local_clearance: true,
                    margin: input.job().finish_tolerance_mm(),
                    linking: if !finishing {
                        StockLinking::Rolling
                    } else {
                        StockLinking::Incoming
                    },
                    ..Default::default()
                },
                leads: chipwise_camcore::link::LeadOptions {
                    inbound: access_leads.clone(),
                    outbound: access_leads,
                    ..Default::default()
                },
                transfers: chipwise_camcore::link::TransferOptions {
                    prefer_local_link: !finishing,
                    // A crease under a thin skin left by an earlier finish has no
                    // open air at its start. Drop straight onto it beside that skin,
                    // as floor and surface finishes do.
                    drop_beside_stock_rim: if finishing { 1.0 } else { 0.0 },
                    ..Default::default()
                },
                entry: chipwise_camcore::link::EntryOptions {
                    styles: entry_styles(ramp_angle, !finishing),
                    ..Default::default()
                },
                ..Default::default()
            };
            if matches!(goal.mode, RestMode::Finish { .. }) {
                // A residual strip can be just a fraction of a millimetre
                // long. Never shuttle hundreds of times across it to enter.
                // A straight ramp or helix still needs a checked approach.
                links
                    .entry
                    .styles
                    .retain(|style| !matches!(style, EntryStyle::RampZigzag { .. }));
            }
            if let Some(clearance) = number(&CLEARANCE)? {
                if clearance < blank.max.z {
                    return Err(invalid(
                        "Clearance height must be at or above the blank.".into(),
                    ));
                }
                goal.frame.raise_clearance(&mut links, clearance);
            }
            let job = OpInput {
                op: OpId(op.id().to_owned()),
                tool: ToolId(tool.into()),
                chart: &chart,
                region: None,
                pattern: &pattern,
                policy: &goal.frame.policy(),
                projection: Projection::ToolAxis,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Trim,
                allowance: goal.settings.allowance_mm,
                depth: goal.floor_z,
                feeds: MoveFeeds {
                    cut: feed,
                    lead: feed,
                    plunge,
                    ramp: super::ramp_feed::entry_ramp_feed(
                        cut,
                        None,
                        plunge,
                        feed,
                        input.machine.max_feed_mm_min,
                        8.0,
                    ),
                    link: feed,
                    retract: feed,
                    rapid: None,
                },
                clearance_margin: links.clearance.safe_distance + links.clearance.retract_distance,
                parameters: Default::default(),
            };
            // Read last, so a bad setting is reported before a missing speed.
            // The spindle speed is stamped at publication.
            let rpm = match op.stamp_spindle_speed(std::sync::Arc::new(|op| {
                match op
                    .overrides()
                    .get(SPINDLE_RPM.key())
                    .filter(|value| !value.is_null())
                {
                    Some(value) => SPINDLE_RPM.decode(Some(value)),
                    None => SPINDLE_RPM.decode(SPINDLE_RPM.get(op.calculated())),
                }
                .filter(|rpm| rpm.is_finite() && *rpm > 0.0)
            })) {
                Some(rpm) => rpm,
                None => size(&SPINDLE_RPM, f64::NAN)?,
            };
            let result = chain(&job.with_selection(&goal.selection).as_input(), links);
            let readouts = rest_notes(&notes.lock().map_err(|error| invalid(error.to_string()))?);
            if pattern.empty.load(Ordering::Relaxed) {
                return Err(NextPlanError::NoRest {
                    operation: op.id().to_owned(),
                    readouts,
                });
            }
            let mut planned = result?;
            let execution = planned.execution.get_or_insert_with(|| OperationExecution {
                readouts: json!({}),
                notes: Vec::new(),
            });
            execution.readouts["restNotes"] = readouts["restNotes"].clone();
            planned.spindle_rpm = Some(rpm);
            Ok(planned)
        })
    }
}

struct RestPasses<'a> {
    strategy: &'a dyn Pattern,
    empty: AtomicBool,
}

impl Pattern for RestPasses<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_selected(ctx, &Selection::default(), ctx.region)
    }

    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        contours: &[Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        self.strategy.generate_on(ctx, contours)
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        let passes = self.strategy.generate_selected(ctx, selection, region)?;
        self.empty.store(passes.is_empty(), Ordering::Relaxed);
        Ok(passes)
    }
}

fn rest_notes(notes: &[RestNote]) -> Value {
    let notes: Vec<_> = notes.iter().map(|note| {
        let kind = match note.kind {
            RestNoteKind::BelowMinimumVolume => "below_minimum_volume",
            RestNoteKind::Unreachable => "unreachable",
            RestNoteKind::OpenPartSection { level_z_mm } => return json!({
                "kind": "open_part_section",
                "levelZMm": level_z_mm,
                "location": note.location.to_array(),
            }),
        };
        json!({"kind": kind, "location": note.location.to_array(), "volumeMm3": note.volume_mm3, "maxThicknessMm": note.max_thickness_mm})
    }).collect();
    json!({"restNotes": notes})
}

#[cfg(test)]
mod params_tests;
