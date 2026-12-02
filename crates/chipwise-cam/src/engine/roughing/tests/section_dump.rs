//! S5 baseline snapshot of the production roughing kernel's inputs and path.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use chipwise_geom::{
    Chart, ChartPoint, Part as PartFrame, Point2, Point3, PointIn, Rigid,
    plane2d::{ClassifiedEdge2, EdgeKind, Seg2},
};
use chipwise_toolpath::{MoveKind, Span};
use serde::Serialize;

use crate::engine::input_error;

use super::super::*;
use super::{
    AdaptiveSection, CycleSplit, MaterialSide, NextRegistry, PatternCtx, PlanError, REPLAY_SPACING,
    RoughingLevel, SpindleDirection, Toolpath, analyse_step, json, oracles, post_sample,
    sample_job,
};

const CHORD_ERROR_MM: f64 = 0.01;
const DEPTH_MATCH_MM: f64 = 1e-3;
const ORIENTATION: &str = "ccw_outer_cw_holes";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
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
}

#[derive(Default)]
struct RecordedLevels {
    schedule: Vec<RoughingLevel>,
    sections: Vec<RecordedSection>,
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
        });
        Ok(section)
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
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

struct RecordedPlan {
    frame: Rigid<Chart, PartFrame>,
    plan_wall_ms: f64,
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
        let pocket = match parameter(op, "strategy").and_then(Value::as_str) {
            Some("adaptive" | "automatic") => false,
            Some("offset" | "pocket") => true,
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
        let pattern: &dyn Pattern = if pocket { &pocket_pattern } else { &adaptive };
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
        let mut planned = chain(
            &OpInput {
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
            },
            options,
        )?;
        if planned.path.is_none() {
            return Err(invalid("Roughing did not produce a toolpath.".into()));
        }
        planned.spindle_rpm = Some(rpm);
        let plan_wall_ms = elapsed_ms(started);
        let data = recording.data.into_inner().unwrap();
        *self.0.lock().unwrap() = Some(RecordedPlan {
            frame,
            plan_wall_ms,
            params,
            data,
        });
        Ok(planned)
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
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

fn section_json(section: &AdaptiveSection) -> Value {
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
        "centre_domain": section.centre_domain,
        "centre_domain_polylines": polylines(&section.centre_domain),
        "protected": section.protected,
        "protected_polylines": polylines(&section.protected),
        "wall_offset": section.wall_offset,
        "wall_offset_polylines": polylines(&section.wall_offset),
        "edges": edges,
    })
}

struct ChartMove {
    points: Vec<Point3>,
    kind: MoveKind,
}

fn chart_moves(path: &Toolpath, frame: Rigid<Chart, PartFrame>) -> Vec<ChartMove> {
    let from_part = frame.inverse();
    path.spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            Span::Event(_) => &[],
            _ => panic!("Expected fixed-axis curves in the Bracket roughing path, got {span:?}"),
        })
        .map(|motion| {
            let points: Vec<_> = motion
                .curve
                .flatten(CHORD_ERROR_MM)
                .into_iter()
                .map(|p| from_part.apply_point(PointIn::new(p)).into_inner())
                .collect();
            assert!(points.len() >= 2, "Cannot flatten {:?}", motion.curve);
            ChartMove {
                points,
                kind: motion.kind,
            }
        })
        .collect()
}

#[derive(Serialize)]
struct PathPoint {
    x: f64,
    y: f64,
    z_chart_depth: f64,
    kind: &'static str,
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

    fn point(&self) -> Point3 {
        Point3::new(self.x, self.y, self.z_chart_depth)
    }
}

fn split_by_level(moves: &[ChartMove], sections: &[RecordedSection]) -> Vec<Vec<PathPoint>> {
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
                    let domain = &section.section.centre_domain;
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

    // Entry/transition motion belongs to the destination level. Keep the
    // terminal exit/retract on the last level so no physical motion is lost.
    let mut destination = *cut_levels.last().expect("No Cut moves in Bracket roughing");
    for level in destinations.iter_mut().rev() {
        if let Some(cut_level) = *level {
            destination = cut_level;
        } else {
            *level = Some(destination);
        }
    }
    let mut paths: Vec<Vec<PathPoint>> = (0..sections.len()).map(|_| Vec::new()).collect();
    for (motion, destination) in moves.iter().zip(destinations) {
        let path = &mut paths[destination.unwrap()];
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
    paths
}

fn output_dir() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map_or_else(
            || workspace.join("target"),
            |path| {
                if path.is_absolute() {
                    path
                } else {
                    workspace.join(path)
                }
            },
        );
    target.join("s5/bracket")
}

fn write_json(path: &Path, value: &Value) {
    let mut file = fs::File::create(path).unwrap();
    serde_json::to_writer_pretty(&mut file, value).unwrap();
    std::io::Write::write_all(&mut file, b"\n").unwrap();
}

#[test]
#[ignore = "S5 spike dump"]
fn s5_bracket_section_dump() {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(dump_bracket);
}

fn dump_bracket() {
    let part = analyse_step(include_bytes!("../../../../../../cam/samples/bracket.step")).unwrap();
    let (job, id) = sample_job("bracket", &part);
    let recording = Arc::new(Mutex::new(None));
    let mut registry = NextRegistry::default();
    registry.register("roughing", RecordingPlanner(Arc::clone(&recording)));
    let planned = crate::Planner::default()
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let path = registry.plan_operation(&planned, &id).unwrap();
    // The recording copy of the roughing planner must reproduce the stock planner exactly.
    {
        let mut stock_registry = NextRegistry::default();
        stock_registry.register("roughing", super::super::Planner::default());
        let (job, id) = sample_job("bracket", &part);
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
        plan_wall_ms,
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
    let paths = split_by_level(&moves, &sections);

    let output = output_dir();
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
    for (index, (record, before_path)) in sections.iter().zip(&paths).enumerate() {
        let file = format!("level-{index}.json");
        let chart_level = record.level;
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
                "plan_wall_ms": plan_wall_ms,
                "section_source": record.source,
                "section_wall_ms": record.section_wall_ms,
                "section": section_json(&record.section),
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
            "path_points": before_path.len(),
        }));
    }
    write_json(
        &output.join("summary.json"),
        &json!({
            "schema_version": 1,
            "sample": "bracket",
            "operation": id,
            "tool": path.tool.0,
            "tool_radius": data.tool_radius,
            "stepover": params.stepover,
            "max_engagement_rad": params.max_engagement,
            "plan_wall_ms": plan_wall_ms,
            "orientation": ORIENTATION,
            "chord_error_mm": CHORD_ERROR_MM,
            "coordinates": "right-handed chart millimetres, signed Z",
            "path_kind": "incoming chord; first point is an anchor",
            "levels": levels,
        }),
    );
    eprintln!(
        "S5 Bracket dumped {} levels to {}",
        sections.len(),
        output.display()
    );

    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let (case, posted) = post_sample(&part, &planned, operation, path).unwrap();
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
    write_json(
        &output.join("before-camcheck.json"),
        &json!({
            "cycle_split": CycleSplit::measure(&replay),
            "cutting_quality": engagement.cutting_quality,
        }),
    );
}
