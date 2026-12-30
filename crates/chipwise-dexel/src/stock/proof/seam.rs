//! Compact oblique split for two overlapping cuts. In a transverse
//! coordinate the common strip need only intersect one splitting plane.
//! Checking the two shear boxes with the same convex-layer oracle avoids
//! tracing a very thin diagonal overlap through thousands of cubes.

use super::{
    Bounds, Point,
    bands::{Band, Chord},
};
use chipwise_geom::array::dot;

#[derive(Clone, Copy)]
pub(super) struct Candidate {
    pub chord: Chord,
    pub band: Band,
}

/// One coordinate changes, with an exact inverse defined by these same
/// stored coefficients. The choice of direction affects success only.
struct Shear {
    axis: usize,
    k: Point,
}

impl Shear {
    fn transverse(chord: Chord) -> Option<Self> {
        let n = chord.transverse();
        let axis = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))?;
        if n[axis] == 0. {
            return None;
        }
        let mut k = n.map(|x| x / n[axis]);
        k[axis] = 0.;
        Some(Self { axis, k })
    }

    fn bound(&self, p: Point, upper: bool, inverse: bool) -> f64 {
        let out = |x: f64| if upper { x.next_up() } else { x.next_down() };
        let mut y = p[self.axis];
        for (k, x) in self.k.into_iter().zip(p) {
            if k != 0. {
                let factor = if inverse { -k } else { k };
                y = out(y + out(factor * x));
            }
        }
        y
    }

    fn enclose(&self, b: Bounds) -> Bounds {
        let extreme = |upper: bool| {
            let p = std::array::from_fn(|i| {
                if (self.k[i] < 0.) != upper {
                    b.max[i]
                } else {
                    b.min[i]
                }
            });
            self.bound(p, upper, false)
        };
        let mut result = b;
        result.min[self.axis] = extreme(false);
        result.max[self.axis] = extreme(true);
        result
    }

    fn vertices(&self, b: Bounds) -> [Point; 8] {
        std::array::from_fn(|i| {
            let mut p = b.corner(i);
            p[self.axis] = self.bound(p, i & (1 << self.axis) != 0, true);
            p
        })
    }

    fn center(&self, c: Candidate) -> f64 {
        let p = c.chord.midpoint();
        p[self.axis] + dot(p, self.k)
    }
}

pub(super) fn joint_cover(a: Candidate, b: Candidate, region: Bounds) -> bool {
    let Some(frame) = Shear::transverse(a.chord) else {
        return false;
    };
    let (x, y) = (frame.center(a), frame.center(b));
    let (low, high) = if x < y { (a, b) } else { (b, a) };
    let split = x.midpoint(y);
    let mut left = frame.enclose(region);
    let axis = frame.axis;
    if !(left.min[axis] < split && split < left.max[axis]) {
        return false;
    }
    let mut right = left;
    left.max[axis] = split;
    right.min[axis] = split;
    low.chord.contains_hull(low.band, &frame.vertices(left))
        && high.chord.contains_hull(high.band, &frame.vertices(right))
}
