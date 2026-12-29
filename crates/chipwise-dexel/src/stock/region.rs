//! Continuous local evidence for inspection. Each query owns only the nearby
//! envelopes, never a lattice or a cache of decisions. The caller supplies
//! the original blank and the full motion prefix in the query frame.

use super::{Component, Layer, Radius, StockShape, Sweep, Tool};
use chipwise_geom::array::{Point, Pose, add, cross, dot, norm, normalize, scale, sub};
use chipwise_trig::hypot;
use std::sync::atomic::{AtomicBool, Ordering};

/// What stopped a local proof. Cancellation never produces evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Canceled,
    Budget,
    Motion,
    Boundary,
}

/// A strict interior point witnesses some material. It says nothing about
/// the rest of the query. Both negative answers cover the whole closed set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Evidence {
    OutsideBlank,
    Covered,
    InteriorPoint(Point),
}

type Result<T> = std::result::Result<T, Limit>;

/// One playback tool, including non-cutting components for exclusion.
pub struct Profile {
    layers: Vec<Layer>,
    error: f64,
    reach: f64,
}

impl Profile {
    pub fn new(tool: &Tool) -> Result<Self> {
        let (slabs, error) = tool
            .revolved
            .slabs_with_bound()
            .map_err(|_| Limit::Motion)?;
        if slabs.len() > 4096 {
            return Err(Limit::Budget);
        }
        let layers = slabs
            .into_iter()
            .map(|s| s.layer().map_err(|_| Limit::Motion))
            .collect::<Result<Vec<_>>>()?;
        let reach = layers
            .iter()
            .map(|l| hypot(l.low.abs().max(l.high.abs()), l.max_radius).next_up())
            .fold(0., f64::max);
        if !(reach.is_finite() && reach > 0. && error.is_finite() && error >= 0.) {
            return Err(Limit::Motion);
        }
        Ok(Self {
            layers,
            error,
            reach,
        })
    }

    pub fn reach(&self) -> f64 {
        self.reach
    }
}

#[derive(Clone, Copy)]
struct Cell {
    lo: Point,
    hi: Point,
}

impl Cell {
    fn corners(self) -> [Point; 8] {
        std::array::from_fn(|i| std::array::from_fn(|a| [self.lo[a], self.hi[a]][i >> a & 1]))
    }

    fn centre(self) -> Point {
        std::array::from_fn(|i| self.lo[i].midpoint(self.hi[i]))
    }

    fn contains(self, p: Point) -> bool {
        (0..3).all(|i| self.lo[i] <= p[i] && p[i] <= self.hi[i])
    }

    fn intersects(self, other: Self) -> bool {
        (0..3).all(|i| self.lo[i] <= other.hi[i] && other.lo[i] <= self.hi[i])
    }
}

/// The exact cutter translation is bracketed by eroding and expanding a
/// frozen-axis chord. The same error bounds both directions. Contacts can
/// defeat a material witness but never establish clearance.
struct Envelope {
    from: Pose,
    delta: Point,
    layer: Layer,
    pad: f64,
    cutting: bool,
    bounds: Cell,
}

impl Envelope {
    // Outer cylinder: necessary axial interval and transverse capsule.
    // These can use different chord parameters, which only enlarges the set.
    fn may_touch(&self, p: Point) -> bool {
        if !self.bounds.contains(p) {
            return false;
        }
        let axis = self.from.axis;
        let v = sub(p, self.from.tip);
        let h = dot(v, axis);
        let dh = dot(self.delta, axis);
        if h < self.layer.low + dh.min(0.) - self.pad || h > self.layer.high + dh.max(0.) + self.pad
        {
            return false;
        }
        let offset = cross(v, axis);
        let travel = cross(self.delta, axis);
        let length = norm(travel);
        let distance = if length > self.pad {
            let along = scale(travel, length.recip());
            norm(sub(
                offset,
                scale(along, dot(offset, along).clamp(0., length)),
            ))
        } else {
            norm(offset) - length
        };
        !distance.is_finite() || distance <= self.layer.max_radius + self.pad
    }

    fn mask(&self, corners: &[Point; 8]) -> u8 {
        if !self.cutting {
            return 0;
        }
        let axis = self.from.axis;
        let to = Pose {
            tip: add(self.from.tip, self.delta),
            axis,
        };
        let sweep = Sweep::new(self.from, to, axis, self.layer);
        let mut mask = 0;
        for (i, &p) in corners.iter().enumerate() {
            if self.bounds.contains(p) && sweep.covers_point(p, 1., -self.pad) {
                mask |= 1 << i;
            }
        }
        mask
    }
}

/// A shear, with its exact inverse defined by the same stored coefficients.
/// Only one coordinate changes. Outward rounding brackets both ends of
/// each of the four edges parallel to it. Their hull encloses the preimage.
#[derive(Clone, Copy)]
struct Shear {
    axis: usize,
    k: Point,
}

impl Shear {
    fn transverse(cut: &Envelope) -> Option<Self> {
        let n = cross(cut.from.axis, cut.delta);
        let axis = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))?;
        if n[axis] == 0. {
            return None;
        }
        let mut k = n.map(|c| c / n[axis]);
        k[axis] = 0.;
        (k != [0.; 3]).then_some(Self { axis, k })
    }

    fn bound(self, p: Point, upper: bool, inverse: bool) -> f64 {
        let out = |x: f64| if upper { x.next_up() } else { x.next_down() };
        let mut value = p[self.axis];
        for (k, x) in self.k.into_iter().zip(p) {
            if k != 0. {
                let term = if inverse { -k } else { k };
                value = out(value + out(term * x));
            }
        }
        value
    }

    fn enclose(self, mut cell: Cell) -> Cell {
        let extreme = |upper| {
            let p = std::array::from_fn(|i| {
                if (self.k[i] < 0.) != upper {
                    cell.hi[i]
                } else {
                    cell.lo[i]
                }
            });
            self.bound(p, upper, false)
        };
        let (lo, hi) = (extreme(false), extreme(true));
        cell.lo[self.axis] = lo;
        cell.hi[self.axis] = hi;
        cell
    }
}

struct Work<'a> {
    canceled: &'a AtomicBool,
    remaining: usize,
}

impl Work<'_> {
    fn charge(&mut self) -> Result<()> {
        if self.canceled.load(Ordering::Relaxed) {
            return Err(Limit::Canceled);
        }
        self.remaining = self.remaining.checked_sub(1).ok_or(Limit::Budget)?;
        Ok(())
    }
}

/// A single bounded inspection. All coordinates refer to one common frame.
/// Supply every span capable of changing the original stock, including
/// contacts, before calling [Self::finish]. Adding a chord consumes the
/// previous state so an interrupted input cannot return a partial verdict.
pub struct Inspector<'a> {
    blank: StockShape,
    blank_pad: f64,
    query: Cell,
    nearby: Vec<Envelope>,
    work: Work<'a>,
    uncertain_motion: bool,
    depth_limited: bool,
}

impl<'a> Inspector<'a> {
    /// Clip the search to the possible extent of the original blank. Zero
    /// width along a section normal is valid and never snapped to a grid.
    pub fn new(
        blank: StockShape,
        error: f64,
        min: Point,
        max: Point,
        canceled: &'a AtomicBool,
    ) -> Result<Self> {
        let (mut lo, mut hi) = blank.bounds().map_err(|_| Limit::Motion)?;
        if let StockShape::Cylinder { start, end, radius } = blank {
            // Avoid cancellation in sqrt(1-axis[i]²) near alignment.
            let axis = normalize(sub(end, start)).ok_or(Limit::Motion)?;
            for i in 0..3 {
                let extent = radius * hypot(axis[(i + 1) % 3], axis[(i + 2) % 3]).next_up();
                lo[i] = start[i].min(end[i]) - extent;
                hi[i] = start[i].max(end[i]) + extent;
            }
        }
        if !(error.is_finite() && error >= 0.)
            || (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i])
        {
            return Err(Limit::Motion);
        }
        let scale = lo
            .into_iter()
            .chain(hi)
            .chain(min)
            .chain(max)
            .map(f64::abs)
            .fold(1., f64::max);
        let blank_pad = error + 8e-9 + 512. * f64::EPSILON * scale;
        if !blank_pad.is_finite() {
            return Err(Limit::Motion);
        }
        Ok(Self {
            blank,
            blank_pad,
            query: Cell {
                lo: std::array::from_fn(|i| min[i].max(lo[i] - blank_pad)),
                hi: std::array::from_fn(|i| max[i].min(hi[i] + blank_pad)),
            },
            nearby: Vec::new(),
            work: Work {
                canceled,
                remaining: 1 << 20,
            },
            uncertain_motion: false,
            depth_limited: false,
        })
    }

    /// Bound all tool points by a translation along this tip chord with the
    /// starting axis held fixed. Include the error of the frame change and
    /// the maximum displacement due to curvature and tool rotation.
    pub fn chord(
        mut self,
        profile: &Profile,
        from: Pose,
        end: Point,
        error: f64,
        cutting: bool,
    ) -> Result<Self> {
        if !from.tip.into_iter().chain(end).all(f64::is_finite)
            || !(error >= 0. && error.is_finite())
            || (norm(from.axis) - 1.).abs() > 1e-10
        {
            return Err(Limit::Motion);
        }
        let axis = normalize(from.axis).ok_or(Limit::Motion)?;
        let from = Pose { axis, ..from };
        let delta = sub(end, from.tip);
        let size = from
            .tip
            .into_iter()
            .chain(end)
            .map(f64::abs)
            .fold(1., f64::max);
        let pad = error + profile.error + 8e-9 * profile.reach.max(1.) + 512. * f64::EPSILON * size;
        if !pad.is_finite() || !delta.into_iter().all(f64::is_finite) {
            return Err(Limit::Motion);
        }
        for &layer in &profile.layers {
            self.work.charge()?;
            let extent = |i: usize, upper: bool| {
                let a = axis[i] * layer.low;
                let b = axis[i] * layer.high;
                let r =
                    layer.max_radius * hypot(axis[(i + 1) % 3], axis[(i + 2) % 3]).next_up() + pad;
                if upper {
                    from.tip[i].max(end[i]) + a.max(b) + r
                } else {
                    from.tip[i].min(end[i]) + a.min(b) - r
                }
            };
            let bounds = Cell {
                lo: std::array::from_fn(|i| extent(i, false)),
                hi: std::array::from_fn(|i| extent(i, true)),
            };
            if !self.query.intersects(bounds) {
                continue;
            }
            if self.nearby.len() >= 8192 {
                return Err(Limit::Budget);
            }
            // Linear and spherical bands are convex. A corner test on a
            // non-convex band would not establish the interior.
            let convex = !matches!(layer.radius, Radius::Circular(_));
            let cutting = cutting && layer.component == Component::Cutter && convex;
            self.uncertain_motion |= !cutting || error > 0. || profile.error > 0.;
            self.nearby.push(Envelope {
                from,
                delta,
                layer,
                pad,
                cutting,
                bounds,
            });
        }
        Ok(self)
    }

    // A bar can miss the whole query even within its bounding box.
    // Try its two cap normals and a radial support plane towards the
    // centre of the cell. A poor direction only loses the exclusion.
    fn outside(&self) -> bool {
        if (0..3).any(|i| self.query.lo[i] > self.query.hi[i]) {
            return true;
        }
        let StockShape::Cylinder { start, end, radius } = self.blank else {
            return false;
        };
        let delta = sub(end, start);
        let Some(axis) = normalize(delta) else {
            return false;
        };
        let radial = cross(axis, cross(sub(self.query.centre(), start), axis));
        let corners = self.query.corners();
        [axis, scale(axis, -1.), radial]
            .into_iter()
            .filter_map(normalize)
            .any(|n| {
                let support =
                    dot(n, delta).max(0.) + radius * norm(cross(axis, n)) + self.blank_pad;
                corners.iter().all(|&p| dot(n, sub(p, start)) > support)
            })
    }

    fn inside(&self, point: Point) -> bool {
        let pad = self.blank_pad;
        match self.blank {
            StockShape::Box { min, max } => {
                (0..3).all(|i| point[i] > min[i] + pad && point[i] < max[i] - pad)
            }
            StockShape::Cylinder { start, end, radius } => {
                let d = sub(end, start);
                let Some(axis) = normalize(d) else {
                    return false;
                };
                let v = sub(point, start);
                let h = dot(v, axis);
                h > pad && h < norm(d) - pad && norm(cross(v, axis)) < radius - pad
            }
        }
    }

    fn material(&mut self, p: Point) -> Result<bool> {
        if !self.query.contains(p) || !self.inside(p) {
            return Ok(false);
        }
        for sweep in &self.nearby {
            self.work.charge()?;
            if sweep.may_touch(p) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn finish(mut self) -> Result<Evidence> {
        self.work.charge()?;
        if self.outside() {
            return Ok(Evidence::OutsideBlank);
        }
        match self.search(self.query, None, 0)? {
            Some(answer) => Ok(answer),
            None if self.depth_limited => Err(Limit::Budget),
            None if self.uncertain_motion => Err(Limit::Motion),
            None => Err(Limit::Boundary),
        }
    }

    fn search(&mut self, cell: Cell, shear: Option<Shear>, depth: u8) -> Result<Option<Evidence>> {
        self.work.charge()?;
        let mut corners = cell.corners();
        if let Some(frame) = shear {
            for (i, p) in corners.iter_mut().enumerate() {
                p[frame.axis] = frame.bound(*p, i & (1 << frame.axis) != 0, true);
            }
        }
        let mut covered = 0u8;
        let mut edges = [0u8; 3];
        let mut hint = None;
        let mut score = 0;
        for cut in &self.nearby {
            self.work.charge()?;
            let mask = cut.mask(&corners);
            if mask == u8::MAX {
                return Ok(Some(Evidence::Covered));
            }
            if mask == 0 {
                continue;
            }
            covered |= mask;
            for (i, known) in edges.iter_mut().enumerate() {
                *known |= mask & (mask >> (1 << i));
            }
            // Only a locally contributing sweep may suggest a frame.
            if depth == 0
                && shear.is_none()
                && mask.count_ones() > score
                && let Some(frame) = Shear::transverse(cut)
            {
                score = mask.count_ones();
                hint = Some(frame);
            }
        }
        // Test actual points of the selection only. The sheared enclosure
        // may include stock outside the requested rectangle.
        if shear.is_none() {
            let centre = cell.centre();
            if self.material(centre)? {
                return Ok(Some(Evidence::InteriorPoint(centre)));
            }
            for (i, p) in corners.iter().enumerate() {
                if covered & (1 << i) == 0 && self.material(*p)? {
                    return Ok(Some(Evidence::InteriorPoint(*p)));
                }
            }
        }
        if covered != u8::MAX {
            return Ok(None);
        }
        if depth >= 32 {
            self.depth_limited |= shear.is_none();
            return Ok(None);
        }
        if let Some(frame) = hint {
            // Try the oblique enclosure once. Reserve at least half of
            // remaining work for the exact original box if it is too large.
            let reserve = self.work.remaining.div_ceil(2);
            self.work.remaining -= reserve;
            let attempt = self.search(frame.enclose(cell), Some(frame), 0);
            self.work.remaining += reserve;
            match attempt {
                Ok(Some(answer)) => return Ok(Some(answer)),
                Ok(None) | Err(Limit::Budget) => {}
                Err(other) => return Err(other),
            }
        }
        // Prefer dimensions whose four edges lack common witnesses.
        let split = (0..3)
            .filter_map(|i| {
                let mid = cell.lo[i].midpoint(cell.hi[i]);
                let known = edges[i] & [0x55, 0x33, 0x0f][i];
                (cell.lo[i] < mid && mid < cell.hi[i]).then_some((
                    4 - known.count_ones(),
                    cell.hi[i] - cell.lo[i],
                    i,
                    mid,
                ))
            })
            .max_by(|a, b| a.partial_cmp(b).unwrap());
        let Some((_, _, i, mid)) = split else {
            return Ok(None);
        };
        let (mut low, mut high) = (cell, cell);
        low.hi[i] = mid;
        high.lo[i] = mid;
        let first = self.search(low, shear, depth + 1)?;
        if matches!(first, Some(Evidence::InteriorPoint(_))) || (shear.is_some() && first.is_none())
        {
            return Ok(first);
        }
        let second = self.search(high, shear, depth + 1)?;
        Ok(match (first, second) {
            (_, Some(Evidence::InteriorPoint(p))) => Some(Evidence::InteriorPoint(p)),
            (Some(Evidence::Covered), Some(Evidence::Covered)) => Some(Evidence::Covered),
            _ => None,
        })
    }
}
