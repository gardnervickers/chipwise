//! Convex inner and outer bounds of a moving filled meridian. For a fixed
//! translation, the sweep of a convex set is convex. Each vertex may use a
//! different parameter, provided it is inside the *same* eroded convex
//! layer. Eroding a finished sweep instead could bridge an uncovered seam.

use super::*;
use crate::{
    stock::planning::{ProfileSlab, SlabRadius},
    tool::{RevolvedTool, Tool},
};
use chipwise_cutter::{BandSurface, ComponentKind, SegmentRole};
use chipwise_geom::array::{add, normalize, scale};
use sha2::{Digest, Sha256};

/// Keep all dot products, squared lengths and support planes far from overflow.
const MAX: f64 = 1e12;
const MAX_BANDS: usize = 4096;

/// The radial center of an off-axis circle may be known only by the lower
/// cap radius. Retain both directed bounds of the reconstructed center.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Radius {
    Line(f64, f64),
    Circle {
        z: f64,
        r: f64,
        offset: [f64; 2],
        outer: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Band {
    pub low: f64,
    pub high: f64,
    pub radius: f64,
    pub component: Component,
    law: Radius,
    // Maximum z for a convex continuation into the next cylinder.
    top: f64,
}

/// A complete tool, shared by all strokes of the same geometry.
#[derive(Clone, Debug)]
pub struct Profile {
    pub(super) bands: Arc<[Band]>,
    pub(super) error: f64,
    reach: f64,
    scale: f64,
    pub(super) angle: f64,
    pub(super) ball_chord: Option<(Point, f64)>,
    pub(super) digest: [u8; 32],
}

// sqrt(r² - (x-z)²), bracketed without assuming a well-conditioned
// subtraction near the end of a circular arc.
fn root(x: f64, z: f64, r: f64, upper: bool) -> f64 {
    let t = (x - z).abs();
    if upper {
        ((r * r).next_up() - (t.next_down().max(0.).powi(2)).next_down())
            .next_up()
            .max(0.)
            .sqrt()
            .next_up()
    } else {
        ((r * r).next_down() - (t.next_up().powi(2)).next_up())
            .next_down()
            .max(0.)
            .sqrt()
            .next_down()
            .max(0.)
    }
}

impl Profile {
    /// Heap bytes of the shared band allocation, excluding the inline handle.
    pub fn retained_bytes(&self) -> usize {
        size_of_val(self.bands.as_ref()) + 2 * size_of::<usize>()
    }

    pub fn new(tool: &Tool) -> Result<Self, Stop> {
        if tool.id.len() > 65536 || !tool.stickout.is_finite() || !tool.gauge_length.is_finite() {
            return Err(Stop::Invalid);
        }
        let mut profile = Self::from_revolved(&tool.revolved)?;
        let mut hash = Sha256::new();
        hash.update(b"chipwise/continuous/tool/1");
        hash.update(profile.digest);
        hash.update(tool.number.to_le_bytes());
        hash.update(tool.stickout.to_le_bytes());
        hash.update(tool.gauge_length.to_le_bytes());
        hash.update(tool.id.as_bytes());
        profile.digest = hash.finalize().into();
        Ok(profile)
    }

    /// Additionally bind the actual gauge offset of a decoded move for
    /// zero-gap matching. Derive this from the original tool profile for
    /// each distinct offset. The tip and axis must already include it.
    pub fn with_gauge(mut self, mm: f64) -> Result<Self, Stop> {
        if !mm.is_finite() {
            return Err(Stop::Invalid);
        }
        let mut hash = Sha256::new();
        hash.update(b"chipwise/continuous/gauge/1");
        hash.update(self.digest);
        hash.update(mm.to_le_bytes());
        self.digest = hash.finalize().into();
        Ok(self)
    }

    /// Further restrict zero-gap matching to one producer-defined
    /// ownership and compensation domain. A tagged profile cannot match
    /// an ordinary untagged instance of the same tool.
    pub fn with_domain(mut self, domain: [u8; 32]) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"chipwise/continuous/domain/1");
        hash.update(self.digest);
        hash.update(domain);
        self.digest = hash.finalize().into();
        self
    }

    pub fn new_in(tool: &Tool, budget: &mut Budget<'_>) -> Result<Self, Stop> {
        Self::build_in(
            tool.revolved.profile().segments().len(),
            tool.id.len().div_ceil(64),
            0,
            budget,
            || Self::new(tool),
        )
    }

    pub(in crate::stock) fn from_assembly_in(
        assembly: &chipwise_cutter::Assembly,
        budget: &mut Budget<'_>,
    ) -> Result<Self, Stop> {
        Self::build_in(
            assembly.profile().segments().len(),
            0,
            size_of::<chipwise_cutter::ProfileSegment>() + size_of::<ComponentKind>(),
            budget,
            || Self::from_revolved(&RevolvedTool::from(assembly)),
        )
    }

    fn build_in(
        n: usize,
        extra_work: usize,
        per_segment: usize,
        budget: &mut Budget<'_>,
        build: impl FnOnce() -> Result<Self, Stop>,
    ) -> Result<Self, Stop> {
        if n > MAX_BANDS {
            return Err(Stop::Unknown(Reason::Unsupported));
        }
        budget.charge(n + 1 + extra_work)?;
        let scratch = n * (size_of::<chipwise_cutter::Band>() + size_of::<Band>() + per_segment);
        budget.reserve(scratch + n * size_of::<Band>() + 2 * size_of::<usize>())?;
        let result = build();
        budget.release(scratch);
        budget.charge(0)?;
        result
    }

    /// Preserve the original meridian. No tessellation or approximate
    /// collinearity test is needed for an inspection or an exact retrace.
    pub fn from_revolved(tool: &RevolvedTool) -> Result<Self, Stop> {
        let n = tool.profile().segments().len();
        if n != tool.components.len() || n > MAX_BANDS {
            return Err(Stop::Invalid);
        }
        let mut bands = Vec::with_capacity(n);
        for (i, (b, kind)) in tool
            .profile()
            .bands()
            .into_iter()
            .zip(&tool.components)
            .enumerate()
        {
            let component = if b.role == SegmentRole::Cutting {
                if *kind != ComponentKind::Cutter {
                    return Err(Stop::Invalid);
                }
                Component::Cutter
            } else if matches!(kind, ComponentKind::Holder | ComponentKind::SpindleNose) {
                Component::Holder
            } else {
                Component::Shank
            };
            let (lo, hi, law) = match b.surface {
                BandSurface::Disc { z, r_outer, .. } => {
                    // A radial face can be dropped only if a neighboring
                    // layer of the same role contains it. Several radial
                    // faces may meet at one height and turn back before
                    // the next side. A shoulder by itself never certifies
                    // any positive volume of removed stock.
                    if z.abs() > MAX || !(0.0..=MAX).contains(&r_outer) {
                        return Err(Stop::Invalid);
                    }
                    let segments = tool.profile().segments();
                    let buried = [i.checked_sub(1), Some(i + 1)]
                        .into_iter()
                        .flatten()
                        .any(|j| {
                            let Some(s) = segments.get(j) else {
                                return false;
                            };
                            s.start().z < s.end().z
                                && s.role() == b.role
                                && tool.components[j] == *kind
                                && if j < i {
                                    s.end().r >= r_outer
                                } else {
                                    s.start().r >= r_outer
                                }
                        });
                    if !buried {
                        bands.push(Band {
                            low: z,
                            high: z,
                            radius: r_outer,
                            law: Radius::Line(r_outer, r_outer),
                            top: z,
                            component,
                        });
                    }
                    continue;
                }
                BandSurface::Cylinder { z_low, z_high, r } => (z_low, z_high, Radius::Line(r, r)),
                BandSurface::Cone {
                    z_low,
                    z_high,
                    r_low,
                    r_high,
                } => (z_low, z_high, Radius::Line(r_low, r_high)),
                BandSurface::Sphere {
                    z_low,
                    z_high,
                    center_z,
                    radius,
                } => (
                    z_low,
                    z_high,
                    Radius::Circle {
                        z: center_z,
                        r: radius,
                        offset: [0.; 2],
                        outer: true,
                    },
                ),
                BandSurface::Torus {
                    z_low,
                    z_high,
                    center_z,
                    radius,
                    center_r,
                    outer,
                } => (
                    z_low,
                    z_high,
                    Radius::Circle {
                        z: center_z,
                        r: radius,
                        offset: [center_r; 2],
                        outer,
                    },
                ),
            };
            bands.push(Band::new(lo, hi, component, law)?);
        }
        Self::build(bands, 0.)
    }

    pub fn from_slabs(slabs: &[ProfileSlab], error: f64) -> Result<Self, Stop> {
        if slabs.len() > MAX_BANDS {
            return Err(Stop::Unknown(Reason::Unsupported));
        }
        let mut bands = Vec::with_capacity(slabs.len());
        for &slab in slabs {
            let [lo, hi] = slab.z;
            let law = match slab.radius {
                SlabRadius::Linear { low, high } => Radius::Line(low, high),
                SlabRadius::Sphere { radius, center_z } => Radius::Circle {
                    r: radius,
                    z: center_z,
                    offset: [0.; 2],
                    outer: true,
                },
                SlabRadius::Circular {
                    radius: r,
                    center_z: z,
                    radius_at_low: q,
                } => {
                    if !(0.0..=MAX).contains(&q) {
                        return Err(Stop::Invalid);
                    }
                    let offset = [
                        (q - root(lo, z, r, true)).next_down(),
                        (q - root(lo, z, r, false)).next_up(),
                    ];
                    Radius::Circle {
                        r,
                        z,
                        offset,
                        outer: true,
                    }
                }
            };
            bands.push(Band::new(lo, hi, slab.component, law)?);
        }
        Self::build(bands, error)
    }

    fn build(mut bands: Vec<Band>, error: f64) -> Result<Self, Stop> {
        if !(0.0..=MAX).contains(&error)
            || !bands
                .iter()
                .any(|b| b.component == Component::Cutter && b.high > b.low)
        {
            return Err(Stop::Invalid);
        }
        for i in 1..bands.len() {
            let next = bands[i];
            let b = &mut bands[i - 1];
            if b.high > next.low {
                return Err(Stop::Invalid);
            }
            if b.high == next.low
                && b.component == next.component
                && b.widens()
                && b.high > b.low
                && let Radius::Line(a, c) = next.law
                && a.min(c) >= b.radius
            {
                b.top = next.high;
            }
        }
        let mut reach = 0.0f64;
        let mut scale = 1.0f64;
        let mut hash = Sha256::new();
        hash.update(error.to_le_bytes());
        for b in &bands {
            let h = b.low.abs().max(b.high.abs());
            reach = reach.max(
                ((h * h).next_up() + (b.radius * b.radius).next_up())
                    .next_up()
                    .sqrt()
                    .next_up(),
            );
            hash.update([b.component as u8]);
            hash.update(b.low.to_le_bytes());
            hash.update(b.high.to_le_bytes());
            match b.law {
                Radius::Line(a, c) => {
                    hash.update([0]);
                    hash.update(a.to_le_bytes());
                    hash.update(c.to_le_bytes());
                }
                Radius::Circle {
                    z,
                    r,
                    offset,
                    outer,
                } => {
                    scale = scale
                        .max(z.abs())
                        .max(r)
                        .max(offset[0].abs())
                        .max(offset[1].abs());
                    hash.update([1, outer as u8]);
                    for x in [z, r, offset[0], offset[1]] {
                        hash.update(x.to_le_bytes());
                    }
                }
            }
        }
        Ok(Self {
            bands: bands.into(),
            error,
            scale,
            angle: 0.,
            ball_chord: None,
            reach: (reach + error).next_up(),
            digest: hash.finalize().into(),
        })
    }

    /// Bound angular travel (radians) from the starting axis throughout
    /// this span. The stroke error then needs to cover tip translation
    /// only. Preserve the original profile for strokes with other bounds.
    pub fn with_angle(mut self, radians: f64) -> Result<Self, Stop> {
        if !radians.is_finite() || radians < 0. {
            return Err(Stop::Invalid);
        }
        self.angle = radians.min(2.);
        Ok(self)
    }

    /// Center height and radius of a complete ball inside the cutter.
    pub fn ball(&self) -> Option<(f64, f64)> {
        self.bands.iter().find_map(|b| {
            if let Radius::Circle {
                z,
                r,
                offset: [0., 0.],
                outer: true,
            } = b.law
                && b.component == Component::Cutter
                && (z == r && b.low <= 0. || b.low <= (z - r).next_down())
                && b.high >= z
                && (b.top >= (z + r).next_up() || (z == r && b.top >= 2. * r))
            {
                Some((z, r))
            } else {
                None
            }
        })
    }

    /// Supply a tighter enclosure of the ball center than the whole-body
    /// angular bound. At every matching parameter, the ball's axis offset
    /// differs from the interpolated endpoint offsets by at most error mm.
    /// Tip and profile error are added separately.
    pub fn with_ball_chord(mut self, end_axis: Point, error: f64) -> Result<Self, Stop> {
        if self.ball().is_none()
            || !(0.0..=1e-10).contains(&(norm(end_axis) - 1.).abs())
            || !(0.0..=MAX).contains(&error)
        {
            return Err(Stop::Invalid);
        }
        self.ball_chord = Some((normalize(end_axis).ok_or(Stop::Invalid)?, error));
        Ok(self)
    }

    // The moving axis, rotation and ball chord are separate leaf fields
    // when they change. Every other property must agree before sharing.
    pub(super) fn same_tool(&self, other: &Self) -> bool {
        let key = |p: &Self| {
            let Self {
                bands: _,
                error,
                reach,
                scale,
                angle: _,
                ball_chord: _,
                digest,
            } = p;
            (*digest, [*error, *reach, *scale].map(f64::to_bits))
        };
        Arc::ptr_eq(&self.bands, &other.bands) && key(self) == key(other)
    }

    pub(super) fn hash_motion(&self, hash: &mut Sha256) {
        hash.update(self.angle.to_le_bytes());
        if let Some((axis, e)) = self.ball_chord {
            hash.update([1]);
            for x in axis.into_iter().chain([e]) {
                hash.update(x.to_le_bytes());
            }
        } else {
            hash.update([0]);
        }
    }

    /// Outward lever arm of the active cutting portion alone.
    pub fn cutting_reach(&self) -> f64 {
        let reach = self
            .bands
            .iter()
            .filter(|b| b.component == Component::Cutter)
            .map(|b| {
                let h = b.low.abs().max(b.high.abs());
                ((h * h).next_up() + (b.radius * b.radius).next_up())
                    .next_up()
                    .sqrt()
                    .next_up()
            })
            .fold(0.0, f64::max);
        (reach + self.error).next_up()
    }

    /// Outward bound on the distance from the tip to any assembly point.
    pub fn reach(&self) -> f64 {
        self.reach
    }
}

impl Band {
    fn new(low: f64, high: f64, component: Component, law: Radius) -> Result<Self, Stop> {
        let valid = |x: f64| x.abs() <= MAX;
        if !(valid(low) && valid(high) && low < high) {
            return Err(Stop::Invalid);
        }
        let radius = match law {
            Radius::Line(a, b) if valid(a) && valid(b) && a >= 0. && b >= 0. => a.max(b),
            Radius::Circle {
                r,
                z,
                offset,
                outer,
            } if valid(z)
                && valid(r)
                && r > 0.
                && offset.into_iter().all(valid)
                && (low - z).abs().max((high - z).abs())
                    <= r + 64. * f64::EPSILON * (z.abs() + r).max(1.) =>
            {
                if outer {
                    if offset[1] == 0. {
                        r
                    } else {
                        (offset[1] + r).next_up()
                    }
                } else {
                    offset[1]
                }
            }
            _ => return Err(Stop::Invalid),
        };
        if radius <= 0. {
            return Err(Stop::Invalid);
        }
        Ok(Self {
            low,
            high,
            component,
            law,
            radius,
            top: high,
        })
    }

    pub(super) fn widens(self) -> bool {
        match self.law {
            Radius::Line(a, b) => b >= a,
            Radius::Circle { z, outer: true, .. } => self.high <= z,
            _ => false,
        }
    }

    pub(super) fn flat_cylinder(self) -> bool {
        self.low == 0. && self.high > 0. && matches!(self.law, Radius::Line(a,b) if a==b && a>0.)
    }

    pub(super) fn bottom_disc(self) -> Self {
        Self {
            high: self.low,
            top: self.low,
            law: Radius::Line(self.radius, self.radius),
            ..self
        }
    }

    pub(super) fn top_disc(self) -> Self {
        Self {
            low: self.high,
            top: self.high,
            law: Radius::Line(self.radius, self.radius),
            ..self
        }
    }

    pub(super) fn bottom(self) -> f64 {
        match self.law {
            Radius::Line(a, _) => a,
            _ => 0.,
        }
    }

    /// A lower bound over [lo,hi]. A concave meridian (negative root)
    /// gets an inscribed cylinder only, never a convex-hull inference.
    fn inner(self, lo: f64, hi: f64) -> f64 {
        match self.law {
            Radius::Line(a, b) if a == b => a,
            Radius::Line(a, b) => {
                let x = if b > a { lo } else { hi };
                let left = (self.high - x).next_down().max(0.);
                let right = (x - self.low).next_down().max(0.);
                let sum = ((a * left).next_down() + (b * right).next_down()).next_down();
                (sum / (self.high - self.low).next_up()).next_down()
            }
            Radius::Circle {
                z,
                r,
                offset,
                outer: true,
            } => (offset[0] + root(lo, z, r, false).min(root(hi, z, r, false))).next_down(),
            Radius::Circle { r, offset, .. } => (offset[0] - r).next_down(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Chord {
    start: Point,
    end: Point,
    axis: Point,
    pub pad: f64,
    angle: f64,
    ball: Option<Ball>,
}

impl Stroke {
    /// Recover one geometric parameter at which the strict interior
    /// witness is certified. This is a fraction of this particular chord,
    /// not a feed fraction, time or line number. Use only with the same
    /// incoming prefix and stroke that produced the contact.
    pub fn witness_parameter(&self, component: Component, point: Point) -> Option<f64> {
        let chord = self.chord().ok()?;
        self.profile
            .bands
            .iter()
            .filter(|b| b.component == component)
            .find_map(|&b| chord.parameter(b, point))
    }

    pub(super) fn chord(&self) -> Result<Chord, Stop> {
        let axis = self.from.axis;
        let scale = self
            .from
            .tip
            .into_iter()
            .chain(self.end)
            .try_fold(1.0f64, |s, x| (x.abs() <= MAX).then_some(s.max(x.abs())))
            .ok_or(Stop::Invalid)?;
        if !(0.0..=MAX).contains(&self.error) || !(0.0..=1e-10).contains(&(norm(axis) - 1.).abs()) {
            return Err(Stop::Invalid);
        }
        // Fixed bound on rounding for unit normalization, support-plane
        // tests, and evaluation of a point along a chord. Includes absolute
        // scale of the pivot and assembly. Nearly tangent results stay open.
        let angle = self.profile.angle;
        let axis = normalize(axis).ok_or(Stop::Invalid)?;
        let pad = (self.error
            + self.profile.error
            + 2048.
                * f64::EPSILON
                * (scale + self.profile.reach() + self.profile.scale + self.error))
            .next_up();
        let mut ball = None;
        if let Some((z, r)) = self.profile.ball() {
            let (to, error) = self.profile.ball_chord.unwrap_or((axis, angle * z.abs()));
            if (angle == 0. && axis != to) || norm(sub(axis, to)) > angle + 64. * f64::EPSILON {
                return Err(Stop::Invalid);
            }
            ball = Some(Ball {
                start: add(self.from.tip, chipwise_geom::array::scale(axis, z)),
                end: add(self.end, chipwise_geom::array::scale(to, z)),
                z,
                r,
                error: (pad + error).next_up(),
            });
        }
        Ok(Chord {
            start: self.from.tip,
            end: self.end,
            axis,
            pad,
            angle,
            ball,
        })
    }
}

#[derive(Clone, Copy)]
struct Ball {
    start: Point,
    end: Point,
    z: f64,
    r: f64,
    error: f64,
}

impl Ball {
    fn parameter(self, p: Point) -> Option<f64> {
        let v = sub(p, self.start);
        let d = sub(self.end, self.start);
        let t = nearest(v, d);
        (norm(sub(v, scale(d, t))) + self.error < self.r).then_some(t)
    }

    fn inside(self, p: Point) -> bool {
        self.parameter(p).is_some()
    }

    fn excludes(self, region: Bounds, gap: f64) -> bool {
        let v = sub(region.center(), self.start);
        let d = sub(self.end, self.start);
        let Some(n) = normalize(sub(v, scale(d, nearest(v, d)))) else {
            return false;
        };
        let p = std::array::from_fn(|i| {
            if n[i] < 0. {
                region.max[i]
            } else {
                region.min[i]
            }
        });
        dot(n, sub(p, self.start)).min(dot(n, sub(p, self.end)))
            > self.r + self.error + gap * (1. + 2048. * f64::EPSILON)
    }
}

pub(super) enum Side {
    Outside,
    Uncertain,
    Overlap,
}

impl Chord {
    pub fn uncertainty(self, profile: &Profile) -> f64 {
        (self.pad + self.angle * profile.reach()).next_up()
    }

    fn ball_for(self, b: Band) -> Option<Ball> {
        self.ball.filter(|ball| b.component==Component::Cutter && matches!(b.law,Radius::Circle{z,r,offset:[0.,0.],outer:true} if z==ball.z && r==ball.r))
    }

    pub(super) fn margin(self, b: Band) -> f64 {
        if self.angle == 0. {
            return self.pad;
        }
        let h = b.low.abs().max(b.high.abs());
        (self.pad + self.angle * (h * h + b.radius * b.radius).sqrt()).next_up()
    }

    /// A common separating plane over the whole stroke can be tighter
    /// than the original world-aligned enclosure near a tilted end cap.
    pub fn above_seed(self, b: Band, gap: f64, seed: &dyn Seed) -> bool {
        let Some(top) = seed.support(self.axis).filter(|s| s.is_finite()) else {
            return false;
        };
        let low = dot(self.start, self.axis).min(dot(self.end, self.axis)) + b.low;
        let margin = (self.margin(b) + gap * (1. + 2048. * f64::EPSILON)).next_up();
        low > (top + margin).next_up()
    }

    pub fn bounds(self, band: Band, gap: f64) -> Bounds {
        let extra = (self.margin(band) + gap * (1. + 2048. * f64::EPSILON)).next_up();
        let axis = self.axis;
        let extent: Point = std::array::from_fn(|i| {
            let a = axis[(i + 1) % 3];
            let b = axis[(i + 2) % 3];
            (a * a + b * b).sqrt() * band.radius + extra
        });
        Bounds {
            min: std::array::from_fn(|i| {
                (self.start[i].min(self.end[i]) + (axis[i] * band.low).min(axis[i] * band.high)
                    - extent[i])
                    .next_down()
            }),
            max: std::array::from_fn(|i| {
                (self.start[i].max(self.end[i])
                    + (axis[i] * band.low).max(axis[i] * band.high)
                    + extent[i])
                    .next_up()
            }),
        }
    }

    /// Clip each component before forming the time-window enclosure.
    /// A broad holder above the entire seed can otherwise make every
    /// tip query visit every nearby pass. Retain the complete tip path
    /// as well, since a retrace can start outside the original material.
    pub fn profile_bounds(self, profile: &Profile, seed: Bounds) -> Bounds {
        let tips = Bounds::point(self.start).union(Bounds::point(self.end));
        profile
            .bands
            .iter()
            .filter_map(|&b| self.bounds(b, 0.).intersection(seed))
            .fold(tips, Bounds::union)
    }

    /// Project a box onto a candidate separating direction. The parameter
    /// used to guess that direction never participates in the proof.
    pub fn excludes(self, b: Band, region: Bounds, gap: f64) -> bool {
        if !self.bounds(b, gap).intersects(region) {
            return true;
        }
        if let Some(ball) = self.ball_for(b)
            && ball.excludes(region, gap)
        {
            return true;
        }
        let p = region.center();
        let delta = sub(self.end, self.start);
        let offset = sub(p, self.start);
        let margin = (self.margin(b) + gap * (1. + 2048. * f64::EPSILON)).next_up();
        let support = |n: Point| {
            let at_min = std::array::from_fn(|i| {
                if n[i] < 0. {
                    region.max[i]
                } else {
                    region.min[i]
                }
            });
            dot(n, sub(at_min, self.start)).min(dot(n, sub(at_min, self.end)))
        };
        let axis = self.axis;
        if support(axis) > b.high + margin || support(scale(axis, -1.)) > -b.low + margin {
            return true;
        }
        let d = cross(delta, axis);
        let w = cross(offset, axis);
        let radial = sub(w, scale(d, nearest(w, d)));
        if let Some(n) = normalize(cross(axis, radial)) {
            let z = dot(n, axis);
            if support(n) > b.radius + margin + (b.low * z).max(b.high * z) {
                return true;
            }
            // The conical side supplies a sloped support plane. A sharp
            // drill must not be replaced with a cylinder at its point.
            if let Radius::Line(lo, hi) = b.law
                && lo != hi
                && let Some(side) = normalize(add(scale(n, b.high - b.low), scale(axis, lo - hi)))
            {
                let h = dot(side, axis);
                let r = norm(cross(side, axis));
                if support(side) > margin + (b.low * h + lo * r).max(b.high * h + hi * r) {
                    return true;
                }
            }
        }
        if let Radius::Circle {
            z,
            r,
            offset: base,
            outer: true,
        } = b.law
        {
            let v = sub(offset, scale(axis, z));
            if let Some(n) = normalize(sub(v, scale(delta, nearest(v, delta)))) {
                let bound = z * dot(n, axis) + r + base[1].max(0.) * norm(cross(n, axis));
                if support(n) > bound + margin {
                    return true;
                }
            }
        }
        false
    }

    /// Test the segment itself when its Cartesian box crosses a side.
    /// A proposed plane need not be optimal. The minimum over both
    /// segment ends and both stroke ends is valid for their convex hulls.
    pub(super) fn segment_side(self, b: Band, points: [Point; 2]) -> Side {
        let axis = self.axis;
        let [a, c] = points;
        if !points.iter().flatten().all(|x| x.abs() <= MAX) {
            return Side::Overlap;
        }
        let off = cross(sub(a, self.start), axis);
        let dir = cross(sub(c, a), axis);
        let radial = add(off, scale(dir, nearest(scale(off, -1.), dir)));
        let Some(n) = normalize(cross(axis, radial)) else {
            return Side::Overlap;
        };
        let height = dot(n, axis);
        let support = (b.low * height).max(b.high * height);
        // A distant end can have large cancelling terms. Round the
        // projection down rather than relying on the tool-scale reserve.
        let lower = |p: Point, tip: Point| {
            (0..3).fold(0.0f64, |s, i| {
                let delta = p[i] - tip[i];
                let d = if n[i] < 0. {
                    delta.next_up()
                } else {
                    delta.next_down()
                };
                (s + (n[i] * d).next_down()).next_down()
            })
        };
        let projected = points
            .into_iter()
            .map(|p| lower(p, self.start).min(lower(p, self.end)))
            .fold(f64::INFINITY, f64::min);
        let pad = self.margin(b);
        if projected > b.radius + pad + support {
            return Side::Outside;
        }
        // Stop refining a whole segment in the uncertainty band of a
        // cylindrical side. The support plane bounds its radius below,
        // and convexity bounds it above at one fixed pose. Allow for
        // projection arithmetic at the margins only for this refusal.
        let shell = pad + 64. * f64::EPSILON * (1. + b.radius + support.abs());
        if matches!(b.law,Radius::Line(lo,hi) if lo==hi)
            && projected >= b.radius - shell + support
            && [self.start, self.end].into_iter().any(|tip| {
                points.into_iter().all(|p| {
                    let v = sub(p, tip);
                    let z = dot(axis, v);
                    z > b.low + pad && z < b.high - pad && norm(cross(v, axis)) <= b.radius + shell
                })
            })
        {
            Side::Uncertain
        } else {
            Side::Overlap
        }
    }

    /// A few inexpensive contact candidates near the meridian. These
    /// points never supply an exclusion and must be checked independently
    /// against the incoming stock and actual eroded moving component.
    pub fn rim(self, b: Band, near: Point) -> impl Iterator<Item = Point> {
        let axis = self.axis;
        let i = (0..3)
            .min_by(|&i, &j| axis[i].abs().total_cmp(&axis[j].abs()))
            .unwrap();
        let mut unit = [0.; 3];
        unit[i] = 1.;
        let u = normalize(cross(axis, unit)).unwrap();
        let v = cross(axis, u);
        let pad = self.margin(b) * 4.;
        [self.end, self.midpoint(), self.start]
            .into_iter()
            .flat_map(move |tip| {
                let h = dot(sub(near, tip), axis).max(b.low + pad).min(b.high - pad);
                let center = add(tip, scale(axis, h));
                let radius = (b.inner(h - pad, h + pad) - pad).max(0.);
                [u, v, scale(u, -1.), scale(v, -1.)]
                    .into_iter()
                    .map(move |n| add(center, scale(n, radius)))
            })
    }

    pub fn enlarged(mut self, d: f64) -> Self {
        self.pad = (self.pad + d).next_up();
        if let Some(ball) = &mut self.ball {
            ball.error = (ball.error + d).next_up();
        }
        self
    }

    pub fn transverse(self) -> Point {
        cross(self.axis, sub(self.end, self.start))
    }
    pub fn midpoint(self) -> Point {
        std::array::from_fn(|i| self.start[i].midpoint(self.end[i]))
    }

    pub fn contains_hull(self, b: Band, vertices: &[Point]) -> bool {
        if vertices.is_empty() {
            return false;
        }
        if let Some(ball) = self.ball_for(b)
            && vertices.iter().all(|&p| ball.inside(p))
        {
            return true;
        }
        vertices.iter().all(|&p| self.layer_inside(b, p))
    }

    // For an exactly coordinate-aligned cylinder moving at one height,
    // the layer test factors into two cap heights and four transverse
    // corners. The nearest parameter and final radial test are the same
    // two nonzero terms as in layer_parameter. The sign change from
    // crossing both vectors with the axis cancels in each dot product.
    fn level_contains(self, b: Band, region: Bounds) -> Option<bool> {
        if !b.flat_cylinder() {
            return None;
        }
        let [x, y, z] = self.axis;
        let (i, j, k) = match (x, y, z) {
            (_, 0., 0.) if x.abs() == 1. => (1, 2, 0),
            (0., _, 0.) if y.abs() == 1. => (2, 0, 1),
            (0., 0., _) if z.abs() == 1. => (0, 1, 2),
            _ => return None,
        };
        if self.start[k] != self.end[k] {
            return None;
        }
        let pad = self.margin(Band { high: b.top, ..b });
        let a = (region.min[k] - self.start[k]) * self.axis[k];
        let c = (region.max[k] - self.start[k]) * self.axis[k];
        if (a.min(c) - pad).next_down() <= b.low || (a.max(c) + pad).next_up() >= b.top {
            return Some(false);
        }
        let u = self.end[i] - self.start[i];
        let v = self.end[j] - self.start[j];
        let d = u * u + v * v;
        for x in [region.min[i], region.max[i]] {
            for y in [region.min[j], region.max[j]] {
                let (p, q) = (x - self.start[i], y - self.start[j]);
                let t = if d > 0. {
                    ((p * u + q * v) / d).clamp(0., 1.)
                } else {
                    0.
                };
                let (r, s) = (p - u * t, q - v * t);
                let inside = (r * r + s * s).sqrt() + pad < b.bottom();
                if !inside {
                    return Some(false);
                }
            }
        }
        Some(true)
    }

    pub fn contains(self, b: Band, box_: Bounds) -> bool {
        if let Some(inside) = self.level_contains(b, box_) {
            return inside;
        }
        if box_.min == box_.max {
            return self.inside(b, box_.min);
        }
        if let Some(ball) = self.ball_for(b)
            && (0..8).all(|i| ball.inside(box_.corner(i)))
        {
            return true;
        }
        (0..8).all(|i| self.layer_inside(b, box_.corner(i)))
    }

    /// Search parameters cheaply. A bad candidate can only lose a proof.
    /// Re-evaluate the strict eroded layer at the chosen parameter.
    pub fn inside(self, b: Band, p: Point) -> bool {
        self.parameter(b, p).is_some()
    }

    fn parameter(self, b: Band, p: Point) -> Option<f64> {
        self.ball_for(b)
            .and_then(|ball| ball.parameter(p))
            .or_else(|| self.layer_parameter(b, p))
    }

    fn layer_inside(self, b: Band, p: Point) -> bool {
        self.layer_parameter(b, p).is_some()
    }

    /// A single cylindrical layer translated along its axis sweeps the
    /// same disc through an interval. Erode *before* translating, so a
    /// vanishingly thin layer can never bridge a gap. A query shank
    /// lies inside the convex hull of its two enlarged transverse discs,
    /// extruded across the entire clipped height. Neither waist joins
    /// nor unrelated cylinders can supply just one end of the interval.
    pub(super) fn encloses_bore(
        self,
        layer: Band,
        query: Chord,
        body: Band,
        gap: f64,
        region: Bounds,
        k: usize,
    ) -> bool {
        if layer.component != Component::Cutter
            || body.component != Component::Shank
            || !matches!(layer.law, Radius::Line(a,b) if a==b)
            || self.angle != 0.
            || query.angle != 0.
            || self.axis[k].abs() != 1.
            || query.axis[k].abs() != 1.
            || [(k + 1) % 3, (k + 2) % 3]
                .into_iter()
                .any(|i| self.axis[i] != 0. || query.axis[i] != 0. || self.start[i] != self.end[i])
        {
            return false;
        }
        let lo = (region.min[k] - self.start[k].min(self.end[k])).next_down();
        let hi = (region.max[k] - self.start[k].max(self.end[k])).next_up();
        let (lo, hi) = if self.axis[k] > 0. {
            (lo, hi)
        } else {
            (-hi, -lo)
        };
        if (layer.high - layer.low).next_down() <= 2. * self.pad
            || (lo - self.pad).next_down() <= layer.low
            || (hi + self.pad).next_up() >= layer.high
        {
            return false;
        }
        let clearance = (query.pad + gap * (1. + 2048. * f64::EPSILON)).next_up();
        let radius = ((layer.radius - self.pad).next_down() - (body.radius + clearance).next_up())
            .next_down();
        radius > 0.
            && [query.start, query.end]
                .into_iter()
                .all(|p| norm(cross(sub(p, self.start), self.axis)) < radius)
    }

    fn layer_parameter(self, b: Band, p: Point) -> Option<f64> {
        let delta = sub(self.end, self.start);
        let offset = sub(p, self.start);
        let axis = self.axis;
        let mut extended = b;
        extended.high = b.top;
        let pad = self.margin(extended);
        let at = |t: f64| {
            let q = sub(offset, scale(delta, t));
            let h = dot(q, axis);
            let lo = (h - pad).next_down();
            let hi = (h + pad).next_up();
            if !(lo > b.low && hi < b.top) {
                return false;
            }
            norm(cross(q, axis)) + pad < b.inner(lo.min(b.high), hi.min(b.high))
        };
        let d = cross(delta, axis);
        let nearest_side = nearest(cross(offset, axis), d);
        if at(nearest_side) {
            return Some(nearest_side);
        }
        if let Radius::Circle { z, .. } = b.law {
            let t = nearest(sub(offset, scale(axis, z)), delta);
            if at(t) {
                return Some(t);
            }
        }
        let dz = dot(delta, axis);
        if dz == 0. {
            return None;
        }
        let h = dot(offset, axis);
        let low = (h - b.low - 2. * pad) / dz;
        let high = (h - b.top + 2. * pad) / dz;
        let a = low.min(high).clamp(0., 1.);
        let c = low.max(high).clamp(0., 1.);
        [a.midpoint(c), a, c].into_iter().find(|&t| at(t))
    }
}

fn nearest(p: Point, d: Point) -> f64 {
    let n = dot(d, d);
    if n > 0. {
        (dot(p, d) / n).clamp(0., 1.)
    } else {
        0.
    }
}

#[cfg(test)]
mod tests;
