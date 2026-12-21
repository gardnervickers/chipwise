//! Certify when a single end pose accounts for the entire cut on a ray.
//! If either side could be reached farther during the tilt, the continuous
//! solver still has to subdivide the motion.

use super::{EPSILON, Point, Radius, Range, Sweep, Tilt, dot};
use crate::sweep::{ProfileTerm, Projection, RayCut, circular};
use crate::tool::CircularRadius;
use chipwise_geom::array::{norm, sub};

/// Fixed for parallel rays through one tilting layer.
pub enum Bounds {
    Quadratic(Quadratic),
    Circular {
        arc: CircularRadius,
        direction: Point,
        chord_error: f64,
    },
}

pub struct Quadratic {
    poses: [Projection; 2],
    axial_error: f64,
    radial_error: f64,
}

struct End<'a> {
    projection: &'a Projection,
    relative: Point,
    height: f64,
    axis: Point,
}

impl<'a> End<'a> {
    fn new(projection: &'a Projection, point: Point, tip: Point, axis: Point) -> Self {
        let relative = sub(point, tip);
        Self {
            projection,
            relative,
            height: dot(relative, axis),
            axis,
        }
    }

    fn height_at(&self, s: f64) -> f64 {
        self.height + s * self.projection.height
    }

    fn extents(&self, limits: Range) -> Range {
        let a = self.height_at(limits.low);
        let b = self.height_at(limits.high);
        Range::new(a.min(b), a.max(b))
    }

    fn radial(&self, sweep: &Sweep) -> [f64; 3] {
        let v = ProfileTerm::at(sweep, self.axis, self.relative, self.height);
        [
            self.projection.squared,
            self.projection.term.product(&v),
            v.product(&v),
        ]
    }
}

impl Bounds {
    pub fn prepare(tilt: Tilt, sweep: &Sweep, direction: Point) -> Option<Self> {
        // Non-cutting layers retain outer contacts. Approximate chords also
        // need their own envelope. Only accelerate cuts needing refinement.
        if tilt.collision
            || tilt.interpolation_error != 0.0
            || tilt.angular_error(1.0) <= tilt.resolution
        {
            return None;
        }
        // Let w=t(1-t), d be tip travel, n the axis and r the vector from
        // tip to a candidate point. At any hit |r| <= reach. The chord of
        // n errs by at most w*angle²/2. Interpolating r·n or r×n adds
        // at most w*|d|*angle since r is linear. This also bounds the pair
        // (r×n, r·n) in the joint norm since |r×v|²+(r·v)² = |r|²|v|².
        // For a sphere use v=r-center*n instead of r×n.
        let travel = norm(sweep.delta);
        let sag = tilt.angle * tilt.angle * 0.5;
        let axial = travel * tilt.angle + tilt.reach * sag;
        let (radial, length, slope, radius) = match sweep.radius {
            Radius::Linear { slope, .. } => (axial, tilt.reach, slope.abs(), tilt.max_radius),
            Radius::Sphere { center, radius } => (center.abs() * sag, center.abs(), 0.0, radius),
            Radius::Circular(arc) => {
                return Some(Self::Circular {
                    arc,
                    direction,
                    chord_error: axial + tilt.roundoff,
                });
            }
        };
        let poses = [
            Projection::new(sweep.axis, direction, sweep.radius)?,
            Projection::new(tilt.last_axis, direction, sweep.radius)?,
        ];
        // A quadratic with positive leading coefficient intersects the ray
        // in one interval. Leave axial disk and nonconvex quadratics alone.
        if poses
            .iter()
            .any(|p| p.squared <= EPSILON || p.height.abs() > 1.0 - EPSILON)
        {
            return None;
        }
        // The chord of |v|² exceeds the squared length of the chord of v
        // by w*|v1-v0|². At a hit |v| <= R and the interpolated radius
        // differs from R by at most w*slope*axial. Bound the chord of
        // |v|²-R² by w*radial_error, using w <= 1/4 in the squared term.
        let drift = travel + length * tilt.angle;
        let radial_error =
            drift * drift + 2.0 * radius * (radial + slope * axial) + 0.25 * radial * radial;
        Some(Self::Quadratic(Quadratic {
            poses,
            axial_error: axial + tilt.roundoff,
            radial_error: radial_error + tilt.roundoff * (1.0 + tilt.reach),
        }))
    }

    pub fn cut(&self, tilt: Tilt, sweep: &Sweep, point: Point, limits: Range) -> RayCut {
        match self {
            Self::Quadratic(bounds) => bounds.cut(tilt, sweep, point, limits),
            Self::Circular {
                arc,
                direction,
                chord_error,
            } => circular::tilted(
                sweep,
                *arc,
                [tilt.last_tip, tilt.last_axis],
                point,
                *direction,
                limits,
                *chord_error,
            )
            .map_or(RayCut::Refine, RayCut::Hit),
        }
    }
}

impl Quadratic {
    fn cut(&self, tilt: Tilt, sweep: &Sweep, point: Point, limits: Range) -> RayCut {
        let a = End::new(&self.poses[0], point, sweep.start, sweep.axis);
        let b = End::new(&self.poses[1], point, tilt.last_tip, tilt.last_axis);
        let x = a.extents(limits);
        let y = b.extents(limits);
        let pad = self.axial_error * 0.25 + tilt.roundoff;
        if x.high.max(y.high) < sweep.slab.low - pad || x.low.min(y.low) > sweep.slab.high + pad {
            return RayCut::Miss;
        }
        // If the minimum of each endpoint quadratic exceeds even the
        // largest chord error, the whole ray misses the swept side.
        let outside = |end: &End| {
            let [a, b, c] = end.radial(sweep);
            let s = (-b / a).clamp(limits.low, limits.high);
            (a * s + 2.0 * b) * s + c
                > 0.25 * self.radial_error + tilt.roundoff * (1.0 + tilt.reach)
        };
        if outside(&b) && outside(&a) {
            return RayCut::Miss;
        }
        self.endpoint(sweep, &b, &a, limits)
            .or_else(|| self.endpoint(sweep, &a, &b, limits))
            .map_or(RayCut::Refine, RayCut::Hit)
    }

    fn endpoint(&self, sweep: &Sweep, at: &End, other: &End, limits: Range) -> Option<Range> {
        let slab = sweep.slab;
        let caps = limits.affine(at.height, at.projection.height, slab)?;
        let [a, b, c] = at.radial(sweep);
        let hit = caps.quadratic(a, 2.0 * b, c)[0]?;
        // Beyond either end of this hit, one constraint is already violated
        // at this pose. At the opposite pose prove it violated by more than
        // the error coefficient. The chord then misses by more than w*error,
        // since both t and (1-t) are at least w.
        let excludes = |s: f64, cap: f64, limit: f64, sign: f64| {
            if s == limit {
                return true;
            }
            if s == cap {
                let h = other.height_at(s);
                if sign * at.projection.height > 0.0 {
                    other.projection.height * sign >= 0.0 && h > slab.high + self.axial_error
                } else {
                    other.projection.height * sign <= 0.0 && h < slab.low - self.axial_error
                }
            } else {
                // Along this ray the radial quadratic is convex at each
                // pose. Check its value and that it increases outwards.
                let [a, b, c] = other.radial(sweep);
                (a * s + b) * sign >= 0.0 && (a * s + 2.0 * b) * s + c > self.radial_error
            }
        };
        (excludes(hit.low, caps.low, limits.low, -1.0)
            && excludes(hit.high, caps.high, limits.high, 1.0))
        .then_some(hit)
    }
}
