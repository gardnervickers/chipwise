//! Read-only bite planning over supplied chronological stock and legal geometry.

use std::collections::HashSet;

use crate::{
    clearance::ClearedColumns,
    eval::{Frame, SectionTravelStock, TravelDomain},
    section::{Level, MoveKind, PathPoint, Point},
};

use super::{
    bite_mask::Mask,
    bite_reach,
    bite_routes::Tree,
    bite_shape::Shape,
    bite_step::{HeadingPrior, Offer, Refusal, Request, Search, Stock},
    continuous_cut,
    geometry::{distance, dot, left, scale, sub, unit},
    motion::CutReplay,
};

const MIN_STROKE_LENGTH_IN_RADII: f64 = 0.5;
// The pinned reconstruction coalesces untagged floor cuts at this physical
// centreline error before rounding, while leaving the reverse links intact.
const POST_CUT_COLLINEAR_MM: f64 = 1e-8;
pub(super) const MIN_STROKE_AREA_IN_SQUARE_RADII: f64 = 1.0 / 20.0;
pub(super) const MIN_PATCH_AREA_IN_SQUARE_RADII: f64 = 1.0 / 4.0;
pub(super) const STROKE_AIM_FRACTION: f64 = 2.0 / 3.0;
// Budgets count geometry offers, including unloaded or illegal ones.
// Fine cells are in R/64 units, so a scaled patch gets the same allotment.
pub(super) const HEADING_PROBES_PER_CELL: usize = 64;
pub(super) const HEADING_PROBES_PER_PATCH: usize = 1 << 19;
pub(super) const HEADING_PROBES_PER_COMMIT: usize = 1 << 16;

/// Immutable snapshot through the caller’s cursor. Coordinates and
/// cutter lengths are in section-chart millimetres. `level` supplies incoming
/// stock, removable and protected rings, the floor and engagement aim.
pub(crate) struct BiteStock<'a> {
    pub level: &'a Level,
    /// All actual motions on this section, in commit order through the cursor.
    /// Earlier levels belong in `scheduled`, not in this planar replay.
    pub committed_path: &'a [PathPoint],
    /// Chronological swept-column state, including earlier levels.
    pub scheduled: &'a ClearedColumns,
    /// Reachable live centres of raster cells, including the component and
    /// any other reachable stock within cutter reach of a possible stroke.
    pub live_cells_mm: &'a [Point],
}

#[derive(Clone, Copy)]
pub(crate) struct LeftoverComponent<'a> {
    pub cell_centres_mm: &'a [Point],
    pub pitch_mm: f64,
}

/// A candidate retains its address in the committed history. A caller
/// may supply a different heading prior for the same witnessed station.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SweptStart {
    pub source_vertex: usize,
    pub position_mm: Point,
    pub heading: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReachKind {
    Standing,
    DirectFed,
    StayDown,
    Lift,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct BiteReach {
    pub kind: ReachKind,
    pub seconds: f64,
    /// Destination poses with their actual motion kinds, excluding the source.
    pub path: Vec<PathPoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GapCause {
    UnderAreaFloor,
    NoLegalStart,
    NoBorderingSweep,
    FirstStepOverLoad,
    Climb,
    Access,
    StrokeUnderMinimum,
    SearchBudget,
    Other(OtherCause),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OtherCause {
    InvalidStockOrFrame,
    NoRemovingStep,
    ContinuousProofUnresolved,
    ThinStockStrip,
    NestedFamily,
    FinishingAllowanceBudget,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct BiteGap {
    pub cause: GapCause,
    pub centre_mm: Point,
    pub residue_mm2: f64,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct CertifiedStroke {
    /// Exact swept travel from the previous station to `cut_mm[0]`.
    pub access_mm: Vec<Point>,
    /// Execute this polyline, then retrace exactly back to its first vertex.
    pub cut_mm: Vec<Point>,
    pub peak_deg: f64,
    pub removed_mm2: f64,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct BitePlan {
    pub start_mm: Point,
    pub approach: BiteReach,
    pub strokes: Vec<CertifiedStroke>,
    /// Exact retrace network from the last stroke's start to the selected station.
    pub return_mm: Vec<Point>,
    /// Removal-free travel from that station to the original cursor.
    pub return_to_cursor: BiteReach,
    pub remainder: Option<BiteGap>,
    pub probes: usize,
}

/// Collect floor cuts' endpoint vertices and floor-reaching entry endpoints
/// within one radius plus one stepover of a live component cell. The caller
/// can pass a subset, or supply its own heading priors for these vertices.
pub(crate) fn bordering_swept_starts(
    level: &Level,
    component: LeftoverComponent<'_>,
    history: &[PathPoint],
) -> Vec<SweptStart> {
    if !component.pitch_mm.is_finite()
        || component.pitch_mm <= 0.0
        || component.cell_centres_mm.is_empty()
    {
        return Vec::new();
    }
    let mask = Mask::new(
        component.cell_centres_mm.to_vec(),
        level.tool_radius,
        component.pitch_mm,
    );
    let reach = level.tool_radius + level.stepover;
    history
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            swept_vertex(history, i, level.depth)
                .filter(|_| mask.border(p.xy(), reach))
                .map(|direction| {
                    let heading = if direction == [0.0; 2] {
                        unit(left(sub(mask.centroid(), p.xy())))
                    } else {
                        direction
                    };
                    SweptStart {
                        source_vertex: i,
                        position_mm: p.xy(),
                        heading,
                    }
                })
        })
        .collect()
}

fn swept_vertex(path: &[PathPoint], i: usize, depth: f64) -> Option<Point> {
    let point = *path.get(i)?;
    if point.z_chart_depth != depth {
        return None;
    }
    if let Some(prior) = i.checked_sub(1).and_then(|j| path.get(j))
        && ((point.kind.is_cut_pass() && prior.z_chart_depth == depth) || point.kind.is_entry())
    {
        return Some(unit(sub(point.xy(), prior.xy())));
    }
    path.get(i + 1)
        .filter(|next| next.kind.is_cut_pass() && next.z_chart_depth == depth)
        .map(|next| unit(sub(next.xy(), point.xy())))
}

/// Certify one component at an earlier swept station without modifying the
/// caller's stock. `domain` includes the protected geometry. Apply approach,
/// strokes (with their own retraces), return_mm and return_to_cursor in order,
/// and stamp the cuts before planning anything against the changed stock.
pub(crate) fn plan_bites(
    stock: BiteStock<'_>,
    domain: &TravelDomain,
    component: LeftoverComponent<'_>,
    cursor: PathPoint,
    starts: &[SweptStart],
) -> Result<BitePlan, BiteGap> {
    let invalid = GapCause::Other(OtherCause::InvalidStockOrFrame);
    let finite = |point: Point| point.into_iter().all(f64::is_finite);
    let level = stock.level;
    let radius = level.tool_radius;
    if level.validate(stock.committed_path).is_err()
        || !stock
            .committed_path
            .last()
            .is_some_and(|&last| bite_reach::same_position(last, cursor))
        || cursor.z_chart_depth < level.depth
        || !finite(cursor.xy())
        || !cursor.z_chart_depth.is_finite()
        || (component.pitch_mm - radius / 64.0).abs() > radius * 1e-12
        || !component.pitch_mm.is_finite()
        || !component.cell_centres_mm.iter().copied().all(finite)
        || !stock.live_cells_mm.iter().copied().all(finite)
    {
        return Err(BiteGap {
            cause: invalid,
            centre_mm: cursor.xy(),
            residue_mm2: 0.0,
        });
    }
    if component.cell_centres_mm.is_empty() {
        return Err(BiteGap {
            cause: GapCause::NoBorderingSweep,
            centre_mm: cursor.xy(),
            residue_mm2: 0.0,
        });
    }
    let mask = Mask::new(
        component.cell_centres_mm.to_vec(),
        radius,
        component.pitch_mm,
    );
    let gap = |cause| gap_in(&mask, cause);
    let reach = radius + level.stepover;
    let mut bordering = false;
    let legal_starts = starts
        .iter()
        .copied()
        .filter_map(|mut start| {
            let index = start.source_vertex;
            if !finite(start.position_mm)
                || !stock
                    .committed_path
                    .get(index)
                    .is_some_and(|p| p.xy() == start.position_mm)
                || swept_vertex(stock.committed_path, index, level.depth).is_none()
                || !mask.border(start.position_mm, reach)
            {
                return None;
            }
            bordering = true;
            start.heading = unit(start.heading);
            (finite(start.heading)
                && start.heading != [0.0; 2]
                && domain.legal(start.position_mm, start.position_mm))
            .then_some(start)
        })
        .collect::<Vec<_>>();
    if !bordering {
        let cause = if bordering_swept_starts(level, component, stock.committed_path).is_empty() {
            GapCause::NoBorderingSweep
        } else {
            GapCause::NoLegalStart
        };
        return Err(gap(cause));
    }
    if mask.area() < MIN_PATCH_AREA_IN_SQUARE_RADII * radius.powi(2) {
        return Err(gap(GapCause::UnderAreaFloor));
    }
    if legal_starts.is_empty() {
        return Err(gap(GapCause::NoLegalStart));
    }
    let live: HashSet<_> = stock
        .live_cells_mm
        .iter()
        .map(|p| p.map(f64::to_bits))
        .collect();
    if !component
        .cell_centres_mm
        .iter()
        .all(|p| live.contains(&p.map(f64::to_bits)))
    {
        return Err(gap(invalid));
    }

    let frame = Frame::new(level, stock.committed_path).map_err(|_| gap(invalid))?;
    let mut travel = SectionTravelStock::with_frame(level, frame).map_err(|_| gap(invalid))?;
    for edge in stock.committed_path.windows(2) {
        travel.stamp(edge[0], edge[1]);
    }
    let (reached, truncated) = bite_reach::rank(
        legal_starts,
        cursor,
        level.depth,
        radius,
        stock.scheduled,
        &travel,
        domain,
    );
    if reached.is_empty() {
        return Err(gap(if truncated {
            GapCause::SearchBudget
        } else {
            GapCause::Access
        }));
    }

    let mut section = CutReplay::new(level, Some(frame)).map_err(|_| gap(invalid))?;
    let mut continuous = continuous_cut::Stock::new(level);
    for edge in stock.committed_path.windows(2) {
        let [a, b] = [edge[0], edge[1]];
        if b.kind.is_cut_pass() {
            section
                .sweep(a.xy(), b.xy(), false, false)
                .map_err(|_| gap(invalid))?;
            continuous.stamp(a, b);
        } else if b.kind.is_entry() {
            section.stamp_entry(a, b, level.depth);
            continuous.stamp(a, b);
        }
    }
    let state = Stock::new(
        |p| p,
        section,
        continuous,
        Some(stock.scheduled.clone()),
        Some(std::rc::Rc::new(domain.clone())),
        level.depth,
    );
    let aim = level.max_engagement_rad.to_degrees() * STROKE_AIM_FRACTION;
    let shape = Shape::new(&mask, radius, aim.to_radians());
    let limit = mask
        .len()
        .saturating_mul(HEADING_PROBES_PER_CELL)
        .min(HEADING_PROBES_PER_COMMIT);
    // Reserve enough of the shared heading budget to try multiple distinct
    // reaches. A single certified start can use the whole budget.
    let allowance = (limit / reached.len()).max(4096);
    let mut probes = 0;
    let mut last_refusal = GapCause::Other(OtherCause::NoRemovingStep);
    for candidate in reached {
        let trial_limit = allowance.min(limit - probes);
        if trial_limit < 2 * (360 / 5) {
            last_refusal = GapCause::SearchBudget;
            break;
        }
        let start = candidate.start;
        let mut search = Search::new(level, trial_limit);
        let sweep = solve(
            &mut search,
            state.clone(),
            mask.clone(),
            SweepRequest {
                shape: &shape,
                border: &[start.position_mm],
                tangent: start.heading,
                incoming_cut: candidate
                    .reach
                    .path
                    .is_empty()
                    .then(|| incoming_cut(stock.committed_path))
                    .flatten(),
                family: None,
                aim,
                radius,
                step: level.stepover,
                trace_level: level.level,
            },
        );
        probes += search.probes;
        let cause = residual_cause(&sweep, &search, radius);
        if sweep.strokes.is_empty() {
            last_refusal = cause;
            continue;
        }
        let at = mask.centroid();
        let extent = sweep
            .strokes
            .iter()
            .flat_map(|s| &s.cuts)
            .flat_map(|cut| [cut.from, cut.offer.point])
            .map(|p| (p[0] - at[0]).abs().max((p[1] - at[1]).abs()))
            .fold(0.0, f64::max)
            + 2.0 * radius;
        let nearby = Mask::new(
            stock
                .live_cells_mm
                .iter()
                .copied()
                .filter(|p| (p[0] - at[0]).abs().max((p[1] - at[1]).abs()) <= extent)
                .collect(),
            radius,
            component.pitch_mm,
        );
        if !preserves_shape(nearby, &sweep, radius, level.max_engagement_rad) {
            last_refusal = GapCause::Other(OtherCause::ThinStockStrip);
            continue;
        }
        let strokes = sweep
            .strokes
            .iter()
            .map(|stroke| CertifiedStroke {
                access_mm: stroke.access.clone(),
                cut_mm: std::iter::once(stroke.start())
                    .chain(stroke.cuts.iter().map(|c| c.offer.point))
                    .collect(),
                peak_deg: stroke
                    .cuts
                    .iter()
                    .map(|c| c.offer.certified_peak)
                    .fold(0.0, f64::max),
                removed_mm2: stroke.removed_mm2,
            })
            .collect();
        let return_to_cursor = bite_reach::reverse(cursor, &candidate.reach, stock.scheduled);
        return Ok(BitePlan {
            start_mm: start.position_mm,
            approach: candidate.reach,
            strokes,
            return_mm: sweep.return_path,
            return_to_cursor,
            remainder: (sweep.mask.len() > 0).then(|| gap_in(&sweep.mask, cause)),
            probes,
        });
    }
    Err(gap(if truncated {
        GapCause::SearchBudget
    } else {
        last_refusal
    }))
}

pub(super) fn incoming_cut(path: &[PathPoint]) -> Option<Point> {
    match path {
        [.., from, to] if to.kind == MoveKind::Cut => Some(from.xy()),
        _ => None,
    }
}

fn gap_in(mask: &Mask, cause: GapCause) -> BiteGap {
    BiteGap {
        cause,
        centre_mm: mask.centroid(),
        residue_mm2: mask.area(),
    }
}

fn residual_cause(sweep: &Sweep, search: &Search<'_>, radius: f64) -> GapCause {
    if sweep.mask.area() < MIN_STROKE_AREA_IN_SQUARE_RADII * radius.powi(2) {
        return GapCause::StrokeUnderMinimum;
    }
    if search.probes >= search.limit {
        return GapCause::SearchBudget;
    }
    Refusal::ALL
        .into_iter()
        .zip(sweep.refusals)
        .filter(|(_, n)| *n > 0)
        .max_by_key(|&(_, n)| n)
        .map_or(GapCause::NoLegalStart, |(reason, _)| match reason {
            Refusal::Centre | Refusal::Protected => GapCause::NoLegalStart,
            Refusal::Access => GapCause::Access,
            Refusal::Direction => GapCause::Climb,
            Refusal::Aim | Refusal::Load => GapCause::FirstStepOverLoad,
            Refusal::Minimum | Refusal::ShortStroke => GapCause::StrokeUnderMinimum,
            Refusal::WorkLimit => GapCause::SearchBudget,
            Refusal::Unresolved => GapCause::Other(OtherCause::ContinuousProofUnresolved),
            Refusal::NoRemoval => GapCause::Other(OtherCause::NoRemovingStep),
            Refusal::Sliver => GapCause::Other(OtherCause::ThinStockStrip),
            Refusal::Family => GapCause::Other(OtherCause::NestedFamily),
            Refusal::Budget => GapCause::Other(OtherCause::FinishingAllowanceBudget),
        })
}

#[derive(Clone, Copy)]
pub(super) struct Family {
    heading: Point,
    lane: f64,
}

impl Family {
    fn normal(self) -> Point {
        [self.heading[1], -self.heading[0]]
    }

    fn permits(self, start: Point, heading: Point, spacing: f64) -> bool {
        dot(heading, self.heading) > 0.0 && dot(start, self.normal()) >= self.lane - spacing
    }

    fn followed_by(prior: Option<Self>, start: Point, heading: Point) -> Self {
        let mut family = prior.unwrap_or(Self {
            heading,
            lane: f64::NEG_INFINITY,
        });
        family.lane = family.lane.max(dot(start, family.normal()));
        family
    }
}

#[derive(Clone)]
pub(super) struct Cut {
    pub(super) from: Point,
    pub(super) offer: Offer,
}

#[derive(Clone)]
pub(super) struct Stroke {
    pub(super) access: Vec<Point>,
    pub(super) cuts: Vec<Cut>,
    pub(super) chained: bool,
    pub(super) removed_mm2: f64,
    pub(super) stop: Refusal,
}

impl Stroke {
    pub(super) fn start(&self) -> Point {
        self.cuts[0].from
    }
    pub(super) fn length(&self) -> f64 {
        self.cuts
            .iter()
            .map(|c| distance(c.from, c.offer.point))
            .sum()
    }
}

struct Draft {
    stock: Stock,
    mask: Mask,
    stroke: Stroke,
    stop: Refusal,
}

fn post_extends_line(stock: &Stock, a: Point, b: Point, c: Point) -> bool {
    let [a, b, c] = [a, b, c].map(|p| stock.world(p));
    let axis = sub(b, a);
    let extent = distance(a, b);
    let heading = scale(axis, extent.recip());
    let delta = sub(c, a);
    let along = dot(delta, heading);
    let normal = sub(delta, scale(heading, along));
    along > extent && dot(normal, normal) <= POST_CUT_COLLINEAR_MM.powi(2)
}

/// Make the stroke and its exact reverse use the same post-visible knots.
/// Rebuild the provisional stock when a chord changes so the certificate and
/// every chained station see the final stroke, including its shared end caps.
fn normalize_stroke(
    search: &Search<'_>,
    stock: &Stock,
    mask: &Mask,
    draft: &mut Draft,
) -> Result<(), Refusal> {
    let cuts = &mut draft.stroke.cuts;
    let original_len = cuts.len();
    loop {
        let count = cuts.len();
        let mut kept = 0;
        for i in 1..count {
            if cuts[kept].offer.allowance == cuts[i].offer.allowance
                && post_extends_line(
                    stock,
                    cuts[kept].from,
                    cuts[kept].offer.point,
                    cuts[i].offer.point,
                )
            {
                let endpoint = cuts[i].offer;
                cuts[kept].offer.point = endpoint.point;
                cuts[kept].offer.slide |= endpoint.slide;
            } else {
                kept += 1;
                cuts.swap(kept, i);
            }
        }
        cuts.truncate(count.min(kept + 1));
        if cuts.len() == count {
            break;
        }
    }
    if cuts.len() == original_len {
        return Ok(());
    }
    if cuts.len() < 2 {
        return Err(Refusal::ShortStroke);
    }
    let mut rebuilt = stock.clone();
    let mut remainder = mask.clone();
    for cut in cuts {
        let [a, b] = [cut.from, cut.offer.point];
        cut.offer.peak = search.check(&rebuilt, a, b, cut.offer.allowance)?;
        cut.offer.heading = unit(sub(b, a));
        if !rebuilt.full_height(a, b) {
            return Err(Refusal::Centre);
        }
        remainder.remove(&remainder.cells(a, b));
        rebuilt.stamp(a, b);
    }
    draft.stroke.removed_mm2 = mask.area() - remainder.area();
    draft.stock = rebuilt;
    draft.mask = remainder;
    Ok(())
}

fn extend(
    search: &mut Search<'_>,
    stock: &Stock,
    mask: &Mask,
    shape: &Shape,
    start: Point,
    first: Offer,
    chained: bool,
    aim: f64,
) -> Draft {
    let mut stock = stock.clone();
    let mut left = mask.clone();
    let mut cuts = Vec::new();
    let mut from = start;
    let mut offer = first;
    let stop = loop {
        if !stock.full_height(from, offer.point) {
            break Refusal::Centre;
        }
        left.remove(&left.cells(from, offer.point));
        stock.stamp(from, offer.point);
        cuts.push(Cut { from, offer });
        from = offer.point;
        if left.len() == 0 {
            break Refusal::NoRemoval;
        }
        let request = Request {
            pose: from,
            prior: HeadingPrior::Directed(offer.heading),
            aim: shape
                .aim_degrees(&left, from, offer.heading)
                .min(aim * 1.10),
            start_ceiling: aim,
            allow_finish: false,
            target: Some(&left),
        };
        match search.propose_step(&stock, request) {
            Ok(next) => offer = next,
            Err(reason) => break reason,
        }
    };
    Draft {
        stock,
        stroke: Stroke {
            access: Vec::new(),
            cuts,
            chained,
            removed_mm2: mask.area() - left.area(),
            stop,
        },
        mask: left,
        stop,
    }
}

#[derive(Default)]
struct Reach {
    short: HashSet<[u64; 2]>,
    full: HashSet<[u64; 2]>,
}

impl Reach {
    fn record(&mut self, mask: &Mask, draft: &Draft, full: bool) {
        let set = if full {
            &mut self.full
        } else {
            &mut self.short
        };
        set.extend(
            mask.removed_points(&draft.mask)
                .map(|point| point.map(f64::to_bits)),
        );
    }

    fn emit(&self, level: usize, stock: &Stock) {
        for (kind, points) in [("short", &self.short), ("full", &self.full)] {
            let mut points: Vec<_> = points
                .iter()
                .map(|p| stock.world(p.map(f64::from_bits)))
                .collect();
            points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            if !points.is_empty() {
                eprintln!(
                    "s5 bite probe {}",
                    serde_json::json!({"level":level, "kind":kind, "cells_world_mm":points})
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Station {
    pose: Point,
    basis: Point,
    access: f64,
    chained: bool,
    incoming_cut: Option<Point>,
}

fn draft(
    search: &mut Search<'_>,
    stock: &Stock,
    mask: &Mask,
    shape: &Shape,
    station: Station,
    family: Option<Family>,
    reach: &mut Option<Reach>,
    radius: f64,
    aim: f64,
) -> Result<(f64, Draft), Refusal> {
    let request = Request {
        pose: station.pose,
        prior: HeadingPrior::Free(station.basis),
        aim,
        start_ceiling: aim * 1.10,
        allow_finish: false,
        target: Some(mask),
    };
    let offers = search.proposals(stock, request, usize::MAX)?;
    let mut best = None;
    let mut failure = Refusal::NoRemoval;
    for first in offers {
        if family.is_some_and(|family| !family.permits(station.pose, first.heading, radius / 16.0))
        {
            failure = Refusal::Family;
            continue;
        }
        let mut trial = extend(
            search,
            stock,
            mask,
            shape,
            station.pose,
            first,
            station.chained,
            aim,
        );
        if trial.stop == Refusal::WorkLimit {
            failure = Refusal::WorkLimit;
            break;
        }
        let length = trial.stroke.length();
        let enough_length =
            trial.stroke.cuts.len() >= 2 && length >= MIN_STROKE_LENGTH_IN_RADII * radius;
        let enough_area =
            trial.stroke.removed_mm2 >= MIN_STROKE_AREA_IN_SQUARE_RADII * radius.powi(2);
        if !enough_length || !enough_area {
            if let Some(reach) = reach
                && !shape.leaves_strip(mask, &trial.mask)
            {
                reach.record(mask, &trial, false);
            }
            failure = if trial.stroke.removed_mm2 <= 0.0 {
                trial.stop
            } else if !enough_length {
                Refusal::ShortStroke
            } else {
                Refusal::Minimum
            };
            continue;
        }
        if let Err(reason) = normalize_stroke(search, stock, mask, &mut trial) {
            failure = reason;
            continue;
        }
        // A stationary start has no link command to divide the preceding
        // ordinary cut from the bite. Reject a merge across that seam.
        if station.incoming_cut.is_some_and(|from| {
            post_extends_line(stock, from, station.pose, trial.stroke.cuts[0].offer.point)
        }) {
            failure = Refusal::Access;
            continue;
        }
        let length = trial.stroke.length();
        if length < MIN_STROKE_LENGTH_IN_RADII * radius
            || trial.stroke.removed_mm2 < MIN_STROKE_AREA_IN_SQUARE_RADII * radius.powi(2)
        {
            failure = Refusal::Minimum;
            continue;
        }
        let score = trial.stroke.removed_mm2 / (station.access + 2.0 * length);
        if reach.is_none()
            && best
                .as_ref()
                .is_some_and(|(score_best, _)| score <= *score_best)
        {
            continue;
        }
        if shape.leaves_strip(mask, &trial.mask) {
            failure = Refusal::Sliver;
            continue;
        }
        if let Err(reason) = search.certify_stroke(
            stock,
            trial
                .stroke
                .cuts
                .iter_mut()
                .map(|cut| (cut.from, &mut cut.offer)),
        ) {
            failure = reason;
            continue;
        }
        if let Some(reach) = reach {
            reach.record(mask, &trial, true);
        }
        if best
            .as_ref()
            .is_none_or(|(score_best, _)| score > *score_best)
        {
            best = Some((score, trial));
        }
    }
    best.ok_or(failure)
}

pub(super) struct Sweep {
    pub(super) strokes: Vec<Stroke>,
    pub(super) return_path: Vec<Point>,
    pub(super) stock: Stock,
    pub(super) mask: Mask,
    pub(super) family: Option<Family>,
    pub(super) attempts: usize,
    pub(super) station_hits: usize,
    pub(super) refusals: [usize; Refusal::ALL.len()],
}

impl Sweep {
    fn reject(&mut self, reason: Refusal) {
        if let Some(index) = Refusal::ALL.iter().position(|&r| r == reason) {
            self.refusals[index] += 1;
        }
    }
}

pub(super) struct SweepRequest<'a> {
    pub(super) shape: &'a Shape,
    pub(super) border: &'a [Point],
    pub(super) tangent: Point,
    pub(super) incoming_cut: Option<Point>,
    pub(super) family: Option<Family>,
    pub(super) aim: f64,
    pub(super) radius: f64,
    pub(super) step: f64,
    pub(super) trace_level: usize,
}

pub(super) fn solve(
    search: &mut Search<'_>,
    stock: Stock,
    mask: Mask,
    request: SweepRequest<'_>,
) -> Sweep {
    let SweepRequest {
        shape,
        border,
        tangent,
        incoming_cut,
        family,
        aim,
        radius,
        step,
        trace_level,
    } = request;
    let end = border[border.len() - 1];
    let mut tree = Tree::new(end, tangent);
    let mut eligible = vec![0];
    let mut parent = 0;
    let mut restricted_border = false;
    let border_reach = radius + step;
    for edge in border.windows(2).rev() {
        let [a, b] = [edge[0], edge[1]];
        if !stock.full_height(a, b) || stock.legal_world(a, b).is_err() {
            break;
        }
        if !stock.posted_border_clear(a, b) {
            restricted_border = true;
            break;
        }
        parent = tree.push(parent, a, unit(sub(b, a)));
        if mask.border(a, border_reach) {
            eligible.push(parent);
        }
    }
    let original_nodes = tree.len();
    let mut result = Sweep {
        strokes: Vec::new(),
        return_path: Vec::new(),
        stock,
        mask,
        family,
        attempts: 0,
        station_hits: 0,
        refusals: [0; Refusal::ALL.len()],
    };
    if restricted_border {
        result.reject(Refusal::Access);
    }
    let mut current = 0;
    let mut rejected = HashSet::new();
    let mut reach = std::env::var_os("S5_TRACE_BITE_REACH")
        .is_some()
        .then(Reach::default);
    let min_area = MIN_STROKE_AREA_IN_SQUARE_RADII * radius.powi(2);
    while result.mask.area() >= min_area && search.probes < search.limit {
        let distances = tree.distances(current);
        eligible.sort_by(|&a, &b| {
            shape
                .stage(tree.point(a))
                .cmp(&shape.stage(tree.point(b)))
                .then_with(|| distances[a].total_cmp(&distances[b]))
                .then(a.cmp(&b))
        });
        let fingerprint = result.stock.fingerprint(&result.mask);
        let mut best = None;
        for &station in &eligible {
            let key = (station, fingerprint);
            if rejected.contains(&key) {
                result.station_hits += 1;
                continue;
            }
            result.attempts += 1;
            let at = Station {
                pose: tree.point(station),
                basis: tree.tangent(station),
                access: distances[station],
                chained: station >= original_nodes,
                incoming_cut: incoming_cut.filter(|_| station == 0 && result.strokes.is_empty()),
            };
            let offer = draft(
                search,
                &result.stock,
                &result.mask,
                shape,
                at,
                result.family,
                &mut reach,
                radius,
                aim,
            );
            match offer {
                Ok((score, trial)) => {
                    if best.as_ref().is_none_or(|(prior, _, _)| score > *prior) {
                        best = Some((score, station, trial));
                    }
                }
                Err(reason) => {
                    result.reject(reason);
                    if reason == Refusal::WorkLimit {
                        break;
                    }
                    rejected.insert(key);
                }
            }
        }
        let Some((_, station, mut next)) = best else {
            break;
        };
        next.stroke.access = tree.route(current, station);
        current = station;
        let first = &next.stroke.cuts[0];
        result.family = Some(Family::followed_by(
            result.family,
            first.from,
            first.offer.heading,
        ));
        let mut tail = station;
        for cut in &next.stroke.cuts {
            tail = tree.push(tail, cut.offer.point, cut.offer.heading);
            eligible.push(tail);
        }
        result.stock = next.stock;
        result.mask = next.mask;
        result.strokes.push(next.stroke);
    }
    result.return_path = tree.route(current, 0);
    if let Some(reach) = reach {
        reach.emit(trace_level, &result.stock);
    }
    result
}

pub(super) fn preserves_shape(mut stock: Mask, sweep: &Sweep, radius: f64, aim_rad: f64) -> bool {
    let shape = Shape::new(&stock, radius, aim_rad);
    for stroke in &sweep.strokes {
        let before = stock.clone();
        for cut in &stroke.cuts {
            stock.remove(&stock.cells(cut.from, cut.offer.point));
        }
        if shape.leaves_strip(&before, &stock) {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[path = "bite/tests.rs"]
mod tests;
