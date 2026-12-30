//! A flat cutter may land at a different station of a previously milled
//! floor or feed across it. Neither needs a centerline retrace or proves
//! positive cutter clearance.

use super::retrace::{axial, between, exact};
use super::*;

mod mixed;
mod tilted;

impl Prefix {
    /// Prove no fresh cutter interior on a producer-authorized axial feed
    /// landing. A positive required cutter gap cannot use this relation.
    /// The entrance and entire noncutting assembly must clear strictly.
    /// The caller must bind tool and compensation identity in the profile
    /// and guarantee the commanded path including rounding and lowering.
    ///
    /// False declines this proof. It does not establish contact. Use
    /// [Self::check] separately for ordinary travel or exact retrace.
    pub fn landing(
        &self,
        stroke: &Stroke,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.floor_feed(stroke, policy, true, budget)
    }

    /// Prove no new cutter interior throughout an explicitly authorized
    /// straight level feed with zero required cutter gap. Both end caps
    /// and the intervening strip must be completely covered. Same tool,
    /// compensation and motion obligations as [Self::landing]. This does
    /// not authorize a rapid or a positive-margin transit.
    pub fn level_feed(
        &self,
        stroke: &Stroke,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.floor_feed(stroke, policy, false, budget)
    }

    fn floor_feed(
        &self,
        stroke: &Stroke,
        policy: Policy,
        landing: bool,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.ready(budget)?;
        budget.charge(stroke.profile.bands.len() + 1)?;
        let chord = stroke.chord()?;
        if ![policy.cutter_gap, policy.body_gap]
            .into_iter()
            .all(|x| (0.0..=1e12).contains(&x))
        {
            return Err(Stop::Invalid);
        }
        if stroke.cutting
            || policy.cutter_gap != 0.
            || !exact(stroke)
            || stroke.from.tip == stroke.end
        {
            return Ok(false);
        }
        if landing {
            if !axial(stroke.end, stroke.from.tip, stroke.from.axis) {
                return Ok(false);
            }
        } else if !same_height(stroke.from.tip, stroke.end, stroke.from.axis) {
            return Ok(false);
        }
        let mut cutting = stroke
            .profile
            .bands
            .iter()
            .filter(|b| b.component == Component::Cutter);
        let Some(&band) = cutting.next() else {
            return Ok(false);
        };
        if cutting.next().is_some() || !band.flat_cylinder() {
            return Ok(false);
        }
        let bottom = if landing {
            Stroke {
                from: Pose {
                    tip: stroke.end,
                    ..stroke.from
                },
                ..stroke.clone()
            }
            .chord()?
        } else {
            chord
        };
        let disc = band.bottom_disc();
        let region = bottom.bounds(disc, 0.);
        let mut floor = Floor {
            stock: self,
            stroke,
            band: disc,
            gap: 0.,
            bottom,
            caps: [false; 2],
            plane: Plane::new(stroke.from.axis),
        };
        let before = budget.stats().bytes;
        let query = if landing {
            FloorQuery::Landing
        } else {
            FloorQuery::Level
        };
        let covered = floor.evaluate(region, band, query, budget);
        budget.release(budget.stats().bytes - before);
        if !covered? && (landing || !floor.raised(band, budget)?) {
            return Ok(false);
        }
        if landing {
            // The cap swept above the proved cylinder bounds *all* additional
            // cutter material. Prove that cap independently of entry and body.
            let top = band.top_disc();
            if let Some(region) = chord.bounds(top, 0.).intersection(self.bounds()) {
                let cap = Travel {
                    stock: self,
                    stroke,
                    chord,
                    band: top,
                    gap: 0.,
                };
                if cap.cover(region, 0, budget)? != Clearance::Clear {
                    return Ok(false);
                }
            }
            // Exact axial descent has strictly positive start height h.
            // Every entrance point lies at a height in [h,H+h]. Below H,
            // strict radial inclusion in matching open cylinders proves
            // clearance. From H through H+h the independent closed cap
            // proof above establishes it, including the seam at H. No
            // tangent endpoint permissions apply to a landing.
        }
        self.body_clear(stroke, chord, policy.body_gap, budget)
    }
}

enum FloorQuery {
    Landing,
    Level,
    Lifted,
}

struct Floor<'a> {
    stock: &'a Prefix,
    stroke: &'a Stroke,
    band: Band,
    gap: f64,
    bottom: Chord,
    caps: [bool; 2],
    plane: Plane,
}

impl Floor<'_> {
    /// A matched plane and compensation domain do not change as a
    /// footprint is subdivided. Select those strokes once. Keep each
    /// matching projection local to this query and its incoming prefix.
    fn evaluate(
        &mut self,
        region: Bounds,
        cutter: Band,
        query: FloorQuery,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let landing = matches!(query, FloorQuery::Landing);
        let s = self.stroke;
        let axis = s.from.axis;
        let mut swaths = Vec::new();
        let mut matched = false;
        let volume = self
            .bottom
            .bounds(cutter, 0.)
            .intersection(self.stock.bounds());
        self.stock
            .search(region, budget, true, &mut |prior, budget| {
                // A deeper opening and a matching floor may each
                // account for only part of the projected footprint.
                // Gather strict full-height cylinders on this pass, but
                // never infer a floor match or either cap from them.
                if !landing
                    && let Plane::Coordinate(_, _, k) = self.plane
                    && let Some(bounds) = volume
                {
                    self.strict_swaths(prior, bounds, k, &mut swaths, budget)?;
                }
                if !prior.cutting
                    || prior.from.axis != axis
                    || prior.profile.digest != s.profile.digest
                    || !exact(prior)
                {
                    return Ok(false);
                }
                budget.charge(prior.profile.bands.len() + 2)?;
                if !Arc::ptr_eq(&prior.profile.bands, &s.profile.bands)
                    && prior.profile.bands != s.profile.bands
                {
                    return Ok(false);
                }
                let (a, b) = (prior.from.tip, prior.end);
                // The root footprint encloses both tips. Every prior tree
                // box includes the full tip path even outside the seed.
                if !landing {
                    self.caps[0] = self.caps[0] || between(s.from.tip, a, b);
                    self.caps[1] = self.caps[1] || between(s.end, a, b);
                }
                if !self.plane.level(a, s.end, axis) || !self.plane.level(b, s.end, axis) {
                    return Ok(false);
                }
                let r = ((self.band.radius - self.bottom.pad).next_down() - prior.chord()?.pad)
                    .next_down();
                self.push(&mut swaths, a, b, r, budget)?;
                matched |= r > 0.;
                Ok(false)
            })?;
        if !matched {
            return Ok(false);
        }
        // Trim only the footprint, and only against a bound on the
        // original material at every height. The clipped faces themselves
        // still need strict coverage. Preserve the full path for matching.
        let Some(clipped) = self.footprint(region, budget)? else {
            return Ok(false);
        };
        if self.cover(clipped, 0, &mut swaths, None, budget)? {
            return Ok(true);
        }
        // A lift proposes a second, hypothetical floor. Require its
        // projected swaths to cover the strip without a second recursive
        // volume search. A partial cover must leave the ordinary travel
        // check and the planner's higher transfer available.
        if matches!(query, FloorQuery::Lifted) {
            return Ok(false);
        }
        self.mixed(clipped, cutter, &mut swaths, budget)
    }

    /// Project the entire possible seed along the tool onto the candidate
    /// floor. For an oblique axis n, the i-th projected coordinate at X is
    /// (e_i - n_i n / |n|²)·X + n_i (n·origin) / |n|². Take support in
    /// both directions, falling back to the original outward seed box.
    /// This projection only applies to an exact motion and plane.
    fn footprint(&self, region: Bounds, budget: &mut Budget<'_>) -> Result<Option<Bounds>, Stop> {
        let mut bounds = self.stock.bounds();
        match self.plane {
            Plane::Coordinate(_, _, k) => {
                bounds.min[k] = region.min[k];
                bounds.max[k] = region.max[k];
            }
            Plane::Oblique(_) => {
                budget.charge(6)?;
                let seed = bounds;
                let origin = self.stroke.end;
                let n = self.stroke.from.axis;
                let square = dot(n, n);
                // With |n| within 1e-10 of one, projection coefficients
                // have bounded absolute conditioning. Guard the products,
                // sums, divide and direction error at the scale of every
                // possible input position. Provider support includes its
                // own geometry, mapping uncertainty and arithmetic.
                let scale = seed
                    .min
                    .into_iter()
                    .chain(seed.max)
                    .chain(origin)
                    .map(f64::abs)
                    .fold(1., f64::max);
                let pad = 2048. * f64::EPSILON * scale;
                let support = |d: Point| {
                    self.stock.seed.support(d).unwrap_or_else(|| {
                        dot(
                            d,
                            std::array::from_fn(
                                |j| if d[j] < 0. { seed.min[j] } else { seed.max[j] },
                            ),
                        )
                    })
                };
                for i in 0..3 {
                    let t = n[i] / square;
                    let mut v = n.map(|x| -t * x);
                    v[i] += 1.;
                    let shift = t * dot(n, origin);
                    bounds.min[i] = (shift - support(v.map(|x| -x)) - pad).next_down();
                    bounds.max[i] = (shift + support(v) + pad).next_up();
                }
                if !bounds.valid() {
                    return Ok(Some(region));
                }
            }
        }
        Ok(bounds.intersection(region))
    }

    fn push(
        &self,
        swaths: &mut Vec<Swath>,
        a: Point,
        b: Point,
        r: f64,
        budget: &mut Budget<'_>,
    ) -> Result<(), Stop> {
        if r <= 0. {
            return Ok(());
        }
        if swaths.len() == swaths.capacity() {
            // Reallocation can temporarily hold both old and new buffers.
            let prior = swaths.len();
            let more = prior.max(4);
            let bytes = (prior + more)
                .checked_mul(size_of::<Swath>())
                .ok_or(Stop::Unknown(Reason::Memory))?;
            budget.reserve(bytes)?;
            swaths
                .try_reserve_exact(more)
                .map_err(|_| Stop::Unknown(Reason::Memory))?;
            budget.release(prior * size_of::<Swath>());
        }
        let start = self.plane.project(a);
        let delta = self.plane.project(sub(b, a));
        let n = dot(delta, delta);
        let reciprocal = if n > f64::MIN_POSITIVE { n.recip() } else { 0. };
        swaths.push(Swath {
            start,
            delta,
            reciprocal,
            limit: (r * r).next_down(),
        });
        Ok(())
    }

    /// The caller projects a closed cell back to the exact footprint
    /// before asking whether a matched swath or end cap contains it.
    fn one_cell(
        &self,
        region: Bounds,
        swaths: &mut [Swath],
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        budget.charge(1)?;
        let s = self.stroke;
        if self.bottom.excludes(self.band, region, self.gap)
            // Only a full three-dimensional tilted query can use the
            // seed here. The exact floor route projects the whole height
            // onto its bottom disc, which need not itself meet the blank.
            || self.band.flat_cylinder() && matches!(self.plane, Plane::Oblique(_))
                && self.stock.classify_seed(region, budget)? == Class::Air
            || self.caps[0] && beyond(region, s.from.tip, s.end)
            || self.caps[1] && beyond(region, s.end, s.from.tip)
        {
            return Ok(true);
        }
        let index = match self.plane {
            Plane::Coordinate(i, j, _) => {
                let corners = [
                    [region.min[i], region.min[j], 0.],
                    [region.max[i], region.max[j], 0.],
                    [region.max[i], region.min[j], 0.],
                    [region.min[i], region.max[j], 0.],
                ];
                find_cover::<4, 2>(swaths, &corners, budget)?
            }
            Plane::Oblique(_) => {
                let corners = std::array::from_fn(|i| self.plane.project(region.corner(i)));
                find_cover::<8, 3>(swaths, &corners, budget)?
            }
        };
        if let Some(i) = index {
            swaths.swap(0, i);
            return Ok(true);
        }
        Ok(false)
    }

    /// Extruding a fixed disk along a level line gives a Cartesian
    /// product of a planar capsule with the full open height interval.
    /// Match that interval exactly. A projection of a convex box is
    /// the convex hull of the projected vertices. All those projections
    /// must be strictly inside one planar capsule, or both closed children
    /// must pass. This works in any frame without rounding the plane.
    fn cover(
        &self,
        region: Bounds,
        depth: u8,
        swaths: &mut [Swath],
        column: Option<mixed::Column>,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let extent = sub(region.max, region.min);
        let axis = (0..3)
            .filter(|&i| !matches!(self.plane, Plane::Coordinate(_,_,k) if k==i))
            .max_by(|&i, &j| extent[i].total_cmp(&extent[j]))
            .unwrap();
        let mid = region.min[axis].midpoint(region.max[axis]);
        // A coarse box often spans many cuts and no single matching
        // swath covers all its corners. Start with the most recently
        // successful candidates, doubling the search on each split.
        // Skipped swaths can only cost a proof. A terminal cell tries
        // every candidate, and both closed children must still pass.
        let terminal = depth >= 36 || mid <= region.min[axis] || mid >= region.max[axis];
        let count = if terminal || column.is_some() {
            swaths.len()
        } else {
            swaths.len().min(
                1usize
                    .checked_shl(u32::from(depth) + 3)
                    .unwrap_or(usize::MAX),
            )
        };
        if self.one_cell(region, &mut swaths[..count], budget)? {
            return Ok(true);
        }
        if let Some(column) = column
            && column.clear(self.stock, region, depth, budget)?
        {
            return Ok(true);
        }
        if terminal {
            return Ok(false);
        }
        // Repeated strict column tests can have thousands of nearby
        // strokes but only a few reach a small projected child. Narrow
        // that search after two subdivisions in each transverse axis.
        // Retain the original set for the sibling and for every fallback.
        let swaths = if depth > 0
            && depth.is_multiple_of(4)
            && swaths.len() > 8
            && self.band.low < self.band.high
            && let Plane::Coordinate(i, j, _) = self.plane
        {
            let c = region.center();
            let half = chipwise_trig::hypot(extent[i], extent[j]) * 0.5;
            let mut kept = 0;
            for index in 0..swaths.len() {
                budget.charge(1)?;
                if swaths[index].near([c[i], c[j], 0.], half) {
                    swaths.swap(index, kept);
                    kept += 1;
                }
            }
            &mut swaths[..kept]
        } else {
            swaths
        };
        let mut left = region;
        let mut right = region;
        left.max[axis] = mid;
        right.min[axis] = mid;
        Ok(self.cover(left, depth + 1, swaths, column, budget)?
            && self.cover(right, depth + 1, swaths, column, budget)?)
    }
}

impl Travel<'_> {
    /// Fast path for strict separation, without any permission to touch.
    /// Each accepted prior cylinder must strictly enclose the complete
    /// axial interval in the query, including motion uncertainty and gap.
    /// The same planar cover then certifies the remaining two dimensions.
    pub(super) fn strict_columns(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let plane = Plane::new(self.stroke.from.axis);
        // A shank is checked even during cutting. For an exact
        // coordinate axis we can clip its whole closed height before
        // projection. No landing or retrace exception applies here.
        match self.band.component {
            Component::Shank if matches!(plane, Plane::Coordinate(..)) => {}
            Component::Cutter if !self.stroke.cutting && self.band.flat_cylinder() => {}
            _ => return Ok(false),
        }
        let cover = Floor {
            stock: self.stock,
            stroke: self.stroke,
            band: self.band,
            bottom: self.chord,
            gap: self.gap,
            caps: [false; 2],
            plane,
        };
        // This is an optional accelerator. Preserve at least half of the
        // remaining work for the ordinary proof on a miss. All visits and
        // scratch are charged even when it fails to prove separation.
        let mut probe = Budget::new(
            (budget.max_work - budget.stats.work) / 2,
            budget.max_bytes - budget.stats.bytes,
            budget.canceled,
        );
        let result = match plane {
            Plane::Coordinate(_, _, k) => cover.enclose_height(region, k, &mut probe),
            Plane::Oblique(_) => cover.enclose_tilted(region, &mut probe),
        };
        budget.charge(probe.stats.work)?;
        budget.reserve(probe.stats.peak_bytes)?;
        budget.release(probe.stats.peak_bytes);
        match result {
            Err(Stop::Unknown(_)) => Ok(false),
            other => other,
        }
    }
}

impl Floor<'_> {
    // Whole-width end slabs can come from a different operation than
    // the wall. For example a facing cut clears the material above a
    // bore even when the flutes that cut the bore end inside the blank.
    // The proposed heights are search hints only. Each removed slab,
    // including the shared split face, must pass strict containment.
    fn trim_or_enclose(
        &self,
        region: &mut Bounds,
        k: usize,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let mut span = [true; 3];
        span[k] = false;
        self.stock.earliest(*region, budget, span, &mut |prior, q| {
            if !prior.cutting {
                return Ok(false);
            }
            let chord = prior.chord()?;
            for &band in prior.profile.bands.iter() {
                q.charge(1)?;
                if band.component != Component::Cutter {
                    continue;
                }
                if chord.encloses_bore(band, self.bottom, self.band, self.gap, *region, k) {
                    return Ok(true);
                }
                let b = chord.bounds(band, 0.);
                if !(0..3).all(|i| i == k || b.min[i] <= region.min[i] && b.max[i] >= region.max[i])
                {
                    continue;
                }
                // Keep the ordinary whole-box shortcut for a neck in
                // an earlier broad cut, before gathering partial swaths.
                if b.min[k] <= region.min[k]
                    && b.max[k] >= region.max[k]
                    && chord.contains(band, *region)
                {
                    return Ok(true);
                }
                let pad = 4. * chord.margin(band);
                let low = b.min[k] + pad;
                let high = b.max[k] - pad;
                if b.max[k] > region.max[k] && low > region.min[k] && low < region.max[k] {
                    let mut cap = *region;
                    cap.min[k] = low;
                    if chord.contains(band, cap) {
                        region.max[k] = low;
                    }
                }
                if b.min[k] < region.min[k] && high > region.min[k] && high < region.max[k] {
                    let mut cap = *region;
                    cap.max[k] = high;
                    if chord.contains(band, cap) {
                        region.min[k] = high;
                    }
                }
            }
            Ok(false)
        })
    }

    /// Only cylinders that strictly span this entire axial interval
    /// may be combined in projection. A missing stroke costs a proof.
    fn strict_swaths(
        &self,
        prior: &Stroke,
        region: Bounds,
        k: usize,
        swaths: &mut Vec<Swath>,
        budget: &mut Budget<'_>,
    ) -> Result<(), Stop> {
        let axis = prior.from.axis;
        if !prior.cutting || axis[(k + 1) % 3] != 0. || axis[(k + 2) % 3] != 0. {
            return Ok(());
        }
        let chord = prior.chord()?;
        let (a, b) = (prior.from.tip, prior.end);
        // For every parameter of the prior stroke take the smaller
        // radial extent and intersect all admissible height intervals.
        let low = (region.min[k] - a[k].max(b[k])).next_down();
        let high = (region.max[k] - a[k].min(b[k])).next_up();
        let (lo, hi) = if axis[k] > 0. {
            (low, high)
        } else {
            (-high, -low)
        };
        for &band in prior.profile.bands.iter() {
            budget.charge(1)?;
            if band.component != Component::Cutter || !band.flat_cylinder() {
                continue;
            }
            let pad = chord.margin(band);
            if (lo - pad).next_down() > band.low && (hi + pad).next_up() < band.high {
                let radius = ((band.radius - pad).next_down() - self.bottom.pad).next_down();
                self.push(swaths, a, b, radius, budget)?;
            }
        }
        Ok(())
    }

    fn enclose_height(
        &self,
        region: Bounds,
        k: usize,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let mut region = region;
        if self.band.component == Component::Shank
            && self.trim_or_enclose(&mut region, k, budget)?
        {
            return Ok(true);
        }
        let mut swaths = Vec::new();
        let shank = self.band.component == Component::Shank;
        let mut collect = |prior: &Stroke, budget: &mut Budget<'_>| {
            let before = swaths.len();
            self.strict_swaths(prior, region, k, &mut swaths, budget)?;
            // Earlier broad cuts may cover the whole projection before
            // many thousands of later finishing strokes are visited.
            if shank
                && swaths.len() > before
                && swaths.len() >= 32
                && swaths.len().is_power_of_two()
            {
                return self.cover(region, 0, &mut swaths, None, budget);
            }
            Ok(false)
        };
        let enclosed = if shank {
            self.stock
                .earliest(region, budget, [false; 3], &mut collect)?
        } else {
            self.stock.search(region, budget, true, &mut collect)?
        };
        if enclosed {
            return Ok(true);
        }
        if swaths.is_empty() {
            return Ok(false);
        }
        self.cover(region, 0, &mut swaths, None, budget)
    }
}

/// Orthogonal projection represented by cross(v, unit_axis), or the two
/// nonconstant coordinates when the normal is a coordinate direction.
/// The inward guard includes the original coordinates of both strokes.
#[derive(Clone, Copy)]
enum Plane {
    Coordinate(usize, usize, usize),
    Oblique(Point),
}
impl Plane {
    fn new(n: Point) -> Self {
        if let Some(k) = (0..3).find(|&i| n[(i + 1) % 3] == 0. && n[(i + 2) % 3] == 0.) {
            Self::Coordinate((k + 1) % 3, (k + 2) % 3, k)
        } else {
            Self::Oblique(chipwise_geom::array::normalize(n).unwrap())
        }
    }

    fn level(self, a: Point, b: Point, axis: Point) -> bool {
        match self {
            Self::Coordinate(_, _, k) => a[k] == b[k],
            Self::Oblique(_) => same_height(a, b, axis),
        }
    }

    fn project(self, p: Point) -> Point {
        match self {
            Self::Coordinate(i, j, _) => [p[i], p[j], 0.],
            Self::Oblique(n) => cross(p, n),
        }
    }
}

struct Swath {
    start: Point,
    delta: Point,
    reciprocal: f64,
    limit: f64,
}

impl Swath {
    /// A search heuristic only. A discarded candidate cannot establish
    /// clearance. The proof still checks all corners of each closed box.
    fn near(&self, center: Point, half_diagonal: f64) -> bool {
        let v = sub(center, self.start);
        let t = (dot(v, self.delta) * self.reciprocal).clamp(0., 1.);
        let dx = v[0] - self.delta[0] * t;
        let dy = v[1] - self.delta[1] * t;
        chipwise_trig::hypot(dx, dy) <= self.limit.sqrt() + half_diagonal
    }
}

/// Recheck every projected corner at one concrete clamped parameter.
/// The nearest-point estimate serves only to suggest that parameter.
fn find_cover<const N: usize, const D: usize>(
    swaths: &[Swath],
    corners: &[Point; N],
    budget: &mut Budget<'_>,
) -> Result<Option<usize>, Stop> {
    for (i, s) in swaths.iter().enumerate() {
        budget.charge(1)?;
        if corners.iter().all(|&p| {
            let v = sub(p, s.start);
            let t = (dot(v, s.delta) * s.reciprocal).clamp(0., 1.);
            let mut dist = 0.;
            for (&offset, &delta) in v.iter().zip(&s.delta).take(D) {
                let x = offset - t * delta;
                dist += x * x;
            }
            dist < s.limit
        }) {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

fn same_height(a: Point, b: Point, n: Point) -> bool {
    super::retrace::height_cmp(a, b, n).is_eq()
}

/// Beyond the normal plane through an endpoint the capsule coincides
/// with the endpoint disk. Use this only if the exact cutting pose was
/// matched. Outward differences give a lower bound on (x-p)·(p-q).
fn beyond(region: Bounds, p: Point, q: Point) -> bool {
    let mut sum = 0.;
    for i in 0..3 {
        if p[i] == q[i] {
            continue;
        }
        let lo = (region.min[i] - p[i]).next_down();
        let hi = (region.max[i] - p[i]).next_up();
        let d = p[i] - q[i];
        let x = if d > 0. { lo } else { hi };
        let y = if x > 0. { d.next_down() } else { d.next_up() };
        sum = (sum + (x * y).next_down()).next_down();
    }
    sum >= 0.
}
