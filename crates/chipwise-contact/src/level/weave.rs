//! Directed contour extraction from transverse chart fibres.

use std::collections::BTreeMap;

use chipwise_geom::{
    Aabb2, Point2, Polyline3, Unit3,
    plane2d::{Contour2, Region2, Seg2},
    tolerance::{ToleranceBudget, ToleranceStage},
};
use rayon::prelude::*;
use serde::Serialize;

use super::{Fibre, FibreDirection, LevelChart};
use crate::ContactError;

const MAX_GRID_CELLS: usize = 4_000_000;
// The budget is local to an initial grid cell so a persistently ambiguous
// patch cannot consume the work available to neighbouring cells.
const MAX_CELL_WORK: usize = 8192;
const MAX_CELL_DEPTH: usize = 48;
const MAX_CLIP_WORK: usize = 131_072;

/// Spacing and feature scale for level extraction, in chart millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LevelOptions {
    /// Upper bound on the spacing between initial parallel fibres.
    pub initial_spacing: f64,
    /// Feature-size target. The initial edge spacing is at most half this
    /// value. An open connected feature whose chart envelope exceeds that
    /// spacing on either axis crosses an initial fibre.
    pub min_feature: f64,
}

impl Default for LevelOptions {
    fn default() -> Self {
        Self {
            initial_spacing: 1.0,
            min_feature: 2.0,
        }
    }
}

/// A directed blocked boundary with blocked material on its left.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LevelLoop {
    /// Developed chart vertices, including the closing vertex. A zero
    /// winding loop has exactly equal first and last chart vertices.
    pub chart: Vec<Point2>,
    /// Part-frame programmed tip positions, including exact closure.
    pub tips: Polyline3,
    /// Tool axis at each retained tip vertex, in the same order as `tips`.
    pub axes: Vec<Unit3>,
    /// Turns about the periodic chart coordinate. Positive follows increasing
    /// chart Y. The final Y is the initial Y plus this many periods.
    pub winding: i32,
    /// Index of the immediately enclosing contractible boundary, or the
    /// lower-X winding boundary for a contractible loop in a winding band.
    /// Winding boundaries have no parent.
    pub parent: Option<usize>,
}

/// Diagnostics for a level construction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct LevelStats {
    /// Number of closed boundaries returned, including domain clipping.
    pub loop_count: usize,
    /// Certified displacement bound for accepted chords, including the
    /// chart-to-part lift error where applicable.
    pub max_chord_deviation: f64,
    /// Number of initial and adaptive fibre casts.
    pub fibres_cast: usize,
}

/// Why a chart patch has no certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum UnresolvedReason {
    /// The chart could not certify the blocked set along a fibre.
    Fibre,
    /// Independently computed edge phase or cycle topology did not agree.
    Topology,
    /// The cell refinement limit was reached before resolving a chord.
    Refinement,
}

/// Bounding chart rectangle (or line) of a patch lacking a certificate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct UnresolvedSpot {
    /// Bounds of the unresolved patch, in the base chart strip.
    pub bounds: Aabb2,
    /// The check that could not be resolved.
    pub reason: UnresolvedReason,
}

/// Blocked boundaries and the complementary rectangular-domain region.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LevelResult {
    /// Closed directed blocked boundaries in deterministic order.
    pub loops: Vec<LevelLoop>,
    /// Clipped blocked region for a planar chart with resolved topology.
    pub blocked: Option<Region2>,
    /// Domain minus the blocked region for a planar chart with resolved topology.
    pub free: Option<Region2>,
    /// Counts and chart chord bounds.
    pub stats: LevelStats,
    /// Patches without a certificate. A nonempty list precludes using the
    /// supplied boundaries as the complete classified region.
    pub unresolved: Vec<UnresolvedSpot>,
}

#[derive(Clone, Copy)]
struct Cut {
    t: f64,
    enters: bool,
}

#[derive(Clone, Default)]
struct Edge {
    start: bool,
    cuts: Vec<Cut>,
}

impl Edge {
    fn from_fibre(fibre: &Fibre, [lo, hi]: [f64; 2]) -> Self {
        let mut edge = Self::default();
        let first = fibre.blocked.partition_point(|&[_, b]| b <= lo);
        for &[a, b] in &fibre.blocked[first..] {
            if a >= hi {
                break;
            }
            if a == b {
                continue;
            }
            if a <= lo {
                edge.start = true;
            } else {
                edge.cuts.push(Cut { t: a, enters: true });
            }
            if b < hi {
                edge.cuts.push(Cut {
                    t: b,
                    enters: false,
                });
            }
        }
        edge
    }

    fn slice(&self, lo: f64, hi: f64) -> Self {
        let first = self.cuts.partition_point(|cut| cut.t <= lo);
        let last = self.cuts.partition_point(|cut| cut.t < hi);
        Self {
            start: self.start ^ !first.is_multiple_of(2),
            cuts: self.cuts[first..last].to_vec(),
        }
    }

    fn end(&self) -> bool {
        self.start ^ !self.cuts.len().is_multiple_of(2)
    }

    fn at(&self, t: f64) -> bool {
        self.start
            ^ !self
                .cuts
                .partition_point(|cut| cut.t <= t)
                .is_multiple_of(2)
    }
}

#[derive(Clone, Copy)]
struct Chord {
    from: Point2,
    to: Point2,
}

impl Chord {
    fn reversed(self) -> Self {
        Self {
            from: self.to,
            to: self.from,
        }
    }
}

#[derive(Clone, Copy)]
struct Crossing {
    point: Point2,
    enters: bool,
    edge: usize,
}

struct Cell {
    bounds: Aabb2,
    // Both X edges are stored in increasing X, both Y edges in increasing Y.
    edges: [Edge; 4],
}

fn edge_point(edge: usize, bounds: Aabb2, t: f64) -> Point2 {
    match edge {
        0 => Point2::new(t, bounds.min.y),
        1 => Point2::new(bounds.max.x, t),
        2 => Point2::new(t, bounds.max.y),
        _ => Point2::new(bounds.min.x, t),
    }
}

fn edge_limits(edge: usize, bounds: Aabb2) -> [f64; 2] {
    let coordinate = edge % 2;
    [bounds.min[coordinate], bounds.max[coordinate]]
}

impl Cell {
    fn phases_match(&self) -> bool {
        let [bottom, right, top, left] = &self.edges;
        bottom.start == left.start
            && bottom.end() == right.start
            && right.end() == top.end()
            && top.start == left.end()
    }

    fn crossings(&self) -> Vec<Crossing> {
        let mut crossings = Vec::new();
        for (edge, data) in self.edges.iter().enumerate() {
            let range = crossings.len();
            crossings.extend(data.cuts.iter().map(|cut| Crossing {
                point: edge_point(edge, self.bounds, cut.t),
                enters: cut.enters ^ (edge >= 2),
                edge,
            }));
            if edge >= 2 {
                crossings[range..].reverse();
            }
        }
        crossings
    }

    fn division_axis(&self, crossings: &[Crossing]) -> usize {
        if let [a, b] = crossings {
            if a.edge == b.edge {
                return a.edge % 2;
            }
            // Trim a narrow strip around a nearly axis-aligned chord while
            // retaining the long span in its tangent direction.
            let delta = (a.point - b.point).abs();
            let size = self.bounds.max - self.bounds.min;
            if delta.x >= size.x * 0.9 && delta.y < size.y * 0.3 {
                return 1;
            }
            if delta.y >= size.y * 0.9 && delta.x < size.x * 0.3 {
                return 0;
            }
        }
        let size = self.bounds.max - self.bounds.min;
        usize::from(size.y > size.x)
    }

    fn split(&self, axis: usize, mid: f64, cross: Edge) -> [Self; 2] {
        let [bottom, right, top, left] = &self.edges;
        let mut low = self.bounds;
        let mut high = self.bounds;
        low.max[axis] = mid;
        high.min[axis] = mid;
        let edges = if axis == 0 {
            [
                [
                    bottom.slice(low.min.x, mid),
                    cross.clone(),
                    top.slice(low.min.x, mid),
                    left.clone(),
                ],
                [
                    bottom.slice(mid, high.max.x),
                    right.clone(),
                    top.slice(mid, high.max.x),
                    cross,
                ],
            ]
        } else {
            [
                [
                    bottom.clone(),
                    right.slice(low.min.y, mid),
                    cross.clone(),
                    left.slice(low.min.y, mid),
                ],
                [
                    cross,
                    right.slice(mid, high.max.y),
                    top.clone(),
                    left.slice(mid, high.max.y),
                ],
            ]
        };
        let [lower, upper] = edges;
        [
            Self {
                bounds: low,
                edges: lower,
            },
            Self {
                bounds: high,
                edges: upper,
            },
        ]
    }
}

#[derive(Default)]
struct Weave {
    contact: Vec<Chord>,
    blocked_edges: Vec<Chord>,
    free_edges: Vec<Chord>,
    unresolved: Vec<UnresolvedSpot>,
    max_chord_deviation: f64,
    fibres_cast: usize,
}

impl Weave {
    fn extend(&mut self, mut other: Self) {
        self.contact.append(&mut other.contact);
        self.blocked_edges.append(&mut other.blocked_edges);
        self.free_edges.append(&mut other.free_edges);
        self.unresolved.append(&mut other.unresolved);
        self.max_chord_deviation = self.max_chord_deviation.max(other.max_chord_deviation);
        self.fibres_cast += other.fibres_cast;
    }

    fn report(&mut self, bounds: Aabb2, reason: UnresolvedReason) {
        self.unresolved.push(UnresolvedSpot { bounds, reason });
    }

    fn border(&mut self, cell: &Cell, edge: usize) {
        let data = &cell.edges[edge];
        let [lo, hi] = edge_limits(edge, cell.bounds);
        let mut a = lo;
        let mut blocked = data.start;
        for b in data.cuts.iter().map(|cut| cut.t).chain([hi]) {
            let mut chord = Chord {
                from: edge_point(edge, cell.bounds, a),
                to: edge_point(edge, cell.bounds, b),
            };
            if edge >= 2 {
                chord = chord.reversed();
            }
            if blocked {
                self.blocked_edges.push(chord);
            } else {
                self.free_edges.push(chord);
            }
            a = b;
            blocked = !blocked;
        }
    }
}

fn grid_axis(lo: f64, hi: f64, step: f64, periodic: bool) -> Option<Vec<f64>> {
    // Shift internal fibres off common exact feature and corner coordinates.
    // Even the longest edge of the shifted grid obeys the requested spacing.
    const SHIFT: f64 = 0.173_205_080_756_887_7;
    let n = (((hi - lo) / step) * (1.0 + SHIFT)).ceil() as usize;
    let n = n.max(if periodic { 3 } else { 1 });
    if n > MAX_GRID_CELLS {
        return None;
    }
    let delta = (hi - lo) / n as f64;
    let grid: Vec<_> = std::iter::once(lo)
        .chain((1..n).map(|i| delta.mul_add(i as f64 + SHIFT, lo)))
        .chain([hi])
        .collect();
    grid.windows(2)
        .all(|pair| pair[0] < pair[1])
        .then_some(grid)
}

fn grid_error<C: LevelChart + ?Sized>(
    chart: &C,
    point: Point2,
    what: &'static str,
) -> ContactError {
    ContactError::InvalidGrid {
        location: chart
            .pose(point)
            .map_or(chipwise_geom::Point3::ZERO, |p| p.tip),
        what,
    }
}

fn checked_fibres<C: LevelChart + ?Sized>(
    chart: &C,
    direction: FibreDirection,
    fixed: &[f64],
    limits: [f64; 2],
) -> Result<Vec<Fibre>, ContactError> {
    let fibres = chart.fibres(direction, fixed, limits)?;
    let valid_interval = |[lo, hi]: [f64; 2]| {
        lo.is_finite() && hi.is_finite() && limits[0] <= lo && lo <= hi && hi <= limits[1]
    };
    if fibres.len() != fixed.len()
        || fibres.iter().any(|f| {
            f.blocked
                .iter()
                .copied()
                .any(|range| !valid_interval(range))
                || f.unresolved
                    .iter()
                    .copied()
                    .any(|range| !valid_interval(range))
                || f.blocked.windows(2).any(|pair| pair[0][1] >= pair[1][0])
        })
    {
        return Err(grid_error(
            chart,
            Point2::ZERO,
            "A chart returned invalid fibre intervals",
        ));
    }
    Ok(fibres)
}

fn note_fibre(work: &mut Weave, direction: FibreDirection, fixed: f64, fibre: &Fibre) {
    let point = |t| match direction {
        FibreDirection::X => Point2::new(t, fixed),
        FibreDirection::Y => Point2::new(fixed, t),
    };
    for &[lo, hi] in &fibre.unresolved {
        work.report(
            Aabb2 {
                min: point(lo),
                max: point(hi),
            },
            UnresolvedReason::Fibre,
        );
    }
}

fn chord_bound(bounds: Aabb2, a: Point2, b: Point2) -> f64 {
    let d = b - a;
    let distance = |point: Point2| {
        let t = ((point - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
        (point - (a + t * d)).length()
    };
    [
        bounds.min,
        Point2::new(bounds.min.x, bounds.max.y),
        bounds.max,
        Point2::new(bounds.max.x, bounds.min.y),
    ]
    .into_iter()
    .map(distance)
    .fold(0.0, f64::max)
}

#[derive(Clone, Copy)]
struct ClippedEnd {
    t: f64,
    edge: usize,
}

// Intersect the entire side line with the cell, extending beyond the tube
// corners. A certified line cannot be bypassed within this cell.
fn clip_line(cell: &Cell, origin: Point2, along: Point2) -> Option<[ClippedEnd; 2]> {
    let mut lower = ClippedEnd {
        t: f64::NEG_INFINITY,
        edge: 0,
    };
    let mut upper = ClippedEnd {
        t: f64::INFINITY,
        edge: 0,
    };
    for (axis, [min_edge, max_edge]) in [[3, 1], [0, 2]].into_iter().enumerate() {
        if along[axis] == 0.0 {
            if origin[axis] < cell.bounds.min[axis] || origin[axis] > cell.bounds.max[axis] {
                return None;
            }
            continue;
        }
        let mut a = ClippedEnd {
            t: (cell.bounds.min[axis] - origin[axis]) / along[axis],
            edge: min_edge,
        };
        let mut b = ClippedEnd {
            t: (cell.bounds.max[axis] - origin[axis]) / along[axis],
            edge: max_edge,
        };
        if a.t > b.t {
            std::mem::swap(&mut a, &mut b);
        }
        if a.t > lower.t {
            lower = a;
        }
        if b.t < upper.t {
            upper = b;
        }
    }
    (lower.t < upper.t).then_some([lower, upper])
}

fn tube_bound<C: LevelChart + ?Sized>(
    chart: &C,
    cell: &Cell,
    [a, b]: [Point2; 2],
    tolerance: f64,
    numerical: f64,
    work: &mut Weave,
) -> Result<Option<f64>, ContactError> {
    let Some(tangent) = (b - a).try_normalize() else {
        return Ok(None);
    };
    let normal = tangent.perp();
    let guard = numerical
        + 32.0
            * f64::EPSILON
            * cell
                .bounds
                .min
                .abs()
                .max(cell.bounds.max.abs())
                .max_element();
    let padding = (tolerance - 2.0 * guard) * std::f64::consts::FRAC_1_SQRT_2;
    if padding <= guard {
        return Ok(None);
    }
    for (origin, along) in [
        (a + padding * normal, tangent),
        (a - padding * normal, tangent),
        (a - padding * tangent, normal),
        (b + padding * tangent, normal),
    ] {
        let Some([lo, hi]) = clip_line(cell, origin, along) else {
            continue;
        };
        let point =
            |end: ClippedEnd| (origin + end.t * along).clamp(cell.bounds.min, cell.bounds.max);
        let phase = |end: ClippedEnd| {
            let t = point(end)[end.edge % 2];
            let edge = &cell.edges[end.edge];
            (!edge.cuts.iter().any(|cut| (cut.t - t).abs() <= guard)).then(|| edge.at(t))
        };
        let Some(blocked) = phase(lo).filter(|expected| phase(hi) == Some(*expected)) else {
            return Ok(None);
        };
        let [from, to] = [point(lo), point(hi)];
        let length = (to - from).length();
        if length <= guard {
            return Ok(None);
        }
        let fibre = match chart.linear_fibre(from, to) {
            Ok(Some(fibre)) => fibre,
            Ok(None) => return Ok(None),
            Err(ContactError::Precision { .. }) => {
                work.fibres_cast += 1;
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        work.fibres_cast += 1;
        let uniform = if blocked {
            fibre.blocked.as_slice() == [[0.0, length]]
        } else {
            fibre.blocked.is_empty()
        };
        if !uniform || !fibre.unresolved.is_empty() {
            return Ok(None);
        }
    }
    Ok(Some(chipwise_trig::hypot(padding, padding) + guard))
}

fn strip_bound<C: LevelChart + ?Sized>(
    chart: &C,
    cell: &Cell,
    [a, b]: [Crossing; 2],
    tolerance: f64,
    numerical: f64,
    work: &mut Weave,
) -> Result<Option<f64>, ContactError> {
    if a.edge.abs_diff(b.edge) != 2 {
        return Ok(None);
    }
    // The chord spans the cell in the fibre direction, so equal parameters
    // on the chord and the boundary are at most this strip width apart.
    let lateral = a.edge % 2;
    let along = 1 - lateral;
    let lower = a.point[lateral].min(b.point[lateral]);
    let upper = a.point[lateral].max(b.point[lateral]);
    let span = upper - lower;
    let guard = numerical
        + 32.0
            * f64::EPSILON
            * cell
                .bounds
                .min
                .abs()
                .max(cell.bounds.max.abs())
                .max_element();
    let padding = tolerance - span - 2.0 * guard;
    if padding <= guard {
        return Ok(None);
    }
    let mut fixed = Vec::with_capacity(2);
    let mut phases = Vec::with_capacity(2);
    for coordinate in [lower - padding, upper + padding] {
        if coordinate <= cell.bounds.min[lateral] || coordinate >= cell.bounds.max[lateral] {
            continue;
        }
        let phase = |edge: usize| {
            let edge = &cell.edges[edge];
            (!edge
                .cuts
                .iter()
                .any(|cut| (cut.t - coordinate).abs() <= guard))
            .then(|| edge.at(coordinate))
        };
        let Some(blocked) = phase(a.edge).filter(|expected| phase(b.edge) == Some(*expected))
        else {
            return Ok(None);
        };
        fixed.push(coordinate);
        phases.push(blocked);
    }
    if fixed.is_empty() {
        return Ok(Some(span + padding + guard));
    }
    let direction = if along == 0 {
        FibreDirection::X
    } else {
        FibreDirection::Y
    };
    let limits = [cell.bounds.min[along], cell.bounds.max[along]];
    work.fibres_cast += fixed.len();
    let fibres = match checked_fibres(chart, direction, &fixed, limits) {
        Ok(fibres) => fibres,
        Err(ContactError::Precision { .. }) => return Ok(None),
        Err(error) => return Err(error),
    };
    for (fibre, blocked) in fibres.iter().zip(phases) {
        let uniform = if blocked {
            fibre.blocked.as_slice() == [limits]
        } else {
            fibre.blocked.is_empty()
        };
        if !uniform || !fibre.unresolved.is_empty() {
            return Ok(None);
        }
    }
    Ok(Some(span + padding + guard))
}

fn record_chord(work: &mut Weave, a: Crossing, b: Crossing, bound: f64) {
    let edge = Chord {
        from: a.point,
        to: b.point,
    };
    work.contact
        .push(if a.enters { edge.reversed() } else { edge });
    work.max_chord_deviation = work.max_chord_deviation.max(bound);
}

fn same_edge_pair<C: LevelChart + ?Sized>(
    chart: &C,
    work: &mut Weave,
    cell: &Cell,
    [a, b]: [Crossing; 2],
    diameter: f64,
    tolerance: f64,
) -> Result<bool, ContactError> {
    if a.edge != b.edge || a.point == b.point || diameter > tolerance {
        return Ok(false);
    }
    // The cell contains both the true arc and the replacement. Put the
    // intermediate vertex strictly inside the cell so that a neighbour
    // sharing both roots can build its own arc without overlapping ours.
    let middle = a.point.midpoint(b.point).midpoint(cell.bounds.center());
    if !middle.cmpgt(cell.bounds.min).all() || !middle.cmplt(cell.bounds.max).all() {
        return Ok(false);
    }
    let bound = diameter
        + lift_deviation(chart, a.point, middle)?.max(lift_deviation(chart, middle, b.point)?);
    if bound > tolerance {
        return Ok(false);
    }
    record_chord(work, a, Crossing { point: middle, ..b }, bound);
    record_chord(work, Crossing { point: middle, ..a }, b, bound);
    Ok(true)
}

fn lift_deviation<C: LevelChart + ?Sized>(
    chart: &C,
    from: Point2,
    to: Point2,
) -> Result<f64, ContactError> {
    let bound = chart.lift_chord_deviation(from, to);
    if bound >= 0.0 {
        Ok(bound)
    } else {
        Err(grid_error(chart, from, "Invalid chart lift chord bound"))
    }
}

fn refine_domain_edges<C: LevelChart + ?Sized>(
    chart: &C,
    work: &mut Weave,
    tolerance: f64,
) -> Result<(), ContactError> {
    let fixed = std::mem::take(&mut work.blocked_edges);
    let mut stack = Vec::new();
    for edge in fixed {
        stack.push((edge, 0));
        let mut remaining = MAX_CLIP_WORK;
        while let Some((edge, depth)) = stack.pop() {
            let bound = lift_deviation(chart, edge.from, edge.to)?;
            if bound <= tolerance {
                work.max_chord_deviation = work.max_chord_deviation.max(bound);
                work.blocked_edges.push(edge);
                continue;
            }
            let mid = edge.from.midpoint(edge.to);
            if remaining == 0 || depth == MAX_CELL_DEPTH || mid == edge.from || mid == edge.to {
                work.report(
                    Aabb2::from_points([edge.from, edge.to]),
                    UnresolvedReason::Refinement,
                );
                break;
            }
            remaining -= 1;
            stack.push((Chord { from: mid, ..edge }, depth + 1));
            stack.push((Chord { to: mid, ..edge }, depth + 1));
        }
        stack.clear();
    }
    Ok(())
}

fn resolve<C: LevelChart + ?Sized>(
    chart: &C,
    cell: &Cell,
    work: &mut Weave,
    tolerance: f64,
    numerical: f64,
    remaining: &mut usize,
    depth: usize,
) -> Result<(), ContactError> {
    let bounds = cell.bounds;
    let crossings = cell.crossings();
    if !cell.phases_match() {
        work.report(bounds, UnresolvedReason::Topology);
        return Ok(());
    }
    if crossings.is_empty() {
        if chart
            .cell_status(bounds)?
            .is_some_and(|blocked| blocked != cell.edges[0].start)
        {
            work.report(bounds, UnresolvedReason::Topology);
        }
        return Ok(());
    }
    if *remaining == 0 || depth == MAX_CELL_DEPTH {
        work.report(bounds, UnresolvedReason::Refinement);
        return Ok(());
    }
    *remaining -= 1;
    let Some(stretch) = chart
        .metric_stretch(bounds)
        .filter(|v| v.is_finite() && *v > 0.0)
    else {
        work.report(bounds, UnresolvedReason::Refinement);
        return Ok(());
    };
    let periodic = chart.periods().is_some_and(|p| p.y != 0.0);
    if let [a, b] = crossings.as_slice()
        && a.edge != b.edge
    {
        let bound = (chord_bound(bounds, a.point, b.point) + numerical) * stretch;
        let lift = lift_deviation(chart, a.point, b.point)?;
        if bound + lift <= tolerance {
            record_chord(work, *a, *b, bound + lift);
            return Ok(());
        }
        if !periodic
            && bound > 2.0 * tolerance
            && let Some(bound) = tube_bound(
                chart,
                cell,
                [a.point, b.point],
                (tolerance - lift) / stretch,
                numerical,
                work,
            )?
        {
            record_chord(work, *a, *b, bound * stretch + lift);
            return Ok(());
        }
        if periodic
            && lift <= 0.5 * tolerance
            && bound > 2.0 * tolerance
            && let Some(bound) = strip_bound(
                chart,
                cell,
                [*a, *b],
                (tolerance - lift) / stretch,
                numerical,
                work,
            )?
        {
            record_chord(work, *a, *b, bound * stretch + lift);
            return Ok(());
        }
    }
    let diameter = ((bounds.max - bounds.min).length() + numerical) * stretch;
    if let [a, b] = crossings.as_slice()
        && same_edge_pair(chart, work, cell, [*a, *b], diameter, tolerance)?
    {
        return Ok(());
    }
    if diameter <= tolerance && crossings.len() == 4 {
        let center = match chart.blocked(bounds.center()) {
            Ok(center) => center,
            Err(ContactError::Precision { .. }) => {
                work.report(bounds, UnresolvedReason::Topology);
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        // Pair around the two perimeter arcs that have the opposite phase
        // to the centre. This creates disjoint chords in their boundary order.
        let pairs: Vec<_> = crossings
            .iter()
            .copied()
            .zip(crossings.iter().copied().cycle().skip(1))
            .filter(|(a, _)| a.enters != center)
            .collect();
        let bounds = pairs
            .iter()
            .map(|(a, b)| lift_deviation(chart, a.point, b.point).map(|bound| diameter + bound))
            .collect::<Result<Vec<_>, _>>()?;
        if pairs
            .iter()
            .zip(&bounds)
            .all(|((a, b), &bound)| a.edge != b.edge && bound <= tolerance)
        {
            for ((a, b), bound) in pairs.into_iter().zip(bounds) {
                record_chord(work, a, b, bound);
            }
            return Ok(());
        }
    }

    let primary = if periodic && lift_deviation(chart, bounds.min, bounds.max)? > 0.5 * tolerance {
        1
    } else {
        cell.division_axis(&crossings)
    };
    for axis in [primary, 1 - primary] {
        let [lo, hi] = [bounds.min[axis], bounds.max[axis]];
        let (a, b) = match axis {
            0 => (&cell.edges[0], &cell.edges[2]),
            _ => (&cell.edges[3], &cell.edges[1]),
        };
        let other = 1 - axis;
        let direction = if other == 0 {
            FibreDirection::X
        } else {
            FibreDirection::Y
        };
        let limits = [bounds.min[other], bounds.max[other]];
        for fraction in [0.5, 0.4375, 0.5625, 0.25, 0.75] {
            let mid = (hi - lo).mul_add(fraction, lo);
            if hi - lo <= 4.0 * numerical || mid <= lo || mid >= hi {
                break;
            }
            if a.cuts
                .iter()
                .chain(&b.cuts)
                .any(|cut| (cut.t - mid).abs() <= numerical)
            {
                continue;
            }
            work.fibres_cast += 1;
            let mut casts = match checked_fibres(chart, direction, &[mid], limits) {
                Ok(casts) => casts,
                Err(ContactError::Precision { .. }) => continue,
                Err(error) => return Err(error),
            };
            let Some(fibre) = casts.pop() else {
                return Err(grid_error(chart, bounds.min, "Missing chart fibre"));
            };
            // An inconclusive trial cut supplies no edge to share. Try
            // another cut while keeping the parent's verified edges intact.
            if !fibre.unresolved.is_empty() {
                continue;
            }
            let inside = Edge::from_fibre(&fibre, limits);
            if a.at(mid) != inside.start || b.at(mid) != inside.end() {
                continue;
            }
            for child in cell.split(axis, mid, inside) {
                resolve(
                    chart,
                    &child,
                    work,
                    tolerance,
                    numerical,
                    remaining,
                    depth + 1,
                )?;
            }
            return Ok(());
        }
    }
    work.report(bounds, UnresolvedReason::Refinement);
    Ok(())
}

struct Ring {
    vertices: Vec<Point2>,
    winding: i32,
}

type Node = [u64; 2];

fn node(p: Point2, seam: Option<[f64; 2]>) -> Node {
    let y = seam.map_or(p.y, |[lo, hi]| if p.y == hi { lo } else { p.y });
    [p.x, y].map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

#[derive(Default)]
struct Neighbours {
    incoming: Option<usize>,
    outgoing: Option<usize>,
    ambiguous: bool,
}

fn trace(chords: &[Chord], seam: Option<[f64; 2]>, period: f64) -> (Vec<Ring>, Vec<Aabb2>) {
    let mut nodes = BTreeMap::<Node, Neighbours>::new();
    for (i, &chord) in chords.iter().enumerate() {
        let start = nodes.entry(node(chord.from, seam)).or_default();
        start.ambiguous |= start.outgoing.replace(i).is_some();
        let end = nodes.entry(node(chord.to, seam)).or_default();
        end.ambiguous |= end.incoming.replace(i).is_some();
    }
    let mut unmatched: Vec<Aabb2> = nodes
        .iter()
        .filter(|(_, n)| n.ambiguous || n.incoming.is_none() || n.outgoing.is_none())
        .map(|(&[x, y], _)| {
            let point = Point2::new(f64::from_bits(x), f64::from_bits(y));
            Aabb2 {
                min: point,
                max: point,
            }
        })
        .collect();
    let mut rings = Vec::new();
    let mut visited = vec![false; chords.len()];
    for (start_index, start) in chords.iter().enumerate() {
        if visited[start_index] {
            continue;
        }
        let mut ring = Ring {
            vertices: vec![start.from],
            winding: 0,
        };
        let mut index = start_index;
        loop {
            if visited[index] {
                break;
            }
            visited[index] = true;
            let end = chords[index].to;
            ring.vertices
                .push(Point2::new(end.x, end.y + f64::from(ring.winding) * period));
            let next = &nodes[&node(end, seam)];
            let Some(outgoing) = next.outgoing.filter(|_| !next.ambiguous) else {
                break;
            };
            // The next edge shares this exact point in the quotient.
            let from = chords[outgoing].from;
            if let Some([lo, hi]) = seam {
                if end.y == hi && from.y == lo {
                    ring.winding += 1;
                } else if end.y == lo && from.y == hi {
                    ring.winding -= 1;
                }
            }
            if outgoing == start_index {
                if ring.vertices.len() < 4 || ring.winding.abs() > 1 {
                    unmatched.push(Aabb2::from_points(&ring.vertices));
                    break;
                }
                if let Some(last) = ring.vertices.last_mut() {
                    *last = Point2::new(
                        start.from.x,
                        start.from.y + f64::from(ring.winding) * period,
                    );
                }
                rings.push(ring);
                break;
            }
            index = outgoing;
        }
    }
    (rings, unmatched)
}

fn signed_area(points: &[Point2]) -> f64 {
    let anchor = points[0];
    0.5 * points
        .windows(2)
        .map(|p| (p[0] - anchor).perp_dot(p[1] - anchor))
        .sum::<f64>()
}

fn crossing_x(a: Point2, b: Point2, y: f64) -> f64 {
    ((y - a.y) / (b.y - a.y)).mul_add(b.x - a.x, a.x)
}

fn in_ring(ring: &Ring, p: Point2) -> bool {
    !ring
        .vertices
        .windows(2)
        .filter(|pair| {
            let [a, b] = [pair[0], pair[1]];
            (a.y > p.y) != (b.y > p.y) && p.x < crossing_x(a, b, p.y)
        })
        .count()
        .is_multiple_of(2)
}

fn in_lift(ring: &Ring, p: Point2, bounds: Aabb2, period: Option<f64>) -> bool {
    if !(bounds.min.x..=bounds.max.x).contains(&p.x) {
        return false;
    }
    if let Some(period) = period {
        let low = ((bounds.min.y - p.y) / period).ceil() as i64;
        let high = ((bounds.max.y - p.y) / period).floor() as i64;
        (low..=high).any(|k| in_ring(ring, p.with_y(p.y + k as f64 * period)))
    } else {
        bounds.contains_point(p) && in_ring(ring, p)
    }
}

fn winding_parent(rings: &[Ring], p: Point2, period: f64) -> Option<usize> {
    let mut left = None::<(f64, usize, bool)>;
    for (i, ring) in rings
        .iter()
        .enumerate()
        .filter(|(_, ring)| ring.winding != 0)
    {
        for pair in ring.vertices.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let decreasing = b.y < a.y;
            let (lo, hi) = if decreasing { (b, a) } else { (a, b) };
            let y = lo.y + (p.y - lo.y).rem_euclid(period);
            if y < hi.y {
                let x = crossing_x(lo, hi, y);
                if x < p.x && left.is_none_or(|(previous, ..)| x > previous) {
                    left = Some((x, i, decreasing));
                }
            }
        }
    }
    left.and_then(|(_, i, enters_blocked)| enters_blocked.then_some(i))
}

fn parents(rings: &[Ring], period: Option<f64>) -> Vec<Option<usize>> {
    let areas: Vec<_> = rings
        .iter()
        .map(|ring| signed_area(&ring.vertices).abs())
        .collect();
    let bounds: Vec<_> = rings
        .iter()
        .map(|ring| Aabb2::from_points(&ring.vertices))
        .collect();
    rings
        .iter()
        .enumerate()
        .map(|(i, ring)| {
            if ring.winding != 0 {
                return None;
            }
            let p = ring.vertices[0];
            (0..rings.len())
                .filter(|&j| rings[j].winding == 0 && areas[j] > areas[i])
                .filter(|&j| in_lift(&rings[j], p, bounds[j], period))
                .min_by(|&j, &k| areas[j].total_cmp(&areas[k]))
                .or_else(|| period.and_then(|period| winding_parent(rings, p, period)))
        })
        .collect()
}

fn region(rings: &[Ring], tolerance: f64) -> chipwise_geom::plane2d::Result<Region2> {
    let contours = rings
        .iter()
        .map(|ring| {
            let segments = ring
                .vertices
                .windows(2)
                .map(|p| Seg2::Line {
                    from: p[0],
                    to: p[1],
                })
                .collect();
            Contour2::new(segments, true, tolerance)
        })
        .collect::<Result<_, _>>()?;
    Region2::from_contours(contours, tolerance)
}

fn lift<C: LevelChart + ?Sized>(
    chart: &C,
    rings: Vec<Ring>,
    nesting: &[Option<usize>],
    work: &mut Weave,
) -> Result<Vec<LevelLoop>, ContactError> {
    let mut index_map = vec![None; rings.len()];
    let mut loops = Vec::with_capacity(rings.len());
    for (i, ring) in rings.into_iter().enumerate() {
        let mut points = Vec::with_capacity(ring.vertices.len());
        let mut axes = Vec::with_capacity(ring.vertices.len());
        for &vertex in &ring.vertices[..ring.vertices.len() - 1] {
            let pose = chart.pose(vertex)?;
            points.push(pose.tip);
            axes.push(pose.axis);
        }
        points.push(points[0]);
        axes.push(axes[0]);
        let Some(tips) = Polyline3::new(points)
            .ok()
            .filter(|tips| tips.points().len() == axes.len())
        else {
            work.report(
                Aabb2::from_points(&ring.vertices),
                UnresolvedReason::Topology,
            );
            continue;
        };
        index_map[i] = Some(loops.len());
        loops.push(LevelLoop {
            chart: ring.vertices,
            tips,
            axes,
            winding: ring.winding,
            parent: nesting[i],
        });
    }
    for boundary in &mut loops {
        let mut parent = boundary.parent;
        while let Some(i) = parent {
            if index_map[i].is_some() {
                break;
            }
            parent = nesting[i];
        }
        boundary.parent = parent.and_then(|i| index_map[i]);
    }
    Ok(loops)
}

/// Extracts the clipped blocked boundaries from a rectangular chart domain.
///
/// Initial transverse fibres expose components that extend across a grid
/// line with a nonzero-width interval. Components or holes hidden in one
/// initial cell, including ones only tangent to its edges, require a
/// refinement fibre intercept. Refinement inside each crossed cell reuses
/// its four edge intervals, so both children share exact crossing coordinates
/// without snapping. For a resolved two-crossing cell, the corners bound
/// the largest distance to its output chord. A chart that supplies oblique
/// fibres can use a narrower bound: the boundary path joining the roots
/// cannot escape a rectangle around the chord if the full cell cuts along
/// its four side lines have uniform phase. Opposite-edge crossings on a
/// periodic chart admit the same test with two transverse strip sides.
/// A cell smaller than the tolerance may join two crossings on the same
/// edge through an interior vertex. The cell diameter bounds both chords.
/// A four-crossing saddle uses the cell diameter and a centre phase query.
/// Each bound includes the chart's endpoint refinement tolerance and
/// applies to the contour seen by the fibres under the feature-size
/// assumption.
///
/// A periodic Y chart expects a domain exactly one period wide in Y. The
/// first and last X fibres share their crossings, so a cycle on the
/// cylinder lifts continuously through the seam. The chord certificate
/// includes the developed-coordinate error and the chart's lift interpolation
/// bound. The tip polyline and tool axes use the same lifted vertices.
pub fn build_level<C: LevelChart + ?Sized>(
    chart: &C,
    domain: Aabb2,
    options: &LevelOptions,
    budget: &ToleranceBudget,
) -> Result<LevelResult, ContactError> {
    let size = domain.max - domain.min;
    let periods = chart.periods();
    if periods.is_some_and(|period| period.x != 0.0) {
        return Err(grid_error(
            chart,
            domain.min,
            "Level loop extraction supports a periodic Y coordinate",
        ));
    }
    let period = periods.map(|p| p.y).filter(|&p| p != 0.0);
    let seam = period.map(|_| [domain.min.y, domain.max.y]);
    let numerical = chart.numerical_tolerance();
    let tolerance = budget.share(ToleranceStage::Contact);
    if !domain.min.is_finite()
        || !domain.max.is_finite()
        || domain.min.abs().max(domain.max.abs()).max_element() > 1e100
        || !size.is_finite()
        || size.min_element() <= 0.0
        || !options.initial_spacing.is_finite()
        || options.initial_spacing <= 0.0
        || !options.min_feature.is_finite()
        || options.min_feature <= 0.0
        || !numerical.is_finite()
        || numerical < 0.0
        || numerical >= tolerance
        || period.is_some_and(|p| {
            !p.is_finite() || p <= 0.0 || (size.y - p).abs() > 16.0 * f64::EPSILON * p
        })
    {
        return Err(grid_error(
            chart,
            domain.min,
            "Invalid level domain, period, spacing, or tolerance",
        ));
    }
    let step = options.initial_spacing.min(options.min_feature * 0.5);
    let invalid_grid = || {
        grid_error(
            chart,
            domain.min,
            "Level grid dimensions are unrepresentable",
        )
    };
    let xs = grid_axis(domain.min.x, domain.max.x, step, false).ok_or_else(invalid_grid)?;
    let ys =
        grid_axis(domain.min.y, domain.max.y, step, period.is_some()).ok_or_else(invalid_grid)?;
    if (xs.len() - 1).saturating_mul(ys.len() - 1) > MAX_GRID_CELLS {
        return Err(invalid_grid());
    }
    let x_limits = [domain.min.x, domain.max.x];
    let y_limits = [domain.min.y, domain.max.y];
    let x_fixed = &ys[..ys.len() - usize::from(seam.is_some())];
    let (rows, columns) = rayon::join(
        || checked_fibres(chart, FibreDirection::X, x_fixed, x_limits),
        || checked_fibres(chart, FibreDirection::Y, &xs, y_limits),
    );
    let rows = rows?;
    let columns = columns?;
    let mut work = Weave {
        fibres_cast: rows.len() + columns.len(),
        ..Weave::default()
    };
    for (&fixed, row) in ys.iter().zip(&rows) {
        note_fibre(&mut work, FibreDirection::X, fixed, row);
    }
    for (&fixed, column) in xs.iter().zip(&columns) {
        note_fibre(&mut work, FibreDirection::Y, fixed, column);
    }
    let blocks: Vec<Result<Weave, ContactError>> = ys
        .par_windows(2)
        .enumerate()
        .map(|(j, y)| {
            let mut work = Weave::default();
            for (i, x) in xs.windows(2).enumerate() {
                let bounds = Aabb2 {
                    min: Point2::new(x[0], y[0]),
                    max: Point2::new(x[1], y[1]),
                };
                let cell = Cell {
                    bounds,
                    edges: [
                        Edge::from_fibre(&rows[j], [x[0], x[1]]),
                        Edge::from_fibre(&columns[i + 1], [y[0], y[1]]),
                        Edge::from_fibre(&rows[(j + 1) % rows.len()], [x[0], x[1]]),
                        Edge::from_fibre(&columns[i], [y[0], y[1]]),
                    ],
                };
                if seam.is_none() && j == 0 {
                    work.border(&cell, 0);
                }
                if i + 2 == xs.len() {
                    work.border(&cell, 1);
                }
                if seam.is_none() && j + 2 == ys.len() {
                    work.border(&cell, 2);
                }
                if i == 0 {
                    work.border(&cell, 3);
                }
                let mut remaining = MAX_CELL_WORK;
                resolve(
                    chart,
                    &cell,
                    &mut work,
                    tolerance,
                    numerical,
                    &mut remaining,
                    0,
                )?;
            }
            Ok(work)
        })
        .collect();
    for block in blocks {
        work.extend(block?);
    }

    refine_domain_edges(chart, &mut work, tolerance)?;
    let mut blocked_chords = Vec::with_capacity(work.contact.len() + work.blocked_edges.len());
    blocked_chords.extend_from_slice(&work.contact);
    blocked_chords.append(&mut work.blocked_edges);
    let (blocked_loops, unmatched) = trace(&blocked_chords, seam, period.unwrap_or_default());
    for bounds in unmatched {
        work.report(bounds, UnresolvedReason::Topology);
    }
    let (mut blocked, mut free) = (None, None);
    if period.is_none() && work.unresolved.is_empty() {
        let mut free_chords = std::mem::take(&mut work.free_edges);
        free_chords.extend(work.contact.iter().map(|chord| chord.reversed()));
        let (free_loops, unmatched) = trace(&free_chords, None, 0.0);
        if unmatched.is_empty() {
            match (
                region(&blocked_loops, numerical),
                region(&free_loops, numerical),
            ) {
                (Ok(b), Ok(f)) => (blocked, free) = (Some(b), Some(f)),
                _ => work.report(domain, UnresolvedReason::Topology),
            }
        } else {
            for bounds in unmatched {
                work.report(bounds, UnresolvedReason::Topology);
            }
        }
    }
    let nesting = parents(&blocked_loops, period);
    let loops = lift(chart, blocked_loops, &nesting, &mut work)?;
    if !work.unresolved.is_empty() {
        blocked = None;
        free = None;
    }
    Ok(LevelResult {
        stats: LevelStats {
            loop_count: loops.len(),
            max_chord_deviation: work.max_chord_deviation,
            fibres_cast: work.fibres_cast,
        },
        loops,
        blocked,
        free,
        unresolved: work.unresolved,
    })
}
