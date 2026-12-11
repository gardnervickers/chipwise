//! Bound the swept ball from below before testing individual decoded chords.
use super::reference::height;
type Segment = ([f64; 3], [f64; 3]);

pub(super) struct Envelope<'a> {
    segments: &'a [Segment],
    lo: [f64; 3],
    hi: [f64; 3],
    children: Option<Box<[Envelope<'a>; 2]>>,
}

impl<'a> Envelope<'a> {
    pub fn new(segments: &'a [Segment]) -> Self {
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
            Box::new([Self::new(a), Self::new(b)])
        });
        Self {
            segments,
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
    pub fn probe(&self, xy: [f64; 2], r: f64, mut best: f64) -> f64 {
        if let Some(children) = &self.children {
            let bounds = children.each_ref().map(|c| c.bound(xy, r));
            let first = usize::from(bounds[1] < bounds[0]);
            for i in [first, 1 - first] {
                if bounds[i] < best {
                    best = children[i].probe(xy, r, best);
                }
            }
        } else {
            for &(a, b) in self.segments {
                best = best.min(height(xy, a, b, r));
            }
        }
        best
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
            }
        }
    }
}
