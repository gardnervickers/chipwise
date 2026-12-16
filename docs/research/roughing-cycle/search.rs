//! Offline search over one translated period. Units mm, s, rad.
use std::f64::consts::{PI, TAU};
type P = [f64; 2];
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
#[derive(Clone, Copy, Debug)]
struct Shape {
    pitch: f64,
    front: f64,
    back: f64,
    handle: f64,
    vertical: f64,
}
impl Shape {
    // One moving circle, two half ellipses or four cubic Bezier spans.
    // The cubics share first and second derivatives at the sidewall
    // extrema in the normal direction, hence common curvature there.
    fn at(self, t: f64, a: f64) -> P {
        let u = t.rem_euclid(1.);
        let right = !(0.25..0.75).contains(&u);
        let reach = if right { self.front } else { self.back };
        let (x, y) = if self.handle == 0. {
            (reach * (TAU * u).cos(), (TAU * u).sin())
        } else {
            let v = 4. * (u - (2. * u).round() / 2.).abs();
            let w = 1. - v;
            let x = reach * w * w * (1. + 2. * v) + 3. * w * v * v * self.handle;
            let y = v * v * (1. + 2. * w) + 3. * w * w * v * self.vertical;
            (if right { x } else { -x }, if u < 0.5 { y } else { -y })
        };
        [a * x + t * self.pitch, a * y]
    }
}
#[derive(Clone, Copy, Debug)]
struct Score {
    ratio: f64,
    radius: f64,
    peak: usize,
    left: usize,
    width: f64,
}
fn score(s: Shape, a: f64, r: f64, n: usize, bins: usize) -> Score {
    let points: Vec<_> = (0..=3 * n + 1)
        .map(|i| s.at(i as f64 / n as f64, a))
        .collect();
    let da = PI / bins as f64;
    let angles: Vec<_> = (0..bins)
        .map(|k| {
            let angle = (k as f64 + 0.5) * da - PI / 2.;
            (angle.cos(), angle.sin())
        })
        .collect();
    let mut out = Score {
        ratio: 0.,
        radius: f64::INFINITY,
        peak: 0,
        left: 0,
        width: 0.,
    };
    for i in 2 * n..3 * n {
        let p = points[i];
        let d = sub(points[i + 1], p);
        let prev = sub(p, points[i - 1]);
        let tangent = sub(points[i + 1], points[i - 1]);
        let len = norm(tangent);
        out.ratio += norm(d) / s.pitch;
        out.radius = out
            .radius
            .min(norm(prev) * norm(d) * len / (2. * (prev[0] * d[1] - prev[1] * d[0]).abs()));
        // Only the forward semicircle can remove material. Prior discs
        // approximate the swept capsules. Refine finalists independently.
        let mut count = 0;
        let mut left = 0;
        let mut width = 0.;
        for (k, &(c, b)) in angles.iter().enumerate() {
            let q = [
                p[0] + r * (tangent[0] * c - tangent[1] * b) / len,
                p[1] + r * (tangent[1] * c + tangent[0] * b) / len,
            ];
            if points[i - 2 * n..i].iter().rev().any(|&z| {
                let e = sub(q, z);
                dot(e, e) <= r * r
            }) {
                continue;
            }
            count += 1;
            left += usize::from(k >= bins / 2);
            width += r * c * da;
        }
        out.peak = out.peak.max(count);
        out.left = out.left.max(left);
        out.width = out.width.max(width);
    }
    out
}
fn main() {
    let args: Vec<f64> = std::env::args()
        .skip(1)
        .map(|x| x.parse().unwrap())
        .collect();
    let (a, r, w) = (args[0], args[1], args[2]);
    let base = Shape {
        pitch: w,
        front: 1.,
        back: 1.,
        handle: 0.,
        vertical: 0.,
    };
    assert!(a > 0. && a < r && w > 0. && w < r);
    let mut rows = Vec::new();
    for mode in ["circle", "return", "ellipse", "cubic"] {
        for j in (4..=20).rev() {
            let pitch = j as f64 / 20.;
            for f in 5..=10 {
                if (mode == "circle" || mode == "return") && f != 10 {
                    continue;
                }
                for b in 3..=10 {
                    if mode == "circle" && b != 10 {
                        continue;
                    }
                    let cubic = mode == "cubic";
                    for h in if cubic { 2..=6 } else { 0..=0 } {
                        if h > b.min(f) {
                            continue;
                        }
                        for v in if cubic { 3..=8 } else { 0..=0 } {
                            let s = Shape {
                                pitch: w * pitch,
                                front: f as f64 / 10.,
                                back: b as f64 / 10.,
                                handle: h as f64 / 10.,
                                vertical: v as f64 / 10.,
                            };
                            let m = score(s, a, r, 72, 180);
                            if m.radius >= 0.48 && m.left <= 1 {
                                rows.push((mode, s, m));
                            }
                        }
                    }
                }
            }
        }
    }
    rows.sort_by(|a, b| a.2.ratio.total_cmp(&b.2.ratio));
    let reference = score(base, a, r, 384, 720);
    println!("limit,mode,pitch,front,back,handle,vertical,ratio,radius,peak_deg,width");
    for (name, cap) in [
        ("original", reference.width),
        ("guided", r * (1. - args[3].to_radians().cos())),
        ("target", w),
    ] {
        for family in ["circle", "return", "ellipse", "cubic"] {
            for &(mode, s, m) in &rows {
                if mode != family || m.width > cap + 0.12 {
                    continue;
                }
                let t = score(s, a, r, 384, 720);
                if t.radius >= 0.5
                    && t.width <= cap + 1e-8
                    && t.left == 0
                    && t.peak <= reference.peak
                {
                    println!(
                        "{name},{mode},{},{},{},{},{},{:.4},{:.4},{:.2},{:.4}",
                        s.pitch,
                        s.front,
                        s.back,
                        s.handle,
                        s.vertical,
                        t.ratio,
                        t.radius,
                        t.peak as f64 / 4.,
                        t.width
                    );
                    break;
                }
            }
        }
    }
}
