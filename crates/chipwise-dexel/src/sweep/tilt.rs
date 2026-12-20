//! Continuous dexel intersections along a tip chord with a shortest-arc axis.
//!
//! Freeze the orientation at the midpoint of a time interval and translate
//! an axial station along its endpoint chord. The remaining displacement
//! is bounded by that station's chord error and the rotation of the part of
//! the layer near the ray. The eroded layer proves removal and the expanded
//! layer bounds possible intersections. Refine only where they disagree.

use chipwise_geom::array::{cross, norm, normalize};

use super::{DirectionTerms, EPSILON, Path, Point, Pose, Range, Sweep, add, circular, dot, scale};
use crate::tool::{CircularRadius, Layer, Radius};

// At most 1023 nodes for a ray. Admission checks that even the global
// reach bound attains the required precision at the deepest leaves.
const MAX_DEPTH: u8 = 9;
const MAX_SPATIAL_ERROR: f64 = 0.001; // mm

impl Sweep {
    pub(crate) fn tilt_resolution(spacing: f64) -> f64 {
        (spacing / 256.0).min(MAX_SPATIAL_ERROR)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Tilt {
    tangent: Point,
    last_axis: Point,
    last_tip: Point,
    angle: f64,
    reach: f64,
    max_radius: f64,
    resolution: f64,
    roundoff: f64,
    interpolation_error: f64,
    collision: bool,
}

impl Sweep {
    pub(crate) fn is_tilting(&self) -> bool {
        matches!(self.path, Path::Tilt(_))
    }

    /// Use the existing closed-form translation for equal axes. For a tilt,
    /// require a search depth that can attain the geometric error allowance.
    pub(crate) fn between(
        from: Pose,
        to: Pose,
        midpoint_axis: Point,
        layer: Layer,
        spacing: f64,
        collision: bool,
        interpolation_error: f64,
    ) -> Result<Self, ()> {
        if from.axis == to.axis && interpolation_error == 0.0 {
            return Ok(Self::new(from, to, midpoint_axis, layer));
        }
        let start = normalize(from.axis).ok_or(())?;
        let end = normalize(to.axis).ok_or(())?;
        let cross_axis = cross(start, end);
        let angle = chipwise_trig::atan2(norm(cross_axis), dot(start, end));
        if angle == 0.0 && interpolation_error == 0.0 {
            return Ok(Self::new(from, to, midpoint_axis, layer));
        }
        let tangent = normalize(cross_axis).map_or([0.0; 3], |line| cross(line, start));
        let reach = chipwise_trig::hypot(layer.low.abs().max(layer.high.abs()), layer.max_radius);
        let resolution = Self::tilt_resolution(spacing);
        let roundoff = 8.0 * EPSILON
            + 64.0
                * f64::EPSILON
                * from
                    .tip
                    .into_iter()
                    .chain(to.tip)
                    .map(f64::abs)
                    .fold(reach.max(1.0), f64::max);
        let tilt = Tilt {
            tangent,
            last_axis: end,
            last_tip: to.tip,
            angle,
            reach,
            max_radius: layer.max_radius,
            resolution,
            roundoff,
            interpolation_error,
            collision,
        };
        let angular_error = tilt.angular_error(1.0);
        let pad = angular_error + interpolation_error;
        if !pad.is_finite()
            || !(0.0..=resolution).contains(&interpolation_error)
            || resolution <= roundoff
            || tilt.angular_error(1.0 / f64::from(1u16 << MAX_DEPTH)) > resolution
        {
            return Err(());
        }
        // A rigid point on the tool follows its endpoint chord within
        // reach*angle²/8. Bound the whole layer by the union of the end
        // boxes and that sag, tighter than padding the box at a frozen
        // midpoint axis by the full first-order angular displacement.
        let sag = reach * angle * angle / 8.0 + interpolation_error + roundoff;
        let first = Self::new(from, from, start, layer);
        let last = Self::new(to, to, end, layer);
        Ok(Self {
            delta: super::sub(to.tip, from.tip),
            path: Path::Tilt(tilt),
            min: std::array::from_fn(|axis| first.min[axis].min(last.min[axis]) - sag),
            max: std::array::from_fn(|axis| first.max[axis].max(last.max[axis]) + sag),
            ..first
        })
    }

    /// Offset the meridian in its axial/radial plane and move the caps.
    /// Both signs bound a Euclidean offset of the convex meridian.
    fn padded(mut self, pad: f64) -> Option<Self> {
        if pad == 0.0 {
            return Some(self);
        }
        let low = self.slab.low;
        self.slab.low -= pad;
        self.slab.high += pad;
        self.radius = match self.radius {
            Radius::Linear { at_low, slope: 0.0 } => {
                let at_low = at_low + pad;
                if at_low <= 0.0 {
                    return None;
                }
                Radius::Linear { at_low, slope: 0.0 }
            }
            Radius::Linear { at_low, slope } => {
                let at_low =
                    at_low + slope * (self.slab.low - low) + pad * chipwise_trig::hypot(slope, 1.0);
                let at_high = at_low + slope * (self.slab.high - self.slab.low);
                if at_low.max(at_high) <= 0.0 {
                    return None;
                }
                if at_low < 0.0 && slope > 0.0 {
                    self.slab.low -= at_low / slope;
                }
                if at_high < 0.0 && slope < 0.0 {
                    self.slab.high -= at_high / slope;
                }
                Radius::Linear {
                    at_low: at_low.max(0.0),
                    slope,
                }
            }
            Radius::Sphere { radius, center } => {
                let radius = radius + pad;
                if radius <= 0.0 {
                    return None;
                }
                self.slab.low = self.slab.low.max(center - radius);
                self.slab.high = self.slab.high.min(center + radius);
                Radius::Sphere { radius, center }
            }
            Radius::Circular(arc) => {
                let radius = arc.radius + pad;
                if radius <= 0.0 {
                    return None;
                }
                let original_at_center = arc.at(arc.center_z);
                let meridian_center = original_at_center - arc.radius;
                let at_center = original_at_center + pad;
                if at_center <= 0.0 {
                    return None;
                }
                // An offset can cross the spindle axis inside the caps.
                // Only heights with a nonnegative profile have material.
                let axial_reach = if meridian_center < 0.0 {
                    (at_center * (radius - meridian_center)).sqrt()
                } else {
                    radius
                };
                self.slab.low = self.slab.low.max(arc.center_z - axial_reach);
                self.slab.high = self.slab.high.min(arc.center_z + axial_reach);
                Radius::Circular(CircularRadius::new(
                    arc.center_z,
                    radius,
                    arc.center_z,
                    at_center,
                ))
            }
        };
        (self.slab.high > self.slab.low).then_some(self)
    }

    fn frozen_ray(
        self,
        point: Point,
        direction: Point,
        limits: Range,
        terms: Option<&DirectionTerms>,
    ) -> Option<Range> {
        match self.radius {
            Radius::Circular(arc) => circular::ray(&self, arc, point, direction, limits),
            _ => self.intersect_ray(terms?.at(&self, point), limits),
        }
    }
}

impl Tilt {
    pub(super) fn geometry(self, out: &mut impl FnMut(&[u8])) {
        for value in self
            .tangent
            .into_iter()
            .chain(self.last_axis)
            .chain(self.last_tip)
            .chain([
                self.angle,
                self.reach,
                self.max_radius,
                self.resolution,
                self.roundoff,
                self.interpolation_error,
            ])
        {
            out(&value.to_bits().to_le_bytes());
        }
        out(&[u8::from(self.collision)]);
    }

    fn angular_error(self, width: f64) -> f64 {
        self.reach * self.angle * width * 0.5 + self.roundoff
    }

    fn axis_at(self, initial: Point, f: f64) -> Point {
        if f == 0.0 {
            return initial;
        }
        if f == 1.0 {
            return self.last_axis;
        }
        let (sin, cos) = chipwise_trig::sin_cos(self.angle * f);
        add(scale(initial, cos), scale(self.tangent, sin))
    }

    fn tip_at(self, sweep: &Sweep, time: f64) -> Point {
        if time == 1.0 {
            self.last_tip
        } else {
            add(sweep.start, scale(sweep.delta, time))
        }
    }

    fn frozen(self, sweep: &Sweep, a: f64, b: f64) -> Sweep {
        let start = self.tip_at(sweep, a);
        Sweep {
            start,
            delta: super::sub(self.tip_at(sweep, b), start),
            axis: self.axis_at(sweep.axis, a.midpoint(b)),
            path: Path::Translation,
            ..*sweep
        }
    }

    /// Translate the midpoint orientation through the true positions of
    /// an axial station near this ray. Its remaining rotation lever is
    /// the radius and the local axial spread, even for a long flute.
    fn envelope(
        self,
        sweep: &Sweep,
        [a, b]: [f64; 2],
        point: Point,
        direction: Point,
        limits: Range,
    ) -> Option<(Sweep, f64)> {
        let mut frozen = self.frozen(sweep, a, b);
        let angle = self.angle * (b - a);
        let sag_factor = angle * angle / 8.0;
        // Before choosing the station, bound axial coordinates under any
        // actual orientation and any station shift along the layer. A
        // station shift projected onto the midpoint axis is second order.
        let global_error = self.angular_error(b - a);
        let global_pad = global_error + self.reach * sag_factor + self.interpolation_error;
        let height = dot(super::sub(point, frozen.start), frozen.axis);
        let travel = dot(frozen.delta, frozen.axis);
        let along = dot(direction, frozen.axis);
        let first = along * limits.low;
        let last = along * limits.high;
        let low = (height + first.min(last) - travel.max(0.0) - global_pad).max(sweep.slab.low);
        let high = (height + first.max(last) - travel.min(0.0) + global_pad).min(sweep.slab.high);
        if low > high {
            return None;
        }
        let station = low.midpoint(high);
        let local_reach = chipwise_trig::hypot((high - low) * 0.5, self.max_radius);
        // The station arc stays within its own chord sag. Offset from
        // that station, tool points rotate by at most half the subangle.
        let angular_error = local_reach * angle * 0.5 + station.abs() * sag_factor + self.roundoff;
        if angular_error >= global_error {
            return Some((frozen, global_error));
        }
        let first_axis = self.axis_at(sweep.axis, a);
        let last_axis = self.axis_at(sweep.axis, b);
        frozen.start = add(
            frozen.start,
            scale(super::sub(first_axis, frozen.axis), station),
        );
        frozen.delta = add(
            frozen.delta,
            scale(super::sub(last_axis, first_axis), station),
        );
        Some((frozen, angular_error))
    }

    pub(super) fn ranges(
        self,
        sweep: &Sweep,
        point: Point,
        direction: Point,
        limits: Range,
        runs: &mut Vec<Range>,
        has_stock: impl Fn(Range) -> bool,
    ) {
        let mut query = RayQuery {
            tilt: self,
            sweep,
            point,
            direction,
            runs,
            has_stock,
        };
        query.visit(0.0, 1.0, limits, MAX_DEPTH);
    }

    fn sample_error(self, fraction: f64) -> f64 {
        if fraction == 0.0 || fraction == 1.0 {
            0.0
        } else {
            self.interpolation_error
        }
    }

    /// Reject points outside the starting-axis swept tube before solving
    /// any envelope. The entire layer fits this padded capsule with caps
    /// because its orientation can change by at most the span's full angle.
    fn may_reach(self, sweep: &Sweep, point: Point) -> bool {
        let pad = self.reach * self.angle + self.interpolation_error + self.roundoff;
        let relative = super::sub(point, sweep.start);
        let height = dot(relative, sweep.axis);
        let axial_travel = dot(sweep.delta, sweep.axis);
        let caps = Range::new(sweep.slab.low - pad, sweep.slab.high + pad);
        let Some(time) = Range::new(0.0, 1.0).affine(height, -axial_travel, caps) else {
            return false;
        };
        let radial = super::sub(relative, scale(sweep.axis, height));
        let travel = super::sub(sweep.delta, scale(sweep.axis, axial_travel));
        let travel_squared = dot(travel, travel);
        let time = if travel_squared > 0.0 {
            (dot(radial, travel) / travel_squared).clamp(time.low, time.high)
        } else {
            time.low
        };
        let nearest = super::sub(radial, scale(travel, time));
        let bound = self.max_radius + pad;
        dot(nearest, nearest) <= bound * bound
    }

    pub(super) fn first_contact(self, sweep: &Sweep, point: Point) -> Option<f64> {
        self.find_contact::<true>(sweep, point)
    }

    pub(super) fn reaches_point(self, sweep: &Sweep, point: Point) -> bool {
        self.find_contact::<false>(sweep, point).is_some()
    }

    fn find_contact<const EARLIEST: bool>(self, sweep: &Sweep, point: Point) -> Option<f64> {
        // The point tube bounds the physical layer. Noncutting rays can
        // keep an outer-envelope contact beyond that layer, so they must
        // use the same envelope for its attributed clock.
        if !self.collision && !self.may_reach(sweep, point) {
            return None;
        }
        if self.sample_contains(sweep, point, 0.0) {
            return Some(0.0);
        }
        let sampled = || self.sampled_contact(sweep, point, [0.5, 1.0]);
        if EARLIEST {
            self.contact::<true>(sweep, point, 0.0, 1.0, MAX_DEPTH)
                .or_else(sampled)
        } else {
            sampled().or_else(|| self.contact::<false>(sweep, point, 0.0, 1.0, MAX_DEPTH))
        }
    }

    fn sample_contains(self, sweep: &Sweep, point: Point, fraction: f64) -> bool {
        let axis = self.axis_at(sweep.axis, fraction);
        let relative = super::sub(point, self.tip_at(sweep, fraction));
        let height = dot(relative, axis);
        let inset = self.sample_error(fraction);
        let cap = Range::new(sweep.slab.low + inset, sweep.slab.high - inset);
        if cap.low >= cap.high || !cap.contains(height) {
            return false;
        }
        let (offset, radius) = match sweep.radius {
            Radius::Linear { at_low, slope } => (
                height,
                at_low + slope * (height - sweep.slab.low) - inset * (1.0 + slope.abs()),
            ),
            Radius::Sphere { center, radius } => (center, radius - inset),
            Radius::Circular(arc) => {
                let axial = arc.radius - inset;
                if axial <= 0.0 || (height - arc.center_z).abs() > axial {
                    return false;
                }
                (
                    height,
                    arc.padded_at(height.clamp(cap.low, cap.high), -inset),
                )
            }
        };
        let radial = super::sub(relative, scale(axis, offset));
        radius > 0.0 && dot(radial, radial) < radius * radius
    }

    fn sampled_contact<const N: usize>(
        self,
        sweep: &Sweep,
        point: Point,
        times: [f64; N],
    ) -> Option<f64> {
        times
            .into_iter()
            .find(|&time| self.sample_contains(sweep, point, time))
    }

    fn contact<const EARLIEST: bool>(
        self,
        sweep: &Sweep,
        point: Point,
        a: f64,
        b: f64,
        depth: u8,
    ) -> Option<f64> {
        let (frozen, angular_error) =
            self.envelope(sweep, [a, b], point, [0.0; 3], Range::new(0.0, 1.0))?;
        let pad = angular_error + self.interpolation_error;
        let cylinder = PointCylinder::new(&frozen, point);
        let intersect = |pad| match &cylinder {
            Some(cylinder) => cylinder.at(pad),
            None => frozen.padded(pad)?.first_contact(point),
        };
        let f = intersect(pad)?;
        let mid = a.midpoint(b);
        let proven = || intersect(-pad).map(|f| a + f * (b - a));
        if angular_error <= self.resolution || depth == 0 {
            if self.collision {
                return Some(a + f * (b - a));
            }
            return proven()
                .into_iter()
                .chain(self.sampled_contact(sweep, point, [a, mid, b]))
                .reduce(f64::min);
        }
        let refined = || {
            self.contact::<EARLIEST>(sweep, point, a, mid, depth - 1)
                .or_else(|| self.contact::<EARLIEST>(sweep, point, mid, b, depth - 1))
        };
        if EARLIEST {
            refined().or_else(proven)
        } else {
            proven().or_else(refined)
        }
    }
}

/// The same axial slab and radial quadratic used by a translated
/// cylinder. A signed pad moves the caps and changes only the quadratic's
/// constant term, so both bounds share the point and translation terms.
struct PointCylinder {
    caps: Range,
    radius: f64,
    height: f64,
    axial_speed: f64,
    radial: [f64; 3],
}

impl PointCylinder {
    fn new(sweep: &Sweep, point: Point) -> Option<Self> {
        let Radius::Linear { at_low, slope: 0.0 } = sweep.radius else {
            return None;
        };
        let local = super::sub(point, sweep.start);
        let motion = scale(sweep.delta, -1.0);
        let height = dot(local, sweep.axis);
        let axial_speed = dot(motion, sweep.axis);
        let local = super::sub(local, scale(sweep.axis, height));
        let motion = super::sub(motion, scale(sweep.axis, axial_speed));
        Some(Self {
            caps: sweep.slab,
            radius: at_low,
            height,
            axial_speed,
            radial: [
                dot(motion, motion),
                2.0 * dot(motion, local),
                dot(local, local),
            ],
        })
    }

    fn at(&self, pad: f64) -> Option<f64> {
        let radius = self.radius + pad;
        let caps = Range::new(self.caps.low - pad, self.caps.high + pad);
        if radius <= 0.0 || caps.high <= caps.low {
            return None;
        }
        let [a, b, c] = self.radial;
        Range::new(0.0, 1.0)
            .affine(self.height, self.axial_speed, caps)?
            .quadratic(a, b, c - radius * radius)
            .into_iter()
            .flatten()
            .map(|range| range.low)
            .reduce(f64::min)
    }
}

struct RayQuery<'a, Stock> {
    tilt: Tilt,
    sweep: &'a Sweep,
    point: Point,
    direction: Point,
    runs: &'a mut Vec<Range>,
    has_stock: Stock,
}

impl<Stock: Fn(Range) -> bool> RayQuery<'_, Stock> {
    fn insert(&mut self, mut range: Range) {
        let first = self.runs.partition_point(|other| other.high < range.low);
        let count = self.runs[first..].partition_point(|other| other.low <= range.high);
        if count == 0 {
            self.runs.insert(first, range);
        } else {
            range.low = range.low.min(self.runs[first].low);
            range.high = range.high.max(self.runs[first + count - 1].high);
            self.runs[first] = range;
            self.runs.drain(first + 1..first + count);
        }
    }

    fn sample(&mut self, time: f64, limits: Range) {
        let frozen = self.tilt.frozen(self.sweep, time, time);
        let terms = DirectionTerms::new(&frozen, self.direction);
        if let Some(hit) = frozen
            .padded(-self.tilt.sample_error(time))
            .and_then(|sweep| sweep.frozen_ray(self.point, self.direction, limits, terms.as_ref()))
        {
            self.insert(hit);
        }
    }

    fn visit(&mut self, a: f64, b: f64, limits: Range, depth: u8) {
        let Some((frozen, angular_error)) =
            self.tilt
                .envelope(self.sweep, [a, b], self.point, self.direction, limits)
        else {
            return;
        };
        let pad = angular_error + self.tilt.interpolation_error;
        // Radius and caps change between the two envelopes, but the terms
        // that depend on ray direction, translation and axis are identical.
        let terms = DirectionTerms::new(&frozen, self.direction);
        let hit =
            |sweep: Sweep, clip| sweep.frozen_ray(self.point, self.direction, clip, terms.as_ref());
        let Some(possible) = frozen.padded(pad).and_then(|sweep| hit(sweep, limits)) else {
            return;
        };
        if !(self.has_stock)(possible) {
            return;
        }
        let margin = if self.tilt.collision {
            0.0
        } else {
            self.tilt.resolution
        };
        let covered = |runs: &[Range], margin: f64| {
            let index = runs.partition_point(|run| run.high < possible.high - margin);
            runs.get(index)
                .is_some_and(|run| run.low <= possible.low + margin)
        };
        let pruning_margin = if depth == MAX_DEPTH { 0.0 } else { margin };
        if covered(self.runs, pruning_margin) {
            return;
        }
        if let Some(proven) = frozen.padded(-pad).and_then(|sweep| hit(sweep, possible)) {
            self.insert(proven);
            if covered(self.runs, pruning_margin) {
                return;
            }
        }
        let mid = a.midpoint(b);
        if depth == MAX_DEPTH {
            // Closed endpoints and the midpoint retain short, real grazes.
            self.sample(a, possible);
            self.sample(b, possible);
            self.sample(mid, possible);
            if covered(self.runs, margin) {
                return;
            }
        }
        if angular_error <= self.tilt.resolution || depth == 0 {
            if self.tilt.collision {
                self.insert(possible);
            } else if depth != MAX_DEPTH {
                self.sample(mid, possible);
            }
        } else {
            self.visit(a, mid, possible, depth - 1);
            self.visit(mid, b, possible, depth - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::Component;

    fn cylinder() -> Layer {
        Layer {
            low: 0.0,
            high: 72.0,
            radius: Radius::Linear {
                at_low: 2.0,
                slope: 0.0,
            },
            max_radius: 2.0,
            component: Component::Cutter,
        }
    }

    fn poses(theta: f64, travel: f64) -> [Pose; 2] {
        [
            Pose {
                tip: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
            },
            Pose {
                tip: [travel, 0.0, 0.0],
                axis: [chipwise_trig::sin(theta), 0.0, chipwise_trig::cos(theta)],
            },
        ]
    }

    fn compare(from: Pose, to: Pose, point: Point, direction: usize, hit: bool) {
        let average = normalize(add(from.axis, to.axis)).unwrap();
        let layer = cylinder();
        let frozen = Sweep::new(from, to, average, layer);
        let actual = Sweep::between(from, to, average, layer, 0.22, false, 0.0).unwrap();
        let mut ranges = Vec::new();
        let limits = Range::new(point[direction] - 0.2, point[direction] + 0.2);
        let mut on_ray = point;
        on_ray[direction] = 0.0;
        actual
            .along(direction)
            .ranges(on_ray, limits, &mut ranges, |_| true);
        assert_eq!(
            ranges.iter().any(|run| run.contains(point[direction])),
            hit,
            "{ranges:?}"
        );
        assert_eq!(actual.first_contact(point).is_some(), hit);
        assert_ne!(frozen.first_contact(point).is_some(), hit);
    }

    #[test]
    fn proves_both_sides_of_a_long_tilting_cut() {
        // At z=60 the positive wall of a radius-two tilted cylinder has
        // x = tip_x + 60*tan(theta) + 2/cos(theta). With counter-travel
        // the wall moves monotonically from ~2.06 to 2.10. Freezing the
        // midpoint axis puts that wall at 2.13 at the end.
        let [mut a, mut b] = poses(0.001, 0.1);
        std::mem::swap(&mut a.axis, &mut b.axis);
        compare(a, b, [2.12, 0.0, 60.0], 0, false);
        // Tilting with travel instead moves the wall monotonically to
        // 2.160001. A point 0.00050 mm inside is really cut.
        let [a, b] = poses(0.001, 0.1);
        compare(a, b, [2.1595, 0.0, 60.0], 0, true);

        let permute = |p: Point| [p[2], -p[0], -p[1]];
        let turn = |p: Pose| Pose {
            tip: add(permute(p.tip), [3.0, -7.0, 5.0]),
            axis: permute(p.axis),
        };
        let p = add(permute([2.1595, 0.0, 60.0]), [3.0, -7.0, 5.0]);
        compare(turn(a), turn(b), p, 1, true);
    }

    #[test]
    fn an_interior_graze_between_endpoints_is_retained() {
        let [_, a] = poses(-0.001, 0.0);
        let [_, b] = poses(0.001, 0.0);
        let axis = [0.0, 0.0, 1.0];
        let layer = cylinder();
        let point = [0.0, 1.99996, 60.0];
        let sweep = Sweep::between(a, b, axis, layer, 0.22, false, 0.0).unwrap();
        assert!(
            Sweep::new(a, a, a.axis, layer)
                .first_contact(point)
                .is_none()
        );
        assert!(
            Sweep::new(b, b, b.axis, layer)
                .first_contact(point)
                .is_none()
        );
        let mut ranges = Vec::new();
        sweep.along(1).ranges(
            [0.0, 0.0, point[2]],
            Range::new(1.5, 2.5),
            &mut ranges,
            |_| true,
        );
        assert!(ranges.iter().any(|run| run.contains(point[1])));
        let time = sweep.first_contact(point).unwrap();
        assert!((0.0..=0.5).contains(&time), "{time}");
    }

    #[test]
    fn a_ray_can_enter_and_leave_the_curved_sweep_twice() {
        let make_pose = |angle: f64| Pose {
            tip: [0.0; 3],
            axis: [chipwise_trig::cos(angle), chipwise_trig::sin(angle), 0.0],
        };
        // A 2 μm radius sphere follows a 10 mm circle. The ray crosses
        // the centre's orbit at ±0.04 rad. At y=0 it stays approximately
        // 8 μm from the centre, so merging the two cuts would remove stock.
        let ball = Layer {
            low: 9.998,
            high: 10.002,
            radius: Radius::Sphere {
                radius: 0.002,
                center: 10.0,
            },
            max_radius: 0.002,
            component: Component::Cutter,
        };
        let sweep = Sweep::between(
            make_pose(-0.05),
            make_pose(0.05),
            [1.0, 0.0, 0.0],
            ball,
            0.3,
            false,
            0.0,
        )
        .unwrap();
        let origin = [10.0 * chipwise_trig::cos(0.04), 0.0, 0.0];
        let mut ranges = Vec::new();
        sweep
            .along(1)
            .ranges(origin, Range::new(-1.0, 1.0), &mut ranges, |_| true);
        assert_eq!(ranges.len(), 2, "{ranges:?}");
        let intersection = 10.0 * chipwise_trig::sin(0.04);
        assert!(ranges[0].contains(-intersection) && ranges[1].contains(intersection));
        assert!(ranges[0].high < 0.0 && ranges[1].low > 0.0);
    }

    #[test]
    fn conservative_noncutting_witness_keeps_its_contact_clock() {
        let pose = Pose {
            tip: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
        };
        let frustum = Layer {
            low: 0.0,
            high: 0.1,
            radius: Radius::Linear {
                at_low: 0.5,
                slope: 20.0,
            },
            max_radius: 2.5,
            component: Component::Holder,
        };
        let sweep = Sweep::between(pose, pose, pose.axis, frustum, 0.22, true, 0.0005).unwrap();
        // The offset side plane at the cap can reach farther radially than
        // the maximum physical cylinder padded by the same amount.
        let x = 2.51 / 2.0_f64.sqrt();
        let point = [x, x, 0.1002];
        let Path::Tilt(tilt) = sweep.path else {
            panic!("expected a bounded pose")
        };
        assert!(!tilt.may_reach(&sweep, point));
        let mut intervals = Vec::new();
        sweep.along(0).ranges(
            [0.0, x, point[2]],
            Range::new(x - 0.01, x + 0.01),
            &mut intervals,
            |_| true,
        );
        assert!(
            intervals.iter().any(|interval| interval.contains(x)),
            "{intervals:?}"
        );
        assert_eq!(sweep.first_contact(point), Some(0.0));
    }

    #[test]
    fn point_polynomial_matches_both_signed_cylinder_envelopes() {
        let axis = normalize([0.3, -0.2, 0.8]).unwrap();
        let from = Pose {
            tip: [-0.6, 1.3, 2.4],
            axis,
        };
        let to = Pose {
            tip: [0.4, -0.7, -1.2],
            axis,
        };
        let layer = Layer {
            low: 0.5,
            high: 3.2,
            ..cylinder()
        };
        let frozen = Sweep::new(from, to, axis, layer);
        for x in -5..=5 {
            for y in -5..=5 {
                for z in -5..=5 {
                    let point = [f64::from(x), f64::from(y), f64::from(z)];
                    let query = PointCylinder::new(&frozen, point).unwrap();
                    for pad in [-0.041, 0.0, 0.079] {
                        let expected = frozen
                            .padded(pad)
                            .and_then(|sweep| sweep.first_contact(point));
                        assert_eq!(query.at(pad).map(f64::to_bits), expected.map(f64::to_bits));
                    }
                }
            }
        }
    }

    #[test]
    fn refuses_unbounded_direct_span_and_preserves_translation_path() {
        let [a, b] = poses(0.15, 14.0);
        let midpoint = normalize(add(a.axis, b.axis)).unwrap();
        assert!(Sweep::between(a, b, midpoint, cylinder(), 0.22, false, 0.0).is_err());
        let b = Pose { axis: a.axis, ..b };
        let stationary_axis = Sweep::between(a, b, a.axis, cylinder(), 0.22, false, 0.0).unwrap();
        assert!(stationary_axis.same_replay_geometry(&Sweep::new(a, b, a.axis, cylinder())));
        assert!(!stationary_axis.is_tilting());
    }
}
