//! Bound the swept ball from below before testing individual decoded chords.
#[cfg(test)]
use super::reference::height;
use super::reference::lowest;
type Segment = ([f64; 3], [f64; 3]);

/// A segment index and the parameter along it of the lowest ball pose.
pub(super) type Pose = (usize, f64);

pub(super) struct Envelope<'a> {
    segments: &'a [Segment],
    first: usize,
    lo: [f64; 3],
    hi: [f64; 3],
    children: Option<Box<[Envelope<'a>; 2]>>,
}

impl<'a> Envelope<'a> {
    pub fn new(segments: &'a [Segment]) -> Self {
        Self::at(segments, 0)
    }
    fn at(segments: &'a [Segment], first: usize) -> Self {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for &(a, b) in segments {
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]).min(b[k]);
                hi[k] = hi[k].max(a[k]).max(b[k]);
            }
        }
        // Preserve motion order for locality. Consecutive short chords
        // usually occupy a much smaller box than the whole pass.
        let children = (segments.len() > 6).then(|| {
            let (a, b) = segments.split_at(segments.len() / 2);
            Box::new([Self::at(a, first), Self::at(b, first + a.len())])
        });
        Self {
            segments,
            first,
            lo,
            hi,
            children,
        }
    }
    fn bound(&self, xy: [f64; 2], r: f64) -> f64 {
        let gap = |k: usize| (self.lo[k] - xy[k]).max(xy[k] - self.hi[k]).max(0.);
        let d2 = gap(0).powi(2) + gap(1).powi(2);
        // Ball sagitta >= d²/(2r). Leave a rounding margin at tangencies.
        if d2 > r * r + 1e-10 {
            f64::INFINITY
        } else {
            self.lo[2] + d2 / (2. * r) - 1e-10
        }
    }
    pub fn probe(&self, xy: [f64; 2], r: f64, best: f64) -> f64 {
        self.excluding(xy, r, best, &|_| false).0
    }
    /// The lowest height and the ball pose that cuts it.
    pub fn owner(&self, xy: [f64; 2], r: f64) -> (f64, Option<Pose>) {
        self.excluding(xy, r, f64::INFINITY, &|_| false)
    }
    /// The lowest height left by the poses that `skip` rejects.
    pub fn excluding(
        &self,
        xy: [f64; 2],
        r: f64,
        best: f64,
        skip: &dyn Fn(Pose) -> bool,
    ) -> (f64, Option<Pose>) {
        let mut found = (best, None);
        self.search(xy, r, skip, &mut found);
        found
    }
    fn search(
        &self,
        xy: [f64; 2],
        r: f64,
        skip: &dyn Fn(Pose) -> bool,
        best: &mut (f64, Option<Pose>),
    ) {
        if let Some(children) = &self.children {
            let bounds = children.each_ref().map(|c| c.bound(xy, r));
            let first = usize::from(bounds[1] < bounds[0]);
            for i in [first, 1 - first] {
                if bounds[i] < best.0 {
                    children[i].search(xy, r, skip, best);
                }
            }
        } else {
            for (k, &(a, b)) in self.segments.iter().enumerate() {
                let (h, t) = lowest(xy, a, b, r);
                let pose = (self.first + k, t);
                if h < best.0 && !skip(pose) {
                    *best = (h, Some(pose));
                }
            }
        }
    }
}

#[test]
fn bounds_match_direct_chord_evaluation() {
    let segments: Vec<_> = (0..80)
        .map(|i| {
            let t = f64::from(i) * 0.15;
            (
                [t.sin(), t.cos(), 0.2 * t],
                [(t + 0.15).sin(), (t + 0.15).cos(), 0.2 * t + 0.03],
            )
        })
        .collect();
    let tree = Envelope::new(&segments);
    for r in [0.1, 1.5, 3.] {
        for i in -40..=40 {
            for j in -40..=40 {
                let xy = [f64::from(i) * 0.1, f64::from(j) * 0.1];
                let direct = segments
                    .iter()
                    .map(|&(a, b)| height(xy, a, b, r))
                    .fold(f64::INFINITY, f64::min);
                assert_eq!(tree.probe(xy, r, f64::INFINITY), direct);
                let (h, pose) = tree.owner(xy, r);
                assert_eq!(h, direct);
                if let Some((i, t)) = pose {
                    assert_eq!(height(xy, segments[i].0, segments[i].1, r), direct);
                    assert!(tree.excluding(xy, r, f64::INFINITY, &|p| p.0 == i).0 >= h);
                    assert!((0.0..=1.0).contains(&t));
                }
            }
        }
    }
}
