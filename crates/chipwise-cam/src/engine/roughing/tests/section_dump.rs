//! S5 baseline snapshot of the production roughing kernel's inputs and path.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use chipwise_camcheck::{gate::Location, posted::PostedReplay};
use chipwise_camcore::{
    pattern::Pass,
    pipeline::{PlanErrorKind, Stage},
};
use chipwise_geom::{
    Chart, ChartPoint, Curve3, Part as PartFrame, Point2, Point3, PointIn, Rigid, Unit3, UnitIn,
    plane2d::{ClassifiedEdge2, EdgeKind, Seg2},
};
use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, Span, ValidateOptions};
use serde::{Deserialize, Serialize};

use crate::engine::{
    input_error,
    spec::{spec, targets::ROUGHING},
};

use super::super::*;
use super::{
    AdaptiveSection, CycleSplit, MaterialSide, NextRegistry, Operation, Part, PatternCtx,
    PlanError, Planned, REPLAY_SPACING, RoughingLevel, SpindleDirection, Toolpath, analyse_step,
    json, oracles, post_sample, sample_job,
};

mod audit;
mod contact;
mod coverage;
mod entry_audit;

const CHORD_ERROR_MM: f64 = 0.01;
const DEPTH_MATCH_MM: f64 = 1e-3;
const ORIENTATION: &str = "ccw_outer_cw_holes";
const KERNEL_LEVEL_SCOPE: &str = "isolated operation from section request through linking; shared full-schedule work and inter-level transitions are excluded";

// Use the production rule on the exact section inputs recorded by the pattern.
// The family callback alone sees each section before this rule limits its centres.
#[path = "../../../../../chipwise-ops-prismatic/src/adaptive/refinement.rs"]
mod refinement;

fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
    PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum SectionSource {
    Base,
    Floor,
    Additional,
}

struct RecordedSection {
    level: RoughingLevel,
    section: AdaptiveSection,
    source: SectionSource,
    section_wall_ms: Option<f64>,
    kernel_level_ms: Option<f64>,
    refined_domain: Option<Region2>,
}

impl RecordedSection {
    fn centre_domain(&self) -> &Region2 {
        self.refined_domain
            .as_ref()
            .unwrap_or(&self.section.centre_domain)
    }
}

struct SectionCall {
    started: Instant,
    level: Option<RoughingLevel>,
}

#[derive(Default)]
struct RecordedLevels {
    schedule: Vec<RoughingLevel>,
    sections: Vec<RecordedSection>,
    calls: Vec<SectionCall>,
    tool_radius: f64,
}

struct Recording<'a> {
    inner: &'a dyn LevelFamily,
    data: Mutex<RecordedLevels>,
}

impl LevelFamily for Recording<'_> {
    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        let schedule = self.inner.levels(ctx, params)?;
        let mut data = self.data.lock().unwrap();
        data.tool_radius = ctx.cutter.profile().max_radius();
        data.schedule = schedule.clone();
        Ok(schedule)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let started = Instant::now();
        self.data.lock().unwrap().calls.push(SectionCall {
            started,
            level: Some(level),
        });
        let section = self.inner.section(ctx, level, params)?;
        let section_wall_ms = Some(elapsed_ms(started));
        let mut data = self.data.lock().unwrap();
        let source = if data.schedule.contains(&level) {
            SectionSource::Base
        } else {
            SectionSource::Additional
        };
        data.sections.push(RecordedSection {
            level,
            section: section.clone(),
            source,
            section_wall_ms,
            kernel_level_ms: None,
            refined_domain: None,
        });
        Ok(section)
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        self.data.lock().unwrap().calls.push(SectionCall {
            started: Instant::now(),
            level: None,
        });
        let sections = self.inner.floor_sections(ctx, params, schedule)?;
        self.data
            .lock()
            .unwrap()
            .sections
            .extend(sections.iter().map(|(level, section)| RecordedSection {
                level: *level,
                section: section.clone(),
                source: SectionSource::Floor,
                section_wall_ms: None,
                kernel_level_ms: None,
                refined_domain: None,
            }));
        Ok(sections)
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.inner.refines_sloping_pockets()
    }

    fn uses_chart_lift(&self) -> bool {
        self.inner.uses_chart_lift()
    }

    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        self.inner.deep_cavity_depth(ctx, at, depth)
    }

    fn lift(&self, ctx: &PatternCtx<'_>, at: Point2, depth: f64) -> Result<ChartPoint, PlanError> {
        self.inner.lift(ctx, at, depth)
    }
}

struct CachedSections<'a>(&'a RecordedLevels);

impl LevelFamily for CachedSections<'_> {
    fn levels(
        &self,
        _ctx: &PatternCtx<'_>,
        _params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        Ok(self.0.schedule.clone())
    }

    fn section(
        &self,
        _ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        _params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        Ok(self
            .0
            .sections
            .iter()
            .find(|record| record.level == level && record.source != SectionSource::Floor)
            .expect("Refinement must request the same recorded sections")
            .section
            .clone())
    }
}

struct CaptureRefinedDomains<'a> {
    adaptive: &'a Adaptive<'a>,
    recording: &'a Recording<'a>,
    readback_time: OnceLock<Duration>,
}

impl Pattern for CaptureRefinedDomains<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let passes = self.adaptive.generate(ctx)?;
        if self.recording.refines_sloping_pockets() {
            let started = Instant::now();
            let mut data = self.recording.data.lock().unwrap();
            let cached = CachedSections(&data);
            let base: Vec<_> = data
                .schedule
                .iter()
                .map(|level| {
                    &data
                        .sections
                        .iter()
                        .find(|record| {
                            record.level == *level && record.source == SectionSource::Base
                        })
                        .expect("Adaptive must record each base section")
                        .section
                })
                .collect();
            let strategy = Adaptive {
                levels: &cached,
                ..*self.adaptive
            };
            let refined = refinement::levels(ctx, &strategy, &data.schedule, &base)?;
            for (level, section) in refined {
                for record in &mut data.sections {
                    if record.level == level && record.source == SectionSource::Additional {
                        record.refined_domain = Some(section.centre_domain.clone());
                    }
                }
            }
            self.readback_time.set(started.elapsed()).unwrap();
        }
        Ok(passes)
    }
}

// Adaptive queues traversal independently of requests for base sections.
// Supplemental floors are requested in one batch. Even on a single worker,
// timestamps between full-operation section requests do not isolate levels.
// Replay a single full chain with the same input and original section geometry.
struct OnlyLevel<'a> {
    inner: &'a dyn LevelFamily,
    record: &'a RecordedSection,
    schedule: &'a [RoughingLevel],
    recorded_sections: &'a [RecordedSection],
    started: OnceLock<Instant>,
}

impl LevelFamily for OnlyLevel<'_> {
    fn levels(
        &self,
        _ctx: &PatternCtx<'_>,
        _params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        if self.record.source == SectionSource::Additional {
            return Ok(self.schedule.to_vec());
        }
        let first = self.schedule[0];
        let mut schedule = vec![first];
        if self.record.source == SectionSource::Base && self.record.level != first {
            schedule.push(self.record.level);
        }
        Ok(schedule)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        if self.record.source != SectionSource::Floor && self.record.level == level {
            self.started.get_or_init(Instant::now);
            self.inner.section(ctx, level, params)
        } else if self.record.source == SectionSource::Additional {
            // Refinement needs unchanged neighbouring centre domains to
            // identify tapering cavities. Replay those cached domains and
            // suppress their traversal by clearing their removable regions.
            let mut section = self
                .recorded_sections
                .iter()
                .find(|record| record.level == level && record.source != SectionSource::Floor)
                .expect("Refinement must request the same neighbouring sections")
                .section
                .clone();
            section.removable = Region2::default();
            Ok(section)
        } else {
            // Preserve the global top used for entries while the empty
            // first section contributes no additional traversal or motion.
            Ok(AdaptiveSection {
                stock: Region2::default(),
                approach_stock: None,
                removable: Region2::default(),
                centre_domain: Region2::default(),
                edges: Vec::new(),
                protected: Region2::default(),
                wall_offset: Region2::default(),
            })
        }
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        _schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        match self.record.source {
            SectionSource::Base | SectionSource::Additional => Ok(Vec::new()),
            SectionSource::Floor => {
                self.started.get_or_init(Instant::now);
                self.inner.floor_sections(ctx, params, self.schedule)
            }
        }
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.record.source == SectionSource::Additional && self.inner.refines_sloping_pockets()
    }

    fn uses_chart_lift(&self) -> bool {
        self.inner.uses_chart_lift()
    }

    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        self.inner.deep_cavity_depth(ctx, at, depth)
    }

    fn lift(&self, ctx: &PatternCtx<'_>, at: Point2, depth: f64) -> Result<ChartPoint, PlanError> {
        self.inner.lift(ctx, at, depth)
    }
}

struct RecordedPlan {
    frame: Rigid<Chart, PartFrame>,
    started: Instant,
    ended: Instant,
    readback_time: Duration,
    params: RoughingParams,
    data: RecordedLevels,
}

struct RecordingPlanner(Arc<Mutex<Option<RecordedPlan>>>);

// Copy of roughing::Planner::plan with the default (unmodified) stock edges.
// Only instrumentation is added around the selected level family and chain.
impl NextPlanner for RecordingPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let started = Instant::now();
        let op = input.operation;
        let invalid = |message: String| input_error(op, message);
        let tool = input.tool.ok_or_else(|| {
            invalid(
                op.calculated
                    .as_ref()
                    .and_then(|cut| cut["notes"][0].as_str())
                    .unwrap_or("Select a roughing tool or resolve the operation's cutting data.")
                    .into(),
            )
        })?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The roughing tool has no catalog ID.".into()))?;
        let number = |key: &str| {
            parameter(op, key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
                .ok_or_else(|| invalid(format!("Roughing requires a finite {key}.")))
        };
        if let Some(bore) = min_bore_diameter(input.geometry)
            && let Some(diameter) = tool["diameter"].as_f64()
            && diameter + 2.0 * number("radial_allowance_mm")? >= bore
        {
            return Err(invalid(format!(
                "The selected tool cannot fit the picked Ø{bore} mm bore with the programmed radial allowance. Select a smaller tool or reduce the allowance."
            )));
        }
        let floor = number("floor_z_mm")?;
        let feed = number("feed_mm_min")?;
        let plunge = number("plunge_mm_min")?;
        let rpm = number("spindle_rpm")?;
        if feed <= 0.0 || plunge <= 0.0 || rpm <= 0.0 {
            return Err(invalid(
                "Roughing feeds and spindle speed must be positive.".into(),
            ));
        }
        let engagement_pct = operation_settings::engagement_percent(
            parameter(op, "max_engagement_pct").unwrap_or(&Value::Null),
        )
        .map_err(invalid)?;
        let cut_direction = match parameter(op, "cut_direction").and_then(Value::as_str) {
            Some("climb") => CutDirection::Climb,
            Some("conventional") => CutDirection::Conventional,
            _ => {
                return Err(invalid(
                    "Roughing cut direction must be climb or conventional.".into(),
                ));
            }
        };
        let params = RoughingParams {
            floor,
            stepdown: number("stepdown_mm")?,
            stepover: number("stepover_mm")?,
            radial_allowance: number("radial_allowance_mm")?,
            bottom_allowance: number("bottom_allowance_mm")?,
            // For a straight wall, radial width a is R * (1 - cos(theta)).
            // The catalog percentage is of diameter (2R).
            max_engagement: 2.0 * (engagement_pct / 100.0).sqrt().asin(),
            cut_direction,
        };
        let region: Option<Region2> = input
            .geometry
            .get("roughing_region")
            .map(|region| {
                serde_json::from_value(region.clone())
                    .map_err(|error| invalid(format!("Invalid roughing footprint: {error}")))
            })
            .transpose()?;
        if region.is_none()
            && (op.targets.as_ref().is_some_and(|targets| {
                !targets.faces.is_empty()
                    || !targets.edges.is_empty()
                    || !targets.features.is_empty()
                    || targets.filter.is_some()
            }) || op.overrides.contains_key(WORKBENCH_TARGETS))
        {
            return Err(invalid(
                "Selected roughing targets require a resolved floor footprint.".into(),
            ));
        }
        if op
            .overrides
            .get("containment")
            .is_some_and(|value| !value.is_null())
        {
            return Err(invalid(
                "Roughing containment requires selected pocket features or floor faces.".into(),
            ));
        }
        if region.is_some()
            && ["rotation", "origin_model"]
                .iter()
                .any(|key| input.operation_setup[*key] != input.resolved_setup[*key])
        {
            return Err(invalid(
                "Selected roughing floors require the setup work frame.".into(),
            ));
        }
        let strategy = spec(ROUGHING).and_then(|spec| {
            spec.settings
                .iter()
                .find(|setting| setting.native == "strategy")
        });
        let pocket = match strategy
            .and_then(|setting| {
                let value = parameter(op, setting.native).and_then(Value::as_str)?;
                setting.choices.iter().find(|choice| choice.value == value)
            })
            .map(|choice| choice.label)
        {
            Some("Adaptive" | "Automatic") => false,
            Some("Offset" | "Pocket") => true,
            _ => {
                return Err(invalid(
                    "Select adaptive roughing or pocket clearing.".into(),
                ));
            }
        };
        let approach_region = if !pocket
            && input.chain.stock.is_some()
            && input.geometry["generated_rest"] != true
            && input.geometry["roughing_bores"].is_null()
        {
            // With prior cuts, a selected floor can approach through its
            // open end. On the blank, keep the picked footprint so a narrow
            // pocket uses a ramp inside the material it needs to remove.
            region
                .clone()
                .map(|region| extend_open_mouth(region, input.operation_setup))
                .transpose()
                .map_err(|error| invalid(format!("Extending the open floor approach: {error}")))?
        } else {
            None
        };
        let clearing_region = approach_region.as_ref().or(region.as_ref());
        let resolved = input.frame.clone().map_err(invalid)?;
        let frame = resolved.frame;
        let chart = resolved.chart();
        let axis = resolved.policy();
        let part = input.part_mesh().map_err(invalid)?;
        let planar = PlanarLevels { part };
        let picked = bores::picked_levels(
            &planar,
            input.geometry,
            &params,
            crate::fixtures::lowest_side_depth(input.operation_setup),
        )
        .map_err(invalid)?;
        let reservations = if region.is_none() {
            bores::model_bores(input.part, frame.inverse())
        } else {
            Vec::new()
        };
        let floor_levels: Vec<PlanarFloor> =
            if region.is_none() && !pocket && op.orientation.is_none() {
                input
                    .geometry
                    .get("flat_floor_levels")
                    .map(|floors| serde_json::from_value(floors.clone()))
                    .transpose()
                    .map_err(|error| invalid(format!("Invalid roughing floor targets: {error}")))?
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
        let picked_floor = approach_region.as_ref().and(region.as_ref());
        let reserved = planar.with_features(&reservations, &floor_levels, picked_floor);
        let levels: &dyn LevelFamily = match &picked {
            Some(picked) => picked,
            None => &reserved,
        };
        let recording = Recording {
            inner: levels,
            data: Mutex::new(RecordedLevels::default()),
        };
        let levels = &recording;
        let adaptive = Adaptive {
            params,
            levels,
            feed_mm_min: feed,
            entry_feed_mm_min: plunge,
        };
        let pocket_pattern = Pocket {
            params,
            levels,
            feed_mm_min: feed,
            entry_feed_mm_min: plunge,
        };
        let capture = CaptureRefinedDomains {
            adaptive: &adaptive,
            recording: &recording,
            readback_time: OnceLock::new(),
        };
        let pattern: &dyn Pattern = if pocket { &pocket_pattern } else { &capture };
        let mut options = link_options();
        options.local_stock_clearance = region.is_some();
        if !floor_levels.is_empty() {
            // The prepared entries use the same incoming section as the
            // level kernel. Proving their links against that snapshot avoids
            // rebuilding stock after each batch of supplemental shelf cuts.
            options.stock_linking = StockLinking::Incoming;
        }
        if let Some(value) = parameter(op, "chip_clearance") {
            options.chip_clearance = value
                .as_bool()
                .ok_or_else(|| invalid("Roughing chip clearance must be true or false.".into()))?;
        }
        let op_input = OpInput {
            op: OpId(op.id.clone()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: clearing_region,
            pattern,
            policy: &axis,
            projection: Projection::CheckOnly,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            // The level family applies radial and axial allowances separately.
            // The shared isotropic clearance protects the as-designed part.
            allowance: 0.0,
            depth: floor,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: options.safe_distance + options.retract_distance,
            parameters: Default::default(),
        };
        let mut planned = chain(&op_input, options.clone())?;
        if planned.path.is_none() {
            return Err(invalid("Roughing did not produce a toolpath.".into()));
        }
        let ended = Instant::now();
        planned.spindle_rpm = Some(rpm);
        let mut data = std::mem::take(&mut *recording.data.lock().unwrap());
        let full_moves = chart_moves(planned.path.as_ref().unwrap(), frame);
        let mut timings = Vec::with_capacity(data.sections.len());
        for record in &data.sections {
            if !full_moves.iter().enumerate().any(|(i, motion)| {
                let at_depth = |p: &Point3| (record.level.depth - p.z).abs() <= DEPTH_MATCH_MM;
                match motion.kind {
                    MoveKind::Cut => motion.points.iter().all(at_depth),
                    MoveKind::Ramp => {
                        (record.source != SectionSource::Additional
                            || record.refined_domain.is_some())
                            && motion.points.last().is_some_and(at_depth)
                            && full_moves.get(i + 1).is_none_or(|next| {
                                !matches!(next.kind, MoveKind::Ramp | MoveKind::Plunge)
                            })
                    }
                    _ => false,
                }
            }) {
                timings.push(None);
                continue;
            }
            let floor = if record.source == SectionSource::Floor {
                std::slice::from_ref(
                    floor_levels
                        .iter()
                        .find(|floor| {
                            (floor.z + params.bottom_allowance - record.level.depth).abs() < 1e-8
                        })
                        .expect("Recorded supplemental floor must match the resolved operation"),
                )
            } else {
                &[]
            };
            let floor_family = planar.with_features(&reservations, floor, picked_floor);
            let only = OnlyLevel {
                inner: if floor.is_empty() {
                    recording.inner
                } else {
                    &floor_family
                },
                record,
                schedule: &data.schedule,
                recorded_sections: &data.sections,
                started: OnceLock::new(),
            };
            let pattern = Adaptive {
                params,
                levels: &only,
                feed_mm_min: feed,
                entry_feed_mm_min: plunge,
            };
            let isolated = OpInput {
                pattern: &pattern,
                ..op_input.clone()
            };
            timings.push(match chain(&isolated, options.clone()) {
                Ok(_) => only.started.get().copied().map(elapsed_ms),
                Err(error) => {
                    eprintln!(
                        "S5 isolated depth {:.3} ({:?}) could not be planned: {error}",
                        record.level.depth, record.source
                    );
                    None
                }
            });
        }
        for (record, timing) in data.sections.iter_mut().zip(timings) {
            record.kernel_level_ms = timing;
        }
        *self.0.lock().unwrap() = Some(RecordedPlan {
            frame,
            started,
            ended,
            readback_time: capture.readback_time.get().copied().unwrap_or_default(),
            params,
            data,
        });
        Ok(planned)
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    duration_ms(started, Instant::now())
}

fn duration_ms(started: Instant, ended: Instant) -> f64 {
    (ended - started).as_secs_f64() * 1_000.0
}

type Polylines = Vec<Vec<[f64; 2]>>;

fn polylines(region: &Region2) -> Polylines {
    // Region2 components already orient outer rings CCW and holes CW in chart XY.
    region
        .components()
        .iter()
        .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
        .map(|contour| {
            contour
                .flatten(CHORD_ERROR_MM)
                .unwrap()
                .points()
                .iter()
                .map(|p| p.to_array())
                .collect()
        })
        .collect()
}

fn edge_points(edge: &ClassifiedEdge2) -> Vec<[f64; 2]> {
    let span = edge.fraction.end - edge.fraction.start;
    let count = match edge.segment {
        Seg2::Line { .. } => 1,
        Seg2::Arc { from, center, .. } => {
            let radius = from.distance(center);
            let step = if CHORD_ERROR_MM >= radius {
                std::f64::consts::PI
            } else {
                4.0 * (CHORD_ERROR_MM / (2.0 * radius)).sqrt().asin()
            };
            (edge.segment.sweep().abs() * span / step).ceil().max(1.0) as usize
        }
    };
    (0..=count)
        .map(|i| {
            let fraction = if i == count {
                edge.fraction.end
            } else {
                edge.fraction.start + span * i as f64 / count as f64
            };
            edge.segment.point_at(fraction).to_array()
        })
        .collect()
}

fn section_json(record: &RecordedSection) -> Value {
    let section = &record.section;
    let domain = record.centre_domain();
    let edges: Vec<_> = section
        .edges
        .iter()
        .map(|edge| {
            let kind = match edge.kind {
                EdgeKind::Open => "Open",
                EdgeKind::Closed => "Closed",
                _ => panic!("Unrecognized stock edge kind {:?}", edge.kind),
            };
            json!({ "kind": kind, "points": edge_points(edge) })
        })
        .collect();
    json!({
        "orientation": ORIENTATION,
        "stock": section.stock,
        "stock_polylines": polylines(&section.stock),
        "approach_stock": section.approach_stock,
        "approach_stock_polylines": section.approach_stock.as_ref().map(polylines),
        "removable": section.removable,
        "removable_polylines": polylines(&section.removable),
        "centre_domain": domain,
        "centre_domain_polylines": polylines(domain),
        "local_refinement": record.refined_domain.is_some(),
        "protected": section.protected,
        "protected_polylines": polylines(&section.protected),
        "wall_offset": section.wall_offset,
        "wall_offset_polylines": polylines(&section.wall_offset),
        "edges": edges,
    })
}

struct ChartMove {
    span: usize,
    item: usize,
    points: Vec<Point3>,
    kind: MoveKind,
}

fn chart_moves(path: &Toolpath, frame: Rigid<Chart, PartFrame>) -> Vec<ChartMove> {
    let from_part = frame.inverse();
    path.spans
        .iter()
        .enumerate()
        .flat_map(|(span_index, span)| {
            let moves = match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                Span::Event(_) => &[],
                _ => panic!("Expected fixed-axis curves in the sample roughing path, got {span:?}"),
            };
            moves
                .iter()
                .enumerate()
                .map(move |(item, motion)| (span_index, item, motion))
        })
        .map(|(span, item, motion)| {
            let points: Vec<_> = motion
                .curve
                .flatten(CHORD_ERROR_MM)
                .into_iter()
                .map(|p| from_part.apply_point(PointIn::new(p)).into_inner())
                .collect();
            assert!(points.len() >= 2, "Cannot flatten {:?}", motion.curve);
            ChartMove {
                span,
                item,
                points,
                kind: motion.kind,
            }
        })
        .collect()
}

#[derive(Deserialize, Serialize)]
struct PathPoint<Kind = &'static str> {
    x: f64,
    y: f64,
    z_chart_depth: f64,
    kind: Kind,
}

impl PathPoint {
    fn new(p: Point3, kind: MoveKind) -> Self {
        let kind = match kind {
            MoveKind::Rapid => "Rapid",
            MoveKind::Lead => "Lead",
            MoveKind::Plunge => "Plunge",
            MoveKind::Ramp => "Ramp",
            MoveKind::Cut => "Cut",
            MoveKind::Link => "Link",
            MoveKind::Retract => "Retract",
        };
        Self {
            x: p.x,
            y: p.y,
            z_chart_depth: p.z,
            kind,
        }
    }
}

impl<Kind> PathPoint<Kind> {
    fn point(&self) -> Point3 {
        Point3::new(self.x, self.y, self.z_chart_depth)
    }
}

fn split_by_level(
    moves: &[ChartMove],
    sections: &[RecordedSection],
) -> (Vec<Vec<PathPoint>>, Vec<usize>) {
    let mut cut_levels = Vec::new();
    let mut destinations = Vec::with_capacity(moves.len());
    for motion in moves {
        let level = if motion.kind == MoveKind::Cut {
            let start = motion.points[0];
            let end = *motion.points.last().unwrap();
            let at_depth = |section: &RecordedSection| {
                (section.level.depth - end.z).abs() <= DEPTH_MATCH_MM
                    && (section.level.depth - start.z).abs() <= DEPTH_MATCH_MM
            };
            let (level, (outside, _)) = sections
                .iter()
                .enumerate()
                .filter(|(_, section)| at_depth(section))
                .map(|(index, section)| {
                    // Allow the declared chord deviation when a chord approaches
                    // a hole boundary. Sample chord middles as well as vertices.
                    let domain = section.centre_domain();
                    let middle = motion.points.windows(2).map(|p| p[0].midpoint(p[1]));
                    let outside = motion
                        .points
                        .iter()
                        .copied()
                        .chain(middle)
                        .filter(|p| {
                            domain.signed_clearance_within(p.truncate(), 2.0 * CHORD_ERROR_MM)
                                < -(CHORD_ERROR_MM + 1e-6)
                        })
                        .count();
                    (index, (outside, (section.level.depth - end.z).abs()))
                })
                .min_by(|a, b| a.1.0.cmp(&b.1.0).then_with(|| a.1.1.total_cmp(&b.1.1)))
                .unwrap_or_else(|| panic!("Cut at chart Z {} has no recorded section", end.z));
            assert_eq!(
                outside, 0,
                "Cut outside chart centre domain at depth {}: {start:?} to {end:?}",
                sections[level].level.depth,
            );
            if cut_levels.last() != Some(&level) {
                assert!(
                    cut_levels.last().is_none_or(|last| *last < level),
                    "Roughing returned to level {level} after {cut_levels:?}",
                );
                cut_levels.push(level);
            }
            Some(level)
        } else {
            None
        };
        destinations.push(level);
    }

    // A narrow pocket can be cleared by its ramp alone. Recognize a complete
    // ramp group ending in its legal floor before assigning the surrounding
    // positioning moves by the next cutting destination.
    let mut previous = 0;
    let mut index = 0;
    while index < moves.len() {
        if let Some(level) = destinations[index] {
            previous = level;
        }
        if moves[index].kind != MoveKind::Ramp {
            index += 1;
            continue;
        }
        let end = index
            + moves[index..]
                .iter()
                .take_while(|motion| matches!(motion.kind, MoveKind::Ramp | MoveKind::Plunge))
                .count();
        let tip = *moves[end - 1].points.last().unwrap();
        let next_cut = destinations[end..]
            .iter()
            .flatten()
            .next()
            .copied()
            .unwrap_or(sections.len());
        if let Some(level) = (previous..next_cut)
            .filter(|&level| {
                let section = &sections[level];
                (section.source != SectionSource::Additional || section.refined_domain.is_some())
                    && (section.level.depth - tip.z).abs() <= DEPTH_MATCH_MM
                    && section
                        .centre_domain()
                        .signed_clearance_within(tip.truncate(), 2.0 * CHORD_ERROR_MM)
                        >= -CHORD_ERROR_MM
            })
            .min_by(|&a, &b| {
                (sections[a].level.depth - tip.z)
                    .abs()
                    .total_cmp(&(sections[b].level.depth - tip.z).abs())
            })
        {
            destinations[end - 1] = Some(level);
            previous = level;
        }
        index = end;
    }

    // Entry/transition motion belongs to the destination level. Keep the
    // terminal exit/retract on the last level so no physical motion is lost.
    let mut destination = *destinations
        .iter()
        .rev()
        .flatten()
        .next()
        .expect("No cut or ramp moves in sample roughing");
    for level in destinations.iter_mut().rev() {
        if let Some(cut_level) = *level {
            destination = cut_level;
        } else {
            *level = Some(destination);
        }
    }
    let destinations: Vec<_> = destinations.into_iter().map(Option::unwrap).collect();
    let mut paths: Vec<Vec<PathPoint>> = (0..sections.len()).map(|_| Vec::new()).collect();
    for (motion, &destination) in moves.iter().zip(&destinations) {
        let path = &mut paths[destination];
        let start = motion.points[0];
        if let Some(last) = path.last() {
            assert!(
                last.point().distance(start) <= 1e-6,
                "Discontinuous roughing path: {:?} to {start:?}",
                last.point(),
            );
        } else {
            // The first point is an anchor. Subsequent kinds label the chord
            // arriving from the preceding point, including flattened arc chords.
            path.push(PathPoint::new(start, motion.kind));
        }
        path.extend(
            motion.points[1..]
                .iter()
                .map(|&point| PathPoint::new(point, motion.kind)),
        );
    }
    (paths, destinations)
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn workspace_relative(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        workspace().join(path)
    }
}

fn output_dir(sample: &str) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map_or_else(|| workspace().join("target"), workspace_relative);
    target.join("s5").join(sample)
}

fn write_json(path: &Path, value: &Value) {
    let mut file = fs::File::create(path).unwrap();
    serde_json::to_writer_pretty(&mut file, value).unwrap();
    std::io::Write::write_all(&mut file, b"\n").unwrap();
}

#[test]
#[ignore = "S5 spike dump"]
fn s5_section_dump() {
    run_sample(None);
}

#[test]
#[ignore = "S5 spike after-path camcheck"]
fn s5_after_camcheck() {
    let directory = std::env::var_os("S5_AFTER_DIR")
        .expect("Set S5_AFTER_DIR to the sample's after-path directory");
    run_sample(Some(workspace_relative(PathBuf::from(directory))));
}

fn run_sample(after_dir: Option<PathBuf>) {
    let executable = std::env::current_exe().unwrap();
    let profile = executable
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap();
    assert_eq!(
        profile, "release",
        "Run the S5 baseline with cargo test --release"
    );
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| dump_sample(profile, after_dir.as_deref()));
}

fn dump_sample(profile: &str, after_dir: Option<&Path>) {
    let sample = std::env::var("S5_SAMPLE").unwrap_or_else(|_| "bracket".into());
    let step: &[u8] = match sample.as_str() {
        "bracket" => include_bytes!("../../../../../../cam/samples/bracket.step"),
        "manifold" => include_bytes!("../../../../../../cam/samples/manifold.step"),
        "mold" => include_bytes!("../../../../../../cam/samples/mold.step"),
        _ => panic!("Unknown S5_SAMPLE {sample:?}. Use bracket, manifold, or mold."),
    };
    let part = analyse_step(step).unwrap();
    let (job, id) = sample_job(&sample, &part);
    let recording = Arc::new(Mutex::new(None));
    let mut registry = NextRegistry::default();
    registry.register(ROUGHING, RecordingPlanner(Arc::clone(&recording)));
    let planned = crate::Planner::default()
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let path = registry.plan_operation(&planned, &id).unwrap();
    // The recording copy of the roughing planner must reproduce the stock planner exactly.
    if after_dir.is_none() {
        let mut stock_registry = NextRegistry::default();
        stock_registry.register(ROUGHING, super::super::Planner::default());
        let (job, id) = sample_job(&sample, &part);
        let stock_planned = crate::Planner::default()
            .plan_preview_with_registry(&part, job, &stock_registry)
            .unwrap();
        let stock_path = stock_registry.plan_operation(&stock_planned, &id).unwrap();
        assert!(
            stock_path.spans == path.spans,
            "RecordingPlanner diverged from roughing::Planner",
        );
    }
    let RecordedPlan {
        frame,
        started,
        ended,
        readback_time,
        params,
        data,
    } = recording
        .lock()
        .unwrap()
        .take()
        .expect("Roughing was not recorded");
    let mut sections = data.sections;
    sections.sort_by(|a, b| {
        b.level
            .depth
            .total_cmp(&a.level.depth)
            .then(a.source.cmp(&b.source))
            .then_with(|| b.level.top.total_cmp(&a.level.top))
    });
    let moves = chart_moves(path, frame);
    let (paths, destinations) = split_by_level(&moves, &sections);
    // Refinement also calls section() to probe a midpoint. Keep those
    // timestamps in the call log and omit rows without a generated path.
    let mut level_of_section = vec![None; sections.len()];
    let sections: Vec<_> = sections
        .into_iter()
        .zip(paths)
        .enumerate()
        .filter(|(_, (record, path))| {
            record.source != SectionSource::Additional || !path.is_empty()
        })
        .enumerate()
        .map(|(level, (section, record))| {
            level_of_section[section] = Some(level);
            record
        })
        .collect();
    let before_sources: BTreeMap<_, _> = moves
        .iter()
        .zip(destinations)
        .map(|(motion, section)| {
            (
                (motion.span, motion.item),
                level_of_section[section].unwrap(),
            )
        })
        .collect();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let (replay, engagement, case, tool) =
        measure_camcheck(&part, &planned, operation, path, &params);
    let depths: Vec<_> = sections
        .iter()
        .map(|(section, _)| section.level.depth)
        .collect();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let before_entries = path
        .spans
        .iter()
        .enumerate()
        .flat_map(|(span, path)| match path {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .enumerate()
                .filter(|(_, m)| matches!(m.kind, MoveKind::Ramp | MoveKind::Plunge))
                .map(|(item, m)| ((span, item), EntryOrigin::new(m, Some((span, item)))))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    let mut baseline = camcheck_json(
        &replay,
        &engagement,
        &before_sources,
        &before_entries,
        frame,
        sections.len(),
        stock,
    );
    baseline["level_stock"] = json!(audit::levels(
        &replay,
        &case,
        &tool,
        stock,
        frame,
        &before_sources,
        &depths
    ));
    drop(replay);
    if let Some(directory) = after_dir {
        let after = replay_after(
            &part,
            &planned,
            operation,
            path,
            frame,
            &params,
            &sections,
            data.tool_radius,
            directory,
        );
        let output = std::env::var_os("S5_AFTER_CAMCHECK")
            .map(PathBuf::from)
            .map_or_else(|| directory.join("after-camcheck.json"), workspace_relative);
        let mut result = after;
        result["baseline_cycle_split"] = baseline["cycle_split"].clone();
        result["baseline_cutting_quality"] = baseline["cutting_quality"].clone();
        result["baseline_levels"] = baseline["levels"].clone();
        result["baseline_level_stock"] = baseline["level_stock"].clone();
        result["baseline_entry_violations"] = baseline["entry_violations"].clone();
        result["sample"] = json!(sample);
        let candidate_rapid_s = result["cycle_split"]["rapid_s"].as_f64().unwrap();
        let kernel_rapid_s = baseline["cycle_split"]["rapid_s"].as_f64().unwrap();
        let rapid_gate = candidate_rapid_s <= kernel_rapid_s + 1e-6;
        result["kernel_rapid_comparison"] = json!({
            "candidate_rapid_s": candidate_rapid_s,
            "kernel_rapid_s": kernel_rapid_s,
            "passed": rapid_gate,
        });
        // CycleSplit already allocates retracts to fed links or rapids
        // according to the posted command.
        let non_cutting_seconds = |cycle: &Value| {
            cycle["fed_links_s"].as_f64().unwrap() + cycle["rapid_s"].as_f64().unwrap()
        };
        let candidate_non_cutting_s = non_cutting_seconds(&result["cycle_split"]);
        let kernel_non_cutting_s = non_cutting_seconds(&baseline["cycle_split"]);
        let non_cutting_gate = candidate_non_cutting_s <= kernel_non_cutting_s + 1e-6;
        result["kernel_non_cutting_comparison"] = json!({
            "candidate_non_cutting_s": candidate_non_cutting_s,
            "kernel_non_cutting_s": kernel_non_cutting_s,
            "passed": non_cutting_gate,
        });
        write_json(&output, &result);
        eprintln!("S5 {sample} camcheck wrote {}", output.display());
        if result["swept_link_certificate_required"] == true {
            let mut failures = Vec::new();
            let quality = &result["cutting_quality"];
            if quality["engaged_link_mm"] != 0.0 || quality["engaged_link_moves"] != 0 {
                failures.push("posted fed-link stock contact".to_string());
            }
            if quality["wrong_direction_mm"] != 0.0 {
                failures.push("posted wrong-direction cutting".to_string());
            }
            if result["entry_violations"] != 0 {
                failures.push("posted entry violations".to_string());
            }
            if !non_cutting_gate {
                failures.push(format!(
                    "posted non-cutting time {candidate_non_cutting_s:.3} s exceeded kernel {kernel_non_cutting_s:.3} s"
                ));
            }
            for (level, (before, after)) in result["baseline_levels"]
                .as_array()
                .unwrap()
                .iter()
                .zip(result["levels"].as_array().unwrap())
                .enumerate()
            {
                if after["entry_count"].as_u64().unwrap() > before["entry_count"].as_u64().unwrap()
                    || after["entry_s"].as_f64().unwrap()
                        > before["entry_s"].as_f64().unwrap() + 1e-6
                {
                    failures.push(format!("L{level} exceeded kernel entry count or time"));
                }
                let after_entries = after["entries"].as_array().unwrap();
                for entry in before["entries"].as_array().unwrap() {
                    if entry["ramp_s"].as_f64().unwrap() > 0.0
                        && !after_entries.iter().any(|after| {
                            after["ramp_s"].as_f64().unwrap() > 0.0
                                && after["to_chart"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .zip(entry["to_chart"].as_array().unwrap())
                                    .all(|(a, b)| {
                                        (a.as_f64().unwrap() - b.as_f64().unwrap()).abs()
                                            <= DEPTH_MATCH_MM
                                    })
                        })
                    {
                        failures.push(format!(
                            "L{level} missing source ramp ending at {}",
                            entry["to_chart"]
                        ));
                    }
                }
                if after_entries
                    .iter()
                    .any(|entry| entry["stock_checked"] != true || entry["stock_collisions"] != 0)
                {
                    failures.push(format!(
                        "L{level} has an unchecked entry or posted entry stock collision"
                    ));
                }
            }
            for (level, (before, after)) in result["baseline_level_stock"]
                .as_array()
                .unwrap()
                .iter()
                .zip(result["level_stock"].as_array().unwrap())
                .enumerate()
            {
                if before["level_present"] == true && after["level_present"] != true {
                    failures.push(format!("L{level} missing from posted cutting and entries"));
                } else if before["floor_cut"] == true && after["floor_cut"] != true {
                    failures.push(format!("L{level} missing horizontal floor cutting"));
                }
                let collisions = after["rapid_collisions"].as_array().unwrap().len();
                if collisions > 0 {
                    failures.push(format!(
                        "L{level} has {collisions} posted rapid stock collisions"
                    ));
                }
                if result["omitted_cut_chords"][level].as_u64().unwrap_or(0) > 0 {
                    failures.push(format!(
                        "L{level} omitted {} planned cut chords",
                        result["omitted_cut_chords"][level]
                    ));
                }
                let missing_posted_cuts = result["cut_chord_coverage"][level]
                    ["reconstructed_cut_moves_without_posted_motion"]
                    .as_array()
                    .unwrap();
                if !missing_posted_cuts.is_empty() {
                    let chords: u64 = missing_posted_cuts
                        .iter()
                        .map(|range| {
                            range["last_chord"].as_u64().unwrap()
                                - range["first_chord"].as_u64().unwrap()
                                + 1
                        })
                        .sum();
                    failures.push(format!(
                        "L{level} omitted {chords} exported cut chords from posted motion"
                    ));
                }
                if result["omitted_entry_chords"][level].as_u64().unwrap_or(0) > 0 {
                    failures.push(format!(
                        "L{level} omitted {} planned entry chords",
                        result["omitted_entry_chords"][level]
                    ));
                }
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        }
        return;
    }

    let kernel_total_ms = (ended - started - readback_time).as_secs_f64() * 1_000.0;
    let kernel_threads = rayon::current_num_threads();
    let call_windows: Vec<_> = data
        .calls
        .iter()
        .enumerate()
        .map(|(i, call)| {
            let next = data.calls.get(i + 1).map_or(ended, |next| next.started);
            json!({
                "call": if call.level.is_some() { "section" } else { "floor_sections" },
                "depth": call.level.map(|level| level.depth),
                "start_ms": duration_ms(started, call.started),
                "until_next_call_ms": duration_ms(call.started, next),
            })
        })
        .collect();

    let output = output_dir(&sample);
    fs::create_dir_all(&output).unwrap();
    // Replace stale level files from an earlier dump with a longer schedule.
    for entry in fs::read_dir(&output).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let obsolete = name
            .to_str()
            .and_then(|name| name.strip_prefix("level-")?.strip_suffix(".json"))
            .and_then(|n| n.parse::<usize>().ok())
            .is_some_and(|n| n >= sections.len());
        if obsolete && entry.file_type().unwrap().is_file() {
            fs::remove_file(entry.path()).unwrap();
        }
    }

    let mut levels = Vec::new();
    for (index, (record, before_path)) in sections.iter().enumerate() {
        assert!(
            record.source != SectionSource::Additional || record.refined_domain.is_some(),
            "Generated refinement level must carry its local centre domain"
        );
        let file = format!("level-{index}.json");
        let chart_level = record.level;
        let kernel_level_scope = if record.source == SectionSource::Additional {
            "isolated operation from refinement section through linking with cached neighbouring geometry; inter-level transitions are excluded"
        } else {
            KERNEL_LEVEL_SCOPE
        };
        write_json(
            &output.join(&file),
            &json!({
                "schema_version": 1,
                "level": index,
                "top": chart_level.top,
                "depth": chart_level.depth,
                "tool_radius": data.tool_radius,
                "stepover": params.stepover,
                "max_engagement_rad": params.max_engagement,
                "plan_wall_ms": kernel_total_ms,
                "kernel_total_ms": kernel_total_ms,
                "kernel_level_ms": record.kernel_level_ms,
                "kernel_threads": kernel_threads,
                "kernel_profile": profile,
                "kernel_level_scope": kernel_level_scope,
                "section_source": record.source,
                "section_wall_ms": record.section_wall_ms,
                "section": section_json(record),
                "before_path": before_path,
            }),
        );
        levels.push(json!({
            "level": index,
            "file": file,
            "top": chart_level.top,
            "depth": chart_level.depth,
            "section_source": record.source,
            "section_wall_ms": record.section_wall_ms,
            "kernel_level_ms": record.kernel_level_ms,
            "kernel_level_scope": kernel_level_scope,
            "path_points": before_path.len(),
        }));
    }
    write_json(
        &output.join("summary.json"),
        &json!({
            "schema_version": 1,
            "sample": sample,
            "operation": id,
            "tool": path.tool.0,
            "tool_radius": data.tool_radius,
            "stepover": params.stepover,
            "max_engagement_rad": params.max_engagement,
            "plan_wall_ms": kernel_total_ms,
            "kernel_total_ms": kernel_total_ms,
            "kernel_threads": kernel_threads,
            "kernel_profile": profile,
            "kernel_level_scope": KERNEL_LEVEL_SCOPE,
            "kernel_section_call_windows": call_windows,
            "orientation": ORIENTATION,
            "chord_error_mm": CHORD_ERROR_MM,
            "coordinates": "right-handed chart millimetres, signed Z",
            "path_kind": "incoming chord; first point is an anchor",
            "chart_to_part": frame,
            "levels": levels,
        }),
    );
    eprintln!(
        "S5 {sample} dumped {} levels to {}",
        sections.len(),
        output.display()
    );

    write_json(&output.join("before-camcheck.json"), &baseline);
}

fn measure_camcheck(
    part: &Part,
    planned: &Planned,
    operation: &Operation,
    path: &Toolpath,
    params: &RoughingParams,
) -> (
    PostedReplay,
    oracles::Engagement,
    chipwise_camcheck::Case,
    chipwise_sim::tool::Tool,
) {
    let (case, posted) = post_sample(part, planned, operation, path).unwrap();
    let replay = posted.replay(&case, REPLAY_SPACING).unwrap();
    let tool = case.tools[0].simulator().unwrap();
    let engagement = oracles::engagement(
        &case,
        &tool,
        &replay.sweep.motion,
        &replay.physical_lines,
        planned.job.stock.bounds(part.bbox).unwrap(),
        params.max_engagement.to_degrees(),
        MaterialSide::for_milling(
            matches!(params.cut_direction, CutDirection::Climb),
            SpindleDirection::Cw,
        ),
    );
    (replay, engagement, case, tool)
}

#[derive(Clone, Copy)]
struct EntryOrigin {
    kind: &'static str,
    kernel: Option<(usize, usize)>,
    programmed_feed_mm_min: Option<f64>,
    helix_pitch_mm_per_turn: Option<f64>,
}

impl EntryOrigin {
    fn new(m: &Move, kernel: Option<(usize, usize)>) -> Self {
        let kind = match (m.kind, m.curve) {
            (MoveKind::Plunge, _) => "plunge",
            (MoveKind::Ramp, Curve3::Helix { .. }) => "helix",
            _ => "ramp",
        };
        let programmed_feed_mm_min = match m.feed {
            Feed::PerMinute(feed) => Some(feed),
            _ => None,
        };
        let helix_pitch_mm_per_turn = match m.curve {
            Curve3::Helix {
                from, to, normal, ..
            } => Some(
                (to - from).dot(normal.get()).abs() * std::f64::consts::TAU
                    / m.curve.sweep().unwrap(),
            ),
            _ => None,
        };
        Self {
            kind,
            kernel,
            programmed_feed_mm_min,
            helix_pitch_mm_per_turn,
        }
    }
}

#[derive(Serialize)]
struct EntryRun {
    from_chart: [f64; 3],
    to_chart: [f64; 3],
    types: std::collections::BTreeSet<&'static str>,
    native_kernel_moves: std::collections::BTreeSet<(usize, usize)>,
    first_nc_line: usize,
    last_nc_line: usize,
    stock_checked: bool,
    removed_mm3: f64,
    stock_collisions: usize,
    ramp_s: f64,
    plunge_s: f64,
    #[serde(flatten)]
    trace: entry_audit::EntryTrace,
}

fn camcheck_json(
    replay: &PostedReplay,
    engagement: &oracles::Engagement,
    sources: &BTreeMap<(usize, usize), usize>,
    entry_origins: &BTreeMap<(usize, usize), EntryOrigin>,
    frame: Rigid<Chart, PartFrame>,
    level_count: usize,
    stock: crate::Bounds,
) -> Value {
    let quality = &engagement.cutting_quality;
    let chart = |p| {
        frame
            .inverse()
            .apply_point(PointIn::new(p))
            .into_inner()
            .to_array()
    };
    let volume = replay.sweep.simulation.removed_volume_by_line();
    let blank_top = entry_audit::blank_top(stock, chart);
    let mut stock_collisions = BTreeMap::<usize, usize>::new();
    for finding in &replay.sweep.simulation.collisions {
        *stock_collisions.entry(finding.line).or_default() += 1;
    }
    let mut splits: Vec<_> = (0..level_count).map(|_| CycleSplit::default()).collect();
    let mut unassigned = CycleSplit::default();
    let mut entries: Vec<Vec<EntryRun>> = (0..level_count).map(|_| Vec::new()).collect();
    let mut previous_entry = None;
    let motion = &replay.sweep.motion;
    for (i, ((origin, timed), &rapid)) in motion
        .origins
        .iter()
        .zip(&motion.moves)
        .zip(&replay.commanded_rapid)
        .enumerate()
    {
        let duration = timed.t1 - timed.t0;
        let level = sources.get(&(origin.span, origin.item)).copied();
        let split = level.map_or(&mut unassigned, |level| &mut splits[level]);
        let entry_level =
            level.filter(|_| !rapid && matches!(origin.kind, MoveKind::Ramp | MoveKind::Plunge));
        if let Some(level) = entry_level {
            let runs = &mut entries[level];
            if previous_entry != entry_level {
                runs.push(EntryRun {
                    from_chart: chart(origin.from.tip),
                    to_chart: chart(origin.to.tip),
                    types: Default::default(),
                    native_kernel_moves: Default::default(),
                    first_nc_line: replay.physical_lines[i],
                    last_nc_line: replay.physical_lines[i],
                    stock_checked: true,
                    removed_mm3: 0.0,
                    stock_collisions: 0,
                    ramp_s: 0.0,
                    plunge_s: 0.0,
                    trace: entry_audit::EntryTrace::new(
                        replay,
                        sources,
                        &stock_collisions,
                        i,
                        level,
                        chart,
                    ),
                });
            }
            let run = runs.last_mut().unwrap();
            let from = chart(origin.from.tip);
            let to = chart(origin.to.tip);
            run.to_chart = to;
            run.last_nc_line = replay.physical_lines[i];
            run.stock_checked &= !timed.rapid;
            let removed = volume.get(&timed.line).copied().unwrap_or(0.0);
            run.removed_mm3 += removed;
            run.stock_collisions += stock_collisions.get(&timed.line).copied().unwrap_or(0);
            let source = entry_origins[&(origin.span, origin.item)];
            run.trace
                .observe(from, to, duration, removed > 0.0, blank_top, source);
            run.types.insert(source.kind);
            run.native_kernel_moves.extend(source.kernel);
            match origin.kind {
                MoveKind::Ramp => run.ramp_s += duration,
                MoveKind::Plunge => run.plunge_s += duration,
                _ => unreachable!(),
            }
        }
        previous_entry = entry_level;
        record_posted_time(split, origin.kind, rapid, duration);
    }
    let cycle = CycleSplit::measure(replay);
    assert!((splits.iter().map(|s| s.entry_s).sum::<f64>() - cycle.entry_s).abs() < 1e-6);
    let seconds = |s: &CycleSplit| s.cutting_s + s.entry_s + s.fed_links_s + s.rapid_s + s.other_s;
    assert!(
        (splits.iter().map(seconds).sum::<f64>() + seconds(&unassigned) + cycle.other_s
            - seconds(&cycle))
        .abs()
            < 1e-6
    );
    let levels: Vec<_> = splits
        .iter()
        .enumerate()
        .map(|(level, split)| {
            let runs = &entries[level];
            let run_seconds: f64 = runs.iter().map(|run| run.ramp_s + run.plunge_s).sum();
            assert!((run_seconds - split.entry_s).abs() < 1e-6);
            json!({"level": level, "entry_s": split.entry_s,
                "entry_count": runs.len(), "entries": runs,
                "total_s": seconds(split), "cycle_split": split})
        })
        .collect();
    json!({
        "cycle_split": cycle,
        "cutting_quality": quality,
        "direction_gate": quality.direction_gate(),
        "link_gate": quality.link_gate(),
        "entry_violations": engagement.entry_violations,
        "enclosed_ramps": engagement.enclosed_ramps,
        "levels": levels,
        "unassigned_cycle_split": unassigned,
    })
}

fn record_posted_time(split: &mut CycleSplit, kind: MoveKind, rapid: bool, seconds: f64) {
    if rapid {
        split.rapid_s += seconds;
    } else {
        match kind {
            MoveKind::Cut | MoveKind::Lead => split.cutting_s += seconds,
            MoveKind::Ramp | MoveKind::Plunge => split.entry_s += seconds,
            _ => split.fed_links_s += seconds,
        }
    }
}

#[derive(Deserialize)]
struct AfterFile {
    after_path: Vec<PathPoint<String>>,
    #[serde(default)]
    incoming: Option<AfterTransfer>,
    #[serde(default)]
    swept_link_certificate_required: bool,
    #[serde(default)]
    replay_source_entries: bool,
    #[serde(default)]
    link_tags: Vec<AfterLink>,
    #[serde(default)]
    pass_tags: Vec<AfterPass>,
    #[serde(default)]
    link_checks: Option<AfterLinkChecks>,
}

#[derive(Deserialize)]
struct AfterPass {
    first_chord: usize,
    last_chord: usize,
    family: String,
}

impl AfterFile {
    fn chord_families(&self) -> Vec<&str> {
        let mut tags: Vec<_> = self.pass_tags.iter().collect();
        // A lap tag may enclose tags for its constituent passes. Let the
        // narrower tag own shared chords in the timing attribution.
        tags.sort_by_key(|tag| std::cmp::Reverse(tag.last_chord.saturating_sub(tag.first_chord)));
        let mut families = vec![None; self.after_path.len()];
        for tag in tags {
            if let Some(chords) = families.get_mut(tag.first_chord..=tag.last_chord) {
                chords.fill(Some(tag.family.as_str()));
            }
        }
        let mut next = "after_passes";
        let mut by_chord = Vec::with_capacity(families.len());
        for family in families.into_iter().rev() {
            next = family.unwrap_or(next);
            by_chord.push(next);
        }
        by_chord.reverse();
        by_chord
    }
}

#[derive(Deserialize)]
struct AfterTransfer {
    departure_chord: usize,
    landing_chord: usize,
    path: Vec<PathPoint<String>>,
}

#[derive(Deserialize)]
struct AfterLinkChecks {
    omitted_cut_chords: usize,
    #[serde(default)]
    omitted_entry_chords: usize,
    #[serde(default)]
    omitted_chords: Vec<Value>,
    #[serde(default)]
    shortened_slot_entries: Vec<[PathPoint<String>; 2]>,
}

#[derive(Deserialize)]
struct AfterLink {
    first_chord: usize,
    last_chord: usize,
    kind: String,
    #[serde(default)]
    certificate: Option<Value>,
}

fn replay_after(
    part: &Part,
    planned: &Planned,
    operation: &Operation,
    before: &Toolpath,
    frame: Rigid<Chart, PartFrame>,
    params: &RoughingParams,
    sections: &[(RecordedSection, Vec<PathPoint>)],
    tool_radius: f64,
    directory: &Path,
) -> Value {
    assert!(matches!(params.cut_direction, CutDirection::Climb));
    let paths: Vec<AfterFile> = (0..sections.len())
        .map(|level| {
            let file = directory.join(format!("level-{level}-after.json"));
            let bytes =
                fs::read(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|error| panic!("{}: {error}", file.display()))
        })
        .collect();
    assert!(
        !directory
            .join(format!("level-{}-after.json", sections.len()))
            .exists(),
        "After path has more levels than the sample"
    );
    // Archived level fragments lack a certified inter-level transfer.
    // Their legacy comparison uses the highest recorded source clearance.
    let safe_z = sections
        .iter()
        .flat_map(|(record, path)| {
            std::iter::once(record.level.top).chain(path.iter().map(|point| point.z_chart_depth))
        })
        .fold(f64::NEG_INFINITY, f64::max);
    let feed = Feed::PerMinute(super::parameter(operation, "feed_mm_min").unwrap());
    let entry = Feed::PerMinute(super::parameter(operation, "plunge_mm_min").unwrap());
    let continuity = ValidateOptions::default().continuity;
    let source_entries: Vec<_> = chart_moves(before, frame)
        .into_iter()
        .filter(|m| matches!(m.kind, MoveKind::Ramp | MoveKind::Plunge))
        .map(|m| {
            let Span::ConstantAxis { moves, .. } = &before.spans[m.span] else {
                unreachable!()
            };
            let original = &moves[m.item];
            (m, original)
        })
        .collect();
    let mut moves = Vec::new();
    let mut sources = BTreeMap::new();
    let mut previous: Option<Point3> = None;
    let mut chords = BTreeMap::new();
    let mut link_sources = BTreeMap::new();
    let mut entry_origins = BTreeMap::new();
    let mut native_entries = 0;
    let mut merged_chords = 0;
    let mut cut_coverage = coverage::CutCoverage::new(sections.len(), frame);
    let mut stitch_chords = 0;
    let mut stitch_mm = 0.0;
    let mut certified_stitch_chords = 0;
    let mut certified_stitch_mm = 0.0;
    let movement = |from: Point3, to: Point3, kind| {
        let point = |p| frame.apply_point(PointIn::new(p)).into_inner();
        Move {
            curve: Curve3::line(point(from), point(to)).unwrap(),
            kind,
            feed: match kind {
                MoveKind::Rapid | MoveKind::Retract => Feed::Rapid,
                MoveKind::Plunge | MoveKind::Ramp => entry,
                _ => feed,
            },
            tag: MoveTag::default(),
        }
    };
    for (level, (file, (section, _))) in paths.iter().zip(sections).enumerate() {
        if let Some(checks) = &file.link_checks {
            for [start, landing] in &checks.shortened_slot_entries {
                assert!(
                    entry_audit::has_linear_slot(&source_entries, start.point(), landing.point()),
                    "L{level} shortened slot entry does not match the native straight-line turns: {:?} to {:?}",
                    start.point(),
                    landing.point(),
                );
            }
        }
        let Some(anchor) = file.after_path.first().map(PathPoint::point) else {
            continue;
        };
        let mut index = 0;
        if let Some(incoming) = &file.incoming {
            assert!(file.swept_link_certificate_required);
            assert!(incoming.landing_chord <= 1);
            index = incoming.landing_chord;
            if index == 1 {
                let landing = &file.after_path[index];
                let dest = landing.point();
                assert!(matches!(landing.kind.as_str(), "Rapid" | "Link"));
                assert!(anchor.truncate() == dest.truncate() && anchor.z > dest.z);
            }
            assert_eq!(previous, incoming.path.first().map(PathPoint::point));
            assert_eq!(
                incoming.path.last().map(PathPoint::point),
                Some(file.after_path[index].point()),
            );
            for pair in incoming.path.windows(2) {
                let (from, to) = (pair[0].point(), pair[1].point());
                let kind = match pair[1].kind.as_str() {
                    "Rapid" => MoveKind::Rapid,
                    "Retract" => MoveKind::Retract,
                    "Link" => MoveKind::Link,
                    _ => panic!("certified transfer contains a cut or entry"),
                };
                sources.insert((0, moves.len()), level);
                chords.insert((0, moves.len()), (level, incoming.landing_chord));
                moves.push(movement(from, to, kind));
                certified_stitch_chords += 1;
                certified_stitch_mm += from.distance(to);
            }
        } else if let Some(last) = previous {
            let transit_z = safe_z.max(last.z).max(anchor.z);
            let lifted_z = |z: f64| {
                if transit_z - z <= continuity {
                    z
                } else {
                    transit_z
                }
            };
            let points = [
                last,
                Point3::new(last.x, last.y, lifted_z(last.z)),
                Point3::new(anchor.x, anchor.y, lifted_z(anchor.z)),
                anchor,
            ];
            for pair in points
                .windows(2)
                .filter(|pair| pair[0].distance(pair[1]) > continuity)
            {
                sources.insert((0, moves.len()), level);
                moves.push(movement(pair[0], pair[1], MoveKind::Rapid));
                stitch_chords += 1;
                stitch_mm += pair[0].distance(pair[1]);
            }
        }
        let last = file.after_path.len() - 1;
        let end = paths[level + 1..]
            .iter()
            .find(|next| !next.after_path.is_empty())
            .and_then(|next| next.incoming.as_ref())
            .map_or(last, |link| link.departure_chord);
        if end != last {
            assert_eq!(end + 1, last);
            let before = file.after_path[end].point();
            let park = &file.after_path[last];
            assert_eq!(park.kind, "Retract");
            assert!(park.point().truncate() == before.truncate() && park.point().z > before.z);
        }
        let mut tags = file.link_tags.iter().peekable();
        while index < end {
            let pair = &file.after_path[index..=index + 1];
            index += 1;
            let (from, mut to) = (pair[0].point(), pair[1].point());
            if from == to {
                if matches!(pair[1].kind.as_str(), "Cut" | "WallContour") {
                    cut_coverage.record_zero_length(level);
                }
                continue;
            }
            let kind = match pair[1].kind.as_str() {
                "Rapid" => MoveKind::Rapid,
                "Lead" => MoveKind::Lead,
                "Plunge" => MoveKind::Plunge,
                "Ramp" => MoveKind::Ramp,
                "Cut" | "WallContour" => MoveKind::Cut,
                "Link" => MoveKind::Link,
                "Retract" => MoveKind::Retract,
                kind => panic!("Unknown S5 move kind {kind:?}"),
            };
            if kind == MoveKind::Cut {
                assert!(
                    [from, to]
                        .iter()
                        .all(|point| (point.z - section.level.depth).abs() <= DEPTH_MATCH_MM),
                    "L{level} cut is outside the recorded floor at {}: {from:?} to {to:?}",
                    section.level.depth,
                );
            }
            let first_chord = index;
            while tags.peek().is_some_and(|tag| tag.last_chord < index) {
                tags.next();
            }
            if file.replay_source_entries
                && kind == MoveKind::Cut
                && tags.peek().is_none_or(|tag| tag.first_chord > index)
            {
                let run = (to - from).normalize();
                let mut extent = from.distance(to);
                while let Some(next) = file
                    .after_path
                    .get(index + 1)
                    .filter(|next| next.kind == pair[1].kind)
                {
                    let delta = next.point() - from;
                    let along = delta.dot(run);
                    if along <= extent
                        || (delta - run * along).length() > 1e-8
                        || tags.peek().is_some_and(|tag| tag.first_chord <= index + 1)
                    {
                        break;
                    }
                    to = next.point();
                    extent = along;
                    index += 1;
                    merged_chords += 1;
                }
            }
            let item = moves.len();
            sources.insert((0, item), level);
            chords.insert((0, item), (level, first_chord));
            if let Some(tag) = tags.peek().filter(|tag| tag.first_chord <= index) {
                link_sources.insert((0, item), (level, tag.first_chord, tag.kind.as_str()));
            }
            let source =
                (file.replay_source_entries && matches!(kind, MoveKind::Ramp | MoveKind::Plunge))
                    .then(|| {
                        source_entries.iter().find(|(source, _)| {
                            source.kind == kind
                                && from.distance(source.points[0]) < 1e-7
                                && file
                                    .after_path
                                    .get(index..index + source.points.len() - 1)
                                    .is_some_and(|chords| {
                                        chords.iter().zip(&source.points[1..]).all(
                                            |(chord, point)| {
                                                chord.kind == pair[1].kind
                                                    && chord.point().distance(*point) < 1e-7
                                            },
                                        )
                                    })
                        })
                    })
                    .flatten();
            if let Some((source, original)) = source {
                if file.swept_link_certificate_required
                    && kind == MoveKind::Ramp
                    && !matches!(original.curve, Curve3::Line { .. })
                {
                    // The spike's exact tangent arrival applies to the long
                    // straight legs of source racetracks only.
                    assert!(
                        source.points.windows(2).all(|p| {
                            p[0].z != p[1].z || p[0].distance(p[1]) < 0.5 * tool_radius
                        }),
                        "native curved entry contains a chord reserved for straight racetracks"
                    );
                }
                entry_origins.insert(
                    (0, item),
                    EntryOrigin::new(original, Some((source.span, source.item))),
                );
                moves.push((*original).clone());
                native_entries += 1;
                index += source.points.len() - 2;
            } else {
                let m = movement(from, to, kind);
                if kind == MoveKind::Cut {
                    cut_coverage.record_move(level, item, first_chord..=index, [from, to], &m);
                }
                if matches!(kind, MoveKind::Ramp | MoveKind::Plunge) {
                    entry_origins.insert((0, item), EntryOrigin::new(&m, None));
                }
                moves.push(m);
            }
        }
        previous = Some(file.after_path[end].point());
    }
    let after = Toolpath {
        spans: vec![Span::ConstantAxis {
            axis: frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner(),
            moves,
        }],
        ..before.clone()
    };
    let (replay, engagement, case, tool) =
        measure_camcheck(part, planned, operation, &after, params);
    let quality = &engagement.cutting_quality;
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let contacts = contact::check(&replay, &case, &tool, stock, frame, &chords);
    assert!(
        (contacts.iter().map(|c| c.engaged_link_mm).sum::<f64>() - quality.engaged_link_mm).abs()
            < 1e-7
    );
    assert!(
        (contacts.iter().map(|c| c.wrong_direction_mm).sum::<f64>() - quality.wrong_direction_mm)
            .abs()
            < 1e-7
    );
    assert_eq!(
        contacts.iter().map(|c| c.engaged_link_moves).sum::<usize>(),
        quality.engaged_link_moves
    );
    assert_eq!(
        contacts
            .iter()
            .map(|c| c.wrong_direction_moves)
            .sum::<usize>(),
        quality.wrong_direction_moves
    );
    let mut result = camcheck_json(
        &replay,
        &engagement,
        &sources,
        &entry_origins,
        frame,
        sections.len(),
        stock,
    );
    let depths: Vec<_> = sections
        .iter()
        .map(|(section, _)| section.level.depth)
        .collect();
    result["level_stock"] = json!(audit::levels(
        &replay, &case, &tool, stock, frame, &sources, &depths
    ));
    result["omitted_cut_chords"] = json!(
        paths
            .iter()
            .map(|path| path
                .link_checks
                .as_ref()
                .map(|checks| checks.omitted_cut_chords))
            .collect::<Vec<_>>()
    );
    result["omitted_entry_chords"] = json!(
        paths
            .iter()
            .map(|path| path
                .link_checks
                .as_ref()
                .map(|checks| checks.omitted_entry_chords))
            .collect::<Vec<_>>()
    );
    result["omitted_cut_witnesses"] = json!(
        paths
            .iter()
            .map(|path| path
                .link_checks
                .as_ref()
                .map(|checks| &checks.omitted_chords))
            .collect::<Vec<_>>()
    );
    result["cut_chord_coverage"] = json!(cut_coverage.finish(&replay));
    let require_certificate = paths
        .iter()
        .any(|file| file.swept_link_certificate_required);
    if require_certificate {
        assert!(
            paths
                .iter()
                .all(|file| file.swept_link_certificate_required)
        );
        for (level, file) in paths.iter().enumerate() {
            for (i, point) in file.after_path.iter().enumerate().skip(1) {
                if point.kind == "Link" && point.point() != file.after_path[i - 1].point() {
                    assert!(
                        file.link_tags.iter().any(|tag| tag.certificate.is_some()
                            && (tag.first_chord..=tag.last_chord).contains(&i)),
                        "L{level} chord {i} emitted a link without its swept-stock certificate"
                    );
                }
            }
        }
    }
    result["swept_link_certificate_required"] = json!(require_certificate);
    result["chord_contacts"] = json!(contacts);
    let mut link_seconds = BTreeMap::new();
    let chord_families: Vec<_> = paths.iter().map(AfterFile::chord_families).collect();
    let mut family_times: Vec<BTreeMap<&str, CycleSplit>> =
        (0..paths.len()).map(|_| BTreeMap::new()).collect();
    for ((origin, timed), &rapid) in replay
        .sweep
        .motion
        .origins
        .iter()
        .zip(&replay.sweep.motion.moves)
        .zip(&replay.commanded_rapid)
    {
        let key = (origin.span, origin.item);
        let seconds = timed.t1 - timed.t0;
        if let Some(&link) = link_sources.get(&key) {
            *link_seconds.entry(link).or_insert(0.0) += seconds;
        }
        if let Some(&level) = sources.get(&key) {
            // Charge each posted block to its first source chord's pass, or
            // the next pass for approach motion between passes.
            let family = chords
                .get(&key)
                .and_then(|&(_, chord)| chord_families[level].get(chord).copied())
                .unwrap_or("transfer");
            let split = family_times[level].entry(family).or_default();
            record_posted_time(split, origin.kind, rapid, seconds);
        }
    }
    result["family_times"] = json!(family_times);
    result["link_times"] = json!(
        link_seconds
            .into_iter()
            .map(|((level, chord, kind), time_s)| json!({
                "level": level, "first_chord": chord, "kind": kind, "time_s": time_s,
            }))
            .collect::<Vec<_>>()
    );
    let location_in_chart = |location: &Location| {
        let level = location
            .span
            .zip(location.item)
            .and_then(|key| sources.get(&key));
        let point_mm = location.point_mm.map(|point| {
            frame
                .inverse()
                .apply_point(PointIn::new(point))
                .into_inner()
        });
        json!({ "level": level, "point_mm": point_mm })
    };
    result["first_wrong_direction_chart"] = json!(
        quality
            .wrong_direction_location
            .as_ref()
            .map(location_in_chart)
    );
    result["first_engaged_link_chart"] = json!(
        quality
            .engaged_link_location
            .as_ref()
            .map(location_in_chart)
    );
    result["chart_to_part"] = json!(frame);
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let chart = |point| {
        frame
            .inverse()
            .apply_point(PointIn::new(Point3::from_array(point)))
            .into_inner()
    };
    let a = chart(stock.min);
    let b = chart(stock.max);
    result["planner_model"] = json!({
        "cut_feed_mm_min": super::parameter(operation, "feed_mm_min").unwrap(),
        "entry_feed_mm_min": super::parameter(operation, "plunge_mm_min").unwrap(),
        "flute_length_mm": tool.flute_length.min(tool.stickout),
        "blank_min": a.min(b).to_array(),
        "blank_max": a.max(b).to_array(),
    });
    result["posted_representation"] = json!({
        "native_source_entry_blocks": native_entries,
        "merged_collinear_cut_chords": merged_chords,
    });
    result["inter_level_replay_rapids"] = json!({
        "chords": stitch_chords,
        "distance_mm": stitch_mm,
        "source_clearance_chart_z": safe_z,
    });
    result["inter_level_certified"] = json!({
        "chords": certified_stitch_chords,
        "distance_mm": certified_stitch_mm,
    });
    result
}
