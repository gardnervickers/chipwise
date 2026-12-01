//! Adapt the three rest machining patterns to workbench operations.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection},
    select::Selection,
};
use chipwise_geom::{
    Aabb2, Bvh, Point3, Rigid, Unit3,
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

use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error,
    next_surface::{bounds_in_chart, selection},
};

pub(super) struct RestPlanner;

impl NextPlanner for RestPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message| input_error(op, message);
        let cut = op.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| {
                invalid(
                    cut["notes"][0]
                        .as_str()
                        .unwrap_or("Select a cutter for this rest operation.")
                        .into(),
                )
            })?;
        let number = |key: &str| {
            op.overrides
                .get(key)
                .filter(|v| !v.is_null())
                .map(|v| {
                    v.as_f64()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| invalid(format!("{key} must be a finite number")))
                })
                .transpose()
        };
        let size = |key: &str, fallback| -> Result<f64, NextPlanError> {
            let value = number(key)?
                .or_else(|| cut[key].as_f64())
                .unwrap_or(fallback);
            if !value.is_finite() || value <= 0.0 {
                return Err(invalid(format!("{key} must be positive")));
            }
            Ok(value)
        };
        let source = match op.overrides.get("rest_source").and_then(Value::as_str) {
            None if op.overrides.get("rest_source").is_none_or(Value::is_null) => {
                RestSource::InProcess
            }
            Some("in_process") => RestSource::InProcess,
            Some("reference_tool") => {
                let diameter = number("reference_diameter_mm")?
                    .ok_or_else(|| invalid("Enter the previous cutter diameter.".into()))?;
                if input
                    .tool
                    .and_then(|tool| tool["diameter"].as_f64())
                    .is_some_and(|d| d >= diameter)
                {
                    return Err(invalid(
                        "The rest cutter must be smaller than the reference cutter.".into(),
                    ));
                }
                RestSource::Reference(ReferenceTool {
                    diameter_mm: diameter,
                    corner_radius_mm: number("reference_corner_radius_mm")?.unwrap_or(0.0),
                    allowance_mm: number("reference_allowance_mm")?.unwrap_or(0.0),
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
            allowance_mm: number("stock_to_leave_mm")?.unwrap_or(0.0),
            tolerance_mm: number("rest_tolerance_mm")?.unwrap_or(input.job.finish_tolerance_mm),
            min_volume_mm3: number("minimum_rest_volume_mm3")?.unwrap_or(0.0),
            overlap_mm: number("rest_overlap_mm")?.unwrap_or(0.0),
        };

        let mut setup = input.setup.clone();
        setup.origin = input.job.origin.unwrap_or(setup.origin);
        let setup = crate::plan::setup_coordinates(input.part.bbox, input.stock, &setup)
            .map_err(invalid)?;
        let [Some(x), Some(y), Some(z)] = setup.rotation.map(|v| Unit3::new(Point3::from_array(v)))
        else {
            return Err(invalid("Invalid setup tool frame".into()));
        };
        let frame = Rigid::from_axes(Point3::from_array(setup.origin_model), x, y, 1e-9)
            .map_err(|error| invalid(error.to_string()))?;
        let bounds = bounds_in_chart(input.part.bbox, frame);
        let blank = bounds_in_chart(input.stock_bounds, frame);
        let chart = PlaneChart::new(frame)
            .with_domain(Aabb2 {
                min: blank.min.truncate(),
                max: blank.max.truncate(),
            })
            .map_err(|error| invalid(error.to_string()))?;
        let depth = cut["params"]["floor_z_mm"]["value"]
            .as_f64()
            .or(number("floor_z_mm")?)
            .unwrap_or(bounds.min.z);
        let feed = size("feed_mm_min", f64::NAN).map_err(|error| {
            cut["notes"][0]
                .as_str()
                .map_or(error, |reason| invalid(reason.into()))
        })?;
        let plunge = size("plunge_mm_min", feed)?;
        let diameter = input
            .tool
            .and_then(|tool| tool["diameter"].as_f64())
            .unwrap_or(1.0);
        let stepover = size("stepover_mm", diameter * 0.1)?;
        let part = input.part_mesh().map_err(invalid)?;
        let bvh = Bvh::new(part)
            .with_simd_candidates(input.contact_backend == chipwise_contact::ContactBackend::Simd);
        let notes = Mutex::new(Vec::new());
        let strategy: Box<dyn Pattern + '_> = match op.kind.as_str() {
            "rest_rough" => Box::new(RestRough {
                part: &bvh,
                settings,
                stepdown_mm: size("stepdown_mm", diameter * 0.25)?,
                stepover_mm: stepover,
                cut_feed: feed,
                notes: &notes,
            }),
            "rest" => Box::new(RestFinish {
                part: &bvh,
                settings,
                pattern: match op.overrides.get("finish_strategy").and_then(Value::as_str) {
                    None | Some("automatic") => FinishPattern::Automatic {
                        slope: number("rest_slope_deg")?.unwrap_or(45.0).to_radians(),
                    },
                    Some("parallel") => FinishPattern::Parallel,
                    Some("waterline") => FinishPattern::Waterline,
                    _ => {
                        return Err(invalid(
                            "Choose automatic, parallel or waterline rest finishing.".into(),
                        ));
                    }
                },
                stepdown_mm: size("stepdown_mm", stepover)?,
                stepover_mm: stepover,
                angle: number("pass_angle_deg")?.unwrap_or(0.0).to_radians(),
                cut_feed: feed,
                notes: &notes,
            }),
            "pencil" => Box::new(Pencil {
                part: &bvh,
                settings,
                offset_passes: match op.overrides.get("offset_passes") {
                    None => 0,
                    Some(value) => value.as_u64().filter(|&v| v <= 64).ok_or_else(|| {
                        invalid("Choose zero to 64 pencil offsets per side.".into())
                    })? as u32,
                },
                stepover_mm: stepover,
                cut_feed: feed,
                notes: &notes,
            }),
            other => return Err(NextPlanError::UnsupportedKind { kind: other.into() }),
        };
        let pattern = RestPasses {
            strategy: &*strategy,
            empty: AtomicBool::new(false),
        };
        let selection = selection(&input)?;
        let ramp_angle = 8.0_f64.to_radians();
        let access_leads = vec![
            LeadStyle::Ramp {
                length: diameter,
                angle: ramp_angle,
            },
            LeadStyle::PerpendicularLine { length: diameter },
            LeadStyle::None,
        ];
        let mut links = LinkOptions {
            ordering: OrderingMode::ByRegion,
            local_stock_clearance: true,
            allow_reverse: op.kind != "rest_rough",
            stock_margin: input.job.finish_tolerance_mm,
            lead_in: access_leads.clone(),
            lead_out: access_leads,
            prefer_local_link: op.kind == "rest_rough",
            stock_linking: if op.kind == "rest_rough" {
                StockLinking::Rolling
            } else {
                StockLinking::Incoming
            },
            entry: vec![
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::Helix {
                    radius_fraction: 0.2,
                    ramp_angle,
                },
            ],
            ..LinkOptions::default()
        };
        if let Some(clearance) = number("clearance_z_mm")? {
            if clearance < blank.max.z {
                return Err(invalid(
                    "Clearance height must be at or above the blank.".into(),
                ));
            }
            links.safe_distance = clearance - blank.max.z;
        }
        let job = OpInput {
            op: OpId(op.id.clone()),
            tool: ToolId(tool.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &Fixed(z),
            projection: Projection::ToolAxis,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Trim,
            allowance: settings.allowance_mm,
            depth,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: links.safe_distance + links.retract_distance,
            parameters: Default::default(),
        };
        let result = chain(&job.with_selection(&selection).as_input(), links);
        let readouts = rest_notes(&notes.lock().map_err(|error| invalid(error.to_string()))?);
        if pattern.empty.load(Ordering::Relaxed) {
            return Err(NextPlanError::NoRest {
                operation: op.id.clone(),
                readouts,
            });
        }
        let mut planned = result?;
        let execution = planned.execution.get_or_insert_with(|| OperationExecution {
            readouts: json!({}),
            notes: Vec::new(),
        });
        execution.readouts["restNotes"] = readouts["restNotes"].clone();
        Ok(planned)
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
