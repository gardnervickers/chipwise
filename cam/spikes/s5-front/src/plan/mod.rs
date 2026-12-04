//! Deterministic front following for independently dumped planar sections.
pub(crate) mod bite_api;
#[path = "bite/mask.rs"]
mod bite_mask;
#[path = "bite/reach.rs"]
mod bite_reach;
#[path = "bite/routes.rs"]
mod bite_routes;
#[path = "bite/shape.rs"]
mod bite_shape;
#[path = "bite/step.rs"]
mod bite_step;
mod chart;
mod continuous_cut;
mod contour;
mod entry;
mod exact_fit;
mod fallback;
mod field;
mod front;
mod fronts_pde;
mod geometry;
mod link;
mod material;
mod motion;
mod order;
pub(super) mod orientation_trace;
mod pocket;
mod profile;
mod ring;
mod ring_roles;
mod round_refinement;
mod solved_front;
#[cfg(test)]
mod tests;
mod wall_distance;
mod wavefront;

use std::{borrow::Cow, collections::HashMap, rc::Rc, time::Instant};

use serde::Serialize;

use crate::{
    eval::{EngagementAngles, engagement_angles, path_seconds},
    section::{
        LeadTag, Level, MoveKind, PassFamily, PassTag, Path, PathException, PathPoint, Point,
    },
};

use chart::Chart;
use contour::Contour;
use field::Field;
use geometry::{add, distance, segment_distance, sub, unit};
use material::Material;
use profile::{Profile, Stage, Work};

pub(super) const LINK_MARGIN: f64 = 0.05;
const MAX_PASSES: usize = 120;
const MAX_VERTICES: usize = 3200;
const MAX_STARTS: usize = 80;
const EPS: f64 = 1e-8;

#[derive(Default, Serialize)]
pub(crate) struct Planned {
    pub(super) after_path: Path,
    #[serde(skip)]
    pub(super) link_margin_mm: f64,
    pass_tags: Vec<PassTag>,
    pub(super) lead_tags: Vec<LeadTag>,
    path_exceptions: Vec<PathException>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inline_transfers: Vec<wavefront::inline_departure::Receipt>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bite_receipts: Vec<wavefront::bites::Receipt>,
    fallbacks: Vec<Notice>,
    gaps: Vec<Gap>,
    finish_stretches: Vec<Finish>,
    finish_stretch_mm: f64,
    spiral_revolutions: usize,
    reused_entry_chords: usize,
    #[serde(flatten)]
    ring_stats: RingStats,
    plan_wall_ms: f64,
    plan_threads: usize,
    plan_profile: &'static str,
    stage_ms: profile::StageMs,
    counters: profile::Counters,
    pocket_checks: Vec<TipCheck>,
    wall_regions: Vec<WallStats>,
    region_methods: Vec<RegionMethod>,
    solved_attempts: Vec<solved_front::SolvedAttempt>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    leftover_regions: Vec<solved_front::LeftoverRegion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wavefront: Option<wavefront::Stats>,
}

#[derive(Serialize)]
struct RegionMethod {
    region: usize,
    method: &'static str,
    first_vertex: Point,
}

#[derive(Clone, Default, Serialize)]
struct RingStats {
    open_strip_passes: usize,
    open_strip_down_returns: usize,
    notch_cleanup_passes: usize,
}

#[derive(Clone, Serialize)]
struct WallStats {
    region: usize,
    open: bool,
    width_mm: f64,
    stepover_mm: f64,
    rungs: usize,
}

#[derive(Clone, Serialize)]
struct TipCheck {
    tip: Point,
    reachable_samples: usize,
    last_rejection: Option<profile::GuardCheck>,
}

#[derive(Clone, Serialize)]
struct Notice {
    kind: &'static str,
    location: Point,
    reason: &'static str,
}

#[derive(Serialize)]
struct Gap {
    level: usize,
    region: Option<usize>,
    kind: &'static str,
    location: Point,
    reason: Cow<'static, str>,
    area_mm2: f64,
}

#[derive(Clone, Serialize)]
struct Finish {
    from: Point,
    to: Point,
    length_mm: f64,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    at: Point,
    reason: &'static str,
}

#[derive(Clone)]
struct Planner<'a> {
    level: &'a Level,
    profile: Rc<Profile>,
    field: Field,
    material: Material,
    path: Path,
    pass_tags: Vec<PassTag>,
    lead_tags: Vec<LeadTag>,
    path_exceptions: Vec<PathException>,
    inline_transfers: Vec<wavefront::inline_departure::Receipt>,
    bites: wavefront::bites::Context,
    bite_receipts: Vec<wavefront::bites::Receipt>,
    pass_family: Option<PassFamily>,
    angles: EngagementAngles,
    aim: f64,
    radius: f64,
    step: f64,
    spacing: f64,
    safe_z: f64,
    labels: Vec<usize>,
    components: usize,
    fallbacks: Vec<Notice>,
    stops: Vec<Block>,
    finish_stretches: Vec<Finish>,
    cut_mm: f64,
    finish_mm: f64,
    spiral_revolutions: usize,
    reused_entry_chords: usize,
    ring_stats: RingStats,
    cut_chords: geometry::CutChords,
    pocket_checks: Vec<TipCheck>,
    wall_regions: Vec<WallStats>,
    solved_regions: Vec<usize>,
    solved_complete: Vec<usize>,
    solved_attempts: Vec<solved_front::SolvedAttempt>,
    leftover_regions: Vec<solved_front::LeftoverRegion>,
    front_mode: FrontMode,
    geometry_chart: bool,
    closed_arrivals: Option<wavefront::arrival::Replay>,
    wavefront_stepper: Option<wavefront::stepper::Search>,
}

#[derive(Clone, Copy)]
pub(crate) enum Equation {
    Laplace,
    Poisson,
}

#[derive(Clone, Copy)]
pub(crate) struct FrontMode {
    pub(crate) poisson: bool,
    pub(crate) harmonic: bool,
    pub(crate) legacy: bool,
    pub(crate) solved: Option<Equation>,
    pub(crate) inspect_incomplete: bool,
    pub(crate) schedule_arrivals: bool,
    pub(crate) open_floor_retry: bool,
    pub(crate) wavefront: bool,
    pub(crate) default_wavefront: bool,
}

impl FrontMode {
    pub(crate) fn tracks_levels(self) -> bool {
        self.wavefront && wavefront::tracks_levels(self)
    }

    pub(crate) fn run9() -> Self {
        Self {
            poisson: false,
            harmonic: false,
            legacy: false,
            solved: None,
            inspect_incomplete: false,
            schedule_arrivals: false,
            open_floor_retry: false,
            wavefront: false,
            default_wavefront: false,
        }
    }
}

impl Default for FrontMode {
    fn default() -> Self {
        Self {
            solved: Some(Equation::Laplace),
            ..Self::run9()
        }
    }
}

#[cfg(test)]
pub(crate) fn plan(level: &Level) -> Result<Planned, String> {
    plan_with_fronts(level, FrontMode::run9())
}

pub(crate) fn plan_with_fronts(level: &Level, front_mode: FrontMode) -> Result<Planned, String> {
    plan_with_stock(level, front_mode, None)
}

pub(crate) use wavefront::cleaned_wall_offsets;

pub(crate) fn plan_with_stock(
    level: &Level,
    front_mode: FrontMode,
    stock: Option<&crate::clearance::ClearedColumns>,
) -> Result<Planned, String> {
    if front_mode.wavefront {
        return wavefront::plan_in_chart(level, front_mode, stock);
    }
    plan_section(level, front_mode, None, None)
}

fn plan_section(
    level: &Level,
    front_mode: FrontMode,
    closed_arrivals: Option<wavefront::arrival::Replay>,
    stepper: Option<wavefront::stepper::Search>,
) -> Result<Planned, String> {
    let started = Instant::now();
    if let Err(reason) = level.validate(&level.before_path) {
        return Ok(Planned::section_gap(level, reason.into(), started));
    }
    // Posted replay supplies a physical blank and per-axis machine costs in
    // its original chart. An isolated section has no such fixed machine axes.
    let chart = if matches!(front_mode.solved, Some(Equation::Laplace))
        && front_mode.inspect_incomplete
        && crate::eval::posted_model().is_none()
    {
        Chart::from_stock(level)
    } else {
        None
    };
    let mapped = ring_roles::normalize(level, chart.map(|chart| chart.section(level)));
    let input = mapped.as_ref().unwrap_or(level);
    let run = || {
        input.validate(&input.before_path)?;
        plan_in_chart(
            input,
            front_mode,
            started,
            chart.is_some(),
            closed_arrivals,
            stepper,
        )
    };
    let result = if let Some(chart) = chart {
        orientation_trace::in_chart(chart, run).map(|mut planned| {
            planned.restore_chart(chart);
            planned
        })
    } else {
        run()
    };
    Ok(result.unwrap_or_else(|reason| Planned::section_gap(level, reason.into(), started)))
}

impl Planned {
    pub(crate) fn has_floor_cut(&self) -> bool {
        self.after_path
            .windows(2)
            .any(|pair| pair[1].kind.is_cut_pass() && pair[0].xy() != pair[1].xy())
    }

    pub(crate) fn record_tracker_empty_fallback(&mut self) {
        if let Some(cut) = self.after_path.iter().find(|p| p.kind.is_cut_pass()) {
            self.fallbacks.push(Notice {
                kind: "tracker_empty_section_fallback",
                location: cut.xy(),
                reason: "tracker and its residual-region recovery posted no floor cut",
            });
        }
    }

    pub(crate) fn stepper_access_blocked(&self) -> bool {
        self.wavefront
            .as_ref()
            .is_some_and(wavefront::Stats::stepper_access_blocked)
            && !self
                .after_path
                .iter()
                .any(|p| p.kind.is_cut_pass() || p.kind.is_entry())
    }

    pub(crate) fn tracker_needs_open_floor(&self) -> bool {
        self.wavefront
            .as_ref()
            .is_some_and(wavefront::Stats::tracker_needs_open_floor)
    }

    pub(crate) fn tracks_levels(&self) -> bool {
        self.wavefront
            .as_ref()
            .is_some_and(wavefront::Stats::tracks_levels)
    }

    pub(crate) fn uses_schedule_arrivals(&self) -> bool {
        self.fallbacks
            .iter()
            .any(|notice| notice.kind == "scheduled_harmonic_arrival")
    }

    fn section_gap(level: &Level, reason: Cow<'static, str>, started: Instant) -> Self {
        let rings = &level.section.removable_polylines;
        let area: f64 = rings.iter().map(|ring| fronts_pde::area(ring)).sum();
        let location = rings
            .iter()
            .flatten()
            .find(|p| p.iter().all(|v| v.is_finite()))
            .copied()
            .unwrap_or_default();
        Self {
            gaps: vec![Gap {
                level: level.level,
                region: None,
                kind: "unplanned_section",
                location,
                reason,
                area_mm2: if area.is_finite() { area.abs() } else { 0.0 },
            }],
            link_margin_mm: LINK_MARGIN,
            plan_wall_ms: started.elapsed().as_secs_f64() * 1_000.0,
            plan_threads: 1,
            plan_profile: plan_profile(),
            ..Self::default()
        }
    }

    fn restore_chart(&mut self, chart: Chart) {
        self.link_margin_mm *= chart.mm_per_unit;
        for p in &mut self.after_path {
            [p.x, p.y] = chart.world(p.xy());
            p.z_chart_depth *= chart.mm_per_unit;
        }
        for notice in &mut self.fallbacks {
            notice.location = chart.world(notice.location);
        }
        for gap in &mut self.gaps {
            gap.location = chart.world(gap.location);
            gap.area_mm2 *= chart.mm_per_unit.powi(2);
        }
        for stretch in &mut self.finish_stretches {
            stretch.from = chart.world(stretch.from);
            stretch.to = chart.world(stretch.to);
            stretch.length_mm *= chart.mm_per_unit;
        }
        self.finish_stretch_mm *= chart.mm_per_unit;
        for check in &mut self.pocket_checks {
            check.tip = chart.world(check.tip);
            if let Some(rejection) = &mut check.last_rejection {
                rejection.at = chart.world(rejection.at);
                if rejection.check == "three_point_radius_mm" {
                    rejection.measured *= chart.mm_per_unit;
                    rejection.limit *= chart.mm_per_unit;
                }
            }
        }
        for region in &mut self.region_methods {
            region.first_vertex = chart.world(region.first_vertex);
        }
        for region in &mut self.wall_regions {
            region.width_mm *= chart.mm_per_unit;
            region.stepover_mm *= chart.mm_per_unit;
        }
        for attempt in &mut self.solved_attempts {
            attempt.restore_chart(chart);
        }
        for region in &mut self.leftover_regions {
            region.restore_chart(chart);
        }
    }
}

fn plan_in_chart(
    level: &Level,
    front_mode: FrontMode,
    started: Instant,
    geometry_chart: bool,
    closed_arrivals: Option<wavefront::arrival::Replay>,
    stepper: Option<wavefront::stepper::Search>,
) -> Result<Planned, String> {
    let profile = Rc::new(Profile::default());
    let fields = profile.measure(Stage::Fields);
    let field = Field::new(level, geometry_chart)?;
    let components = field.components();
    orientation_trace::regions(&field, &components);
    let spacing = (level.tool_radius / 8.0).max(1.5 * field.pitch);
    let mut labels = vec![usize::MAX; field.remaining.len()];
    for (i, component) in components.iter().enumerate() {
        for &cell in &component.cells {
            labels[cell] = i;
        }
    }
    let mut planner = Planner {
        field,
        level,
        profile: Rc::clone(&profile),
        material: Material::new(level, geometry_chart)?,
        path: Vec::new(),
        pass_tags: Vec::new(),
        lead_tags: Vec::new(),
        path_exceptions: Vec::new(),
        inline_transfers: Vec::new(),
        bites: wavefront::bites::Context::default(),
        bite_receipts: Vec::new(),
        pass_family: None,
        angles: engagement_angles(),
        aim: level.max_engagement_rad.to_degrees(),
        radius: level.tool_radius,
        step: level.stepover,
        spacing,
        safe_z: level
            .before_path
            .iter()
            .map(|p| p.z_chart_depth)
            .fold(level.top + level.tool_radius, f64::max),
        labels,
        components: components.len(),
        fallbacks: Vec::new(),
        stops: Vec::new(),
        finish_stretches: Vec::new(),
        cut_mm: 0.0,
        finish_mm: 0.0,
        spiral_revolutions: 0,
        reused_entry_chords: 0,
        ring_stats: RingStats::default(),
        cut_chords: geometry::CutChords::default(),
        pocket_checks: Vec::new(),
        wall_regions: Vec::new(),
        solved_regions: Vec::new(),
        solved_complete: Vec::new(),
        solved_attempts: Vec::new(),
        leftover_regions: Vec::new(),
        front_mode,
        geometry_chart,
        closed_arrivals,
        wavefront_stepper: stepper,
    };
    drop(fields);
    let wavefront = if front_mode.wavefront {
        Some(planner.clear_wavefront())
    } else {
        planner.reuse_entries();
        None
    };
    if !front_mode.wavefront && !front_mode.legacy && !front_mode.harmonic && !front_mode.poisson {
        if level.section.wall_offset_polylines.is_empty()
            && level.section.protected_polylines.is_empty()
            && !level.section.centre_domain_polylines.is_empty()
        {
            planner.fallbacks.push(Notice {
                kind: "wall_distance_no_wall_fallback",
                location: planner.field.origin,
                reason: "no protected centre boundary defines a distance ladder",
            });
            planner.clear();
        } else {
            let simple = planner.path.is_empty()
                && level.section.centre_domain_polylines.len() == 2
                && level.section.wall_offset_polylines.len() == 1;
            let direct = simple
                && matches!(front_mode.solved, Some(Equation::Laplace))
                && !front_mode.inspect_incomplete
                && planner.directly_finish_open_wall(0);
            let original = simple.then(|| planner.clone());
            let exact = simple
                && !direct
                && planner.clear_wall_offsets()
                && !planner
                    .fallbacks
                    .iter()
                    .any(|notice| notice.kind == "wall_pass_blocked");
            if exact {
                planner.fallbacks.push(Notice {
                    kind:"wall_distance_exact_band",
                    location:planner.path[0].xy(),
                    reason:"vector parallel sets evaluate the single exterior wall-distance family",
                });
            } else if !direct {
                if let Some(original) = &original {
                    planner = original.clone();
                }
                if front_mode.solved.is_some() {
                    planner.solve_remaining_regions();
                }
                planner.clear_remaining_wall_regions();
                let mut alternate_selected = false;
                if let Some(mut alternate) = original
                    && planner
                        .wall_regions
                        .iter()
                        .any(|r| r.open && r.width_mm < 2.0 * planner.step)
                    && planner.wall_distance_needs_exterior_fallback()
                    && alternate.clear_exterior_wall()
                    && alternate.reachable_planning_cells() <= planner.reachable_planning_cells()
                {
                    alternate.wall_regions = planner.wall_regions;
                    alternate.fallbacks.push(Notice {
                        kind:"wall_distance_exterior_fallback",
                        location:alternate.field.origin,
                        reason:"the analytic finishing pass covered the fragmented thin exterior fronts",
                    });
                    planner = alternate;
                    alternate_selected = true;
                }
                if !alternate_selected {
                    planner.finish_wall_distance_residue();
                }
            }
        }
    } else if !front_mode.wavefront && (level.section.local_refinement || !planner.clear_ring()) {
        let exterior_finished = !level.section.local_refinement && planner.clear_exterior_wall();
        if front_mode.harmonic {
            planner.try_harmonic_fronts();
        }
        if !exterior_finished {
            if planner.reused_entry_chords == 0 {
                planner.clear();
            } else if !level.section.local_refinement {
                planner.clear_entry_fronts();
            }
        }
    }
    let gaps = planner.record_fine_residue();
    if let Some(last) = planner.path.last().copied()
        && last.z_chart_depth < planner.safe_z - EPS
    {
        planner.emit(last.xy(), planner.safe_z, MoveKind::Retract);
    }
    let vector_wall = planner
        .fallbacks
        .iter()
        .any(|n| n.kind == "wall_distance_exact_band");
    let region_methods = level
        .section
        .centre_domain_polylines
        .iter()
        .enumerate()
        .filter(|(_, ring)| !front_mode.wavefront && fronts_pde::area(ring) > 0.0)
        .map(|(region, ring)| RegionMethod {
            region,
            first_vertex: ring[0],
            method: if planner.solved_complete.contains(&region) {
                if matches!(front_mode.solved, Some(Equation::Poisson)) {
                    "poisson"
                } else {
                    "laplace"
                }
            } else if vector_wall {
                "vector_wall_offsets"
            } else if planner.wall_regions.iter().any(|r| r.region == region) {
                "wall_distance_with_entry_or_residue_fallback_if_recorded"
            } else {
                "entry_or_rest_stock_if_recorded"
            },
        })
        .collect();
    Ok(Planned {
        after_path: planner.path,
        link_margin_mm: LINK_MARGIN,
        pass_tags: planner.pass_tags,
        lead_tags: planner.lead_tags,
        path_exceptions: planner.path_exceptions,
        inline_transfers: planner.inline_transfers,
        bite_receipts: planner.bite_receipts,
        fallbacks: planner.fallbacks,
        gaps,
        finish_stretches: planner.finish_stretches,
        finish_stretch_mm: planner.finish_mm,
        spiral_revolutions: planner.spiral_revolutions,
        reused_entry_chords: planner.reused_entry_chords,
        ring_stats: planner.ring_stats,
        plan_wall_ms: started.elapsed().as_secs_f64() * 1_000.0,
        plan_threads: 1,
        plan_profile: plan_profile(),
        stage_ms: profile.report(),
        counters: profile.counters(),
        pocket_checks: planner.pocket_checks,
        wall_regions: planner.wall_regions,
        region_methods,
        solved_attempts: planner.solved_attempts,
        leftover_regions: planner.leftover_regions,
        wavefront,
    })
}

fn plan_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

#[derive(Clone, Copy)]
enum Join {
    Continue,
    Down,
    ClearRapid,
    Lift(Option<Point>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Open,
    Closed,
    Trochoid,
    Spiral,
    SlotEnd,
    Front,
}

#[derive(Clone)]
struct Trial {
    chain: Vec<Point>,
    lead: Vec<Point>,
    return_link: Vec<Point>,
    chord_bounds: Vec<geometry::ChordBounds>,
    clear_chords: Vec<bool>,
    join: Join,
    material: Material,
    engaged: f64,
    loaded: f64,
    work: f64,
    length: f64,
    finish: Vec<Finish>,
    blocked: Option<Block>,
    corner: Option<[Point; 3]>,
    spiral: bool,
    wall_contour_start: Option<usize>,
    shape: Shape,
    peak: f64,
    front: bool,
    wall_front_lead: Option<usize>,
}

struct Candidate {
    contour: Rc<Contour>,
    start: usize,
    score: f64,
}

impl Planner<'_> {
    fn emit(&mut self, p: Point, z: f64, kind: MoveKind) {
        self.path.push(PathPoint {
            x: p[0],
            y: p[1],
            z_chart_depth: z,
            kind,
        });
    }

    fn current(&self) -> Option<Point> {
        self.path.last().map(|p| p.xy())
    }

    fn heading(&self) -> Option<Point> {
        let last = self.path.last()?;
        let a = self.path.get(self.path.len().checked_sub(2)?)?;
        ((matches!(last.kind, MoveKind::Cut | MoveKind::WallContour)
            || (last.kind == MoveKind::Ramp
                && (last.z_chart_depth - self.level.depth).abs() <= EPS
                && (last.z_chart_depth - a.z_chart_depth).abs() <= EPS))
            && distance(last.xy(), a.xy()) > EPS)
            .then_some(unit(sub(last.xy(), a.xy())))
    }

    fn travel_above(&mut self, to: Point, z: f64) {
        if let Some(last) = self.path.last().copied()
            && last.z_chart_depth < self.safe_z - EPS
        {
            self.emit(last.xy(), self.safe_z, MoveKind::Retract);
        }
        self.emit(to, self.safe_z, MoveKind::Rapid);
        if (self.safe_z - z).abs() > EPS {
            self.emit(to, z, MoveKind::Plunge);
        }
    }

    fn clear(&mut self) {
        if !link::legacy_links() {
            for component in self.stock_region_order() {
                self.clear_component(component);
            }
            return;
        }
        let mut order: Vec<_> = (0..self.components).collect();
        while !order.is_empty() {
            let current = self.current().unwrap_or([0.0, 0.0]);
            let mut costs = vec![f64::INFINITY; self.components];
            for (i, &occupied) in self.field.remaining.iter().enumerate() {
                let label = self.labels[i];
                if occupied && label < costs.len() {
                    costs[label] = costs[label].min(distance(current, self.field.index_point(i)));
                }
            }
            order.sort_by(|&a, &b| costs[a].total_cmp(&costs[b]).then(a.cmp(&b)));
            let component = order.remove(0);
            self.clear_component(component);
        }
    }

    fn clear_component(&mut self, component: usize) {
        self.clear_component_with_budget(component, MAX_PASSES, MAX_STARTS);
    }

    fn clear_component_with_budget(&mut self, component: usize, passes: usize, starts: usize) {
        let mut last_failure = None;
        let mut finish_corner = false;
        let strong = (0.5 * self.radius * self.step / self.field.pitch.powi(2)).ceil() as usize;
        for _ in 0..passes {
            if !self.has_remaining(component) {
                return;
            }
            let mut selected = None;
            let mut corner = None;
            let mut small: Option<(Trial, &'static str, usize)> = None;
            let mut attempts = [
                (1.0, ""),
                (0.72, "smaller_stepover"),
                (0.48, "smaller_stepover"),
                (0.25, "smaller_stepover"),
                (0.15, "smaller_stepover"),
                (0.09, "smaller_stepover"),
                (0.0, "wall_pass"),
            ];
            if finish_corner {
                attempts.rotate_right(1);
                finish_corner = false;
            }
            for (fraction, kind) in attempts {
                let candidates = self.candidates(component, fraction, kind == "open_edge_rail");
                for candidate in candidates.iter().take(starts) {
                    match self.try_candidate(candidate, false) {
                        Ok(trial) => {
                            if let Some(block) = trial.blocked {
                                last_failure = Some(block);
                            }
                            if corner.is_none() && trial.corner.is_some() {
                                corner = trial.corner;
                            }
                            let progress = self.progress(&trial, component, strong);
                            if trial.engaged >= 1.8 * self.radius && progress >= strong {
                                selected = Some((trial, kind));
                                break;
                            }
                            if progress > 0
                                && small.as_ref().is_none_or(|(previous, _, earlier)| {
                                    progress > *earlier
                                        || (progress == *earlier && trial.work > previous.work)
                                })
                            {
                                small = Some((trial, kind, progress));
                            }
                        }
                        Err(blocked) => last_failure = Some(blocked),
                    }
                }
                if selected.is_some() {
                    break;
                }
            }
            if selected.is_none()
                && let Some((trial, kind, _)) = small.take()
                && trial.work > 0.15 * self.radius * self.step
            {
                selected = Some((trial, kind));
            }
            if selected.is_none() {
                let near = last_failure
                    .map(|block| block.at)
                    .or_else(|| self.current())
                    .unwrap_or([0.0; 2]);
                if corner
                    .into_iter()
                    .chain(self.wall_corners(component, near))
                    .any(|corner| self.try_corner(component, corner))
                {
                    finish_corner = true;
                    continue;
                }
            }
            if selected.is_none() {
                selected = self
                    .try_finishing(component)
                    .map(|trial| (trial, "finish_region"));
            }
            let Some((trial, kind)) = selected else {
                self.record_residue(
                    component,
                    last_failure,
                    "no admissible continuation at the minimum stepover",
                );
                return;
            };
            if !kind.is_empty() {
                self.fallbacks.push(Notice {
                    kind,
                    location: trial.chain[0],
                    reason: match kind {
                        "open_edge_rail" => "straight classified open edge supports a one-way pass",
                        "wall_pass" => "finishing rail on the legal side of the wall",
                        "finish_region" => "verified sweep completes the raster component",
                        _ => "the wider contour could not make a sustained cut within the guards",
                    },
                });
            }
            if trial.spiral {
                self.fallbacks.push(Notice {
                    kind: "closed_front_spiral",
                    location: trial.chain[0],
                    reason: "tangential blend completed a loaded closed front",
                });
            }
            self.commit(trial);
        }
        self.record_residue(
            component,
            last_failure,
            "deterministic pass budget exhausted",
        );
    }

    fn has_remaining(&self, component: usize) -> bool {
        self.field
            .remaining
            .iter()
            .zip(&self.labels)
            .any(|(&r, &id)| r && id == component)
    }

    fn record_residue(&mut self, component: usize, block: Option<Block>, default: &'static str) {
        for patch in self.field.components() {
            if self.labels[patch.cells[0]] == component {
                let near = block.filter(|b| {
                    patch
                        .cells
                        .iter()
                        .any(|&i| distance(b.at, self.field.index_point(i)) <= 2.0 * self.radius)
                });
                self.stops.push(Block {
                    at: patch.seed,
                    reason: near.map_or(default, |b| b.reason),
                });
            }
        }
    }

    fn record_fine_residue(&self) -> Vec<Gap> {
        let _timer = self.profile.measure(Stage::Fields);
        let samples: Vec<_> = self.material.residue_cells().collect();
        let mut remaining: HashMap<_, _> = samples
            .iter()
            .filter_map(|&cell| {
                let point = self.material.cell_point(cell);
                let reachable = self.field.can_reach(point, self.radius);
                let exact_fit = self.field.exact_fit_at(point);
                (exact_fit.is_some() || reachable || !self.level.section.local_refinement)
                    .then_some((cell, (reachable && exact_fit.is_none(), exact_fit)))
            })
            .collect();
        let mut gaps = Vec::new();
        for seed in samples {
            let Some(classification) = remaining.remove(&seed) else {
                continue;
            };
            let (reachable, exact_fit) = classification;
            let mut patch = vec![seed];
            let mut centre = [0.0; 2];
            let mut resolvable = false;
            let mut next = 0;
            while next < patch.len() {
                let cell = patch[next];
                let point = self.material.cell_point(cell);
                centre = add(centre, point);
                resolvable |= self
                    .field
                    .cell(point)
                    .is_some_and(|i| self.field.remaining[i]);
                for neighbor in self.material.cell_neighbors(cell).into_iter().flatten() {
                    if remaining.get(&neighbor) == Some(&classification) {
                        remaining.remove(&neighbor);
                        patch.push(neighbor);
                    }
                }
                next += 1;
            }
            let count = patch.len() as f64;
            let centre = geometry::scale(centre, count.recip());
            let location = patch
                .iter()
                .map(|&i| self.material.cell_point(i))
                .min_by(|a, b| distance(*a, centre).total_cmp(&distance(*b, centre)))
                .unwrap();
            let (kind, reason) = if let Some(index) = exact_fit {
                let clearance = self.field.exact_fit_clearance(index);
                (
                    "exact_fit",
                    format!(
                        "enclosed entry fails centre-domain, protected-stock or depth checks: exact-fit cutter, measured clearance {clearance:+.7} R"
                    )
                    .into(),
                )
            } else if !reachable {
                (
                    "unreachable_stock",
                    "no legal centre can reach this stock with the cutter footprint".into(),
                )
            } else if !resolvable {
                (
                    "below_planning_raster_resolution",
                    "fine replay found residue between occupied planning samples".into(),
                )
            } else {
                let failure = self
                    .stops
                    .iter()
                    .filter(|b| {
                        distance(location, b.at) < 2.0 * self.radius
                            || patch.iter().any(|&cell| {
                                distance(self.material.cell_point(cell), b.at) <= self.radius
                            })
                    })
                    .min_by(|a, b| {
                        let entry = |block: &Block| block.reason.starts_with("enclosed entry");
                        entry(b).cmp(&entry(a)).then_with(|| {
                            distance(location, a.at).total_cmp(&distance(location, b.at))
                        })
                    });
                (
                    "uncut_stock",
                    failure
                        .map_or(
                            "the checked passes did not sweep this reachable stock",
                            |b| b.reason,
                        )
                        .into(),
                )
            };
            gaps.push(Gap {
                level: self.level.level,
                region: self
                    .field
                    .cell(location)
                    .map(|cell| self.labels[cell])
                    .filter(|&label| label < self.components),
                kind,
                reason,
                location,
                area_mm2: count * self.material.pitch.powi(2),
            });
        }
        gaps
    }

    fn progress(&self, trial: &Trial, component: usize, limit: usize) -> usize {
        let mut seen = vec![false; self.field.remaining.len()];
        let mut count = 0;
        for pair in trial.chain.windows(2) {
            for cell in self.field.swept_cells(pair[0], pair[1], self.radius) {
                if self.labels[cell] == component && !seen[cell] {
                    seen[cell] = true;
                    count += 1;
                    if count >= limit {
                        return count;
                    }
                }
            }
        }
        count
    }

    fn try_corner(&mut self, component: usize, [a, b, c]: [Point; 3]) -> bool {
        let r = self.minimum_radius(b) * 1.01;
        let arcs = fallback::corner_arcs(
            &self.field,
            a,
            b,
            c,
            r,
            self.step,
            self.spacing,
            MAX_VERTICES,
        );
        let mut committed = false;
        for arc in arcs {
            if arc
                .windows(2)
                .any(|w| self.target_on_right(w[0], w[1], component))
                && let Ok(trial) = self.approach(&arc, false, Shape::Open)
                && trial.blocked.is_none()
                && self.progress(&trial, component, 1) > 0
            {
                self.fallbacks.push(Notice {
                    kind: "corner_arc",
                    location: arc[0],
                    reason: "progressive radius-limited concave corner cut",
                });
                self.commit_as(trial, PassFamily::CornerPeel);
                committed = true;
            }
        }
        if !committed {
            self.fallbacks.push(Notice {
                kind: "corner_arc_blocked",
                location: b,
                reason: "no corner fillet passed the centre, entry, and load checks",
            });
        }
        committed
    }

    fn finish_budget(&self, trial: &Trial) -> bool {
        let length: f64 = trial.finish.iter().map(|stretch| stretch.length_mm).sum();
        self.finish_mm + length < 0.01 * (self.cut_mm + trial.length)
    }

    fn try_finishing(&self, component: usize) -> Option<Trial> {
        let rest: Vec<_> = self
            .field
            .remaining
            .iter()
            .zip(&self.labels)
            .enumerate()
            .filter(|&(_, (&r, &id))| r && id == component)
            .map(|(i, _)| self.field.index_point(i))
            .collect();
        if rest.len() > 1024 || self.cut_mm <= self.radius {
            return None;
        }
        self.candidates(component, 0.25, false)
            .iter()
            .take(MAX_STARTS)
            .find_map(|candidate| {
                let trial = self.try_candidate(candidate, true).ok()?;
                (self.finish_budget(&trial)
                    && rest.iter().all(|&p| {
                        trial
                            .chain
                            .windows(2)
                            .any(|w| segment_distance(p, w[0], w[1]) <= self.radius)
                    })
                    && !trial.material.residue_points().any(|p| {
                        // Residue cells on the other raster can straddle
                        // a component boundary. Err on the side of refusing
                        // the finish allowance there.
                        let h = self.field.pitch * 0.5;
                        [-h, 0.0, h].into_iter().any(|y| {
                            [-h, 0.0, h].into_iter().any(|x| {
                                self.field
                                    .cell(add(p, [x, y]))
                                    .is_some_and(|i| self.labels[i] == component)
                            })
                        })
                    }))
                .then_some(trial)
            })
    }

    /// Split only pre-cleared spans. Checking against the pre-pass stock
    /// makes it impossible to classify a chord as clear because it cut itself.
    fn contour_air(&self, trial: &Trial) -> Vec<(usize, usize, bool)> {
        if !trial.front || trial.spiral || !trial.finish.is_empty() {
            return Vec::new();
        }
        let points = &trial.chain;
        if trial.shape == Shape::Front {
            let mut spans = Vec::new();
            let mut first = 0;
            while first < trial.clear_chords.len() {
                if !trial.clear_chords[first] {
                    first += 1;
                    continue;
                }
                let len = trial.clear_chords[first..]
                    .iter()
                    .take_while(|&&clear| clear)
                    .count();
                let end = first + len;
                let down = first == 0
                    || end + 1 == points.len()
                    || (trial.wall_front_lead.is_none() && !link::legacy_links())
                    || self.contour_link_cheaper(
                        points,
                        first,
                        end,
                        self.wall_front_link_kind(points, first, end),
                    );
                spans.push((first, end, down));
                first = end;
            }
            return spans;
        }
        let mut gaps = Vec::new();
        let mut i = 0;
        while i + 1 < points.len() {
            let clear =
                |i: usize| self.clear_between(points[i], points[i + 1], self.radius + LINK_MARGIN);
            if !clear(i) {
                i += 1;
                continue;
            }
            let first = i;
            i += 1;
            while i + 1 < points.len() && clear(i) {
                i += 1;
            }
            if first == 0 || i - first < 2 {
                continue;
            }
            let down = i + 1 < points.len()
                && points[first..=i]
                    .windows(2)
                    .all(|w| !self.crosses_link(w[0], w[1]))
                && self.contour_link_cheaper(points, first, i, MoveKind::Link);
            gaps.push((first, i, down));
        }
        gaps
    }

    fn wall_front_link_kind(&self, points: &[Point], first: usize, last: usize) -> MoveKind {
        let length = points[first..=last]
            .windows(2)
            .map(|w| distance(w[0], w[1]))
            .sum::<f64>();
        if length >= 2.0 * self.radius {
            MoveKind::Rapid
        } else {
            MoveKind::Link
        }
    }

    fn contour_link_cheaper(
        &self,
        points: &[Point],
        first: usize,
        last: usize,
        kind: MoveKind,
    ) -> bool {
        let depth = self.level.depth;
        let at = |[x, y]: Point, z_chart_depth, kind| PathPoint {
            x,
            y,
            z_chart_depth,
            kind,
        };
        let mut down = vec![
            at(points[first - 1], depth, MoveKind::Cut),
            at(points[first], depth, MoveKind::Cut),
        ];
        let mut lift = down.clone();
        down.extend(points[first + 1..=last].iter().map(|&p| at(p, depth, kind)));
        lift.extend([
            at(points[first], self.safe_z, MoveKind::Retract),
            at(points[last], self.safe_z, MoveKind::Rapid),
            at(points[last], depth, MoveKind::Plunge),
        ]);
        let next = at(points[last + 1], depth, MoveKind::Cut);
        down.push(next);
        lift.push(next);
        path_seconds(&down) <= path_seconds(&lift)
    }

    fn commit(&mut self, trial: Trial) {
        let family = self
            .pass_family
            .unwrap_or(match (trial.spiral, trial.shape) {
                (true, _) => PassFamily::Spiral,
                (_, Shape::Open) => PassFamily::OneWayOffset,
                (_, Shape::Closed) => PassFamily::OffsetRing,
                (_, Shape::Spiral) => PassFamily::Spiral,
                (_, Shape::Trochoid) => PassFamily::Trochoid,
                (_, Shape::SlotEnd) => PassFamily::CornerPeel,
                (_, Shape::Front) => PassFamily::WallOffset,
            });
        self.commit_as(trial, family);
    }

    fn commit_as(&mut self, trial: Trial, family: PassFamily) {
        self.commit_with_air(trial, family, None);
    }

    fn commit_with_air(
        &mut self,
        mut trial: Trial,
        family: PassFamily,
        bridges: Option<Vec<wavefront::WallBridge>>,
    ) {
        let start = trial.lead.first().copied().unwrap_or(trial.chain[0]);
        if bridges.is_none() {
            self.prefer_stay_down(&mut trial, start);
            if self.front_mode.wavefront {
                wavefront::inline_departure::commit(self, &mut trial);
            }
        }
        let first = self.path.len();
        let depth = self.level.depth;
        // A legacy wall rail can run across faces whose previous levels
        // already cleared the whole band.
        let rest_wall = trial.shape == Shape::Spiral && trial.wall_contour_start.is_some();
        let profile = Rc::clone(&self.profile);
        let links = profile.measure(Stage::Links);
        match trial.join {
            Join::Continue => {}
            Join::Down | Join::ClearRapid => {
                let clear_wall_return = rest_wall
                    && self.current().is_some_and(|from| {
                        std::iter::once(from)
                            .chain(trial.return_link.iter().copied())
                            .zip(trial.return_link.iter().copied().chain([start]))
                            .all(|(a, b)| self.pocket_link_clear(a, b))
                    });
                let kind = if matches!(trial.join, Join::ClearRapid) || clear_wall_return {
                    MoveKind::Rapid
                } else {
                    MoveKind::Link
                };
                for &point in &trial.return_link {
                    self.emit(point, depth, kind);
                }
                self.emit(start, depth, kind);
            }
            Join::Lift(air) => {
                self.travel_above(air.unwrap_or(start), depth);
                if air.is_some() {
                    self.emit(start, depth, MoveKind::Link);
                }
            }
        }
        for &point in trial.lead.iter().skip(1) {
            self.emit(point, depth, MoveKind::Lead);
        }
        drop(links);
        let air = self.contour_air(&trial);
        let bridged = bridges.is_some();
        let mut bridges = bridges.unwrap_or_default().into_iter().peekable();
        // A certified prefix can end within its proposed lead, or replace
        // part of that lead with a lift. Tag only the contiguous fed prefix
        // that actually emits one chord per chain step.
        let emitted_lead = trial.wall_front_lead.map(|proposed| {
            air.iter()
                .filter_map(|&(first, _, down)| (!down).then_some(first))
                .fold(
                    proposed.min(trial.chain.len().saturating_sub(1)),
                    usize::min,
                )
        });
        let _fields = profile.measure(Stage::Fields);
        let mut gaps = air.into_iter().peekable();
        let mut air_mm = 0.0;
        let mut index = 0;
        let chain = &trial.chain;
        let first_chain_chord = self.path.len();
        while index + 1 < chain.len() {
            if let Some((first, last, down)) = gaps.next_if(|&(from, _, _)| from == index) {
                let span_mm = chain[first..=last]
                    .windows(2)
                    .map(|w| distance(w[0], w[1]))
                    .sum::<f64>();
                air_mm += span_mm;
                if let Some(bridge) = bridges.next_if(|bridge| bridge.first == first) {
                    for point in bridge.route {
                        self.emit(point, depth, MoveKind::Link);
                    }
                } else if down {
                    // Front trials verified the complete live capsule for
                    // each chord of this span before committing the cut.
                    let kind = if trial.shape == Shape::Front && span_mm >= 2.0 * self.radius {
                        MoveKind::Rapid
                    } else {
                        MoveKind::Link
                    };
                    for &point in &chain[first + 1..=last] {
                        self.emit(point, depth, kind);
                    }
                    self.fallbacks.push(Notice {
                        kind: "contour_air_link",
                        location: chain[first],
                        reason: "clear contour span was faster than a lift",
                    });
                } else if last + 1 < chain.len() {
                    self.travel_above(chain[last], depth);
                    self.fallbacks.push(Notice {
                        kind: "contour_air_lift",
                        location: chain[first],
                        reason: "clear contour span ended this pass",
                    });
                }
                index = last;
                continue;
            }
            let kind = if rest_wall && self.pocket_link_clear(chain[index], chain[index + 1]) {
                air_mm += distance(chain[index], chain[index + 1]);
                MoveKind::Rapid
            } else if trial.clear_chords.get(index) == Some(&true) {
                air_mm += distance(chain[index], chain[index + 1]);
                MoveKind::Link
            } else if trial.wall_contour_start.is_some_and(|start| index >= start) {
                MoveKind::WallContour
            } else {
                MoveKind::Cut
            };
            if kind.is_cut_pass() {
                self.field
                    .stamp(chain[index], chain[index + 1], self.radius);
                self.cut_chords
                    .insert(chain[index], chain[index + 1], self.step);
            }
            self.emit(chain[index + 1], depth, kind);
            index += 1;
        }
        self.profile.count(Work::DistanceUpdates);
        self.field.update();
        self.material = trial.material;
        self.spiral_revolutions += usize::from(trial.spiral);
        self.cut_mm += trial.length - air_mm;
        for stretch in trial.finish {
            self.finish_mm += stretch.length_mm;
            self.finish_stretches.push(stretch);
        }
        if trial.shape == Shape::Spiral
            && let Some(prefix) = trial.wall_contour_start
            && self.path.len() - first_chain_chord == trial.chain.len() - 1
        {
            // The legacy wall rail blends from its setup pose over a
            // prefix of the contour. Measure that blend as an approach.
            let end = first_chain_chord + prefix;
            let fed_prefix = self.path[first_chain_chord..end]
                .iter()
                .rev()
                .take_while(|point| {
                    point.kind.is_cut_pass()
                        || matches!(point.kind, MoveKind::Lead | MoveKind::Link)
                })
                .count();
            if fed_prefix > 0 {
                self.lead_tags.push(LeadTag {
                    first_chord: end - fed_prefix,
                    last_chord: end - 1,
                });
            }
        }
        if let Some(n) = emitted_lead.filter(|&n| n >= 2) {
            self.lead_tags.push(LeadTag {
                first_chord: first_chain_chord,
                last_chord: first_chain_chord + n - 1,
            });
        }
        if bridged {
            let mut cutting = first.max(1)..self.path.len();
            if let Some(first_chord) = cutting.clone().find(|&i| self.path[i].kind.is_cut_pass())
                && let Some(last_chord) = cutting.rfind(|&i| self.path[i].kind.is_cut_pass())
            {
                self.pass_tags.push(PassTag {
                    first_chord,
                    last_chord,
                    family,
                });
            }
        } else {
            self.tag_passes_from(first, family);
        }
        wavefront::wedge::continue_from_border(self, first);
    }

    fn tag_passes_from(&mut self, first: usize, family: PassFamily) {
        let mut start = None;
        for index in first.max(1)..=self.path.len() {
            if self.path.get(index).is_some_and(|p| p.kind.is_cut_pass()) {
                start.get_or_insert(index);
            } else if let Some(first_chord) = start.take() {
                self.pass_tags.push(PassTag {
                    first_chord,
                    last_chord: index - 1,
                    family,
                });
            }
        }
    }
}
