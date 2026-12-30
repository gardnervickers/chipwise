//! Compare pairings and clipped Parallel patches on analytic graph surfaces.
//! No machine, safety or timing qualification. See the accompanying study.
use chipwise_camcore::{
    chart::PlaneChart,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::CancellationToken,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Point2 as P, Point3 as V, Rigid, Unit3,
    plane2d::{Contour2, Region2},
    tolerance::ToleranceBudget,
};
use chipwise_ops_surface::parallel::{CuttingDirection, ParallelFinish};
use chipwise_toolpath::OpId;
use std::{f64::consts::TAU, time::Instant};

const R: f64 = 3.;
const H: f64 = 0.020;
const N: usize = 512;
type Stroke = Vec<V>;
type Pair = (P, P);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Job {
    Straight,
    Bend,
    Rims,
}
impl Job {
    // An independent intended contact coordinate system. The candidates
    // receive sampled rails, with the second rail sampled less densely.
    fn at(self, u: f64, v: f64) -> P {
        let t = TAU * u;
        match self {
            Self::Straight => P::new(48. * u, 6. * v),
            Self::Bend => {
                let w = 6. + 2.5 * (t - 0.6).cos();
                P::new(52. * u, 5. * t.sin() + (v - 0.5) * w)
            }
            Self::Rims => {
                let center = P::new(2.5, -0.5) * (1. - v);
                center + (11. + 6. * v) * P::new(t.cos(), t.sin())
            }
        }
    }

    // A changing slope and sign of normal curvature. Exact graph normal.
    fn surface(self, p: P) -> (V, V) {
        let (z, dx, dy) = match self {
            Self::Straight => (0., 0., 0.),
            _ => {
                let (x, y) = (p.x / 10., p.y / 8.);
                (1.3 * x.sin() + y.cos(), 0.13 * x.cos(), -0.125 * y.sin())
            }
        };
        (p.extend(z), V::new(-dx, -dy, 1.).normalize())
    }

    fn center(self, q: P) -> V {
        let (p, n) = self.surface(q);
        p + R * n
    }

    fn rail(self, side: usize) -> Vec<P> {
        let count = N / (side + 1);
        (0..=count)
            .map(|j| self.at(j as f64 / count as f64, side as f64))
            .collect()
    }

    fn pair(self, closest: bool) -> Vec<Pair> {
        let resample = |rail: Vec<P>| {
            let mut arc = vec![0.];
            for edge in rail.windows(2) {
                arc.push(arc.last().unwrap() + edge[0].distance(edge[1]));
            }
            (0..=N)
                .map(|i| {
                    let d = *arc.last().unwrap() * (i as f64 / N as f64);
                    let j = arc.partition_point(|&v| v < d).clamp(1, rail.len() - 1);
                    rail[j - 1].lerp(rail[j], (d - arc[j - 1]) / (arc[j] - arc[j - 1]))
                })
                .collect::<Vec<_>>()
        };
        let a = resample(self.rail(0));
        let b = resample(self.rail(1));
        let mut pair: Vec<_> = a.into_iter().zip(b).collect();
        if closest {
            // Move both ends toward normal runs, regularized by their
            // initial positions and clamped to open end constraints.
            let original = pair.clone();
            for i in 0..=N {
                if self != Self::Rims && (i == 0 || i == N) {
                    continue;
                }
                let project = |p: P, side: fn(Pair) -> P| {
                    original
                        .windows(2)
                        .map(|s| {
                            let (x, y) = (side(s[0]), side(s[1]));
                            let d = y - x;
                            x + ((p - x).dot(d) / d.length_squared()).clamp(0., 1.) * d
                        })
                        .min_by(|x, y| x.distance_squared(p).total_cmp(&y.distance_squared(p)))
                        .unwrap()
                };
                let (x, y) = pair[i];
                pair[i] = (
                    project(x.midpoint(y), |s| s.0),
                    project(x.midpoint(y), |s| s.1),
                );
            }
        }
        pair
    }

    fn rows(self, pitch: f64, closest: bool, centered: bool, reserve: bool) -> Vec<Stroke> {
        let pair = self.pair(closest);
        let width = pair
            .iter()
            .map(|&(a, b)| self.center(a).distance(self.center(b)))
            .fold(0., f64::max);
        let mut count = (width / pitch).ceil() as usize;
        if reserve {
            // At 20 µm use the same half-height reserve and dual spacing
            // check as the production planner, with exact graph normals.
            let cap = pitch.min(2. * (H / 2. * (2. * R - H / 2.)).sqrt());
            count =
                (pair.iter().map(|&(a, b)| a.distance(b)).fold(0., f64::max) / cap).ceil() as usize;
            loop {
                let mut step = 0_f64;
                for &(a, b) in &pair {
                    let mut prev = (self.surface(a).0, self.center(a));
                    for i in 1..=count * 2 {
                        let p = a.lerp(b, i as f64 / (count * 2) as f64);
                        let next = (self.surface(p).0, self.center(p));
                        step = step
                            .max(2. * next.0.distance(prev.0))
                            .max(2. * next.1.distance(prev.1));
                        prev = next;
                    }
                }
                if step <= cap + 1e-8 {
                    break;
                }
                count = (count as f64 * step / cap).ceil() as usize;
                assert!(count <= 100);
            }
        }
        let offset = if centered { 0.5 } else { 0. };
        (0..count + usize::from(!centered))
            .map(|i| {
                let mut row = pair
                    .iter()
                    .map(|&(a, b)| self.center(a.lerp(b, (i as f64 + offset) / count as f64)))
                    .collect::<Stroke>();
                if i % 2 == 1 {
                    row.reverse()
                }
                row
            })
            .collect()
    }

    fn parallel(self, patches: usize, pitch: f64, edges: bool) -> Vec<Stroke> {
        let chart = PlaneChart::new(Rigid::from_axes(V::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap());
        let mut strokes = vec![];
        // Concede exact section boundaries and free smooth contact offset to
        // Parallel. Overlap the boundaries by one sample on either side.
        for k in 0..patches {
            let lo = (k * N / patches).saturating_sub(1);
            let hi = ((k + 1) * N / patches + 1).min(N);
            let mid = |j: usize| self.at(j as f64 / N as f64, 0.5);
            let chord = mid(hi) - mid(lo);
            let poly = (lo..=hi)
                .map(|i| self.at(i as f64 / N as f64, 0.))
                .chain((lo..=hi).rev().map(|i| self.at(i as f64 / N as f64, 1.)))
                .map(|p| p.extend(0.).to_array())
                .collect::<Vec<_>>();
            let region = Region2::from_contours(
                vec![Contour2::from_bulges(&poly, true, 1e-8).unwrap()],
                1e-8,
            )
            .unwrap();
            let ctx = PatternCtx {
                op: &OpId("patch".into()),
                chart: &chart,
                region: Some(&region),
                cutter: &Cutter::new(CutterShape::Ball { diameter: 2. * R }, 12.).unwrap(),
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: -4.,
                cancellation: &CancellationToken::default(),
            };
            let passes = ParallelFinish {
                angle: chord.y.atan2(chord.x),
                stepover: pitch,
                direction: CuttingDirection::Zigzag,
            }
            .generate(&ctx)
            .unwrap();
            for pass in passes {
                let Pass::Chart { path, .. } = pass else {
                    unreachable!()
                };
                assert_eq!(path.segments.len(), 1);
                let (a, b) = (path.segments[0].from(), path.segments[0].to());
                let n = (a.distance(b) / 0.2).ceil().max(1.) as usize;
                strokes.push(
                    (0..=n)
                        .map(|i| self.center(a.lerp(b, i as f64 / n as f64)))
                        .collect(),
                );
            }
        }
        if edges {
            for i in 0..2 {
                strokes.push(self.rail(i).into_iter().map(|q| self.center(q)).collect());
            }
        }
        strokes
    }
}

// Entry of p + h*n into a swept sphere, including both finite caps.
#[derive(Clone, Copy)]
struct Sweep {
    a: V,
    b: V,
    d: V,
    len: f64,
}
impl Sweep {
    fn hit(&self, p: V, n: V) -> f64 {
        let mut best = f64::INFINITY;
        let q = self.a - p;
        let t = self.d.dot(n);
        let axial = q.dot(self.d);
        let u = q - axial * self.d;
        let k = n - t * self.d;
        let aa = k.length_squared();
        let bb = k.dot(u);
        let disc = bb * bb - aa * (u.length_squared() - R * R);
        if disc >= 0. && aa > 1e-14 {
            let h = (bb - disc.sqrt()) / aa;
            if (0. ..=self.len).contains(&(t * h - axial)) {
                best = h;
            }
        }
        for x in [q, self.b - p] {
            let b = x.dot(n);
            let disc = b * b - x.length_squared() + R * R;
            if disc >= 0. {
                best = best.min(b - disc.sqrt());
            }
        }
        best
    }
}

// Give segmented Parallel an optimistic alternative. Ignore the setup
// between separate operations, allow interleaving and reversing individual
// strokes across patches, charge long gaps as lateral rapids.
fn optimize(strokes: &[Stroke], pitch: f64) -> f64 {
    let mut ends = strokes
        .iter()
        .map(|s| [s[0], *s.last().unwrap()])
        .collect::<Vec<_>>();
    let mut current = ends.remove(0)[1];
    let mut seconds = ENTRY;
    while !ends.is_empty() {
        let mut best = (f64::INFINITY, 0, 0);
        for (i, pair) in ends.iter().enumerate() {
            for (j, &p) in pair.iter().enumerate() {
                let gap = current.distance(p);
                let t = if gap > pitch * 2. + 1e-6 {
                    ENTRY + gap / RAPID
                } else {
                    gap / FEED
                };
                if t < best.0 {
                    best = (t, i, j);
                }
            }
        }
        seconds += best.0;
        current = ends.swap_remove(best.1)[1 - best.2];
    }
    seconds
}
const FEED: f64 = 900. / 60.;
const RAPID: f64 = 4000. / 60.;
const ENTRY: f64 = 3. / 5. + 3. / RAPID;
fn analyze(job: Job, name: &str, pitch: f64, make: impl Fn() -> Vec<Stroke>) {
    let start = Instant::now();
    let strokes = make();
    let mut times = [start.elapsed().as_micros(); 5];
    for t in &mut times[1..] {
        let start = Instant::now();
        let sample = std::hint::black_box(make());
        *t = start.elapsed().as_micros();
        assert_eq!(sample.len(), strokes.len());
    }
    times.sort_unstable();
    let micros = times[2];
    let mut length = 0.;
    let mut link = 0.;
    let mut starts = 1;
    let mut lateral_rapid = 0.;
    let mut turns = 0_f64;
    let mut sweeps = vec![];
    for (i, row) in strokes.iter().enumerate() {
        if i > 0 {
            let gap = strokes[i - 1].last().unwrap().distance(row[0]);
            link += gap;
            if gap > 2. * pitch + 1e-6 {
                starts += 1;
                lateral_rapid += gap;
            }
        }
        let mut prev: Option<V> = None;
        for edge in row.windows(2) {
            let [a, b] = [edge[0], edge[1]];
            let len = a.distance(b);
            if len < 1e-8 {
                continue;
            }
            let d = (b - a) / len;
            if let Some(t) = prev {
                turns = turns.max(t.dot(d).clamp(-1., 1.).acos().to_degrees());
            }
            prev = Some(d);
            length += len;
            sweeps.push(Sweep { a, b, d, len });
        }
    }

    // A conservative XY bin query. The reported window is +/-0.5 mm.
    // A capsule intersecting the normal in the window must be within R+0.5.
    const GRID: usize = 64;
    let bin = |x: f64| ((x + 32.) / 2.).floor().clamp(0., (GRID - 1) as f64) as usize;
    let mut grid = vec![vec![]; GRID * GRID];
    for s in &sweeps {
        let lo = s.a.min(s.b) - V::splat(R + 0.5);
        let hi = s.a.max(s.b) + V::splat(R + 0.5);
        for x in bin(lo.x)..=bin(hi.x) {
            for y in bin(lo.y)..=bin(hi.y) {
                grid[x * GRID + y].push(s);
            }
        }
    }
    let mut max = 0_f64;
    let mut edge = 0_f64;
    let mut min = f64::INFINITY;
    let mut lay = vec![];
    let mut bad = 0;
    let mut gaps = 0;
    for i in 0..=384 {
        let u = i as f64 / 384.;
        for j in 0..=80 {
            let v = j as f64 / 80.;
            let (p, n) = job.surface(job.at(u, v));
            let tangent = (job.surface(job.at(u + 1e-5, v)).0 - job.surface(job.at(u - 1e-5, v)).0)
                .normalize();
            let mut h = f64::INFINITY;
            let mut direction = V::ZERO;
            for s in &grid[bin(p.x) * GRID + bin(p.y)] {
                let candidate = s.hit(p, n);
                if candidate < h {
                    h = candidate;
                    direction = s.d;
                }
            }
            if h > 0.5 {
                gaps += 1;
            }
            min = min.min(h);
            if h > H {
                bad += 1;
            }
            if j == 0 || j == 80 || (job != Job::Rims && (i == 0 || i == 384)) {
                edge = edge.max(h);
            } else {
                max = max.max(h);
            }
            lay.push(direction.dot(tangent).abs().min(1.).acos().to_degrees());
        }
    }
    lay.sort_by(f64::total_cmp);
    let p95 = lay[lay.len() * 95 / 100];
    let seconds =
        (length + link - lateral_rapid) / FEED + lateral_rapid / RAPID + starts as f64 * ENTRY;
    let optimistic = seconds.min(length / FEED + optimize(&strokes, pitch));
    println!(
        "{job:?},{name},{pitch:.3},{},{starts},{length:.2},{link:.2},{seconds:.2},{p95:.3},{turns:.3},{:.3},{:.3},{:.3},{bad},{gaps},{micros},{optimistic:.2}",
        strokes.len(),
        min * 1000.,
        max * 1000.,
        edge * 1000.
    );
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--figure") {
        return figure();
    }
    println!(
        "job,method,pitch,rows,starts,cut,links,seconds,p95_lay_deg,max_turn_deg,min_um,interior_um,edge_um,above20,gaps,generate_us,reordered_s"
    );
    for job in [Job::Straight, Job::Bend, Job::Rims] {
        for pitch in [0.60, 0.50, 0.40] {
            if std::env::args().nth(1).as_deref() == Some("centered") {
                analyze(job, "centered", pitch, || {
                    job.rows(pitch, false, true, false)
                });
                continue;
            }
            for (name, closest) in [("length", false), ("closest", true)] {
                analyze(job, name, pitch, || job.rows(pitch, closest, false, false));
            }
            analyze(job, "centered", pitch, || {
                job.rows(pitch, false, true, false)
            });
            if pitch == 0.6 {
                analyze(job, "guided20", pitch, || {
                    job.rows(pitch, false, true, true)
                });
                analyze(job, "nearest20", pitch, || {
                    job.rows(pitch, true, true, true)
                });
            }
            let patches: &[usize] = match job {
                Job::Straight => &[1],
                Job::Bend => &[1, 4, 8, 16, 32],
                Job::Rims => &[4, 8, 16, 32, 64],
            };
            for &n in patches {
                for edges in [false, true] {
                    analyze(
                        job,
                        &format!("parallel{n}{}", if edges { "+rails" } else { "" }),
                        pitch,
                        || job.parallel(n, pitch, edges),
                    );
                }
            }
        }
    }
}

// A projection of exactly the polylines scored above. An endpoint does
// not imply a lift. Omit transfers, which the study only models.
fn figure() {
    println!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1320 980" width="1320" height="980">
<title>Stroke continuity on two analytic surfaces</title>
<rect width="1320" height="980" fill="white"/>
<style>text{{font-family:system-ui,sans-serif;fill:#162c36}}.sub{{font-size:17px;fill:#435c68}}.row{{font-size:21px;font-weight:600}}</style>
<text x="48" y="55" font-size="36" font-weight="650">Finishing along a changing strip</text>
<text x="49" y="87" class="sub">Ball centers seen along the spindle axis. Orange points mark stroke starts. Transfers are hidden.</text>
<path d="M48 118H1272M660 142V908M48 433H1272M48 920H1272" stroke="rgb(198,210,214)"/>"#
    );
    for (job, patches, pitch, caption, cy, scale) in [
        (Job::Bend, 32, 0.4, "Changing width", 314., 10.5),
        (Job::Rims, 64, 0.5, "Eccentric rims", 706., 10.7),
    ] {
        let dx = if job == Job::Bend { 26. } else { 0. };
        for guided in [false, true] {
            let (x, name, descriptor, color, rows) = if guided {
                (
                    980.,
                    "Guided",
                    String::from("20 µm target"),
                    "#00705e",
                    job.rows(0.6, false, true, true),
                )
            } else {
                (
                    339.,
                    "Parallel",
                    format!("{patches} patches + both rails, {pitch:.2} mm"),
                    "#234f8d",
                    job.parallel(patches, pitch, true),
                )
            };
            let title_y = if job == Job::Bend { 162 } else { 467 };
            println!(
                r#"<text x="{x}" y="{title_y}" text-anchor="middle" class="row">{caption} · {name}</text>
<text x="{x}" y="{}" text-anchor="middle" class="sub">{descriptor} · {} strokes</text>"#,
                title_y + 27,
                rows.len()
            );
            let screen = |p: V| (x + (p.x - dx) * scale, cy - p.y * scale);
            print!(
                r#"<path fill="none" stroke="{color}" stroke-width="1.2" stroke-linejoin="round" d=""#
            );
            for row in &rows {
                print!("M");
                for &p in row {
                    let (x, y) = screen(p);
                    print!("{x:.2},{y:.2} ");
                }
            }
            println!(r#""/><g fill="rgb(205,79,17)" opacity="0.8">"#);
            for row in &rows {
                let (x, y) = screen(row[0]);
                println!(r#"<circle cx="{x:.2}" cy="{y:.2}" r="1.55"/>"#);
            }
            println!("</g>");
        }
    }
    println!(
        r#"<text x="48" y="956" class="sub">Analytic comparison · 6 mm ball · zero allowance · equal scale within each pair</text></svg>"#
    );
}
