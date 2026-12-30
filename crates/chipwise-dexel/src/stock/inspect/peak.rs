//! Prove a vertical threshold by covering every possibly offending column
//! from below the threshold to above the entire seed. A complete air cover
//! proves compliance. One strict material witness, on a selected chart and
//! above its highest admissible threshold, proves noncompliance.

use super::{Bounds, Budget, Class, Domain, Floor, Interval as I, Query, Reason, Stop, Units};
use std::collections::VecDeque;

type Triangle = [[f64; 2]; 3];
type Box2 = [I; 2];

fn edge(a: [f64; 2], b: [f64; 2], [x, y]: Box2) -> I {
    let [x0, y0] = a.map(I::exact);
    let [x1, y1] = b.map(I::exact);
    (x1 - x0) * (y - y0) - (y1 - y0) * (x - x0)
}

fn determinant([a, b, c]: Triangle) -> I {
    edge(a, b, c.map(I::exact))
}

impl Floor<'_> {
    fn count(self) -> usize {
        match self {
            Self::Quadratic { trim, .. } => trim.len().max(1),
            Self::Triangles(t) => t.len(),
        }
    }

    fn trim(self, i: usize) -> Option<Triangle> {
        match self {
            Self::Quadratic { trim, .. } => trim.get(i).copied(),
            Self::Triangles(mesh) => Some(mesh[i].map(|[x, y, _]| [x, y])),
        }
    }

    pub(super) fn validate(self, budget: &mut Budget<'_>) -> Result<(), Stop> {
        if self.count() == 0 {
            return Err(Stop::Invalid);
        }
        if let Self::Quadratic {
            constant,
            linear,
            square,
            ..
        } = self
            && ![constant]
                .into_iter()
                .chain(linear)
                .chain(square)
                .all(f64::is_finite)
        {
            return Err(Stop::Invalid);
        }
        for i in 0..self.count() {
            budget.charge(1)?;
            if let Self::Triangles(mesh) = self
                && mesh[i].iter().any(|p| !p[2].is_finite())
            {
                return Err(Stop::Invalid);
            }
            if let Some(t) = self.trim(i) {
                if !t.iter().flatten().all(|x| x.is_finite()) {
                    return Err(Stop::Invalid);
                }
                let d = determinant(t).finite()?;
                if d.low <= 0. && d.high >= 0. {
                    return Err(Stop::Invalid);
                }
            }
        }
        Ok(())
    }

    fn height(self, i: usize, xy: Box2) -> Result<I, Stop> {
        let [x, y] = xy;
        match self {
            Self::Quadratic {
                constant,
                linear: [a, b],
                square: [c, d, e],
                ..
            } => (I::exact(constant)
                + x * I::exact(a)
                + y * I::exact(b)
                + x.square() * I::exact(c)
                + x * y * I::exact(d)
                + y.square() * I::exact(e))
            .finite(),
            Self::Triangles(mesh) => {
                let [a, b, c] = mesh[i].map(|[x, y, _]| [x, y]);
                let [z0, z1, z2] = mesh[i].map(|p| I::exact(p[2]));
                let slope = edge(c, a, xy) * (z1 - z0) + edge(a, b, xy) * (z2 - z0);
                let z = (z0 + slope * determinant([a, b, c]).reciprocal()?).finite()?;
                // Barycentric interpolation is a convex combination on
                // this trim, even when the cell straddles a long edge.
                I {
                    low: z.low.max(z0.low.min(z1.low).min(z2.low)),
                    high: z.high.min(z0.high.max(z1.high).max(z2.high)),
                }
                .finite()
            }
        }
    }
}

fn clipped(mut xy: Box2, trim: Option<Triangle>) -> Option<Box2> {
    if let Some(t) = trim {
        for (i, x) in xy.iter_mut().enumerate() {
            let [a, b, c] = t.map(|p| p[i]);
            x.low = x.low.max(a.min(b).min(c));
            x.high = x.high.min(a.max(b).max(c));
            if x.low > x.high {
                return None;
            }
        }
    }
    Some(xy)
}

// A possibly intersecting cell stays in the upper proof. A point has
// the opposite rule and must be positively inside the selected trim.
fn selected(xy: Box2, trim: Option<Triangle>, witness: bool) -> bool {
    let Some(t) = trim else {
        return true;
    };
    if witness && t.contains(&xy.map(|v| v.low)) {
        return true;
    }
    let ccw = determinant(t).low > 0.;
    (0..3).all(|i| {
        let side = edge(t[i], t[(i + 1) % 3], xy);
        match (witness, ccw) {
            (true, true) => side.low >= 0.,
            (true, false) => side.high <= 0.,
            (false, true) => side.high >= 0.,
            (false, false) => side.low <= 0.,
        }
    })
}

// Separating-axis test for two convex sets. The clipping step already
// establishes overlap along X and Y. For each triangle edge, one corner
// must be definitely on its inside side. Avoid reporting a vacuous zero
// when the rectangle misses every face, or a trim contact is ambiguous.
fn overlaps([x, y]: Box2, trim: Option<Triangle>) -> bool {
    let Some(t) = trim else {
        return true;
    };
    if t.iter()
        .any(|&[a, b]| x.low <= a && a <= x.high && y.low <= b && b <= y.high)
    {
        return true;
    }
    let ccw = determinant(t).low > 0.;
    (0..3).all(|i| {
        [x.low, x.high].into_iter().any(|a| {
            [y.low, y.high].into_iter().any(|b| {
                let side = edge(t[i], t[(i + 1) % 3], [a, b].map(I::exact));
                if ccw { side.low >= 0. } else { side.high <= 0. }
            })
        })
    })
}

// Solve the exact frame map by the third row of its inverse. A transpose
// could underestimate the top for rounded non-cardinal basis vectors.
pub(super) fn seed_height(domain: Domain, seed: Bounds) -> Result<I, Stop> {
    let [a, b, c] = domain.axes.map(|p| p.map(I::exact));
    let normal: [I; 3] = std::array::from_fn(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        a[j] * b[k] - a[k] * b[j]
    });
    let mut height = I::exact(0.);
    let mut determinant = I::exact(0.);
    for i in 0..3 {
        let x = I {
            low: seed.min[i],
            high: seed.max[i],
        } - I::exact(domain.origin[i]);
        height = height + normal[i] * x;
        determinant = determinant + normal[i] * c[i];
    }
    (height * determinant.finite()?.reciprocal()?).finite()
}

fn area([x, y]: Box2) -> Result<I, Stop> {
    ((I::exact(x.high) - I::exact(x.low)) * (I::exact(y.high) - I::exact(y.low))).finite()
}

fn split(xy: Box2) -> Option<[Box2; 2]> {
    let first = usize::from(xy[1].width() > xy[0].width());
    for axis in [first, 1 - first] {
        let I { low, high } = xy[axis];
        let mid = low.midpoint(high);
        if low < mid && mid < high {
            let [mut left, mut right] = [xy; 2];
            left[axis].high = mid;
            right[axis].low = mid;
            return Some([left, right]);
        }
    }
    None
}

struct Test<'a> {
    floor: Floor<'a>,
    top: f64,
    offset: I,
    limit: f64,
}

impl Test<'_> {
    fn threshold(&self, piece: usize, xy: Box2) -> Result<I, Stop> {
        (self.floor.height(piece, xy)? + self.offset).finite()
    }

    // A witness is a lower bound only. Try at the threshold and in the
    // interior of the remaining column (floating stock). Once a violation
    // is known, climb towards the top using strictly proved points only.
    // A failed higher probe never reduces the global upper bound.
    fn probe(
        &self,
        q: &mut Query<'_, '_>,
        piece: usize,
        xy: [f64; 2],
        interior: bool,
    ) -> Result<(), Stop> {
        let point = xy.map(I::exact);
        if !selected(point, self.floor.trim(piece), true) {
            return Ok(());
        }
        let floor = self.threshold(piece, point)?.high;
        let base = (floor + self.limit).next_up().next_up();
        if base > self.top {
            return Ok(());
        }
        let mut lo = base;
        let mut hi = self.top;
        let mut z = lo;
        for step in 0..24 {
            let excess = (z - floor).next_down();
            let p = [xy[0], xy[1], z];
            let class = match q.classify(Bounds::point(p)) {
                // This refinement is optional once a violation is proved.
                Err(Stop::Unknown(_)) if q.result.achieved => break,
                result => result?,
            };
            if excess > self.limit && class == Class::Solid {
                q.result.witness(q.domain, p, true)?;
                q.result.interval.as_mut().unwrap().low = excess;
                q.result.achieved = true;
                lo = z;
            } else if q.result.achieved {
                hi = z;
            } else if !interior || step > 0 {
                break;
            }
            z = lo.midpoint(hi);
            if !(lo < z && z < hi) {
                break;
            }
        }
        Ok(())
    }

    // Check dyadic points on both centre lines before spending many
    // splits across a long strip. A miss here discards no area. This is
    // a bounded counterexample search, never a compliance test.
    fn cross_section(&self, q: &mut Query<'_, '_>, piece: usize, xy: Box2) -> Result<(), Stop> {
        let center = xy.map(|x| x.low.midpoint(x.high));
        for level in 1..=7 {
            let n = 1usize << level;
            for axis in [0, 1] {
                let I { low, high } = xy[axis];
                for i in (1..n).step_by(2) {
                    q.budget.charge(1)?;
                    let mut p = center;
                    p[axis] = (low + (high - low) * (i as f64 / n as f64)).clamp(low, high);
                    self.probe(q, piece, p, false)?;
                    if q.result.achieved {
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    fn examine(&self, q: &mut Query<'_, '_>, piece: usize, xy: Box2) -> Result<bool, Stop> {
        let trim = self.floor.trim(piece);
        if !selected(xy, trim, false) {
            return Ok(true);
        }
        let [x, y] = xy;
        let low = (self.threshold(piece, xy)?.low + self.limit).next_down();
        if low > self.top {
            return Ok(true);
        }
        let column = Bounds {
            min: [x.low, y.low, low],
            max: [x.high, y.high, self.top],
        };
        if q.classify(column)? == Class::Air {
            return Ok(true);
        }
        self.probe(q, piece, xy.map(|x| x.low.midpoint(x.high)), true)?;
        Ok(false)
    }
}

impl Query<'_, '_> {
    pub(super) fn peak(
        &mut self,
        floor: Floor<'_>,
        allowance: f64,
        error: f64,
        limit: f64,
    ) -> Result<(), Stop> {
        let bounds = self.domain.local;
        let root: Box2 = std::array::from_fn(|i| I {
            low: bounds.min[i],
            high: bounds.max[i],
        });
        let test = Test {
            floor,
            top: seed_height(self.domain, self.prefix.bounds())?.high,
            offset: (I::exact(allowance)
                + I {
                    low: -error,
                    high: error,
                })
            .finite()?,
            limit,
        };
        // The fallback covers every selected piece before any subdivision.
        // Use the vertex range for triangle floors to avoid extrapolation
        // into an empty part of the bounding rectangle.
        let mut high = 0f64;
        let mut remaining = 0f64;
        let mut possible = false;
        let mut present = false;
        for i in 0..floor.count() {
            self.budget.charge(1)?;
            if let Some(xy) =
                clipped(root, floor.trim(i)).filter(|&xy| selected(xy, floor.trim(i), false))
            {
                possible = true;
                present |= overlaps(xy, floor.trim(i));
                let low = test.threshold(i, xy)?.low;
                high = high.max((test.top - low).next_up());
                remaining = (remaining + area(xy)?.high).next_up();
            }
        }
        if !possible {
            return Err(Stop::Invalid);
        }
        if !present {
            self.result.unresolved_area_mm2 = Some(remaining.min(area(root)?.high));
            return Err(Stop::Unknown(Reason::Boundary));
        }
        self.result.interval = Some(I { low: 0., high }.finite()?);
        self.result.units = Some(Units::Mm);
        self.result.unresolved_area_mm2 = Some(remaining.min(area(root)?.high));
        let mut queue = VecDeque::new();
        let mut unresolved = false;
        let mut screened = false;
        for i in 0..floor.count() {
            self.budget.charge(1)?;
            let Some(xy) =
                clipped(root, floor.trim(i)).filter(|&xy| selected(xy, floor.trim(i), false))
            else {
                continue;
            };
            let mut next = Some((xy, 0usize));
            while let Some((cell, depth)) = next {
                self.budget.charge(1)?;
                let settled = test.examine(self, i, cell)?;
                if !settled && !screened && !self.result.achieved {
                    test.cross_section(self, i, cell)?;
                    screened = true;
                }
                if settled {
                    remaining = (remaining - area(cell)?.low.max(0.)).next_up().max(0.);
                    self.result.unresolved_area_mm2 = Some(remaining.min(area(root)?.high));
                } else if self.result.achieved {
                    return Ok(());
                } else if depth < 72
                    && let Some(children) = split(cell)
                {
                    if queue.capacity() - queue.len() < 2 {
                        let capacity = queue.capacity();
                        let n = capacity.clamp(4, 2048);
                        self.budget
                            .reserve((capacity + n) * size_of::<(Box2, usize)>())?;
                        queue
                            .try_reserve_exact(capacity + n - queue.len())
                            .map_err(|_| Stop::Unknown(Reason::Memory))?;
                        self.budget.release(capacity * size_of::<(Box2, usize)>());
                    }
                    queue.extend(children.map(|c| (c, depth + 1)));
                } else {
                    unresolved = true;
                }
                next = queue.pop_front();
            }
        }
        if !unresolved {
            self.result.achieved = true;
            self.result.unresolved_area_mm2 = Some(0.);
            self.result.interval = Some(I {
                low: 0.,
                high: high.min(limit),
            });
        }
        Ok(())
    }
}
