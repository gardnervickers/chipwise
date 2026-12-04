//! A conservative engagement bound on chronological cutter sweeps.
//!
//! The forward angular gauge has two probe radii. An interval is cleared
//! only when both complete probes can be proved clear. An uncertain
//! interval contributes its full angular width to the load upper bound.

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

use crate::section::{Level, MoveKind, PathPoint, Point, segments};

use super::geometry::{add, dot, left, lerp, scale, sub};

mod boundary;
mod memo;
mod sweep_tree;

const QUARTER_TURN: f64 = std::f64::consts::FRAC_PI_2;
// Dyadic widths keep track of unproved load without a floating subtraction
// accidentally dropping angular measure, especially on the climb side.
const ANGLE_TICKS: u32 = 1 << 16;
const MIN_TRAVEL_IN_RADII: f64 = 1.0 / 16_384.0;
const TRAVEL_BANDS_PER_RADIUS: usize = 64;
const POSITION_ROUNDOFF_ULPS: f64 = 256.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::plan) enum Refusal {
    Direction { at: Point },
    Load { at: Point, lower_deg: f64 },
    Unresolved { at: Point },
}

impl Refusal {
    pub(in crate::plan) fn at(self) -> Point {
        match self {
            Self::Direction { at } | Self::Load { at, .. } | Self::Unresolved { at } => at,
        }
    }

    pub(in crate::plan) fn reason(self) -> &'static str {
        match self {
            Self::Direction { .. } => "continuous cut intercepts stock on the left",
            Self::Load { .. } => "continuous cut exceeds the engagement ceiling",
            Self::Unresolved { .. } => "continuous cut engagement could not be certified",
        }
    }
}

#[derive(Clone, Copy)]
struct Sweep {
    a: Point,
    b: Point,
    heading: Point,
    length_squared: f64,
}

impl Sweep {
    fn new(a: Point, b: Point) -> Self {
        let heading = sub(b, a);
        let length_squared = dot(heading, heading);
        Self {
            a,
            b,
            heading,
            length_squared,
        }
    }

    fn distance_squared(self, p: Point) -> f64 {
        let relative = sub(p, self.a);
        let t = if self.length_squared > 0.0 {
            (dot(relative, self.heading) / self.length_squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = sub(relative, scale(self.heading, t));
        dot(d, d)
    }

    fn within(self, p: Point, limit_squared: f64) -> bool {
        let relative = sub(p, self.a);
        let along = dot(relative, self.heading);
        // The two cap regions need no division. Use the original projection
        // in the interior, including its rounding at the clearance limit.
        let d = if along <= 0.0 {
            relative
        } else if along >= self.length_squared && self.length_squared.is_finite() {
            sub(relative, self.heading)
        } else {
            sub(relative, scale(self.heading, along / self.length_squared))
        };
        dot(d, d) <= limit_squared
    }

    fn bounds(self, pad: f64) -> [Point; 2] {
        [
            std::array::from_fn(|i| self.a[i].min(self.b[i]) - pad),
            std::array::from_fn(|i| self.a[i].max(self.b[i]) + pad),
        ]
    }
}

#[derive(Default)]
struct Index {
    sweeps: Vec<Sweep>,
    bins: BTreeMap<[i64; 2], Vec<usize>>,
}

impl Index {
    fn cell(point: Point, size: f64) -> [i64; 2] {
        point.map(|v| (v / size).floor() as i64)
    }

    fn insert(&mut self, sweep: Sweep, radius: f64, roundoff: f64) {
        let [low, high] = sweep
            .bounds(radius + roundoff)
            .map(|p| Self::cell(p, radius));
        let index = self.sweeps.len();
        self.sweeps.push(sweep);
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                self.bins.entry([x, y]).or_default().push(index);
            }
        }
    }
}

struct Region {
    edges: Vec<Sweep>,
    bounds: Option<[Point; 2]>,
}

impl Region {
    fn new(rings: &crate::section::Polylines) -> Self {
        Self {
            edges: segments(rings).map(|(a, b)| Sweep::new(a, b)).collect(),
            bounds: crate::section::bounds(rings).map(|(a, b)| [a, b]),
        }
    }

    /// Membership over a disk separated from the polygon boundary.
    fn membership(&self, p: Point, reach: f64) -> Option<bool> {
        let Some([low, high]) = self.bounds else {
            return Some(false);
        };
        if (0..2).any(|i| p[i] < low[i] - reach || p[i] > high[i] + reach) {
            return Some(false);
        }
        let mut winding = 0;
        let reach_squared = reach * reach;
        for edge in &self.edges {
            let [a, b] = [edge.a, edge.b];
            if (0..2).all(|i| a[i].min(b[i]) - reach <= p[i] && p[i] <= a[i].max(b[i]) + reach)
                && edge.distance_squared(p) <= reach_squared
            {
                return None;
            }
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let turn = edge.heading[0] * (p[1] - a[1]) - edge.heading[1] * (p[0] - a[0]);
                if b[1] > a[1] && turn > 0.0 {
                    winding += 1;
                } else if b[1] < a[1] && turn < 0.0 {
                    winding -= 1;
                }
            }
        }
        Some(winding != 0)
    }
}

struct SectionStock {
    depth: f64,
    radius: f64,
    roundoff: f64,
    stock: Region,
    removable: Region,
    protected: Region,
    memo: RefCell<memo::Memo>,
}

#[derive(Clone)]
pub(in crate::plan) struct Stock {
    section: Rc<SectionStock>,
    prefix: Rc<Index>,
    pending: Vec<Sweep>,
    pending_branch: Option<usize>,
}

impl Stock {
    pub(in crate::plan) fn new(level: &Level) -> Self {
        let section = &level.section;
        let radius = level.tool_radius;
        let coordinate = [
            &section.stock_polylines,
            &section.removable_polylines,
            &section.protected_polylines,
        ]
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|p| p.iter().copied())
        .map(f64::abs)
        .fold(radius, f64::max);
        Self {
            section: Rc::new(SectionStock {
                depth: level.depth,
                radius,
                roundoff: POSITION_ROUNDOFF_ULPS * f64::EPSILON * coordinate,
                stock: Region::new(&section.stock_polylines),
                removable: Region::new(&section.removable_polylines),
                protected: Region::new(&section.protected_polylines),
                memo: RefCell::default(),
            }),
            prefix: Rc::new(Index::default()),
            pending: Vec::new(),
            pending_branch: Some(0),
        }
    }

    /// Add only the portion of an emitted cut or entry whose tip reaches
    /// the section plane. A travel move never removes stock in this model.
    pub(in crate::plan) fn stamp(&mut self, from: PathPoint, to: PathPoint) {
        if !to.kind.is_cut_pass() && !matches!(to.kind, MoveKind::Ramp | MoveKind::Plunge) {
            return;
        }
        let plane = self.section.depth;
        let [mut a, mut b] = [from.xy(), to.xy()];
        let [za, zb] = [from.z_chart_depth, to.z_chart_depth];
        if za > plane && zb > plane {
            return;
        }
        if za > plane {
            a = lerp(a, b, (plane - za) / (zb - za));
        } else if zb > plane {
            b = lerp(a, b, (plane - za) / (zb - za));
        }
        self.insert(Sweep::new(a, b));
    }

    fn insert(&mut self, sweep: Sweep) {
        if let Some(prefix) = Rc::get_mut(&mut self.prefix) {
            for pending in self.pending.drain(..) {
                prefix.insert(pending, self.section.radius, self.section.roundoff);
            }
            prefix.insert(sweep, self.section.radius, self.section.roundoff);
            self.pending_branch = Some(0);
        } else {
            self.pending_branch = self.pending_branch.and_then(|branch| {
                self.section
                    .memo
                    .borrow_mut()
                    .branch(self.prefix.sweeps.len(), branch, sweep)
            });
            self.pending.push(sweep);
        }
    }

    pub(in crate::plan) fn certify_chord(
        &self,
        from: Point,
        to: Point,
        ceiling_deg: f64,
    ) -> Result<f64, Refusal> {
        let Some(branch) = self.pending_branch else {
            return self.prove_chord(from, to, ceiling_deg);
        };
        // This section owns one committed Index shared by the trial clones.
        // Its length changes only when no clone can see the older prefix.
        // The branch key preserves all pending sweep bits and their order.
        let generation = self.prefix.sweeps.len();
        let key = memo::key(branch, from, to, ceiling_deg);
        if let Some(answer) = self.section.memo.borrow_mut().get(generation, key) {
            return answer;
        }
        let answer = self.prove_chord(from, to, ceiling_deg);
        self.section
            .memo
            .borrow_mut()
            .insert(generation, key, answer);
        answer
    }

    fn prove_chord(&self, from: Point, to: Point, ceiling_deg: f64) -> Result<f64, Refusal> {
        let radius = self.section.radius;
        let length = vector_length(sub(to, from));
        if !length.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
            || !ceiling_deg.is_finite()
            || !(0.0..=180.0).contains(&ceiling_deg)
        {
            return Err(Refusal::Unresolved { at: from });
        }
        if length == 0.0 {
            return Ok(0.0);
        }
        let heading = scale(sub(to, from), length.recip());
        let station_count = (TRAVEL_BANDS_PER_RADIUS as f64 * length / radius)
            .ceil()
            .max(1.0) as usize;
        let mut proof = ChordProof {
            stock: self,
            heading,
            ceiling: ceiling_deg.to_radians(),
            chord: Sweep::new(from, to),
            local: None,
        };
        let mut peak = 0.0_f64;
        for i in 0..station_count {
            let a = lerp(from, to, i as f64 / station_count as f64);
            let b = lerp(from, to, (i + 1) as f64 / station_count as f64);
            let passed = Sweep::new(from, a);
            let bound = match proof.certify_band(a, b, passed) {
                Err(Refusal::Unresolved { at }) => {
                    // A conclusive violation anywhere on the chord can
                    // decide an ambiguous band without spending more work
                    // subdividing at the first boundary transition.
                    if let Some(failure) = boundary::chord_refusal(
                        self,
                        heading,
                        [from, to],
                        at,
                        station_count,
                        proof.ceiling,
                    ) {
                        return Err(failure);
                    }
                    return Err(Refusal::Unresolved { at });
                }
                result => result?,
            };
            peak = peak.max(bound);
        }
        Ok(peak.to_degrees())
    }
}

fn vector_length(v: Point) -> f64 {
    v[0].hypot(v[1])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Occupancy {
    Clear,
    Live,
    Unknown,
}

#[derive(Clone, Copy)]
struct Angle {
    lo: f64,
    hi: f64,
    ticks: u32,
}

impl Angle {
    fn width(self) -> f64 {
        self.hi - self.lo
    }

    fn split(self) -> [Self; 2] {
        let mid = (self.lo + self.hi) * 0.5;
        [
            Self {
                lo: self.lo,
                hi: mid,
                ticks: self.ticks / 2,
            },
            Self {
                lo: mid,
                hi: self.hi,
                ticks: self.ticks / 2,
            },
        ]
    }
}

#[derive(Clone, Copy)]
struct ProbeStencil {
    rays: [(f64, f64); 3],
    half_arc_sine: f64,
}

impl ProbeStencil {
    fn new(angle: Angle) -> Self {
        Self {
            rays: [angle.lo, angle.hi, (angle.lo + angle.hi) * 0.5].map(f64::sin_cos),
            half_arc_sine: (angle.width() * 0.25).sin(),
        }
    }
}

struct ProbeBand {
    centres: [Point; 2],
    corners: [Point; 4],
    middle: Point,
    reach: f64,
    sag: f64,
}

impl ProbeBand {
    fn new(
        [a, b]: [Point; 2],
        heading: Point,
        stencil: ProbeStencil,
        radius: f64,
        roundoff: f64,
        half_travel: f64,
    ) -> Self {
        let lateral = left(heading);
        let [lo, hi, mid] = stencil.rays.map(|(sine, cosine)| {
            add(
                scale(heading, radius * cosine),
                scale(lateral, radius * sine),
            )
        });
        Self {
            centres: [a, b],
            corners: [add(a, lo), add(a, hi), add(b, lo), add(b, hi)],
            middle: add(lerp(a, b, 0.5), mid),
            reach: half_travel + 2.0 * radius * stencil.half_arc_sine + roundoff,
            sag: 2.0 * radius * stencil.half_arc_sine.powi(2) + roundoff,
        }
    }

    fn covered_by(&self, sweep: Sweep, inner_squared: f64) -> bool {
        // At a coincident cap the complete angular arc is covered by
        // identity, including nominal-radius points on the cap itself.
        // Convexity then gives coverage for every intermediate centre.
        self.centres.iter().enumerate().all(|(i, &centre)| {
            centre == sweep.a
                || centre == sweep.b
                || self.corners[2 * i..2 * i + 2]
                    .iter()
                    .all(|&p| sweep.within(p, inner_squared))
        })
    }
}

struct ChordProof<'a> {
    stock: &'a Stock,
    heading: Point,
    ceiling: f64,
    chord: Sweep,
    local: Option<sweep_tree::SweepTree>,
}

impl ChordProof<'_> {
    fn certify_band(&mut self, a: Point, b: Point, passed: Sweep) -> Result<f64, Refusal> {
        let right = self.bound(
            a,
            b,
            passed,
            Angle {
                lo: -QUARTER_TURN,
                hi: 0.0,
                ticks: ANGLE_TICKS,
            },
            self.ceiling,
        );
        if right.lower_rad() > self.ceiling {
            return Err(Refusal::Load {
                at: b,
                lower_deg: right.lower_rad().to_degrees(),
            });
        }
        let left = self.bound(
            a,
            b,
            passed,
            Angle {
                lo: 0.0,
                hi: QUARTER_TURN,
                ticks: ANGLE_TICKS,
            },
            0.0,
        );
        if left.lower > 0 {
            return Err(Refusal::Direction { at: b });
        }
        if right.upper_rad() <= self.ceiling && left.upper == 0 {
            return Ok(right.upper_rad());
        }
        if vector_length(sub(b, a)) <= self.stock.section.radius * MIN_TRAVEL_IN_RADII {
            let [max_right, max_left] =
                boundary::upper_bound(self.stock, self.heading, passed, a, b);
            if max_right <= self.ceiling && max_left == 0.0 {
                return Ok(max_right);
            }
            return Err(Refusal::Unresolved { at: b });
        }

        if self.local.is_none() {
            self.local = Some(sweep_tree::SweepTree::new(self.stock, self.chord));
        }
        // Keep the same previous-station sweep in both halves. Crediting
        // additional cuts here would hide a station-end load from the
        // ordinary independent replay's chronological gauge.
        let mid = lerp(a, b, 0.5);
        let left_peak = self.certify_band(a, mid, passed)?;
        let right_peak = self.certify_band(mid, b, passed)?;
        Ok(left_peak.max(right_peak))
    }

    fn bound(&mut self, a: Point, b: Point, passed: Sweep, angle: Angle, ceiling: f64) -> Bounds {
        let mut result = Bounds {
            lower: 0,
            upper: angle.ticks,
        };
        let mut pending = VecDeque::from([angle]);
        while result.upper_rad() > ceiling && result.lower_rad() <= ceiling {
            // Dyadic breadth-first order proves the widest intervals first.
            let Some(arc) = pending.pop_front() else {
                break;
            };
            match self.classify(a, b, passed, arc) {
                Occupancy::Clear => result.upper -= arc.ticks,
                Occupancy::Live => result.lower += arc.ticks,
                Occupancy::Unknown if arc.ticks > 1 => pending.extend(arc.split()),
                Occupancy::Unknown => {}
            }
        }
        result
    }

    fn classify(&mut self, a: Point, b: Point, passed: Sweep, angle: Angle) -> Occupancy {
        let section = &self.stock.section;
        let r = section.radius;
        let mut all_clear = true;
        let stencil = ProbeStencil::new(angle);
        let half_travel = vector_length(sub(b, a)) * 0.5;
        for radius in [r, r * (1.0 - 1.0 / 64.0)] {
            let band = ProbeBand::new(
                [a, b],
                self.heading,
                stencil,
                radius,
                section.roundoff,
                half_travel,
            );
            match self.probe(&band, passed) {
                Occupancy::Live => return Occupancy::Live,
                Occupancy::Clear => {}
                Occupancy::Unknown => all_clear = false,
            }
        }
        if all_clear {
            Occupancy::Clear
        } else {
            Occupancy::Unknown
        }
    }

    fn probe(&self, band: &ProbeBand, passed: Sweep) -> Occupancy {
        let section = &self.stock.section;
        let radius = section.radius;
        let inner = (radius - band.sag).max(0.0);
        let inner_squared = inner * inner;
        let outer = radius + band.reach;
        let outer_squared = outer * outer;
        let covers = |sweep: Sweep| inner > 0.0 && band.covered_by(sweep, inner_squared);
        if covers(passed) {
            return Occupancy::Clear;
        }
        let mut intersects = passed.within(band.middle, outer_squared);
        let [low, high] = [
            band.middle.map(|v| v - band.reach),
            band.middle.map(|v| v + band.reach),
        ]
        .map(|p| Index::cell(p, radius));
        let mut test = |sweep: Sweep| {
            if !sweep.within(band.middle, outer_squared) {
                return false;
            }
            intersects = true;
            covers(sweep)
        };
        let covered = if let Some(tree) = self
            .local
            .as_ref()
            .filter(|tree| tree.covers_bins([low, high]))
        {
            tree.any(
                band.middle,
                outer + 4.0 * section.roundoff,
                [low, high],
                &mut test,
            )
        } else {
            let prefix = &*self.stock.prefix;
            self.stock
                .pending
                .iter()
                .rev()
                .copied()
                .chain((low[1]..=high[1]).flat_map(|y| {
                    (low[0]..=high[0]).flat_map(move |x| {
                        prefix
                            .bins
                            .get(&[x, y])
                            .into_iter()
                            .flatten()
                            .rev()
                            .map(move |&i| prefix.sweeps[i])
                    })
                }))
                .any(&mut test)
        };
        if covered {
            return Occupancy::Clear;
        }
        let stock = section.stock.membership(band.middle, band.reach);
        if stock == Some(false) {
            return Occupancy::Clear;
        }
        let removable = section.removable.membership(band.middle, band.reach);
        if removable == Some(false) {
            return Occupancy::Clear;
        }
        let protected = section.protected.membership(band.middle, band.reach);
        match (stock, removable, protected, intersects) {
            (_, _, Some(true), _) => Occupancy::Clear,
            (Some(true), Some(true), Some(false), false) => Occupancy::Live,
            _ => Occupancy::Unknown,
        }
    }
}

struct Bounds {
    lower: u32,
    upper: u32,
}

impl Bounds {
    fn radians(ticks: u32) -> f64 {
        QUARTER_TURN * (f64::from(ticks) / f64::from(ANGLE_TICKS))
    }

    fn lower_rad(&self) -> f64 {
        (Self::radians(self.lower) - 8.0 * f64::EPSILON).max(0.0)
    }

    fn upper_rad(&self) -> f64 {
        if self.upper == 0 {
            0.0
        } else {
            Self::radians(self.upper) + 8.0 * f64::EPSILON
        }
    }
}
