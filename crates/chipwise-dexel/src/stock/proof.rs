//! Continuous evidence about one incoming stock. There are no samples in
//! this model. The producer supplies a conservative seed and a complete,
//! ordered prefix in a single frame. A stroke brackets the commanded
//! geometry at *matching parameters*, including on curved motion.
//!
//! Only the inner volumes of active cutters can certify absence. To certify
//! presence, exclude the outer volumes of **all** preceding components,
//! including any unintended contacts. A query never modifies its prefix.
//! Check travel against the incoming prefix, then append it separately.
//!
//! # Producer obligations
//!
//! Supply each span in order, in the same right-handed frame, with a
//! complete assembly. The rigid motion and profile bounds apply in both
//! directions, at matching geometric parameters throughout the span.
//! In particular, for each eroded posed layer its interior must remain
//! inside the real layer. A Hausdorff distance to final stock, a chord
//! tolerance on the tip alone or an unsigned mesh approximation cannot
//! make that guarantee. Split time in the producer when needed. A zero
//! length active span includes the posted cutting pose.
//!
//! [Prefix::fingerprint] names conservative geometry and roles. It is
//! insufficient to publish a result. Bind the branch, source program,
//! tools, kinematics, clock, setup transform, cursor and generation in the
//! producer. Check cancellation and identity again at delivery. A failed
//! append invalidates that branch, so retain a clone for speculative work.
//!
//! # Decisions
//!
//! [Prefix::classify] tests a whole closed region, possibly a point.
//! A strict solid point is not a thickness measurement. A possible
//! surface remains unknown. The quantitative reducers in [super::inspect]
//! keep complete bounds across subdivision. [Prefix::check] instead tests
//! a swept assembly, including stationary poses. Only [Clearance::Clear]
//! proves the requested gaps. [Clearance::Retrace] is a separate
//! no-new-interior relation for the active cutter, with strict gaps on
//! all other components. [Prefix::landing] separately tests authorized
//! flat-floor entry. [Prefix::previous_cut] permits a bounded repeat
//! decision and gives no travel permission.

use crate::tool::Component;
use chipwise_geom::array::{Point, Pose, cross, dot, norm, sub};
use std::{fmt, sync::Arc};

mod bands;
mod clearance;
mod history;
mod rotation;
mod seam;
pub use bands::Profile;
pub use clearance::{Clearance, Policy};
pub use history::Prefix;

/// Underlying uncertainty and exhausted resources are different outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    History,
    Unsupported,
    Boundary,
    /// A possible unintended contact prevents a strict material witness.
    Contact,
    Numeric,
    Precision,
    Work,
    Memory,
}

/// Neither cancellation nor invalid input can produce an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Invalid,
    Canceled,
    Unknown(Reason),
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Continuous stock evaluation stopped ({self:?})")
    }
}

impl std::error::Error for Stop {}

/// Applies to the whole closed query, including the edges and endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Air,
    Solid,
    Unknown(Reason),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub work: usize,
    pub bytes: usize,
    pub peak_bytes: usize,
}

/// A shared, deterministic limit for input, indexing, classification,
/// subdivision and output. Callers charge retained and transient allocations
/// before acquiring them. Fixed-size result and invocation frames are inline.
pub struct Budget<'a> {
    max_work: usize,
    max_bytes: usize,
    canceled: &'a dyn Fn() -> bool,
    stats: Stats,
}

impl<'a> Budget<'a> {
    pub fn new(work: usize, bytes: usize, canceled: &'a dyn Fn() -> bool) -> Self {
        Self {
            max_work: work,
            max_bytes: bytes,
            canceled,
            stats: Stats::default(),
        }
    }

    pub fn charge(&mut self, units: usize) -> Result<(), Stop> {
        if (self.canceled)() {
            return Err(Stop::Canceled);
        }
        if units > self.max_work - self.stats.work {
            return Err(Stop::Unknown(Reason::Work));
        }
        if self.max_bytes == 0 {
            return Err(Stop::Unknown(Reason::Memory));
        }
        self.stats.work += units;
        Ok(())
    }

    pub fn reserve(&mut self, bytes: usize) -> Result<(), Stop> {
        self.charge(0)?;
        if bytes > self.max_bytes - self.stats.bytes {
            return Err(Stop::Unknown(Reason::Memory));
        }
        self.stats.bytes += bytes;
        self.stats.peak_bytes = self.stats.peak_bytes.max(self.stats.bytes);
        Ok(())
    }

    pub fn release(&mut self, bytes: usize) {
        self.stats.bytes = self
            .stats
            .bytes
            .checked_sub(bytes)
            .expect("unbalanced stock budget");
    }

    /// Work units and bytes still available to the next query.
    pub fn remaining(&self) -> (usize, usize) {
        (
            self.max_work - self.stats.work,
            self.max_bytes - self.stats.bytes,
        )
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
}

/// Axis-aligned, possibly degenerate closed domain in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Bounds {
    pub fn valid(self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] <= self.max[i]
        })
    }

    pub fn intersects(self, other: Self) -> bool {
        (0..3).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        self.intersects(other).then(|| Self {
            min: std::array::from_fn(|i| self.min[i].max(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].min(other.max[i])),
        })
    }

    pub fn center(self) -> Point {
        std::array::from_fn(|i| self.min[i].midpoint(self.max[i]))
    }

    pub fn point(p: Point) -> Self {
        Self { min: p, max: p }
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    fn corner(self, i: usize) -> Point {
        std::array::from_fn(|j| [self.min[j], self.max[j]][i >> j & 1])
    }
}

/// Local interval coordinates along the three right-handed basis vectors.
/// The supplied coefficients define the map, even if slightly rounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Domain {
    pub origin: Point,
    pub axes: [Point; 3],
    pub local: Bounds,
}

impl Domain {
    /// Evaluate the affine map outwards, including arithmetic cancellation
    /// for large local origins. Never substitute a nearby sample.
    pub fn enclosure(self) -> Result<Bounds, Stop> {
        let [a, b, c] = self.axes;
        if !self.local.valid()
            || !self
                .origin
                .into_iter()
                .chain(self.axes.into_iter().flatten())
                .all(f64::is_finite)
            || self.axes.iter().any(|&v| (dot(v, v) - 1.).abs() > 1e-10)
            || (0..3).any(|i| dot(self.axes[i], self.axes[(i + 1) % 3]).abs() > 1e-10)
            || norm(sub(cross(a, b), c)) > 1e-9
        {
            return Err(Stop::Invalid);
        }
        let mut out = Bounds::point(self.origin);
        for (j, axis) in self.axes.into_iter().enumerate() {
            for (i, k) in axis.into_iter().enumerate() {
                if k != 0. {
                    let x = k * self.local.min[j];
                    let y = k * self.local.max[j];
                    out.min[i] = (out.min[i] + x.min(y).next_down()).next_down();
                    out.max[i] = (out.max[i] + x.max(y).next_up()).next_up();
                }
            }
        }
        out.valid().then_some(out).ok_or(Stop::Invalid)
    }
}

/// Implementors must enclose all possible material in `bounds`. Neither a
/// reconstructed contour nor a ray-vote box supplies this guarantee.
pub trait Seed: Send + Sync {
    fn bounds(&self) -> Bounds;
    /// Optional outward upper bound on dot(p, direction) over the entire
    /// seed, including input uncertainty. The direction need not be unit.
    /// Return None if unsupported. This is a bounded primitive query.
    fn support(&self, _direction: Point) -> Option<f64> {
        None
    }
    fn classify(&self, region: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop>;
    /// Inspect the original uncut blank through any inherited remounts.
    fn classify_seed(&self, region: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        self.classify(region, budget)
    }
    fn depth(&self) -> usize {
        0
    }
    fn visit_shared_allocations(&self, _visit: &mut dyn FnMut(usize, usize) -> bool) {}
    fn fingerprint(&self) -> Option<[u8; 32]> {
        None
    }
    /// Maximum displacement in mm of each contributing input geometry.
    fn uncertainty(&self) -> Option<f64> {
        None
    }
}

/// Translation of a complete assembly. At every fraction of this chord
/// the producer bounds the displacement of every point of the real motion
/// from the corresponding point at the fixed starting axis by `error` mm.
/// Include curvature, angular reach, transfer and interpolation errors.
/// Zero declares an exact translation. Profile approximation is separate.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub profile: Profile,
    pub from: Pose,
    pub end: Point,
    pub error: f64,
    pub cutting: bool,
}

#[cfg(test)]
mod tests;
