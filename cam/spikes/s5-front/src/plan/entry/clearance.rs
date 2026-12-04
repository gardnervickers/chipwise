//! Track material removed by the emitted schedule, including preceding levels.
//! The section's removable mask describes the intended cut, and cannot prove
//! that a cutter footprint has already been cleared.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use serde::{Deserialize, Serialize};

use crate::{
    eval::capsule_x_span,
    section::{Level, MoveKind, PathPoint, Point},
    tolerance::{POSTED_TOLERANCE_MM, posted_coordinate},
};

mod axial_geometry;

const MARGIN: f64 = 0.05;
// A reused native curve and the planner's approximation can each be a
// chord tolerance away from the curve. Erode entry evidence on both axes.
const NATIVE_ENTRY_PAD: f64 = 0.0201;

fn exact_entry_rail(a: PathPoint, b: PathPoint, radius: f64) -> bool {
    b.kind == MoveKind::Ramp
        && a.z_chart_depth == b.z_chart_depth
        && segment_distance_sq(a.xy(), b.xy(), b.xy()) >= (radius * 0.5).powi(2)
}

fn sweep_pad(a: PathPoint, b: PathPoint, radius: f64) -> f64 {
    if b.kind == MoveKind::Ramp && !exact_entry_rail(a, b, radius) {
        NATIVE_ENTRY_PAD
    } else {
        POSTED_TOLERANCE_MM
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(crate) struct PostedModel {
    pub cut_feed_mm_min: f64,
    pub entry_feed_mm_min: f64,
    pub flute_length_mm: f64,
    pub blank_min: [f64; 3],
    pub blank_max: [f64; 3],
}

#[derive(Clone)]
pub(crate) struct ClearedColumns {
    pub model: PostedModel,
    origin: Point,
    pitch: f64,
    pad: f64,
    width: usize,
    height: usize,
    radius: f64,
    surface: Vec<f64>,
    sweeps: Vec<[PathPoint; 2]>,
    sweep_bins: BTreeMap<[i32; 2], Vec<usize>>,
    station_depths: BTreeMap<[u64; 2], f64>,
    point_query: RefCell<PointQuery>,
    axial_cache: RefCell<AxialCache>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AxialAccess {
    Clear,
    Blocked,
    NeedsStackedProof,
}

#[derive(Default)]
struct AxialCache {
    cleared: BTreeSet<[u64; 3]>,
    pending: BTreeMap<[u64; 3], AxialAccess>,
    posted: BTreeMap<[u64; 3], bool>,
    generation: usize,
    candidate_sweeps: Vec<u64>,
}

impl Clone for AxialCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Default)]
struct PointQuery {
    depth: Option<u64>,
    bins: BTreeMap<[i32; 2], PointBin>,
}

impl Clone for PointQuery {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Default)]
struct PointBin {
    sweep_count: usize,
    capsules: Vec<PointCapsule>,
}

struct PointCapsule {
    a: Point,
    b: Point,
    lo: Point,
    hi: Point,
    radius_sq: f64,
}

impl PointCapsule {
    fn new([a, b]: [Point; 2], radius: f64) -> Self {
        Self {
            a,
            b,
            lo: std::array::from_fn(|i| a[i].min(b[i]) - radius),
            hi: std::array::from_fn(|i| a[i].max(b[i]) + radius),
            radius_sq: radius * radius,
        }
    }

    fn contains(&self, p: Point) -> bool {
        p[0] >= self.lo[0]
            && p[0] <= self.hi[0]
            && p[1] >= self.lo[1]
            && p[1] <= self.hi[1]
            && segment_distance_sq(p, self.a, self.b) < self.radius_sq
    }
}

impl ClearedColumns {
    pub(crate) fn new(level: &Level, model: PostedModel) -> Option<Self> {
        Self::from_radius(level.tool_radius, model)
    }

    fn from_radius(radius: f64, model: PostedModel) -> Option<Self> {
        let origin = [model.blank_min[0], model.blank_min[1]];
        let end = [model.blank_max[0], model.blank_max[1]];
        let pitch = radius / 24.0;
        let [width, height] =
            std::array::from_fn(|i| ((end[i] - origin[i]) / pitch).ceil() as usize);
        if width == 0 || height == 0 || width.saturating_mul(height) > 2_000_000 {
            return None;
        }
        Some(Self {
            model,
            sweeps: Vec::new(),
            sweep_bins: BTreeMap::new(),
            station_depths: BTreeMap::new(),
            point_query: RefCell::default(),
            axial_cache: RefCell::default(),
            origin,
            pitch,
            pad: pitch / 2.0_f64.sqrt(),
            width,
            height,
            radius,
            surface: vec![model.blank_max[2]; width * height],
        })
    }

    /// Height from which the whole inflated tip capsule can descend in air.
    /// Include each cell that could intersect the capsule, including at a
    /// tangency. A cell carries a depth only when its entire area was swept.
    pub(crate) fn clear_height(&self, a: Point, b: Point, margin: f64) -> f64 {
        let mut height = f64::NEG_INFINITY;
        let radius = self.radius + margin + self.pad + POSTED_TOLERANCE_MM;
        for (row, lo, hi) in self.slices(a, b, radius) {
            for &z in &self.surface[row + lo..row + hi] {
                if z == self.model.blank_max[2] {
                    return z;
                }
                height = height.max(z);
            }
        }
        height
    }

    pub(crate) fn sweep_count(&self) -> usize {
        self.sweeps.len()
    }

    /// A source curve can deviate from its chart chord on either axis.
    /// Prove the enlarged tip capsule clear through the lowest possible Z
    /// before replacing part of a native descent with an air transfer.
    pub(super) fn clear_entry_chord(&self, a: PathPoint, b: PathPoint) -> bool {
        let pad = sweep_pad(a, b, self.radius);
        let lower = a.z_chart_depth.min(b.z_chart_depth) - pad;
        self.clear_height(a.xy(), b.xy(), pad) <= lower
    }

    pub(crate) fn clear_link(&self, a: Point, b: Point, depth: f64) -> bool {
        let radius = self.radius + MARGIN + self.pad + POSTED_TOLERANCE_MM;
        self.slices(a, b, radius).all(|(row, lo, hi)| {
            self.surface[row + lo..row + hi]
                .iter()
                .all(|&surface| surface <= depth + 1e-8)
        })
    }

    /// The shared linker allows an exact fed retrace of a straight cut. On
    /// an axis-aligned straight rail the same proof holds for a subsegment:
    /// posting rounds the fixed coordinate identically across all endpoints.
    pub(crate) fn retraces_cut(&self, from: Point, to: Point, depth: f64) -> bool {
        self.sweep_bins.get(&self.key(from)).is_some_and(|indices| {
            indices.iter().rev().take(192).any(|&index| {
                let [a, b] = self.sweeps[index];
                if a.z_chart_depth != depth
                    || b.z_chart_depth != depth
                    || !(b.kind.is_cut_pass() || exact_entry_rail(a, b, self.radius))
                {
                    return false;
                }
                let [a, b] = [a.xy(), b.xy()];
                swept_segment_contains(a, b, from, to)
            })
        })
    }

    pub(crate) fn retraces_posted_cut(&self, from: Point, to: Point, depth: f64) -> bool {
        self.sweep_bins.get(&self.key(from)).is_some_and(|indices| {
            let [from, to] = [from, to].map(|p| p.map(posted_coordinate));
            let depth = posted_coordinate(depth);
            indices.iter().rev().take(192).any(|&index| {
                let [a, b] = self.sweeps[index];
                b.kind.is_cut_pass()
                    && a.xy() != b.xy()
                    && self.retained_cut_ends(index) == [true; 2]
                    && a.z_chart_depth == b.z_chart_depth
                    && posted_coordinate(b.z_chart_depth) == depth
                    && swept_segment_contains(
                        a.xy().map(posted_coordinate),
                        b.xy().map(posted_coordinate),
                        from,
                        to,
                    )
            })
        })
    }

    pub(crate) fn adjacent_cut_stations(&self, from: Point, depth: f64) -> Vec<Point> {
        let Some(indices) = self.sweep_bins.get(&self.key(from)) else {
            return Vec::new();
        };
        let mut stations = Vec::new();
        for &index in indices.iter().rev().take(192) {
            let [a, b] = self.sweeps[index];
            if a.z_chart_depth == depth
                && b.z_chart_depth == depth
                && b.kind.is_cut_pass()
                && let Some(end) = match (a.xy() == from, b.xy() == from) {
                    (true, false) => Some(b.xy()),
                    (false, true) => Some(a.xy()),
                    _ => None,
                }
                && !stations.contains(&end)
            {
                stations.push(end);
            }
        }
        stations
    }

    /// A fed chord may reuse certified boundary-touching end disks, as in
    /// the shared linker's ClearedPlane. Prove the intervening rectangular
    /// strip by subdivision against prior cylindrical sweeps. This fallback
    /// cannot promote a chord to rapid, which requires the inflated raster.
    pub(crate) fn clear_fed_strip(&self, a: Point, b: Point, depth: f64) -> bool {
        self.fed_strip(a, b, depth, false)
    }

    pub(crate) fn clear_posted_fed_strip(&self, a: Point, b: Point, depth: f64) -> bool {
        self.fed_strip(a, b, depth, true)
    }

    fn fed_strip(&self, a: Point, b: Point, depth: f64, posted: bool) -> bool {
        let disk_clear = |p| {
            if posted {
                self.posted_fed_cap(p, depth)
            } else {
                self.clear_arrival(p, depth)
            }
        };
        let source = [a, b];
        let [a, b] = if posted {
            [a, b].map(|p| p.map(posted_coordinate))
        } else {
            [a, b]
        };
        let delta = [b[0] - a[0], b[1] - a[1]];
        let length = delta[0].hypot(delta[1]);
        if length <= 1e-8 || length > 8.0 * self.radius || !source.into_iter().all(disk_clear) {
            return false;
        }
        let r = if posted {
            self.radius
        } else {
            self.radius + POSTED_TOLERANCE_MM
        };
        let normal = [-delta[1] * r / length, delta[0] * r / length];
        let at = |u: f64, v: f64| std::array::from_fn(|i| a[i] + u * delta[i] + v * normal[i]);
        let mut pending = vec![([0.0_f64, -1.0_f64], [1.0_f64, 1.0_f64])];
        let mut sweep_checks = 0;
        for _ in 0..96 {
            let Some((lo, hi)) = pending.pop() else {
                return true;
            };
            let middle = [lo[0].midpoint(hi[0]), lo[1].midpoint(hi[1])];
            let centre = at(middle[0], middle[1]);
            let corners = [
                at(lo[0], lo[1]),
                at(lo[0], hi[1]),
                at(hi[0], lo[1]),
                at(hi[0], hi[1]),
            ];
            if (0..2).any(|i| {
                corners
                    .iter()
                    .all(|p| p[i] < self.model.blank_min[i] - POSTED_TOLERANCE_MM)
                    || corners
                        .iter()
                        .all(|p| p[i] > self.model.blank_max[i] + POSTED_TOLERANCE_MM)
            }) {
                continue;
            }
            if !self.point_clear(centre, depth + POSTED_TOLERANCE_MM) {
                return false;
            }
            let covered = self
                .sweep_bins
                .get(&self.key(centre))
                .is_some_and(|indices| {
                    indices.iter().rev().take(96).any(|&index| {
                        if sweep_checks >= 1800 {
                            return false;
                        }
                        sweep_checks += 1;
                        let [from, to] = self.sweeps[index];
                        let pad = sweep_pad(from, to, self.radius);
                        let available = (self.radius - pad).powi(2);
                        clip_sweep(
                            from,
                            to,
                            self.model.blank_max[2] - self.model.flute_length_mm + pad,
                            depth - (pad - POSTED_TOLERANCE_MM),
                        )
                        .is_some_and(|[a, b]| {
                            corners
                                .iter()
                                .all(|&p| segment_distance_sq(p, a, b) <= available)
                        })
                    })
                });
            if covered {
                continue;
            }
            let along = length * (hi[0] - lo[0]);
            let across = r * (hi[1] - lo[1]);
            if along.max(across) < self.pitch * 0.25 || sweep_checks >= 1800 {
                return false;
            }
            let axis = usize::from(across > along);
            let (mut left, mut right) = (hi, lo);
            left[axis] = middle[axis];
            right[axis] = middle[axis];
            pending.push((right, hi));
            pending.push((lo, left));
        }
        false
    }

    /// The shared air-rapid policy also requires the tip chord to avoid the
    /// original stock AABB when the within-bounds override is disabled.
    pub(crate) fn outside_blank(&self, a: Point, b: Point) -> bool {
        (0..2).any(|i| {
            a[i].max(b[i]) < self.model.blank_min[i] - POSTED_TOLERANCE_MM
                || a[i].min(b[i]) > self.model.blank_max[i] + POSTED_TOLERANCE_MM
        })
    }

    /// At a centre beyond a blank face, an outward axial-XY translation can
    /// only shrink the intersection of the fixed-axis cutter with the blank.
    /// Each inward leg has the corresponding already-cleared endpoint disc.
    pub(crate) fn exterior_leg(&self, a: Point, b: Point, depth: f64) -> bool {
        self.exterior_end_cap(a, b)
            .is_some_and(|p| self.clear_arrival(p, depth))
    }

    pub(crate) fn posted_exterior_leg(&self, a: Point, b: Point, depth: f64) -> bool {
        self.exterior_end_cap(a, b)
            .is_some_and(|p| self.posted_fed_cap(p, depth))
    }

    fn exterior_end_cap(&self, a: Point, b: Point) -> Option<Point> {
        (0..2).find_map(|i| {
            if a[1 - i] != b[1 - i] {
                return None;
            }
            if a[i].max(b[i]) < self.model.blank_min[i] - POSTED_TOLERANCE_MM {
                Some(if a[i] > b[i] { a } else { b })
            } else if a[i].min(b[i]) > self.model.blank_max[i] + POSTED_TOLERANCE_MM {
                Some(if a[i] < b[i] { a } else { b })
            } else {
                None
            }
        })
    }

    pub(crate) fn exterior_stations(&self, at: Point) -> Vec<Point> {
        let offset = self.radius + MARGIN + self.pad + 2.0 * POSTED_TOLERANCE_MM;
        if self.clear_height(at, at, MARGIN) == f64::NEG_INFINITY {
            return vec![at];
        }
        let mut stations = Vec::new();
        for axis in 0..2 {
            let outside = if at[axis] < self.model.blank_min[axis] - POSTED_TOLERANCE_MM {
                self.model.blank_min[axis] - offset
            } else if at[axis] > self.model.blank_max[axis] + POSTED_TOLERANCE_MM {
                self.model.blank_max[axis] + offset
            } else {
                continue;
            };
            let mut point = at;
            point[axis] = outside;
            stations.push(point);
        }
        stations
    }

    pub(crate) fn stamp(&mut self, a: PathPoint, b: PathPoint) {
        let pad = sweep_pad(a, b, self.radius);
        let axial_pad = pad - POSTED_TOLERANCE_MM;
        let lower = a.z_chart_depth.max(b.z_chart_depth) + axial_pad;
        if a.z_chart_depth.min(b.z_chart_depth) < self.model.blank_max[2] {
            self.index_sweep(a, b);
            for point in [a, b] {
                if b.kind != MoveKind::Ramp
                    && point.z_chart_depth + self.model.flute_length_mm
                        > self.model.blank_max[2] + POSTED_TOLERANCE_MM
                {
                    self.station_depths
                        .entry(point.xy().map(f64::to_bits))
                        .and_modify(|depth| *depth = depth.min(point.z_chart_depth))
                        .or_insert(point.z_chart_depth);
                }
            }
        }
        // All points of the capsule are swept through this common axial slab.
        // Any gap between it and the previous cleared column keeps the prior
        // depth. The radial subtraction includes posted position roundoff.
        let upper = a.z_chart_depth.min(b.z_chart_depth) + self.model.flute_length_mm - pad;
        if lower >= self.model.blank_max[2] || upper < lower {
            return;
        }
        let radius = self.radius - self.pad - pad;
        // Borrow the raster separately so the span iterator needs no allocation.
        let slices = StampGrid::from(&*self).slices(a.xy(), b.xy(), radius);
        for (row, lo, hi) in slices {
            for z in &mut self.surface[row + lo..row + hi] {
                if *z <= upper && *z > lower {
                    *z = lower;
                }
            }
        }
    }

    fn key(&self, p: Point) -> [i32; 2] {
        p.map(|axis| (axis / (self.radius * 0.5)).floor() as i32)
    }

    fn index_sweep(&mut self, a: PathPoint, b: PathPoint) {
        let lo = self.key(std::array::from_fn(|i| {
            a.xy()[i].min(b.xy()[i]) - self.radius
        }));
        let hi = self.key(std::array::from_fn(|i| {
            a.xy()[i].max(b.xy()[i]) + self.radius
        }));
        let index = self.sweeps.len();
        self.sweeps.push([a, b]);
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                self.sweep_bins.entry([x, y]).or_default().push(index);
            }
        }
    }

    pub(crate) fn clear_arrival(&self, p: Point, depth: f64) -> bool {
        self.axial_access(p, depth) == AxialAccess::Clear
    }

    /// Check the complete cutter disk in the chronological swept volume.
    /// Any capsule used for a positive certificate covers the entire axial
    /// interval. The arrangement has no search budget.
    pub(crate) fn axial_access(&self, p: Point, depth: f64) -> AxialAccess {
        let blank_top = self.model.blank_max[2];
        if depth >= blank_top + POSTED_TOLERANCE_MM
            || self
                .station_depths
                .get(&p.map(f64::to_bits))
                .is_some_and(|&z| z <= depth)
            || self.clear_height(p, p, 0.0) <= depth + 1e-8
        {
            return AxialAccess::Clear;
        }

        let [x, y] = p;
        let key = [x, y, depth].map(f64::to_bits);
        let mut cache = self.axial_cache.borrow_mut();
        if cache.cleared.contains(&key) {
            return AxialAccess::Clear;
        }
        if cache.generation != self.sweeps.len() {
            cache.generation = self.sweeps.len();
            cache.pending.clear();
            cache.posted.clear();
        }
        if let Some(&known) = cache.pending.get(&key) {
            return known;
        }

        let answer = self.classify_axial_access(p, depth, &mut cache.candidate_sweeps);
        if answer == AxialAccess::Clear {
            cache.cleared.insert(key);
        } else {
            cache.pending.insert(key, answer);
        }
        answer
    }

    /// Check the endpoint disc at the same decimal pose as the adjoining cut.
    /// Nominal arrival alone cannot certify a cap tangent to a rounded sweep.
    fn posted_fed_cap(&self, p: Point, depth: f64) -> bool {
        if self.clear_height(p, p, 0.0) <= depth + 1e-8 {
            return true;
        }
        let p = p.map(posted_coordinate);
        let z = posted_coordinate(depth);
        let key = [p[0], p[1], z].map(f64::to_bits);
        let mut cache = self.axial_cache.borrow_mut();
        if cache.generation != self.sweeps.len() {
            cache.generation = self.sweeps.len();
            cache.pending.clear();
            cache.posted.clear();
        }
        if let Some(clear) = cache.posted.get(&key) {
            return *clear;
        }
        let top = self.model.blank_max[2] - self.model.flute_length_mm;
        let blank_min = [self.model.blank_min[0], self.model.blank_min[1]];
        let blank_max = [self.model.blank_max[0], self.model.blank_max[1]];
        let bound = self.radius + POSTED_TOLERANCE_MM;
        let lo = self.key(p.map(|v| v - bound));
        let hi = self.key(p.map(|v| v + bound));
        let mut indices = BTreeSet::new();
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                if let Some(bin) = self.sweep_bins.get(&[x, y]) {
                    indices.extend(bin.iter().copied());
                }
            }
        }
        let mut capsules = Vec::new();
        for i in indices {
            let [a, b] = self.sweeps[i];
            if b.kind.is_cut_pass() && a.xy() != b.xy() {
                let retained = self.retained_cut_ends(i);
                let [qa, qb] = [a, b].map(posted_pose);
                if retained == [true; 2] {
                    if let Some(line) = clip_sweep(qa, qb, top, z) {
                        capsules.push((line, self.radius));
                    }
                    continue;
                }
                for (known, end) in retained.into_iter().zip([qa, qb]) {
                    if known && (top..=z).contains(&end.z_chart_depth) {
                        capsules.push(([end.xy(); 2], self.radius));
                    }
                }
            }
            // A merged cut or a reconstructed source entry can differ from
            // its individual knots. Credit only the shared inner envelope.
            let pad = sweep_pad(a, b, self.radius);
            if let Some(line) = clip_sweep(a, b, top + pad, depth - (pad - POSTED_TOLERANCE_MM)) {
                capsules.push((line, self.radius - pad));
            }
        }
        let clear = axial_geometry::covers(p, self.radius, blank_min, blank_max, &capsules);
        // Recompute after a new sweep, which can make the last cut mergeable.
        cache.posted.insert(key, clear);
        clear
    }

    /// Both the nominal axial path and the column at the rounded NC position
    /// must be clear before a caller may feed vertically through it.
    pub(crate) fn clear_posted_axial(&self, p: Point, depth: f64) -> bool {
        self.clear_arrival(p, depth) && self.posted_fed_cap(p, depth)
    }

    fn retained_cut_ends(&self, i: usize) -> [bool; 2] {
        let edge = self.sweeps[i];
        let before = i.checked_sub(1).and_then(|j| self.sweeps.get(j));
        let after = self.sweeps.get(i + 1);
        [
            !before.is_some_and(|&prev| may_merge_cuts(prev, edge)),
            !after.is_some_and(|&next| may_merge_cuts(edge, next)),
        ]
    }

    fn classify_axial_access(
        &self,
        p: Point,
        depth: f64,
        candidate_sweeps: &mut Vec<u64>,
    ) -> AxialAccess {
        let top = self.model.blank_max[2];
        let depth = depth.max(self.model.blank_min[2]);
        let flute = self.model.flute_length_mm;
        let blank_lo = [self.model.blank_min[0], self.model.blank_min[1]];
        let blank_hi = [self.model.blank_max[0], self.model.blank_max[1]];
        let covers = |sweeps: &[([Point; 2], f64)]| {
            axial_geometry::covers(p, self.radius, blank_lo, blank_hi, sweeps)
        };

        if self.sweep_bins.get(&self.key(p)).is_some_and(|indices| {
            indices.iter().rev().any(|&index| {
                let [a, b] = self.sweeps[index];
                self.station_on_full_sweep(a, b, p, depth)
            })
        }) {
            return AxialAccess::Clear;
        }

        // A point in the landing disk can only be covered by a sweep
        // indexed within the bins touched by that disk. Do not truncate the
        // indexed chronology to its most recent entries.
        let bound = self.radius + NATIVE_ENTRY_PAD - POSTED_TOLERANCE_MM;
        let lo_bin = self.key(p.map(|axis| axis - bound));
        let hi_bin = self.key(p.map(|axis| axis + bound));
        // A sweep can occupy several bins. Mark each one once and then
        // visit the set bits in the original chronological order.
        let word_bits = u64::BITS as usize;
        candidate_sweeps.resize(self.sweeps.len().div_ceil(word_bits), 0);
        candidate_sweeps.fill(0);
        for y in lo_bin[1]..=hi_bin[1] {
            for x in lo_bin[0]..=hi_bin[0] {
                if let Some(bin) = self.sweep_bins.get(&[x, y]) {
                    for &index in bin {
                        candidate_sweeps[index / word_bits] |= 1 << (index % word_bits);
                    }
                }
            }
        }
        let indices = candidate_sweeps.iter().enumerate().flat_map(|(word, &bits)| {
            let mut remaining = bits;
            std::iter::from_fn(move || {
                if remaining == 0 {
                    return None;
                }
                let index = word * word_bits + remaining.trailing_zeros() as usize;
                remaining &= remaining - 1;
                Some(index)
            })
        });

        let near = |[a, b]: [Point; 2], radius: f64| {
            segment_distance_sq(p, a, b) <= (self.radius + radius).powi(2)
        };
        let sweeps: Vec<_> = indices
            .filter_map(|index| {
                let [a, b] = self.sweeps[index];
                let uncertainty = sweep_pad(a, b, self.radius) - POSTED_TOLERANCE_MM;
                (near([a.xy(), b.xy()], self.radius + uncertainty)
                    && a.z_chart_depth.min(b.z_chart_depth) - uncertainty <= top
                    && a.z_chart_depth.max(b.z_chart_depth) + flute + uncertainty >= depth)
                    .then_some(([a, b], uncertainty))
            })
            .collect();
        let mut full = Vec::new();
        let mut outer_floor = Vec::new();
        let mut needs_more_evidence = false;
        for &([a, b], uncertainty) in &sweeps {
            let outer_radius = self.radius + uncertainty;
            let outer = clip_sweep(a, b, depth - flute - uncertainty, depth + uncertainty)
                .filter(|&line| near(line, outer_radius));
            let Some(outer) = outer else {
                continue;
            };
            let inner_radius = self.radius - uncertainty;
            let capsule = clip_sweep(a, b, top - flute + uncertainty, depth - uncertainty)
                .filter(|&line| inner_radius > 0.0 && near(line, inner_radius));
            if let Some(line) = capsule {
                full.push((line, inner_radius));
            }
            needs_more_evidence |= uncertainty > 0.0 || capsule != Some(outer);
            outer_floor.push((outer, outer_radius));
        }
        if covers(&full) {
            AxialAccess::Clear
        } else if !needs_more_evidence || !covers(&outer_floor) {
            // A hole at the requested floor is sufficient to refute axial
            // access. When every relevant sweep is full-height, the
            // planar union is also necessary.
            AxialAccess::Blocked
        } else if sweeps.iter().all(|&([a, b], uncertainty)| {
            a.z_chart_depth.min(b.z_chart_depth) + flute - uncertainty >= top
        }) {
            // Every available interval reaches blank top. The inner and
            // outer floor unions already bound every intervening slab.
            AxialAccess::NeedsStackedProof
        } else {
            self.cover_axial_slabs(depth, top, &sweeps, covers)
        }
    }

    fn cover_axial_slabs(
        &self,
        depth: f64,
        top: f64,
        sweeps: &[([PathPoint; 2], f64)],
        covers: impl Fn(&[([Point; 2], f64)]) -> bool,
    ) -> AxialAccess {
        let flute = self.model.flute_length_mm;
        let mut heights = vec![depth, top];
        for &([a, b], uncertainty) in sweeps {
            for point in [a, b] {
                for z in [
                    point.z_chart_depth + uncertainty,
                    point.z_chart_depth + flute - uncertainty,
                ] {
                    if depth < z && z < top {
                        heights.push(z);
                    }
                }
            }
        }
        heights.sort_unstable_by(f64::total_cmp);
        heights.dedup();
        let mut unresolved = false;
        let mut capsules = Vec::new();
        for slab in heights.windows(2) {
            let [bottom, top] = [slab[0], slab[1]];
            capsules.clear();
            capsules.extend(sweeps.iter().filter_map(|&([a, b], uncertainty)| {
                let radius = self.radius - uncertainty;
                (radius > 0.0).then_some(())?;
                let line = clip_sweep(a, b, top - flute + uncertainty, bottom - uncertainty)?;
                Some((line, radius))
            }));
            if covers(&capsules) {
                continue;
            }

            // Constant-depth sweeps have exactly these axial events.
            // Moving Z boundaries or uncertainty can require extra
            // evidence. A hole even in the outer slice proves blockage.
            let z = bottom.midpoint(top);
            capsules.clear();
            capsules.extend(sweeps.iter().filter_map(|&([a, b], uncertainty)| {
                let line = clip_sweep(a, b, z - flute - uncertainty, z + uncertainty)?;
                Some((line, self.radius + uncertainty))
            }));
            if !covers(&capsules) {
                return AxialAccess::Blocked;
            }
            unresolved = true;
        }
        if unresolved {
            AxialAccess::NeedsStackedProof
        } else {
            AxialAccess::Clear
        }
    }

    pub(crate) fn station_on_full_sweep(
        &self,
        a: PathPoint,
        b: PathPoint,
        station: Point,
        depth: f64,
    ) -> bool {
        (b.kind != MoveKind::Ramp || exact_entry_rail(a, b, self.radius))
            && clip_sweep(
                a,
                b,
                self.model.blank_max[2] - self.model.flute_length_mm + POSTED_TOLERANCE_MM,
                depth,
            )
            .is_some_and(|[a, b]| segment_distance_sq(station, a, b) <= 1e-24)
    }

    pub(super) fn clear_slot_arrival(&mut self, centre: Point, depth: f64) -> bool {
        self.clear_arrival(centre, depth)
    }

    /// Candidate entry stations on the exact planar legs of the most recent
    /// native racetrack, inset from the end so the lead can approach a cap.
    pub(crate) fn rail_arrivals(&self, p: Point, depth: f64) -> Vec<Point> {
        let indices = self.sweep_bins.get(&self.key(p)).into_iter().flatten();
        indices
            .rev()
            .filter_map(|&index| {
                let [a, b] = self.sweeps[index];
                if !exact_entry_rail(a, b, self.radius)
                    || (a.z_chart_depth - depth).abs() > 1e-8
                    || depth + self.model.flute_length_mm
                        < self.model.blank_max[2] + POSTED_TOLERANCE_MM
                {
                    return None;
                }
                let [a, b] = [a.xy(), b.xy()];
                let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
                let length = dx.hypot(dy);
                let along = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length;
                let inset = (0.05 * self.radius).min(length * 0.25);
                let t = along.clamp(inset, length - inset) / length;
                Some([a[0] + t * dx, a[1] + t * dy])
            })
            .take(4)
            .collect()
    }

    /// Start a climb lead on a nearby committed cut or exact entry rail. The
    /// callers still certify each axial approach and the lead's engagement.
    pub(crate) fn nearby_floor_arrivals(&self, p: Point, heading: Point, depth: f64) -> Vec<Point> {
        let [x, y] = self.key(p);
        let mut seen = BTreeSet::new();
        let mut candidates = Vec::new();
        for dy in -2..=2 {
            for dx in -2..=2 {
                let Some(sweeps) = self.sweep_bins.get(&[x + dx, y + dy]) else {
                    continue;
                };
                for &index in sweeps.iter().rev().take(90) {
                    if !seen.insert(index) {
                        continue;
                    }
                    let [a, b] = self.sweeps[index];
                    if b.kind == MoveKind::Ramp && !exact_entry_rail(a, b, self.radius) {
                        continue;
                    }
                    let Some([a, b]) = clip_sweep(
                        a,
                        b,
                        self.model.blank_max[2] - self.model.flute_length_mm + POSTED_TOLERANCE_MM,
                        depth,
                    ) else {
                        continue;
                    };
                    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
                    let length_sq = dx * dx + dy * dy;
                    let fraction = if length_sq == 0.0 {
                        0.0
                    } else {
                        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length_sq).clamp(0.0, 1.0)
                    };
                    let projection = [a[0] + fraction * dx, a[1] + fraction * dy];
                    for start in [a, b, projection] {
                        let [dx, dy] = [p[0] - start[0], p[1] - start[1]];
                        let distance = dx.hypot(dy);
                        if distance < 0.02 || distance > 1.25 * self.radius {
                            continue;
                        }
                        let alignment = (dx * heading[0] + dy * heading[1]) / distance;
                        if alignment >= -0.05 {
                            let cost = distance * (1.0 + 2.0 * (1.0 - alignment));
                            candidates.push((cost, start));
                        }
                    }
                }
            }
        }
        candidates.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1[0].total_cmp(&b.1[0]))
                .then(a.1[1].total_cmp(&b.1[1]))
        });
        candidates.dedup_by(|a, b| a.1 == b.1);
        let mut starts: Vec<Point> = Vec::new();
        for (_, start) in candidates {
            if starts
                .iter()
                .all(|p| (p[0] - start[0]).hypot(p[1] - start[1]) > 0.10)
            {
                starts.push(start);
                if starts.len() == 48 {
                    break;
                }
            }
        }
        starts
    }

    /// Conservative fixed-axis cylindrical point containment. Clip the
    /// interpolation parameter to the axial slab, then test radial distance
    /// to the remaining part of the segment.
    pub(crate) fn point_clear(&self, point: Point, z: f64) -> bool {
        if z > self.model.blank_max[2] + POSTED_TOLERANCE_MM
            || (0..2).any(|i| {
                point[i] < self.model.blank_min[i] - POSTED_TOLERANCE_MM
                    || point[i] > self.model.blank_max[i] + POSTED_TOLERANCE_MM
            })
        {
            return true;
        }
        let [x, y] =
            std::array::from_fn(|i| ((point[i] - self.origin[i]) / self.pitch).floor() as usize);
        if x < self.width
            && y < self.height
            && self.surface[y * self.width + x] <= z - POSTED_TOLERANCE_MM
        {
            return true;
        }
        let key = self.key(point);
        let Some(sweeps) = self.sweep_bins.get(&key) else {
            return false;
        };
        let mut cache = self.point_query.borrow_mut();
        if cache.depth != Some(z.to_bits()) {
            cache.depth = Some(z.to_bits());
            cache.bins.clear();
        }
        let bin = cache.bins.entry(key).or_default();
        if bin.sweep_count != sweeps.len() {
            bin.sweep_count = sweeps.len();
            bin.capsules.clear();
            bin.capsules
                .extend(sweeps.iter().rev().take(768).filter_map(|&index| {
                    let [a, b] = self.sweeps[index];
                    let pad = sweep_pad(a, b, self.radius);
                    let clipped = clip_sweep(a, b, z - self.model.flute_length_mm + pad, z - pad)?;
                    Some(PointCapsule::new(clipped, self.radius - pad))
                }));
        }
        bin.capsules.iter().any(|capsule| capsule.contains(point))
    }

    fn slices(
        &self,
        a: Point,
        b: Point,
        radius: f64,
    ) -> impl Iterator<Item = (usize, usize, usize)> {
        StampGrid::from(self).slices(a, b, radius)
    }
}

fn posted_pose(p: PathPoint) -> PathPoint {
    PathPoint {
        x: posted_coordinate(p.x),
        y: posted_coordinate(p.y),
        z_chart_depth: posted_coordinate(p.z_chart_depth),
        ..p
    }
}

/// Use a wider test than the post's collinear merge so an ambiguous interior
/// vertex never supplies an exact posted cap.
fn may_merge_cuts([a, b]: [PathPoint; 2], [c, d]: [PathPoint; 2]) -> bool {
    b.kind.is_cut_pass()
        && b.kind == d.kind
        && (b.z_chart_depth - c.z_chart_depth).abs() <= POSTED_TOLERANCE_MM
        && segment_distance_sq(b.xy(), c.xy(), c.xy()) <= POSTED_TOLERANCE_MM.powi(2)
        && segment_distance_sq(b.xy(), a.xy(), d.xy()) <= POSTED_TOLERANCE_MM.powi(2)
}

fn swept_segment_contains(a: Point, b: Point, from: Point, to: Point) -> bool {
    (from == a && to == b)
        || (from == b && to == a)
        || (0..2).any(|fixed| {
            let free = 1 - fixed;
            a[fixed] == b[fixed]
                && from[fixed] == a[fixed]
                && to[fixed] == a[fixed]
                && [from, to]
                    .into_iter()
                    .all(|p| (a[free].min(b[free])..=a[free].max(b[free])).contains(&p[free]))
        })
}

fn clip_sweep(a: PathPoint, b: PathPoint, bottom: f64, top: f64) -> Option<[Point; 2]> {
    let (a, b) = if a.z_chart_depth <= b.z_chart_depth {
        (a, b)
    } else {
        (b, a)
    };
    if a.z_chart_depth > top || b.z_chart_depth < bottom || top < bottom {
        return None;
    }
    let dz = b.z_chart_depth - a.z_chart_depth;
    if dz == 0.0 {
        return Some([a.xy(), b.xy()]);
    }
    let low = ((bottom - a.z_chart_depth) / dz).max(0.0);
    let high = ((top - a.z_chart_depth) / dz).min(1.0);
    (low <= high).then(|| {
        [low, high].map(|t| std::array::from_fn(|i| a.xy()[i] + t * (b.xy()[i] - a.xy()[i])))
    })
}

fn segment_distance_sq(p: Point, a: Point, b: Point) -> f64 {
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    let [x, y] = [p[0] - a[0], p[1] - a[1]];
    let length_sq = dx * dx + dy * dy;
    let t = if length_sq == 0.0 {
        0.0
    } else {
        ((x * dx + y * dy) / length_sq).clamp(0.0, 1.0)
    };
    (x - t * dx).powi(2) + (y - t * dy).powi(2)
}

#[derive(Clone, Copy)]
struct StampGrid {
    origin: Point,
    pitch: f64,
    width: usize,
    height: usize,
}

impl From<&ClearedColumns> for StampGrid {
    fn from(grid: &ClearedColumns) -> Self {
        Self {
            origin: grid.origin,
            pitch: grid.pitch,
            width: grid.width,
            height: grid.height,
        }
    }
}

impl StampGrid {
    fn slices(
        self,
        a: Point,
        b: Point,
        radius: f64,
    ) -> impl Iterator<Item = (usize, usize, usize)> {
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let normal_y = if dy != 0.0 {
            radius * dx / dx.hypot(dy) * dy.signum()
        } else {
            0.0
        };
        let range = move |axis: usize, low: f64, high: f64, size: usize| {
            let index = |v| (v - self.origin[axis]) / self.pitch - 0.5;
            let lo = index(low).ceil().clamp(0.0, size as f64) as usize;
            let hi = (index(high).floor() + 1.0).clamp(lo as f64, size as f64) as usize;
            lo..hi
        };
        range(
            1,
            a[1].min(b[1]) - radius,
            a[1].max(b[1]) + radius,
            self.height,
        )
        .map(move |y| {
            let at = self.origin[1] + (y as f64 + 0.5) * self.pitch - a[1];
            let (lo, hi) = capsule_x_span(dx, dy, normal_y, at, radius);
            let x = range(0, a[0] + lo, a[0] + hi, self.width);
            (y * self.width, x.start, x.end)
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn axial_discs_chain_full_height_across_touching_floor_sweeps() {
        let radius = 1.0;
        let flute = 3.0 * radius;
        let model = PostedModel {
            cut_feed_mm_min: 1.0,
            entry_feed_mm_min: 1.0,
            flute_length_mm: flute,
            blank_min: [0.0, 0.0, -2.0 * flute],
            blank_max: [4.0 * radius, 4.0 * radius, 0.0],
        };
        let at = [2.0 * radius; 2];
        let target = -1.75 * flute;
        let station = |z_chart_depth| PathPoint {
            x: at[0],
            y: at[1],
            z_chart_depth,
            kind: MoveKind::Cut,
        };
        for (gap, expected) in [
            (0.0, AxialAccess::Clear),
            (radius / 8.0, AxialAccess::Blocked),
        ] {
            let mut stock = ClearedColumns::from_radius(radius, model).unwrap();
            let upper = station(target + flute + gap);
            let lower = station(target);
            stock.stamp(upper, upper);
            stock.stamp(lower, lower);
            assert_eq!(stock.axial_access(at, target), expected);
        }
    }

    use super::*;

    #[test]
    fn posted_cap_requires_a_real_posted_station() {
        let model = PostedModel {
            cut_feed_mm_min: 1000.0,
            entry_feed_mm_min: 500.0,
            flute_length_mm: 10.0,
            blank_min: [0.0, 0.0, -4.0],
            blank_max: [5.0, 5.0, 0.0],
        };
        let mut stock = ClearedColumns::from_radius(0.5, model).unwrap();
        let at = |x, y| PathPoint {
            x,
            y,
            z_chart_depth: -1.0,
            kind: MoveKind::Cut,
        };
        let (a, b) = (at(1.0, 2.0), at(3.0, 2.00006));
        let station = [2.0, 2.00003];
        stock.stamp(a, b);
        assert!(stock.clear_arrival(station, -1.0));
        assert!(!stock.posted_fed_cap(station, -1.0));
        assert!(stock.posted_fed_cap(b.xy(), -1.0));
        assert!(stock.retraces_posted_cut(b.xy(), a.xy(), -1.0));
    }

    #[test]
    fn boundary_station_can_leave_its_blank_face_without_new_contact() {
        let model = PostedModel {
            cut_feed_mm_min: 1000.0,
            entry_feed_mm_min: 500.0,
            flute_length_mm: 20.0,
            blank_min: [0.0, 0.0, -10.0],
            blank_max: [10.0, 10.0, 0.0],
        };
        let mut stock = ClearedColumns::from_radius(1.0, model).unwrap();
        let at = |x| PathPoint {
            x,
            y: 3.0,
            z_chart_depth: -4.0,
            kind: MoveKind::Cut,
        };
        let (from, to) = (at(-0.8), at(-1.5));
        assert!(!stock.exterior_leg(from.xy(), to.xy(), -4.0));
        stock.stamp(to, from);
        assert!(stock.exterior_leg(from.xy(), to.xy(), -4.0));
        assert!(stock.exterior_leg(to.xy(), from.xy(), -4.0));
        assert!(stock.retraces_cut(to.xy(), from.xy(), -4.0));
        assert!(!stock.exterior_leg(from.xy(), [-1.5, 3.001], -4.0));
        assert!(!stock.exterior_leg(from.xy(), to.xy(), -4.1));
        assert!(!stock.clear_link(from.xy(), to.xy(), -4.0));
    }

    #[test]
    fn raceway_arrival_uses_the_swept_line_without_certifying_lateral_margin() {
        let model = PostedModel {
            cut_feed_mm_min: 1000.0,
            entry_feed_mm_min: 500.0,
            flute_length_mm: 10.0,
            blank_min: [0.0, 0.0, -10.0],
            blank_max: [5.0, 5.0, 0.0],
        };
        let mut grid = ClearedColumns::from_radius(1.0, model).unwrap();
        let ramp_at = |x| PathPoint {
            x,
            y: 2.0,
            z_chart_depth: -4.0,
            kind: MoveKind::Ramp,
        };
        grid.stamp(ramp_at(1.0), ramp_at(4.0));
        assert!(grid.clear_arrival([2.0, 2.0], -4.0));
        assert!(!grid.clear_arrival([2.0, 2.1], -4.0));
        assert!(!grid.clear_arrival([2.0, 2.0], -4.01));
        assert!(!grid.clear_link([2.0, 2.0], [3.0, 2.0], -4.0));
    }

    #[test]
    fn overlapping_racetrack_legs_prove_an_interior_arrival() {
        let model = PostedModel {
            cut_feed_mm_min: 1000.0,
            entry_feed_mm_min: 500.0,
            flute_length_mm: 5.0,
            blank_min: [-4.0, -4.0, -5.0],
            blank_max: [4.0, 4.0, 0.0],
        };
        let mut stock = ClearedColumns::from_radius(1.0, model).unwrap();
        for x in [-0.04, 0.04] {
            let point = |y| PathPoint {
                x,
                y,
                z_chart_depth: -1.0,
                kind: MoveKind::Ramp,
            };
            stock.stamp(point(-2.0), point(2.0));
        }
        assert!(!stock.clear_link([0.0, 0.0], [0.0, 0.5], -1.0));
        assert!(stock.clear_arrival([0.0, 1.8], -1.0));
        assert!(!stock.clear_arrival([0.0, 2.05], -1.0));
        assert!(!stock.clear_arrival([0.0, 1.8], -1.01));
    }

    #[test]
    fn clearance_requires_earlier_sweeps_and_a_contiguous_axial_column() {
        let model = PostedModel {
            cut_feed_mm_min: 1000.0,
            entry_feed_mm_min: 500.0,
            flute_length_mm: 5.0,
            blank_min: [0.0, 0.0, -20.0],
            blank_max: [5.0, 5.0, 0.0],
        };
        let mut grid = ClearedColumns {
            model,
            sweeps: Vec::new(),
            sweep_bins: BTreeMap::new(),
            station_depths: BTreeMap::new(),
            origin: [0.0, 0.0],
            pitch: 0.25,
            pad: 0.25 / 2.0_f64.sqrt(),
            width: 20,
            height: 20,
            radius: 1.0,
            surface: vec![0.0; 400],
            point_query: RefCell::default(),
            axial_cache: RefCell::default(),
        };
        let point = |x, y, z| PathPoint {
            x,
            y,
            z_chart_depth: z,
            kind: MoveKind::Cut,
        };
        let route = ([1.0, 2.5], [4.0, 2.5]);
        assert!(!grid.clear_link(route.0, route.1, -4.0));
        for i in 0..=20 {
            let y = i as f64 * 0.25;
            grid.stamp(point(0.0, y, -8.0), point(5.0, y, -8.0));
        }
        assert!(!grid.clear_link(route.0, route.1, -4.0));
        for z in [-4.0, -8.0] {
            for i in 0..=20 {
                let y = i as f64 * 0.25;
                grid.stamp(point(0.0, y, z), point(5.0, y, z));
            }
        }
        assert!(grid.clear_link(route.0, route.1, -8.0));
        assert!(!grid.clear_link(route.0, route.1, -9.0));
    }
}

/// A supplemental entry can land on a small rest target surrounded by
/// untouched stock at its new depth. Include that surrounding stock before
/// fitting an enclosed pocket path. The protected rings remain unchanged.
pub(crate) fn admit_unswept_entry_cavities(level: &mut Level, deepest_prior: f64) -> usize {
    use crate::section::MoveKind;
    use clipper2_rust::{FillRule, PathsD, PointD, area_paths, intersect_d, union_d};

    if level.depth >= deepest_prior - POSTED_TOLERANCE_MM {
        return 0;
    }
    let ending_at_floor: Vec<_> = level
        .before_path
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            (p.kind == MoveKind::Ramp
                && (p.z_chart_depth - level.depth).abs() < 1e-6
                && level
                    .before_path
                    .get(i + 1)
                    .is_none_or(|next| !next.kind.is_entry()))
            .then_some(p.xy())
        })
        .collect();
    if ending_at_floor.is_empty() {
        return 0;
    }
    let area = |ring: &[Point]| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
            .sum::<f64>()
            * 0.5
    };
    let inside = |ring: &[Point], [x, y]: Point| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|&(a, b)| {
                (a[1] > y) != (b[1] > y) && a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) > x
            })
            .count()
            % 2
            != 0
    };
    let targets: PathsD = level
        .section
        .removable_polylines
        .iter()
        .map(|ring| ring.iter().map(|&[x, y]| PointD::new(x, y)).collect())
        .collect();
    let mut additions = Vec::new();
    for hole in &level.section.protected_polylines {
        let signed = area(hole);
        if signed >= 0.0 || !ending_at_floor.iter().any(|&p| inside(hole, p)) {
            continue;
        }
        let cavity: PathsD = vec![hole.iter().rev().map(|&[x, y]| PointD::new(x, y)).collect()];
        let target_area = area_paths(&intersect_d(&targets, &cavity, FillRule::NonZero, 6));
        // A target occupying most of the cavity already provides the guide.
        // The extra guard is for isolated rest targets inside an uncut cavity.
        if target_area < -0.25 * signed {
            additions.extend(cavity);
        }
    }
    if additions.is_empty() {
        return 0;
    }
    level.section.removable_polylines = union_d(&targets, &additions, FillRule::NonZero, 6)
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| [p.x, p.y]).collect())
        .collect();
    additions.len()
}

/// A supplemental exterior floor can begin before the surrounding stock has
/// been reached. Give the existing front solver the stock between its rest
/// target and the open edge so its first arrival can come from air.
pub(crate) fn can_approach_open_floor(
    level: &Level,
    model: PostedModel,
    deepest_prior: f64,
) -> bool {
    let depth = level.depth;
    if depth >= deepest_prior - POSTED_TOLERANCE_MM
        || !level.before_path.iter().any(|p| p.kind.is_cut_pass())
    {
        return false;
    }
    let [min_x, min_y, _] = model.blank_min;
    let [max_x, max_y, _] = model.blank_max;
    level.before_path.iter().any(|p| {
        if p.kind != MoveKind::Rapid || (p.z_chart_depth - depth).abs() > POSTED_TOLERANCE_MM {
            return false;
        }
        let dx = (p.x - p.x.clamp(min_x, max_x)).abs();
        let dy = (p.y - p.y.clamp(min_y, max_y)).abs();
        dx.hypot(dy) >= level.tool_radius - POSTED_TOLERANCE_MM
    })
}

pub(crate) fn admit_open_floor_stock(level: &mut Level, model: PostedModel) {
    use clipper2_rust::{FillRule, PathD, PathsD, PointD, area, difference_d, union_d};

    let [min_x, min_y, _] = model.blank_min;
    let [max_x, max_y, _] = model.blank_max;
    let to_path =
        |ring: &[Point]| -> PathD { ring.iter().map(|&[x, y]| PointD::new(x, y)).collect() };
    let blank = vec![to_path(&[
        [min_x, min_y],
        [max_x, min_y],
        [max_x, max_y],
        [min_x, max_y],
    ])];
    let protected: PathsD = level
        .section
        .protected_polylines
        .iter()
        .map(|ring| to_path(ring))
        .collect();
    let exterior: PathsD = difference_d(&blank, &protected, FillRule::NonZero, 6)
        .into_iter()
        .filter(|ring| {
            area(ring) < 0.0
                || ring.iter().any(|p| {
                    [p.x - min_x, p.x - max_x, p.y - min_y, p.y - max_y]
                        .iter()
                        .any(|d| d.abs() <= POSTED_TOLERANCE_MM)
                })
        })
        .collect();
    let targets: PathsD = level
        .section
        .removable_polylines
        .iter()
        .map(|ring| to_path(ring))
        .collect();
    level.section.removable_polylines = union_d(&targets, &exterior, FillRule::NonZero, 6)
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| [p.x, p.y]).collect())
        .collect();
}
