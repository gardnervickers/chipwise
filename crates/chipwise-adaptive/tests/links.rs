//! Stay-down links keep a real margin from the stock still uncut when they
//! run: the verifier counts a link that grazes it as a collision.

use chipwise_adaptive::{Input, Kind, Output, P, plan};

const R: f64 = 3.0;
/// Replay grid (mm).
const CELL: f64 = 0.02;

/// Uncut material on a grid, cleared as the cuts sweep it.
struct Replay {
    origin: P,
    width: usize,
    height: usize,
    stock: Vec<bool>,
}

impl Replay {
    fn new(lo: P, hi: P, inside: impl Fn(P) -> bool) -> Self {
        let width = ((hi[0] - lo[0]) / CELL).ceil() as usize;
        let height = ((hi[1] - lo[1]) / CELL).ceil() as usize;
        let mut stock = vec![false; width * height];
        for j in 0..height {
            for i in 0..width {
                let p = [
                    lo[0] + (i as f64 + 0.5) * CELL,
                    lo[1] + (j as f64 + 0.5) * CELL,
                ];
                stock[j * width + i] = inside(p);
            }
        }
        Self {
            origin: lo,
            width,
            height,
            stock,
        }
    }

    fn cell(&self, p: P) -> P {
        [
            (p[0] - self.origin[0]) / CELL,
            (p[1] - self.origin[1]) / CELL,
        ]
    }

    /// Visits the cells within `radius` of `p`.
    fn disc(&self, p: P, radius: f64, mut each: impl FnMut(usize)) {
        let [ci, cj] = self.cell(p);
        let rc = radius / CELL;
        let j0 = (cj - rc).floor().max(0.0) as usize;
        let j1 = ((cj + rc).ceil().max(0.0) as usize).min(self.height);
        for j in j0..j1 {
            let dy = j as f64 + 0.5 - cj;
            let half = rc * rc - dy * dy;
            if half < 0.0 {
                continue;
            }
            let half = half.sqrt();
            let i0 = (ci - half - 0.5).ceil().max(0.0) as usize;
            let i1 = (((ci + half - 0.5).floor() + 1.0).max(0.0) as usize).min(self.width);
            for i in i0..i1 {
                each(j * self.width + i);
            }
        }
    }

    fn along(points: &[P], step: f64, mut each: impl FnMut(P)) {
        for pair in points.windows(2) {
            let d = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            let n = (d / step).ceil().max(1.0) as usize;
            for s in 0..=n {
                let t = s as f64 / n as f64;
                each([
                    pair[0][0] + t * (pair[1][0] - pair[0][0]),
                    pair[0][1] + t * (pair[1][1] - pair[0][1]),
                ]);
            }
        }
    }

    /// The least clearance (mm) any link keeps from the stock uncut when it
    /// runs, searched up to `reach`.
    fn least_link_clearance(&mut self, out: &Output, reach: f64) -> f64 {
        let mut least = reach;
        for motion in &out.motions {
            match motion.kind {
                Kind::Link => Self::along(&motion.points, 0.1, |p| {
                    let [ci, cj] = self.cell(p);
                    self.disc(p, R + reach, |k| {
                        if self.stock[k] {
                            let (i, j) = ((k % self.width) as f64, (k / self.width) as f64);
                            let d = (i + 0.5 - ci).hypot(j + 0.5 - cj) * CELL;
                            least = least.min(d - R);
                        }
                    });
                }),
                Kind::Cut | Kind::Helix => {
                    let mut swept = Vec::new();
                    Self::along(&motion.points, 0.25, |p| self.disc(p, R, |k| swept.push(k)));
                    for k in swept {
                        self.stock[k] = false;
                    }
                }
                Kind::Lift => {}
            }
        }
        least
    }
}

fn level_file(text: &str) -> (f64, f64, Vec<Vec<P>>, Vec<Vec<P>>) {
    let mut lines = text.lines();
    let head: Vec<f64> = lines
        .next()
        .expect("header")
        .split_whitespace()
        .map(|v| v.parse().expect("number"))
        .collect();
    let (mut domain, mut material) = (Vec::new(), Vec::new());
    for line in lines {
        let mut words = line.split_whitespace();
        let Some(tag) = words.next() else { continue };
        let values: Vec<f64> = words.skip(1).map(|v| v.parse().expect("number")).collect();
        let ring: Vec<P> = values.as_chunks::<2>().0.to_vec();
        if tag == "D" {
            domain.push(ring);
        } else {
            material.push(ring);
        }
    }
    (head[0], head[1], domain, material)
}

/// A level of a side of round bar on the shaft sample (em6, A0): the bar's
/// section is a strip and the part's shadow stands on it, so links run
/// beside stock walls the passes before them left. Relaxed link chords
/// came within a hundredth of those walls, or into them, and the verifier
/// blocked the job for it (#309).
#[test]
fn links_on_a_bar_level_keep_clear_of_uncut_stock() {
    let (radius, width_of_cut, domain, material) =
        level_file(include_str!("fixtures/shaft-bar-a0-level.level.txt"));
    assert_eq!(radius, R);
    let out = plan(&Input {
        radius,
        width_of_cut,
        domain,
        material: material.clone(),
        cell: None,
        min_clearing_width: Some(2.25),
        link_clearance: Some(0.3625),
        trochoid_width: Some(3.75),
    });
    let links = out.motions.iter().filter(|m| m.kind == Kind::Link).count();
    assert!(links > 3, "{links} stay-down links to judge");
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in material.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k] - 2.0 * R);
            hi[k] = hi[k].max(p[k] + 2.0 * R);
        }
    }
    let mut replay = Replay::new(lo, hi, |p| even_odd(&material, p));
    let least = replay.least_link_clearance(&out, 0.2);
    assert!(
        least >= 0.05,
        "a link passes {least:.3} mm from uncut stock"
    );
}

fn even_odd(rings: &[Vec<P>], p: P) -> bool {
    let mut inside = false;
    for ring in rings {
        for k in 0..ring.len() {
            let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
            if (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
            {
                inside = !inside;
            }
        }
    }
    inside
}
