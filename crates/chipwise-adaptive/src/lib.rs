//! Guided-front adaptive clearing of one level. See `DESIGN.md`.

mod bitmap;
mod continuous;
mod corner;
mod field;
mod guide;
mod link;

use bitmap::Bitmap;
pub use continuous::{TransitCost, continuous_width, plan_continuous};
pub use field::P;
use field::{Domain, Field, distance};
use guide::Guide;

/// Coarse cells are this many fine cells wide.
const COARSE: usize = 4;
/// Stay-down links keep at least this many coarse cells clear of the
/// material, and guides stand one cell further off.
const LINK_CLEAR_CELLS: f64 = 1.5;
/// Guide nodes keep this many coarse cells inside the domain.
const GUIDE_MARGIN_CELLS: f32 = 0.75;
/// Tool centres keep this far (mm) inside the domain.
const WALL_MARGIN: f64 = 0.01;
/// Step along a pass, mm.
const STEP: f64 = 0.25;
/// Longest chord, mm, on which a pass may have cut a corner of the domain
/// short, and the least depth of the cut that is worth restoring.
const CORNER_CHORD: f64 = 1.0;
const CORNER_DEPTH: f64 = 0.02;
/// Guide resampling, mm.
const GUIDE_SPACING: f64 = 0.5;
/// How fast a pass may roll in to, and out of, the material.
const ROLL_IN: f64 = 2.0;
const ROLL_OUT: f64 = 1.0;
/// Engagement may exceed the target by this factor before the pass backs off.
const OVER: f64 = 1.25;
/// A pass must remove this much (mm^2) over this engaged length (mm).
const MIN_PASS_AREA: f64 = 0.15;
const MIN_PASS_LENGTH: f64 = 1.0;
/// A hop shorter than this (mm) is folded into the pass it leads to. A
/// pass's roll-in and roll-out make its own move longer than this.
const SHORT_MOVE: f64 = 3.0;
/// The most (mm^2) a spiral's closing run takes; more is a pass of its own.
const MAX_CLOSE_AREA: f64 = 1.0;
/// Work limit for generating adaptive passes on a level.
pub const MAX_PASSES: usize = 20_000;
/// The planning window reaches this far past the material: tool radii
/// plus millimetres.
const WINDOW_RADII: f64 = 4.0;
const WINDOW_MM: f64 = 8.0;
/// Within this clearance (mm) of the domain boundary a cut is following a
/// wall, and its chords stay within `WALL_TOLERANCE` (mm) of the marched
/// path. That tolerance must stay under `WALL_MARGIN`.
const WALL_BAND: f64 = 0.25;
const WALL_TOLERANCE: f64 = 0.004;
/// Output chords stay this close (mm) to the marched path.
const CUT_TOLERANCE: f64 = 0.02;
/// Link chords stay this close (mm) to the relaxed route. It is well
/// inside the room a route keeps from stock and walls.
const LINK_TOLERANCE: f64 = 0.2;
/// The most of a route's standoff from the stock its chords may use.
const LINK_ROOM_SHARE: f64 = 0.4;
/// The share of a route's standoff a link's chords keep from the stock.
/// The verifier replays links against its own stock model, which differs
/// from the planner's by a few hundredths, so a chord one fine cell off the
/// stock counts there as a collision.
const LINK_MARGIN_SHARE: f64 = 0.5;
/// Chord tolerance (mm) for a route too tight for coarse chords.
const FINE_LINK_TOLERANCE: f64 = 0.02;
/// Length (mm) over which a pass rolls in from, and out to, its guide.
const ROLL_LENGTH: f64 = 2.0;
/// Smallest round entry orbit, in tool radii.
const MIN_ORBIT: f64 = 0.25;

/// A round entry orbit of 72 chords that ends exactly where it starts. The
/// sine of a whole turn is not quite zero, so a last point worked out from
/// the angle misses the first by a rounding error whenever the centre is
/// near an axis, and the orbit would not be a closed loop.
fn round_orbit(centre: P, orbit: f64) -> Vec<P> {
    let mut points: Vec<P> = (0..72)
        .map(|k| {
            let a = f64::from(k) / 72.0 * std::f64::consts::TAU;
            [
                centre[0] + orbit * chipwise_trig::cos(a),
                centre[1] + orbit * chipwise_trig::sin(a),
            ]
        })
        .collect();
    points.push(points[0]);
    points
}
/// Places tried for a racetrack entry in a pocket whose widest point has
/// no room for one.
const SLOT_ENTRY_TRIES: usize = 64;
/// A strip is cut with trochoids when its free width along its length
/// stays within this share of its widest.
const TROCHOID_TAPER: f64 = 0.8;
/// Least stock (mm2) under a strip that is worth a trochoid.
const MIN_TROCHOID_AREA: f64 = 2.0;
/// Smallest half-width of a racetrack entry, mm.
const MIN_SLOT_HALF: f64 = 0.1;
/// How far a racetrack entry runs each way from its centre, in tool radii.
const SLOT_REACH: f64 = 2.0;
/// A spiral runs on past its last lap for at least this much material, mm^2.
/// It costs no link, so the bar is lower than for a pass.
const MIN_CLOSE_AREA: f64 = 0.05;
/// Link resampling, mm.
const LINK_SPACING: f64 = 0.5;
/// Material the tool can cut less than this many coarse cells into is out of
/// reach.
const REACH_CELLS: f64 = 1.0;

#[derive(Clone, PartialEq)]
pub struct Input {
    pub radius: f64,
    /// Target radial width of cut.
    pub width_of_cut: f64,
    /// Legal tool centres: even-odd rings.
    pub domain: Vec<Vec<P>>,
    /// Removable material: even-odd rings.
    pub material: Vec<Vec<P>>,
    /// Fine cell size; `None` picks `radius / 128`.
    pub cell: Option<f64>,
    /// Optional minimum free width for guide generation. With no override,
    /// Wavefront uses `max(0.5 * radius, 3 mm)`. Continuous allows a
    /// cutting front to advance into any legal strip and separately
    /// groups independent entries by the minimum orbit diameter.
    pub min_clearing_width: Option<f64>,
    /// Clearance (mm) stay-down link routes keep from the domain boundary;
    /// `None` picks three quarters of a coarse cell. Raise it to what the
    /// caller's own check demands of travel beside a wall.
    pub link_clearance: Option<f64>,
    /// Free width (mm) below which a straight strip of the domain is cut
    /// with trochoidal loops instead of the ordinary passes, down to the
    /// narrowest strip the tool can orbit in. `None` cuts no trochoids:
    /// strips under `min_clearing_width` are then left.
    pub trochoid_width: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cut,
    /// Stay-down travel through cleared space.
    Link,
    /// Travel that must lift clear of the stock.
    Lift,
    Helix,
}

#[derive(Clone)]
pub struct Motion {
    /// If present, the corner revisits in `points` rely on the complete
    /// motion. Retry this original cut before attempting a partial pass.
    pub plain: Option<Vec<P>>,
    pub kind: Kind,
    pub points: Vec<P>,
}

#[derive(Clone, Default)]
pub struct Output {
    pub motions: Vec<Motion>,
    pub target_area: f64,
    pub left_area: f64,
    pub passes: usize,
    pub rejected_passes: usize,
    /// Width of cut over target at each engaged step.
    pub load: Vec<f32>,
    /// Material cells a stay-down link would have touched (it was lifted).
    pub lifted_for_contact: usize,
    pub cell: f64,
}

struct Sample {
    g: P,
    n: P,
    /// Path length from the previous sample, at full depth.
    step: f64,
}

struct Marched {
    points: Vec<P>,
    lambdas: Vec<f64>,
    removed: Vec<f64>,
    advance: Vec<f64>,
}

struct Planner {
    r: f64,
    w: f64,
    /// How far (mm) guides stand off the material.
    standoff: f64,
    /// How far (mm) link routes keep inside the domain.
    wall_clearance: f64,
    c: f64,
    cg: f64,
    origin: P,
    material: Bitmap,
    domain: Domain,
    blocked: Vec<bool>,
    components: Vec<u32>,
    cw: usize,
    ch: usize,
    helix_discs: Vec<(P, f64)>,
    /// Exact opening discs by containing cell, with centre and radius in mm.
    compact: Vec<(usize, P, f64)>,
    /// Where the latest entry's discs start in `helix_discs`.
    entry_from: usize,
    scratch: link::Scratch,
    /// Roll-out of the last closed pass, held until the next pass is known.
    rollout: Option<Vec<P>>,
    out: Output,
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn dist(a: P, b: P) -> f64 {
    chipwise_trig::hypot(a[0] - b[0], a[1] - b[1])
}

fn unit(v: P) -> P {
    let l = chipwise_trig::hypot(v[0], v[1]);
    if l > 0.0 {
        [v[0] / l, v[1] / l]
    } else {
        [0.0, 0.0]
    }
}

/// Drops points that lie within `tolerance` of the line through their kept
/// neighbours (Ramer, Douglas and Peucker).
fn simplify(points: &[P], tolerance: f64) -> Vec<P> {
    simplify_by(points, |_| tolerance)
}

/// As [`simplify`], with a tolerance for each point. A stretch is replaced
/// by its chord only when every point of it is within its own tolerance.
fn simplify_by(points: &[P], tolerance: impl Fn(usize) -> f64) -> Vec<P> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (points[a], points[b]);
        let e = sub(pb, pa);
        let len2 = e[0] * e[0] + e[1] * e[1];
        // The point farthest out, measured in its own tolerance.
        let mut worst = (0.0f64, a);
        for (k, p) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = sub(*p, pa);
            let t = if len2 > 0.0 {
                ((d[0] * e[0] + d[1] * e[1]) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let off = chipwise_trig::hypot(d[0] - t * e[0], d[1] - t * e[1]) / tolerance(k);
            if off > worst.0 {
                worst = (off, k);
            }
        }
        if worst.0 > 1.0 {
            keep[worst.1] = true;
            stack.push((a, worst.1));
            stack.push((worst.1, b));
        }
    }
    points
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(p, _)| *p)
        .collect()
}

/// The smallest radius of a round tool-centre region a tool of `radius`
/// enters by a round helix, with the caller's `link_clearance` and the
/// default cell: the smallest orbit inside the wall inset, plus one coarse
/// cell for the grid the clearance is measured on. A narrower round region
/// has no entry and is left.
pub fn min_helix_room(radius: f64, link_clearance: f64) -> f64 {
    let cg = radius / 128.0 * COARSE as f64;
    MIN_ORBIT * radius + link_clearance.max(WALL_MARGIN + cg) + cg
}

/// Free width for the tool centre below which Adaptive Wavefront leaves a
/// pocket and reports it: cross passes in a narrower strip would all be
/// short moves. Shared by the planner and by the automatic job, which
/// sizes a follow-up tool to it. Never under 3 mm for a tool of 8 mm and
/// up; a smaller tool takes strips down to three quarters of its radius,
/// such as the crescent a round bar leaves beside a small part.
pub fn min_clearing_width(radius: f64) -> f64 {
    (0.5 * radius).max((0.75 * radius).min(3.0))
}

/// The free width a straight strip of tool-centre domain needs for a tool
/// of `radius` to enter it at `min_clearing_width`, with the default cell,
/// wherever the strip falls on the grid: the width is measured at coarse
/// nodes, and the one nearest the middle can stand half a cell off it.
/// Two cells leave that node half a cell over the minimum, not on it.
pub fn min_strip_room(radius: f64, min_clearing_width: f64) -> f64 {
    min_clearing_width + 2.0 * radius / 128.0 * COARSE as f64
}

struct Window {
    origin: P,
    cw: usize,
    ch: usize,
    c: f64,
    cg: f64,
}

fn bounds(rings: &[Vec<P>]) -> (P, P) {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in rings.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

fn window(input: &Input) -> Option<Window> {
    let r = input.radius;
    let c = input.cell.unwrap_or(r / 128.0);
    let cg = c * COARSE as f64;
    let pad = 2.0 * cg;
    let (mut lo, mut hi) = bounds(&input.material);
    if !lo[0].is_finite() {
        return None;
    }
    // Work in a window round the material, not across the whole domain: a
    // small pocket on a large part costs what the pocket costs. The margin
    // leaves room for the tool, its links and its entries beside the stock.
    let (domain_lo, domain_hi) = bounds(&input.domain);
    let margin = WINDOW_RADII * r + WINDOW_MM;
    for k in 0..2 {
        lo[k] = (lo[k] - margin).max(lo[k].min(domain_lo[k]));
        hi[k] = (hi[k] + margin).min(hi[k].max(domain_hi[k]));
    }
    let origin = [lo[0] - pad, lo[1] - pad];
    let width = ((hi[0] - lo[0] + 2.0 * pad) / cg).ceil() as usize;
    let height = ((hi[1] - lo[1] + 2.0 * pad) / cg).ceil() as usize;
    Some(Window {
        origin,
        cw: width.saturating_add(1),
        ch: height.saturating_add(1),
        c,
        cg,
    })
}

/// Construct the chart, material and legal centre field shared by the
/// level generators. Each invocation owns its working set.
fn prepare(input: &Input, window: Window, min_width: f64) -> Planner {
    let Window {
        origin,
        cw,
        ch,
        c,
        cg,
    } = window;
    let r = input.radius;
    let scale = |rings: &[Vec<P>], cell: f64| -> Vec<Vec<P>> {
        rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|p| [(p[0] - origin[0]) / cell, (p[1] - origin[1]) / cell])
                    .collect()
            })
            .collect()
    };
    let mut material = Bitmap::new(cw * COARSE, ch * COARSE);
    material.fill_even_odd(&scale(&input.material, c));
    let domain = Domain::new(cw, ch, &scale(&input.domain, cg), 0.5 * min_width / cg);
    let mut planner = Planner {
        r,
        w: input.width_of_cut,
        standoff: (LINK_CLEAR_CELLS + 1.0) * cg,
        wall_clearance: input.link_clearance.unwrap_or(0.0),
        c,
        cg,
        origin,
        material,
        domain,
        blocked: vec![false; cw * ch],
        components: Vec::new(),
        cw,
        ch,
        helix_discs: Vec::new(),
        compact: Vec::new(),
        entry_from: 0,
        scratch: link::Scratch::default(),
        rollout: None,
        out: Output {
            cell: c,
            ..Output::default()
        },
    };
    planner.out.target_area = planner.material.count() as f64 * c * c;
    // Correct subcell openings even when slot loops are turned off.
    let inset = planner.wall_clearance.max(WALL_MARGIN + cg);
    let minimum = (0.5 * min_width).max(inset + MIN_ORBIT * r);
    let limit = (0.5 * input.trochoid_width.unwrap_or(0.)).max(minimum + cg);
    for ring in &input.domain {
        let (lo, hi) = bounds(std::slice::from_ref(ring));
        planner.open_compact(ring, lo, hi, minimum, limit);
    }
    planner
}

pub fn plan(input: &Input) -> Output {
    let Some(window) = window(input) else {
        return Output::default();
    };
    let min_width = input
        .min_clearing_width
        .unwrap_or((0.5 * input.radius).max(3.0));
    let mut planner = prepare(input, window, min_width);
    let (r, c) = (planner.r, planner.c);
    let mut whole = planner.material.clone();
    if let Some(width) = input.trochoid_width {
        planner.trochoids(width, min_width, &input.material);
    }
    planner.drop_unreachable();
    planner.label_components();
    planner.run();
    // Account against the whole target, including what was set aside as out
    // of reach, by replaying the cuts.
    let rc = r / c;
    for motion in &planner.out.motions {
        if motion.kind == Kind::Cut {
            for p in &motion.points {
                let f = planner.fine(*p);
                whole.disc_clear(f[0], f[1], rc);
            }
        }
    }
    for (centre, reach) in &planner.helix_discs {
        let f = planner.fine(*centre);
        whole.disc_clear(f[0], f[1], reach / c);
    }
    let mut motions = std::mem::take(&mut planner.out.motions);
    for motion in &mut motions {
        // Links are reduced where they are made and checked.
        if motion.kind != Kind::Cut {
            continue;
        }
        // Beside a wall the chords follow the marched path closely, so the
        // skin left on it is even and the margin from it can be small.
        let near_wall: Vec<bool> = motion
            .points
            .iter()
            .map(|p| planner.domain.clearance(planner.coarse(*p)) * planner.cg < WALL_BAND)
            .collect();
        motion.points = simplify_by(&motion.points, |k| {
            if near_wall[k] {
                WALL_TOLERANCE
            } else {
                CUT_TOLERANCE
            }
        });
        planner.square_corners(&mut motion.points, &mut whole);
    }
    for motion in motions.iter_mut().filter(|m| m.kind == Kind::Cut) {
        motion.plain = planner.revisit_corners(&mut motion.points, &mut whole);
    }
    planner.out.left_area = whole.count() as f64 * c * c;
    planner.out.motions = motions;
    planner.out
}

/// The closed pass just cut, kept so the spiral can be closed off.
struct Lap {
    samples: Vec<Sample>,
    lambda: f64,
    at: P,
}

impl Planner {
    fn fine(&self, p: P) -> P {
        [
            (p[0] - self.origin[0]) / self.c,
            (p[1] - self.origin[1]) / self.c,
        ]
    }

    fn coarse(&self, p: P) -> P {
        [
            (p[0] - self.origin[0]) / self.cg,
            (p[1] - self.origin[1]) / self.cg,
        ]
    }

    fn world(&self, p: P) -> P {
        [
            p[0] * self.cg + self.origin[0],
            p[1] * self.cg + self.origin[1],
        ]
    }

    fn guide_valid(&self, i: usize, j: usize) -> bool {
        self.domain.field.at(i, j) >= GUIDE_MARGIN_CELLS && self.domain.open_at(i, j)
    }

    fn distance_to_domain(&self) -> Field {
        let legal = WALL_MARGIN / self.cg;
        distance(self.cw, self.ch, |i, j| {
            f64::from(self.domain.field.at(i, j)) >= legal
        })
    }

    /// Sets aside material no legal tool centre can cut at least
    /// `REACH_CELLS` coarse cells into. A rasterised wall leaves such skins,
    /// and they would otherwise read as fronts along every wall.
    fn drop_unreachable(&mut self) {
        let (w, h) = (self.cw, self.ch);
        let to_domain = self.distance_to_domain();
        let limit = (self.r / self.cg - REACH_CELLS) as f32;
        for j in 0..h {
            for i in 0..w {
                if to_domain.at(i, j) > limit {
                    for k in 0..COARSE {
                        self.material.clear_span(
                            (j * COARSE + k) as i64,
                            (i * COARSE) as i64,
                            (i * COARSE + COARSE - 1) as i64,
                        );
                    }
                }
            }
        }
    }

    /// Connected components of the nodes guides may use.
    fn label_components(&mut self) {
        let (w, h) = (self.cw, self.ch);
        self.components = vec![0; w * h];
        let mut next = 0u32;
        let mut stack = Vec::new();
        for start in 0..w * h {
            if self.components[start] != 0 || !self.guide_valid(start % w, start / w) {
                continue;
            }
            next += 1;
            self.components[start] = next;
            stack.push(start);
            while let Some(n) = stack.pop() {
                let (i, j) = (n % w, n / w);
                let mut visit = |i: usize, j: usize, this: &mut Self| {
                    let m = j * w + i;
                    if this.components[m] == 0 && this.guide_valid(i, j) {
                        this.components[m] = next;
                        stack.push(m);
                    }
                };
                if i > 0 {
                    visit(i - 1, j, self);
                }
                if i + 1 < w {
                    visit(i + 1, j, self);
                }
                if j > 0 {
                    visit(i, j - 1, self);
                }
                if j + 1 < h {
                    visit(i, j + 1, self);
                }
            }
        }
    }

    /// Brings `dm`, the distance in coarse cells from each node to the nearest
    /// coarse cell holding material (capped at `cap`), up to date inside
    /// `dirty`. Returns whether any material is left.
    fn refresh(
        &self,
        dm: &mut Field,
        front: &mut guide::Front,
        dirty: &mut Option<[usize; 4]>,
        cap: f32,
        visible: impl Fn(usize, usize) -> bool,
    ) -> bool {
        if self.material.count() == 0 {
            return false;
        }
        let (w, h) = (self.cw, self.ch);
        let Some([i0, i1, j0, j1]) = dirty.take() else {
            return true;
        };
        // Values up to `cap` inside the window depend only on material
        // within `cap` of it.
        let pad = cap.ceil() as usize + 1;
        let (a0, a1) = (i0.saturating_sub(pad), (i1 + pad).min(w - 1));
        let (b0, b1) = (j0.saturating_sub(pad), (j1 + pad).min(h - 1));
        let (c0, c1) = (a0.saturating_sub(pad), (a1 + pad).min(w - 1));
        let (d0, d1) = (b0.saturating_sub(pad), (b1 + pad).min(h - 1));
        let local = distance(c1 - c0 + 1, d1 - d0 + 1, |i, j| {
            visible(i + c0, j + d0) && self.material.block_any(i + c0, j + d0, COARSE)
        });
        for j in b0..=b1 {
            for i in a0..=a1 {
                dm.values[j * w + i] = local.at(i - c0, j - d0).min(cap);
            }
        }
        front.update(dm, [a0, a1, b0, b1]);
        true
    }

    /// Marks the coarse cells within the tool radius of `points` as changed.
    fn touch(&self, dirty: &mut Option<[usize; 4]>, points: &[P], reach: f64) {
        for p in points {
            let c = self.coarse(*p);
            let r = reach / self.cg + 1.0;
            let i0 = (c[0] - r).floor().max(0.0) as usize;
            let i1 = ((c[0] + r).ceil().max(0.0) as usize).min(self.cw - 1);
            let j0 = (c[1] - r).floor().max(0.0) as usize;
            let j1 = ((c[1] + r).ceil().max(0.0) as usize).min(self.ch - 1);
            *dirty = Some(match *dirty {
                None => [i0, i1, j0, j1],
                Some(d) => [d[0].min(i0), d[1].max(i1), d[2].min(j0), d[3].max(j1)],
            });
        }
    }

    fn run(&mut self) {
        let standoff = self.standoff;
        // Node distances are roots of integers; an off-lattice level keeps the
        // contour from passing exactly through nodes.
        let level = ((self.r + self.standoff) / self.cg + 0.5) as f32 + 0.013_7;
        let free_level = ((self.r + self.standoff) / self.cg - 0.5) as f32;
        let mut pos: Option<P> = None;
        let mut dm = Field {
            width: self.cw,
            height: self.ch,
            values: vec![0.0; self.cw * self.ch],
        };
        let mut front = guide::Front::new(self.cw, self.ch, level);
        let mut dirty = Some([0, self.cw - 1, 0, self.ch - 1]);
        let mut last_lap: Option<Lap> = None;
        let mut clock = [std::time::Duration::ZERO; 5];
        let mut lap = std::time::Instant::now();
        let mut tick = |slot: usize, lap: &mut std::time::Instant| {
            clock[slot] += lap.elapsed();
            *lap = std::time::Instant::now();
        };
        for _ in 0..MAX_PASSES {
            tick(4, &mut lap);
            if !self.refresh(&mut dm, &mut front, &mut dirty, level + 3.0, |_, _| true) {
                break;
            }
            let dm = &dm;
            tick(0, &mut lap);
            let guides: Vec<Guide> = guide::contours(dm, &front, |i, j| {
                self.guide_valid(i, j) && !self.blocked[j * self.cw + i]
            })
            .into_iter()
            .filter(|g| guide::length(&g.points, g.closed) * self.cg >= 1.0)
            .map(|g| guide::smooth(&g, GUIDE_SPACING / self.cg))
            .collect();
            if guides.is_empty() {
                if let Some(at) = self.close_lap(&mut last_lap, &mut dirty) {
                    pos = Some(at);
                    continue;
                }
                pos = self.flush_rollout().or(pos);
                match self.helix(dm, free_level, pos) {
                    Some(at) => {
                        let discs = self.helix_discs[self.entry_from..].to_vec();
                        let centres: Vec<P> = discs.iter().map(|d| d.0).collect();
                        self.touch(&mut dirty, &centres, discs[0].1);
                        pos = Some(at);
                        continue;
                    }
                    None => break,
                }
            }
            // Pick the guide: carry on round a closed front, else the nearest
            // start. Round a part with several bays this circulates, so the
            // link is the short hop to the next bay, not a return along the
            // pass just cut.
            let mut best: Option<(f64, usize, usize, bool)> = None;
            for (n, g) in guides.iter().enumerate() {
                let (cost, start, carry) = match pos {
                    None => (-guide::length(&g.points, g.closed), 0, false),
                    Some(at) => {
                        let at = self.coarse(at);
                        if g.closed {
                            let (start, d) = g
                                .points
                                .iter()
                                .enumerate()
                                .map(|(k, p)| (k, dist(*p, at) * self.cg))
                                .min_by(|a, b| a.1.total_cmp(&b.1))
                                .expect("a guide has points");
                            let carry = d <= self.w + standoff + 2.0 * self.cg;
                            (if carry { -1.0 } else { d }, start, carry)
                        } else {
                            (dist(g.points[0], at) * self.cg, 0, false)
                        }
                    }
                };
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, n, start, carry));
                }
            }
            tick(1, &mut lap);
            let (cost, n, start, carry) = best.expect("guides are not empty");
            if !carry && let Some(at) = self.close_lap(&mut last_lap, &mut dirty) {
                pos = Some(at);
                continue;
            }
            last_lap = None;
            let chosen = &guides[n];
            if std::env::var_os("ADAPTIVE_DEBUG").is_some() {
                let s = self.world(chosen.points[start]);
                let e = self.world(*chosen.points.last().expect("points"));
                let ec = chosen.points.last().expect("points");
                let (ei, ej) = (ec[0] as usize, ec[1] as usize);
                eprintln!(
                    "  end=({:.2},{:.2}) valid={} open={} clr={:.2} blocked={} dm={:.2} level={level:.2}",
                    e[0],
                    e[1],
                    self.guide_valid(ei, ej),
                    self.domain.open_at(ei, ej),
                    self.domain.field.at(ei, ej),
                    self.blocked[ej * self.cw + ei],
                    dm.at(ei, ej),
                );
                eprintln!(
                    "pass guides={} closed={} carry={carry} cost={cost:.2} len={:.1} start=({:.1},{:.1}) pos={pos:?}",
                    guides.len(),
                    chosen.closed,
                    guide::length(&chosen.points, chosen.closed) * self.cg,
                    s[0],
                    s[1],
                );
            }
            let samples = self.samples(chosen, start);
            let lambda0 = match (carry, pos) {
                (true, Some(at)) => {
                    let s = &samples[0];
                    let d = sub(at, s.g);
                    (d[0] * s.n[0] + d[1] * s.n[1]).max(0.0)
                }
                _ => 0.0,
            };
            let keep = self.material.clone();
            let marched = self.march(&samples, lambda0, if carry { pos } else { None });
            tick(2, &mut lap);
            let eps = (2.0 * self.c * self.c).max(0.03 * self.w * STEP);
            let engaged: Vec<bool> = marched.removed.iter().map(|a| *a > eps).collect();
            let area: f64 = marched.removed.iter().sum();
            let cut_length: f64 = marched
                .advance
                .iter()
                .zip(&engaged)
                .filter(|(_, e)| **e)
                .map(|(d, _)| *d)
                .sum();
            if area < MIN_PASS_AREA || cut_length < MIN_PASS_LENGTH {
                self.material = keep;
                self.out.rejected_passes += 1;
                if std::env::var_os("ADAPTIVE_DEBUG").is_some() {
                    eprintln!(
                        "  rejected area={area:.2} cut_length={cut_length:.2} samples={}",
                        samples.len()
                    );
                }
                for p in &chosen.points {
                    let (i, j) = ((p[0] - 0.5).round() as i64, (p[1] - 0.5).round() as i64);
                    for dj in -1..=1 {
                        for di in -1..=1 {
                            let (i, j) = (i + di, j + dj);
                            if i >= 0 && j >= 0 && (i as usize) < self.cw && (j as usize) < self.ch
                            {
                                self.blocked[j as usize * self.cw + i as usize] = true;
                            }
                        }
                    }
                }
                continue;
            }
            self.out.passes += 1;
            self.touch(&mut dirty, &marched.points, self.r);
            pos = self.emit(
                &samples,
                chosen.closed,
                &marched,
                &engaged,
                pos,
                carry,
                dm,
                free_level,
                &keep,
            );
            if self.rollout.is_some() && engaged.last() == Some(&true) {
                last_lap = Some(Lap {
                    lambda: *marched.lambdas.last().expect("a marched pass"),
                    at: *marched.points.last().expect("a marched pass"),
                    samples,
                });
            }
            tick(3, &mut lap);
        }
        self.flush_rollout();
        if std::env::var_os("ADAPTIVE_DEBUG").is_some() {
            eprintln!(
                "time ms: distance {:.0} guides {:.0} march {:.0} emit+links {:.0} other {:.0}",
                clock[0].as_secs_f64() * 1e3,
                clock[1].as_secs_f64() * 1e3,
                clock[2].as_secs_f64() * 1e3,
                clock[3].as_secs_f64() * 1e3,
                clock[4].as_secs_f64() * 1e3,
            );
        }
    }

    /// Where a spiral stops, its last lap leaves the wedge its own start
    /// ramped over. Runs on round the same guide until that is cut, so the
    /// spiral ends on an even skin. Returns where the tool ends up.
    fn close_lap(&mut self, last: &mut Option<Lap>, dirty: &mut Option<[usize; 4]>) -> Option<P> {
        let lap = last.take()?;
        self.rollout.as_ref()?;
        let keep = self.material.clone();
        let trial = self.march(&lap.samples, lap.lambda, Some(lap.at));
        self.material = keep.clone();
        let eps = (2.0 * self.c * self.c).max(0.03 * self.w * STEP);
        // The engaged stretch from the start, across short gaps of air.
        let (mut end, mut air, mut area) = (None, 0.0, 0.0);
        for k in 1..trial.removed.len() {
            if trial.removed[k] > eps {
                end = Some(k);
                air = 0.0;
                area += trial.removed[k];
            } else {
                air += trial.advance[k];
                if air > self.r {
                    break;
                }
            }
        }
        // More than a wedge is a pass in its own right and is planned as one.
        let end = end.filter(|_| (MIN_CLOSE_AREA..MAX_CLOSE_AREA).contains(&area))?;
        let marched = self.march(&lap.samples[..=end], lap.lambda, Some(lap.at));
        if marched.points != trial.points[..=end] {
            self.material = keep;
            return None;
        }
        self.out.passes += 1;
        self.touch(dirty, &marched.points, self.r);
        let roll = (ROLL_LENGTH / STEP) as usize;
        let count = lap.samples.len();
        let tail: Vec<P> = (1..=roll)
            .map(|j| {
                let i = (end + j) % (count - 1);
                let depth = marched.lambdas[end] * (1.0 - j as f64 / roll as f64);
                let s = &lap.samples[i];
                let depth = depth.min(trial.lambdas[i]);
                [s.g[0] + depth * s.n[0], s.g[1] + depth * s.n[1]]
            })
            .collect();
        let at = marched.points[end];
        if let Some(Motion {
            plain: _,
            kind: Kind::Cut,
            points,
        }) = self.out.motions.last_mut()
        {
            points.extend_from_slice(&marched.points[1..]);
        }
        self.rollout = Some(tail);
        Some(at)
    }

    /// Pass samples along a guide, from `start` (closed guides go once round).
    fn samples(&self, guide: &Guide, start: usize) -> Vec<Sample> {
        self.stations(guide, start, STEP, false)
    }

    fn stations(&self, guide: &Guide, start: usize, step: f64, include_knots: bool) -> Vec<Sample> {
        let n = guide.points.len();
        let mut points: Vec<P> = (0..n)
            .map(|k| self.world(guide.points[(start + k) % n]))
            .collect();
        if guide.closed {
            points.push(points[0]);
        }
        let segments = points.len() - 1;
        let right = |k: usize| {
            let t = unit(sub(points[k + 1], points[k]));
            [t[1], -t[0]]
        };
        let vertex_normal = |k: usize| -> P {
            let before = if k > 0 {
                Some(right(k - 1))
            } else if guide.closed {
                Some(right(segments - 1))
            } else {
                None
            };
            let after = if k < segments {
                Some(right(k))
            } else if guide.closed {
                Some(right(0))
            } else {
                None
            };
            match (before, after) {
                (Some(a), Some(b)) => unit([a[0] + b[0], a[1] + b[1]]),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => [0.0, 0.0],
            }
        };
        let reach = self.standoff + 2.0 * self.w;
        let mut out = Vec::new();
        for k in 0..segments {
            let (a, b) = (points[k], points[k + 1]);
            let (na, nb) = (vertex_normal(k), vertex_normal(k + 1));
            let turn = chipwise_trig::acos((na[0] * nb[0] + na[1] * nb[1]).clamp(-1.0, 1.0));
            let len = dist(a, b);
            let pieces = ((len / step).ceil().max((turn * reach / step).ceil()) as usize).max(1);
            for q in 0..pieces {
                if q == 0 && k > 0 && !include_knots {
                    continue;
                }
                let t = q as f64 / pieces as f64;
                out.push(Sample {
                    g: [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])],
                    n: unit([na[0] + t * (nb[0] - na[0]), na[1] + t * (nb[1] - na[1])]),
                    step: (len / pieces as f64).max(turn * reach / pieces as f64),
                });
            }
            if k + 1 == segments {
                out.push(Sample {
                    g: b,
                    n: nb,
                    step: len / pieces as f64,
                });
            }
        }
        out
    }

    /// Restores the corners of the domain that a pass along its walls cuts
    /// short. The pass is marched in steps, so where two walls meet it
    /// crosses from one to the other on a chord and leaves a crescent in
    /// the corner. Such a chord has both ends at a wall and its middle
    /// further from one: the pass is taken out through the corner there.
    fn square_corners(&self, points: &mut Vec<P>, whole: &mut Bitmap) {
        let clearance = |p: P| self.domain.clearance(self.coarse(p)) * self.cg;
        let mut k = 0;
        while k + 1 < points.len() {
            let (p, q) = (points[k], points[k + 1]);
            k += 1;
            let chord = [q[0] - p[0], q[1] - p[1]];
            let length = chipwise_trig::hypot(chord[0], chord[1]);
            let (at_p, at_q) = (clearance(p), clearance(q));
            let middle = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
            let room = clearance(middle);
            if length > CORNER_CHORD
                || length <= 0.0
                || at_p.max(at_q) >= WALL_BAND
                || room < at_p.max(at_q) + CORNER_DEPTH
            {
                continue;
            }
            // Each end stands at its own wall. The corner is where the two
            // walls, each read from the slope of the clearance at its end,
            // are both the kept margin away.
            let slope = |p: P| {
                let h = 0.5 * CORNER_DEPTH;
                let g = [
                    clearance([p[0] + h, p[1]]) - clearance([p[0] - h, p[1]]),
                    clearance([p[0], p[1] + h]) - clearance([p[0], p[1] - h]),
                ];
                let size = chipwise_trig::hypot(g[0], g[1]);
                (size > 0.0).then(|| [g[0] / size, g[1] / size])
            };
            let (Some(gp), Some(gq)) = (slope(p), slope(q)) else {
                continue;
            };
            let cross = gp[0] * gq[1] - gp[1] * gq[0];
            if cross.abs() < 0.5 {
                continue;
            }
            let keep = WALL_MARGIN + WALL_TOLERANCE;
            // corner . gp = p . gp + keep - at_p, and likewise at q.
            let rp = p[0] * gp[0] + p[1] * gp[1] + keep - at_p;
            let rq = q[0] * gq[0] + q[1] * gq[1] + keep - at_q;
            let corner = [
                (rp * gq[1] - rq * gp[1]) / cross,
                (rq * gp[0] - rp * gq[0]) / cross,
            ];
            let moved = chipwise_trig::hypot(corner[0] - middle[0], corner[1] - middle[1]);
            if moved <= CORNER_CHORD && self.clear_at(corner) {
                let [x, y] = self.fine(corner);
                whole.disc_clear(x, y, self.r / self.c);
                points.insert(k, corner);
                k += 1;
            }
        }
    }

    /// Cuts the straight strips of the domain narrower than `width` with
    /// trochoidal loops: circles that fill the strip from wall to wall,
    /// advancing along its centreline by the width of cut each turn, entered
    /// by a helix on the first circle, then once round the strip's outline
    /// for its corners. The ordinary passes need room to lay a front across
    /// the stock; in a strip this narrow they degenerate into short orbits
    /// joined by links, or the strip is not entered at all.
    ///
    /// A strip that bends, tapers or is too narrow to orbit in is left to
    /// the ordinary passes and their minimum width.
    fn trochoids(&mut self, width: f64, min_width: f64, material: &[Vec<P>]) {
        let (w, h) = (self.cw, self.ch);
        let legal = (WALL_MARGIN / self.cg) as f32;
        let half = 0.5 * width / self.cg;
        let field = &self.domain.field;
        let to_wide = distance(w, h, |i, j| f64::from(field.at(i, j)) >= half);
        let narrow: Vec<bool> = (0..w * h)
            .map(|n| field.values[n] >= legal && f64::from(to_wide.values[n]) > 1.5 * half + 1.0)
            .collect();
        let mut seen = vec![false; w * h];
        for seed in 0..w * h {
            if !narrow[seed] || seen[seed] {
                continue;
            }
            // One connected strip.
            let mut strip = vec![seed];
            seen[seed] = true;
            let mut next = 0;
            while next < strip.len() {
                let n = strip[next];
                next += 1;
                let (i, j) = (n % w, n / w);
                for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                    let (a, b) = (i as i64 + di, j as i64 + dj);
                    if a < 0 || b < 0 || a >= w as i64 || b >= h as i64 {
                        continue;
                    }
                    let m = b as usize * w + a as usize;
                    if narrow[m] && !seen[m] {
                        seen[m] = true;
                        strip.push(m);
                    }
                }
            }
            if self.compact.iter().any(|(n, _, _)| strip.contains(n)) {
                continue;
            }
            if let Some(path) = self.trochoid(&strip, min_width, material) {
                self.cut_trochoid(path);
            }
        }
    }

    /// A grid node can miss the minimum opening by a fraction of a cell.
    /// In a compact pocket the principal axis of the raster can also turn
    /// with grid phase, taking a travelling loop through a wall. Try the
    /// polygon bounds centre for an ordinary engagement-controlled front.
    /// The disc must fit the entire domain including any islands, and
    /// account for the component within the resolution of drop_unreachable.
    fn open_compact(&mut self, ring: &[P], lo: P, hi: P, minimum: f64, limit: f64) {
        if lo[0] > hi[0] || lo[1] > hi[1] {
            return;
        }
        let centre = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        let span = ring.iter().map(|&p| dist(centre, p)).fold(0.0, f64::max);
        if span < minimum || span > limit + REACH_CELLS * self.cg {
            return;
        }
        let (a, b) = (self.coarse(lo), self.coarse(hi));
        if a[0] < 0. || a[1] < 0. || b[0] >= self.cw as f64 || b[1] >= self.ch as f64 {
            return;
        }
        let c = self.coarse(centre);
        let Some(room) = self.domain.inscribed_radius(c, limit / self.cg) else {
            return;
        };
        let radius = room * self.cg;
        if radius < minimum || span > radius + REACH_CELLS * self.cg {
            return;
        }
        // Only extend the opening. Keep the signed wall field unchanged.
        for j in a[1] as usize..=b[1] as usize {
            for i in a[0] as usize..=b[0] as usize {
                let d = dist(c, [i as f64 + 0.5, j as f64 + 0.5]);
                if d <= room {
                    let opened = &mut self.domain.opened.values[j * self.cw + i];
                    *opened = opened.min(d as f32);
                }
            }
        }
        let index = c[0] as usize + self.cw * c[1] as usize;
        self.compact.push((index, centre, radius));
    }

    /// The trochoid for one strip of coarse nodes: its entry circle and its
    /// path, or `None` when the strip is not a straight even slot.
    fn trochoid(
        &self,
        strip: &[usize],
        min_width: f64,
        material: &[Vec<P>],
    ) -> Option<(P, f64, Vec<P>)> {
        let w = self.cw;
        let at = |n: usize| self.world([(n % w) as f64 + 0.5, (n / w) as f64 + 0.5]);
        // The strip's long axis: the principal direction of its nodes.
        let count = strip.len() as f64;
        let mean = strip.iter().fold([0.0, 0.0], |sum, &n| {
            let p = at(n);
            [sum[0] + p[0] / count, sum[1] + p[1] / count]
        });
        let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
        for &n in strip {
            let d = sub(at(n), mean);
            xx += d[0] * d[0];
            xy += d[0] * d[1];
            yy += d[1] * d[1];
        }
        let angle = 0.5 * chipwise_trig::atan2(2.0 * xy, xx - yy);
        let along = [chipwise_trig::cos(angle), chipwise_trig::sin(angle)];
        let reach = strip
            .iter()
            .map(|&n| {
                let d = sub(at(n), mean);
                d[0] * along[0] + d[1] * along[1]
            })
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            });
        let on_axis = |t: f64| [mean[0] + t * along[0], mean[1] + t * along[1]];
        let room = |t: f64| self.domain.clearance(self.coarse(on_axis(t))) * self.cg;
        // Free half width along the axis, a coarse cell apart.
        let stations = ((reach.1 - reach.0) / self.cg).ceil().max(1.0) as usize;
        let rooms: Vec<(f64, f64)> = (0..=stations)
            .map(|k| {
                let t = reach.0 + (reach.1 - reach.0) * k as f64 / stations as f64;
                (t, room(t))
            })
            .collect();
        // A neck between wider areas already has two fronts available.
        // When the ordinary clearing width fits through the whole strip,
        // leave it connected instead of starting a fresh helix in it.
        // An isolated or blind slot tapers to zero clearance at its end.
        if rooms.iter().all(|&(_, room)| 2.0 * room >= min_width) {
            return None;
        }
        let widest = rooms.iter().map(|s| s.1).fold(0.0, f64::max);
        // The loops run as close to the walls as any pass may.
        let inset = WALL_MARGIN + WALL_TOLERANCE;
        // The orbit is the strip's half width. Near its ends the room on the
        // axis is the distance to the end wall instead, so only stations
        // further than that from the ends are measured, and they must agree:
        // a strip that tapers is not a slot.
        let middle: Vec<f64> = rooms
            .iter()
            .filter(|s| s.0 >= reach.0 + 1.5 * widest && s.0 <= reach.1 - 1.5 * widest)
            .map(|s| s.1)
            .collect();
        if middle.iter().any(|room| *room < TROCHOID_TAPER * widest) {
            return None;
        }
        let rough = middle.iter().copied().fold(widest, f64::min);
        // The field is exact only beside a wall, so the orbit is found
        // there: the furthest out from the axis, on either side, that a
        // tool centre is still allowed.
        let across = [-along[1], along[0]];
        let allowed = |t: f64| {
            [-1.0, 1.0]
                .into_iter()
                .map(|side| {
                    let c = on_axis(t);
                    let (mut inside, mut outside) = (0.0, rough + 4.0 * self.cg);
                    for _ in 0..20 {
                        let out = 0.5 * (inside + outside);
                        let p = [c[0] + side * out * across[0], c[1] + side * out * across[1]];
                        if self.domain.clearance(self.coarse(p)) * self.cg >= inset {
                            inside = out;
                        } else {
                            outside = out;
                        }
                    }
                    inside
                })
                .fold(f64::INFINITY, f64::min)
        };
        let orbit = rooms
            .iter()
            .filter(|s| s.0 >= reach.0 + 1.5 * widest && s.0 <= reach.1 - 1.5 * widest)
            .map(|s| allowed(s.0))
            .fold(allowed(0.5 * (reach.0 + reach.1)), f64::min);
        if !(orbit >= MIN_ORBIT * self.r) {
            return None;
        }
        // The axis must stay inside the strip from end to end; a bend takes
        // it out through a wall, and such a strip is not a slot.
        let fits = |room: f64| room >= 0.5 * widest;
        let first = rooms.iter().position(|s| fits(s.1))?;
        let last = rooms.iter().rposition(|s| fits(s.1))?;
        if rooms[first..=last].iter().any(|s| !fits(s.1)) {
            return None;
        }
        // The loops reach the strip's end walls: the axis is followed out
        // from the run to where a tool centre is last allowed.
        let limit = |inside: f64, outside: f64| {
            let (mut inside, mut outside) = (inside, outside);
            for _ in 0..20 {
                let middle = 0.5 * (inside + outside);
                if room(middle) >= inset {
                    inside = middle;
                } else {
                    outside = middle;
                }
            }
            inside
        };
        let span = reach.1 - reach.0 + 4.0 * self.cg;
        let near = limit(rooms[first].0, rooms[first].0 - span);
        let far = limit(rooms[last].0, rooms[last].0 + span);
        let (start, length) = (near + orbit, far - near - 2.0 * orbit);
        if length < 0.0 {
            return None;
        }
        let turns = (length / self.w).ceil().max(1.0);
        // A full revolution sweeps at most orbit + cutter radius beyond
        // its moving centre. Project all incoming material onto the strip
        // axis and discard only complete turns strictly outside that span.
        // Keep the phase and pitch of the loaded turns. The shortened end
        // walls of the outline are also entirely in air.
        let (lo, hi) =
            material
                .iter()
                .flatten()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &p| {
                    let d = sub(p, mean);
                    let t = d[0] * along[0] + d[1] * along[1];
                    (lo.min(t), hi.max(t))
                });
        let pitch = length / turns;
        let skip = |gap: f64| {
            if pitch > 0.0 {
                ((gap - self.cg) / pitch).floor().max(0.0)
            } else {
                0.0
            }
        };
        let lead = skip(lo - self.r - orbit - start);
        let tail = skip(start + length - orbit - self.r - hi);
        if lead + tail >= turns {
            return None;
        }
        let first = lead * pitch;
        let last = length - tail * pitch;
        let per_turn = ((std::f64::consts::TAU * orbit / STEP).ceil() as usize).max(24);
        let centre = |t: f64| on_axis(start + t.min(last));
        let mut path = Vec::new();
        // One more turn at the far end closes the last crescent.
        for k in lead as usize * per_turn..=((turns - tail) as usize + 1) * per_turn {
            let turn = k as f64 / per_turn as f64;
            let a = turn * std::f64::consts::TAU;
            let c = centre(length * turn / turns);
            path.push([
                c[0] + orbit * chipwise_trig::cos(a),
                c[1] + orbit * chipwise_trig::sin(a),
            ]);
        }
        // Once round the outline the orbits leave their corners in.
        let corner = |t: f64, side: f64| {
            let c = on_axis(t);
            [
                c[0] + side * orbit * across[0],
                c[1] + side * orbit * across[1],
            ]
        };
        let outline = |a, b| {
            [
                corner(b, -1.0),
                corner(b, 1.0),
                corner(a, 1.0),
                corner(a, -1.0),
                corner(b, -1.0),
            ]
        };
        let original = outline(near, far);
        let trimmed = outline(near + first, far - tail * pitch);
        if original.iter().all(|p| self.clear_at(*p)) {
            // Keep the original sampling phase along the two long walls.
            // Changing it perturbs the raster stock even on identical lines.
            let span = far - near;
            let head = first / span;
            let end = tail * pitch / span;
            for (side, pair) in original.windows(2).enumerate() {
                let (pair, lo, hi) = match side {
                    1 => (pair, end, 1.0 - head),
                    3 => (pair, head, 1.0 - end),
                    _ => (&trimmed[side..=side + 1], 0., 1.),
                };
                let steps = (dist(pair[0], pair[1]) / STEP).ceil().max(1.0) as usize;
                for k in (lo * steps as f64).ceil() as usize..=(hi * steps as f64).floor() as usize
                {
                    let t = k as f64 / steps as f64;
                    path.push([
                        pair[0][0] + t * (pair[1][0] - pair[0][0]),
                        pair[0][1] + t * (pair[1][1] - pair[0][1]),
                    ]);
                }
            }
        }
        path.dedup();
        if !path.iter().all(|p| self.clear_at(*p)) {
            return None;
        }
        // Worth it only where there is stock to cut.
        let reach = self.r / self.c;
        let stock: u64 = path
            .iter()
            .step_by(per_turn / 8)
            .map(|p| {
                let f = self.fine(*p);
                self.material.disc_count(f[0], f[1], reach)
            })
            .sum();
        (stock as f64 * self.c * self.c >= MIN_TROCHOID_AREA).then(|| (centre(first), orbit, path))
    }

    fn cut_trochoid(&mut self, (centre, loops, path): (P, f64, Vec<P>)) {
        // The descent keeps inside the wall by the caller's clearance, as
        // every helix entry does, and steps out to the loops at depth.
        let inside = self.wall_clearance.max(WALL_MARGIN + self.cg) - WALL_MARGIN - WALL_TOLERANCE;
        let orbit = (loops - inside).max(0.5 * loops);
        let entry = round_orbit(centre, orbit);
        if let Some(from) = self
            .out
            .motions
            .last()
            .and_then(|m| m.points.last().copied())
        {
            self.out.motions.push(Motion {
                plain: None,
                kind: Kind::Lift,
                points: vec![from, entry[0]],
            });
        }
        let f = self.fine(centre);
        self.material
            .disc_clear(f[0], f[1], (self.r + orbit) / self.c);
        self.helix_discs.push((centre, self.r + orbit));
        self.out.motions.push(Motion {
            plain: None,
            kind: Kind::Helix,
            points: entry,
        });
        let reach = self.r / self.c;
        for p in &path {
            let f = self.fine(*p);
            self.material.disc_clear(f[0], f[1], reach);
        }
        // The pass starts where the descent ends.
        let mut points = vec![[centre[0] + orbit, centre[1]]];
        points.extend(path);
        points.dedup();
        self.out.motions.push(Motion {
            plain: None,
            kind: Kind::Cut,
            points,
        });
        self.out.passes += 1;
    }

    fn clear_at(&self, p: P) -> bool {
        self.domain.clearance(self.coarse(p)) * self.cg >= WALL_MARGIN
    }

    fn march(&mut self, samples: &[Sample], lambda0: f64, from: Option<P>) -> Marched {
        let cap = self.standoff + 2.5 * self.w;
        let rc = self.r / self.c;
        let cell_area = self.c * self.c;
        let mut out = Marched {
            points: Vec::with_capacity(samples.len()),
            lambdas: Vec::with_capacity(samples.len()),
            removed: Vec::with_capacity(samples.len()),
            advance: Vec::with_capacity(samples.len()),
        };
        let mut lambda = lambda0.min(cap);
        let mut prev = from;
        for sample in samples {
            let at = |l: f64| [sample.g[0] + l * sample.n[0], sample.g[1] + l * sample.n[1]];
            let mut lo = (lambda - ROLL_OUT * sample.step).max(0.0);
            let mut hi = (lambda + ROLL_IN * sample.step).min(cap);
            if prev.is_none() {
                (lo, hi) = (lambda, lambda);
            }
            // Wall clamp: the deepest legal depth at or below `hi`.
            if !self.clear_at(at(hi)) {
                let (mut ok, mut bad) = if self.clear_at(at(lo)) {
                    (lo, hi)
                } else {
                    (0.0, lo)
                };
                for _ in 0..8 {
                    let mid = 0.5 * (ok + bad);
                    if self.clear_at(at(mid)) {
                        ok = mid;
                    } else {
                        bad = mid;
                    }
                }
                hi = ok;
                lo = lo.min(ok);
            }
            let chosen = match prev {
                None => hi,
                Some(prev) => {
                    let excess = |l: f64, factor: f64, this: &Self| {
                        let p = at(l);
                        this.material
                            .crescent_count(this.fine(p), this.fine(prev), rc)
                            as f64
                            * cell_area
                            - factor * this.w * dist(p, prev)
                    };
                    // Width of cut is within 2% under target: good enough.
                    let slack = 0.02 * self.w * STEP;
                    // False position between an under-target and an
                    // over-target depth, halving a stale end (Illinois).
                    let solve = |mut a: f64, mut fa: f64, mut b: f64, mut fb: f64, this: &Self| {
                        let mut side = 0i8;
                        for _ in 0..8 {
                            let mid = (a * fb - b * fa) / (fb - fa);
                            let f = excess(mid, 1.0, this);
                            if f <= 0.0 {
                                (a, fa) = (mid, f);
                                if f >= -slack {
                                    break;
                                }
                                if side == -1 {
                                    fb *= 0.5;
                                }
                                side = -1;
                            } else {
                                (b, fb) = (mid, f);
                                if side == 1 {
                                    fa *= 0.5;
                                }
                                side = 1;
                            }
                        }
                        a
                    };
                    let guess = lambda.clamp(lo, hi);
                    let at_guess = excess(guess, 1.0, self);
                    if (-slack..=0.0).contains(&at_guess) {
                        guess
                    } else if at_guess < 0.0 {
                        let at_hi = if guess < hi {
                            excess(hi, 1.0, self)
                        } else {
                            at_guess
                        };
                        if at_hi <= 0.0 {
                            hi
                        } else {
                            solve(guess, at_guess, hi, at_hi, self)
                        }
                    } else {
                        let at_lo = if guess > lo {
                            excess(lo, 1.0, self)
                        } else {
                            at_guess
                        };
                        if at_lo < 0.0 {
                            solve(lo, at_lo, guess, at_guess, self)
                        } else if lo > 0.0 && excess(lo, OVER, self) > 0.0 {
                            // Over the engagement bound even at the
                            // shallowest rate-limited depth: back off further.
                            let at_zero = excess(0.0, 1.0, self);
                            if at_zero < 0.0 {
                                solve(0.0, at_zero, lo, at_lo, self)
                            } else {
                                0.0
                            }
                        } else {
                            lo
                        }
                    }
                }
            };
            lambda = chosen;
            let p = at(lambda);
            let f = self.fine(p);
            let removed = match prev {
                Some(q) => self.material.crescent_clear(f, self.fine(q), rc),
                None => self.material.disc_clear(f[0], f[1], rc),
            } as f64
                * cell_area;
            out.points.push(p);
            out.lambdas.push(lambda);
            out.removed.push(removed);
            out.advance.push(prev.map_or(0.0, |q| dist(p, q)));
            prev = Some(p);
        }
        out
    }

    /// Emits a held roll-out, returning where it leaves the tool.
    fn flush_rollout(&mut self) -> Option<P> {
        let tail = self.rollout.take()?;
        let end = tail.last().copied();
        if let Some(Motion {
            plain: _,
            kind: Kind::Cut,
            points,
        }) = self.out.motions.last_mut()
        {
            points.extend(tail);
        }
        end
    }

    /// Appends the pass to the output and returns where the tool ends up.
    ///
    /// Each engaged run is emitted with a roll-in from the guide and a
    /// roll-out back to it, so every link starts and ends standing clear of
    /// the stock.
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        samples: &[Sample],
        closed: bool,
        marched: &Marched,
        engaged: &[bool],
        pos: Option<P>,
        carry: bool,
        dm: &Field,
        free_level: f32,
        before: &Bitmap,
    ) -> Option<P> {
        let roll = (ROLL_LENGTH / STEP) as usize;
        let air_gap = 3.0 * self.r;
        // Runs of samples that removed material, merged across short
        // stretches of air. The march took out every such sample's material,
        // engaged or not, so a run is emitted from the first of them to the
        // last: its roll-in and roll-out stand shallower than the march and
        // would leave a crumb the stock no longer holds. Only runs with an
        // engaged sample are cut.
        let mut runs: Vec<(usize, usize, bool)> = Vec::new();
        let mut k = 0;
        while k < engaged.len() {
            if marched.removed[k] <= 0.0 {
                k += 1;
                continue;
            }
            let first = k;
            let mut cuts = false;
            while k < engaged.len() && marched.removed[k] > 0.0 {
                cuts |= engaged[k];
                k += 1;
            }
            let last = k - 1;
            match runs.last_mut() {
                Some(run) if marched.advance[run.1 + 1..first].iter().sum::<f64>() <= air_gap => {
                    run.1 = last;
                    run.2 |= cuts;
                }
                _ => runs.push((first, last, cuts)),
            }
        }
        let dropped = runs.iter().any(|run| !run.2);
        let runs: Vec<(usize, usize)> = runs
            .into_iter()
            .filter(|run| run.2)
            .map(|(first, last, _)| (first, last))
            .collect();
        // What a run that is not cut removed stays in the stock: it is put
        // back, and what is cut, from where a carried pass began, is taken
        // out again.
        if dropped {
            self.material = before.clone();
            for (n, &(first, last)) in runs.iter().enumerate() {
                let from = if n == 0 && carry { 0 } else { first };
                for p in &marched.points[from..=last] {
                    let f = self.fine(*p);
                    self.material.disc_clear(f[0], f[1], self.r / self.c);
                }
            }
        }
        let mut pos = pos;
        // A closed pass keeps its roll-out back until it is known whether the
        // next pass carries straight on.
        match self.rollout.take() {
            Some(tail) if !carry => {
                pos = tail.last().copied();
                if let Some(Motion {
                    plain: _,
                    kind: Kind::Cut,
                    points,
                }) = self.out.motions.last_mut()
                {
                    points.extend(tail);
                }
            }
            _ => {}
        }
        let at = |i: usize, l: f64| {
            let s = &samples[i];
            [s.g[0] + l * s.n[0], s.g[1] + l * s.n[1]]
        };
        let count = samples.len();
        let mut resume = pos;
        let mut previous_tail = 0usize;
        for (n, &(first, last)) in runs.iter().enumerate() {
            for (i, &a) in engaged[first..=last].iter().enumerate() {
                if a && marched.advance[first + i] > 0.0 {
                    let load = marched.removed[first + i] / marched.advance[first + i] / self.w;
                    self.out.load.push(load as f32);
                }
            }
            let carried = n == 0 && carry;
            let mut points = Vec::with_capacity(last - first + 2 * roll + 2);
            let head = if carried {
                0
            } else {
                first.saturating_sub(roll)
            };
            if carried {
                points.extend_from_slice(&marched.points[..first]);
            } else {
                for j in 0..roll {
                    let i = first.saturating_sub(roll - j);
                    let depth = marched.lambdas[first] * j as f64 / roll as f64;
                    points.push(at(i, depth.min(marched.lambdas[i])));
                }
            }
            points.extend_from_slice(&marched.points[first..=last]);
            let tail: Vec<P> = (1..=roll)
                .map(|j| {
                    let i = if closed {
                        (last + j) % (count - 1)
                    } else {
                        (last + j).min(count - 1)
                    };
                    let depth = marched.lambdas[last] * (1.0 - j as f64 / roll as f64);
                    at(i, depth.min(marched.lambdas[i]))
                })
                .collect();
            if carried
                && let Some(Motion {
                    plain: _,
                    kind: Kind::Cut,
                    points: cut,
                }) = self.out.motions.last_mut()
            {
                cut.append(&mut points);
            } else {
                if n > 0 {
                    // Air between two engaged runs of one pass: travel along
                    // the guide, which stands clear by construction.
                    let mut travel = vec![resume.expect("a previous run")];
                    if previous_tail < head {
                        travel.extend((previous_tail..=head).map(|i| at(i, 0.0)));
                    }
                    travel.push(points[0]);
                    if self.can_fold(&travel) {
                        travel.pop();
                        travel.append(&mut points);
                        points = travel;
                    } else if self.link_touches(&travel, before) {
                        // The guide's chords cut inside a convex corner of
                        // the stock; route round it instead.
                        let link = self.link(travel[0], points[0], dm, free_level, before);
                        self.out.motions.push(link);
                    } else {
                        self.out.motions.push(Motion {
                            plain: None,
                            kind: Kind::Link,
                            points: travel,
                        });
                    }
                } else if let Some(from) = pos.filter(|_| carried) {
                    // Carrying on from an entry: the march began where the
                    // tool stood, so that first move is part of the cut.
                    if points.first() != Some(&from) {
                        points.insert(0, from);
                    }
                } else if let Some(from) = pos {
                    let link = self.link(from, points[0], dm, free_level, before);
                    if link.kind == Kind::Link && self.can_fold(&link.points) {
                        // A hop this short reads as a stray move. Fold it
                        // into the pass as its approach.
                        let mut approach = link.points;
                        approach.pop();
                        approach.append(&mut points);
                        points = approach;
                    } else {
                        self.out.motions.push(link);
                    }
                }
                if let Some(link) = self.out.motions.last()
                    && link.kind == Kind::Link
                    && link.points.last() == points.first()
                    && let Some(bend) = self.roll_in(&link.points)
                {
                    points.splice(
                        ..0,
                        link.points[bend..link.points.len() - 1].iter().copied(),
                    );
                    self.out
                        .motions
                        .last_mut()
                        .unwrap()
                        .points
                        .truncate(bend + 1);
                }
                self.out.motions.push(Motion {
                    plain: None,
                    kind: Kind::Cut,
                    points,
                });
            }
            // The last run of a closed pass may carry straight on into the
            // next lap, so its roll-out waits.
            if closed && n + 1 == runs.len() {
                resume = Some(marched.points[last]);
                self.rollout = Some(tail);
            } else {
                resume = tail.last().copied();
                previous_tail = (last + roll).min(count - 1);
                if let Some(Motion { points, .. }) = self.out.motions.last_mut() {
                    points.extend(tail);
                }
            }
        }
        resume
    }

    /// The guide can end closer to a wall than travel permits. Start the
    /// roll-in at the last clear bend instead, retaining the exact routed
    /// chords and the same domain and length limits as a folded short hop.
    fn roll_in(&self, route: &[P]) -> Option<usize> {
        let (&end, before) = route.split_last()?;
        let room = |p| self.domain.clearance(self.coarse(p)) * self.cg;
        if room(end) >= self.wall_clearance {
            return None;
        }
        let bend = before
            .iter()
            .rposition(|&p| room(p) >= self.wall_clearance)?;
        (bend > 0 && self.can_fold(&route[bend..])).then_some(bend)
    }

    /// Folding a hop makes it part of the cut. An invalid chord then
    /// loses the pass and every pass relying on its load, whereas a link
    /// can be replaced with another checked arrival. Prove the whole hop
    /// stays in the domain, including room for subsequent simplification.
    fn can_fold(&self, path: &[P]) -> bool {
        guide::length(path, false) < SHORT_MOVE
            && path.windows(2).all(|w| {
                self.domain.contains_chord(
                    self.coarse(w[0]),
                    self.coarse(w[1]),
                    (WALL_MARGIN + CUT_TOLERANCE) / self.cg,
                    WALL_TOLERANCE / self.cg,
                )
            })
    }

    fn link(&mut self, from: P, to: P, dm: &Field, free_level: f32, stock: &Bitmap) -> Motion {
        self.route_with(from, to, dm, free_level, |planner, points| {
            planner.link_touches(points, stock)
        })
    }

    /// Use the caller's sweep test while relaxing and shortening a route.
    /// A shortcut which violates the actual transit envelope must leave the
    /// original bends available to the caller.
    fn route_with(
        &mut self,
        from: P,
        to: P,
        dm: &Field,
        free_level: f32,
        blocked: impl Fn(&Self, &[P]) -> bool,
    ) -> Motion {
        let inside = GUIDE_MARGIN_CELLS.max((self.wall_clearance / self.cg) as f32);
        let free =
            |i: usize, j: usize| dm.at(i, j) >= free_level && self.domain.field.at(i, j) >= inside;
        let mut scratch = std::mem::take(&mut self.scratch);
        let route = link::route(
            &mut scratch,
            self.cw,
            self.ch,
            self.coarse(from),
            self.coarse(to),
            free,
        );
        self.scratch = scratch;
        let Some(route) = route else {
            return Motion {
                plain: None,
                kind: Kind::Lift,
                points: vec![from, to],
            };
        };
        let mut raw = vec![from];
        raw.extend(route.into_iter().map(|p| self.world(p)));
        raw.push(to);
        // The grid route hugs free space in stair steps. Resample and relax
        // them; the check below still judges the result.
        let total = guide::length(&raw, false);
        let count = ((total / LINK_SPACING).ceil() as usize).max(1);
        let mut points = Vec::with_capacity(count + 1);
        let (mut k, mut walked) = (0usize, 0.0f64);
        for n in 0..=count {
            let target = total * n as f64 / count as f64;
            while k + 2 < raw.len() && walked + dist(raw[k], raw[k + 1]) < target {
                walked += dist(raw[k], raw[k + 1]);
                k += 1;
            }
            let seg = dist(raw[k], raw[k + 1]);
            let t = if seg > 0.0 {
                ((target - walked) / seg).clamp(0.0, 1.0)
            } else {
                0.0
            };
            points.push([
                raw[k][0] + t * (raw[k + 1][0] - raw[k][0]),
                raw[k][1] + t * (raw[k + 1][1] - raw[k][1]),
            ]);
        }
        for _ in 0..12 {
            let old = points.clone();
            for i in 1..points.len() - 1 {
                points[i] = [
                    0.25 * old[i - 1][0] + 0.5 * old[i][0] + 0.25 * old[i + 1][0],
                    0.25 * old[i - 1][1] + 0.5 * old[i][1] + 0.25 * old[i + 1][1],
                ];
            }
        }
        // Few long chords: a link is travel in air, and every chord is a
        // move the machine starts and ends. The check below judges the
        // chords that are output.
        let touches = |points: &[P]| blocked(self, points);
        // The coarse chords use part of the room the route keeps from the
        // stock, so they are sized to it; where even that touches, the
        // closely followed route is tried before lifting.
        let coarse = simplify(&points, LINK_TOLERANCE.min(LINK_ROOM_SHARE * self.standoff));
        let points = if !touches(&coarse) {
            coarse
        } else {
            let fine = simplify(&points, FINE_LINK_TOLERANCE);
            // Relaxing pulls a route round a corner of the stock towards
            // it; the route as found keeps its full standoff.
            let fine = if touches(&fine) {
                simplify(&raw, FINE_LINK_TOLERANCE)
            } else {
                fine
            };
            if touches(&fine) {
                self.out.lifted_for_contact += 1;
                return Motion {
                    plain: None,
                    kind: Kind::Lift,
                    points: vec![from, to],
                };
            }
            fine
        };
        // The smooth route can still have many short chords where even
        // one coarse chord touched. Remove bends locally. Keep the wall
        // inset in the guide field and repeat the fine stock test on each
        // shortcut. The prepared audit still checks the resulting path.
        let points = link::shortcut(points, |a, b| {
            let steps = (dist(a, b) / (0.5 * self.cg)).ceil() as usize;
            (1..steps).all(|step| {
                let t = step as f64 / steps as f64;
                let p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
                self.domain.clearance(self.coarse(p)) >= f64::from(inside)
            }) && !touches(&[a, b])
        });
        Motion {
            plain: None,
            kind: Kind::Link,
            points,
        }
    }

    /// Independent check of link chords on the fine stock: a link keeps a
    /// margin from it, not merely off it.
    fn link_touches(&self, points: &[P], stock: &Bitmap) -> bool {
        let rc = (self.r + LINK_MARGIN_SHARE * self.standoff) / self.c;
        points.windows(2).any(|pair| {
            let steps = (dist(pair[0], pair[1]) / 0.5).ceil().max(1.0) as usize;
            (0..=steps).any(|s| {
                let t = s as f64 / steps as f64;
                let f = self.fine([
                    pair[0][0] + t * (pair[1][0] - pair[0][0]),
                    pair[0][1] + t * (pair[1][1] - pair[0][1]),
                ]);
                stock.disc_count(f[0], f[1], rc) > 0
            })
        })
    }

    /// Entry loop for a pocket too narrow for a round orbit: a racetrack
    /// along the longest clear line through `centre`. Returns the loop and
    /// the discs it clears.
    #[allow(clippy::type_complexity)]
    fn slot_entry(&self, centre: P, room: f64, inset: f64) -> Option<(Vec<P>, Vec<(P, f64)>)> {
        // Narrower than the room at the centre, so the line can run on
        // where the pocket is not quite as wide.
        let half = (0.75 * room).min(MIN_ORBIT * self.r);
        if half < MIN_SLOT_HALF {
            return None;
        }
        let clear = |p: P| self.domain.clearance(self.coarse(p)) * self.cg >= inset + half;
        if !clear(centre) {
            return None;
        }
        let reach = |dir: P| {
            let mut run = 0.0;
            while run < SLOT_REACH * self.r {
                let next = run + 0.5 * self.cg;
                if !clear([centre[0] + next * dir[0], centre[1] + next * dir[1]]) {
                    break;
                }
                run = next;
            }
            run
        };
        let mut best: Option<(f64, P, f64, f64)> = None;
        for k in 0..24 {
            let a = k as f64 / 24.0 * std::f64::consts::PI;
            let dir = [chipwise_trig::cos(a), chipwise_trig::sin(a)];
            let (ahead, behind) = (reach(dir), reach([-dir[0], -dir[1]]));
            if best.is_none_or(|b| ahead + behind > b.0) {
                best = Some((ahead + behind, dir, ahead, behind));
            }
        }
        let (span, dir, ahead, behind) = best?;
        // The loop must be at least as long as the smallest round orbit.
        if 2.0 * span + std::f64::consts::TAU * half < std::f64::consts::TAU * MIN_ORBIT * self.r {
            return None;
        }
        let normal = [-dir[1], dir[0]];
        let end = |t: f64| [centre[0] + t * dir[0], centre[1] + t * dir[1]];
        let (a, b) = (end(-behind), end(ahead));
        // Counterclockwise: out along the right side, round `b`, back along
        // the left side, round `a`.
        let mut points = Vec::new();
        for (at, turn) in [(b, 0.0), (a, std::f64::consts::PI)] {
            for k in 0..=12 {
                let angle =
                    turn - std::f64::consts::FRAC_PI_2 + k as f64 / 12.0 * std::f64::consts::PI;
                let (c, s) = (chipwise_trig::cos(angle), chipwise_trig::sin(angle));
                points.push([
                    at[0] + half * (c * dir[0] + s * normal[0]),
                    at[1] + half * (c * dir[1] + s * normal[1]),
                ]);
            }
        }
        points.push(points[0]);
        let count = (span / (0.5 * self.cg)).ceil().max(1.0) as usize;
        let discs = (0..=count)
            .map(|k| (end(-behind + span * k as f64 / count as f64), self.r + half))
            .collect();
        Some((points, discs))
    }

    /// The roomiest racetrack entry anywhere in the pocket of node `n`, for
    /// when its widest point has no room for one: a banana-shaped pocket is
    /// widest in a blob where every line is short, and has its long clear
    /// line somewhere narrower.
    #[allow(clippy::type_complexity)]
    fn slot_entry_elsewhere(
        &self,
        dm: &Field,
        n: usize,
        inset: f64,
    ) -> Option<(Vec<P>, Vec<(P, f64)>)> {
        let w = self.cw;
        let touch = (self.r / self.cg) as f32;
        let floor = ((inset + MIN_SLOT_HALF) / self.cg) as f32;
        let mut nodes: Vec<usize> = (0..self.components.len())
            .filter(|&m| {
                self.components[m] == self.components[n]
                    && dm.values[m] <= touch
                    && self.domain.field.values[m] >= floor
            })
            .collect();
        nodes.sort_by(|a, b| {
            self.domain.field.values[*b]
                .total_cmp(&self.domain.field.values[*a])
                .then(a.cmp(b))
        });
        let stride = nodes.len().div_ceil(SLOT_ENTRY_TRIES).max(1);
        nodes
            .into_iter()
            .step_by(stride)
            .filter_map(|m| {
                let room = f64::from(self.domain.field.values[m]) * self.cg - inset;
                let centre = self.world([(m % w) as f64 + 0.5, (m / w) as f64 + 0.5]);
                self.slot_entry(centre, room, inset)
            })
            // The widest loop, then the longest: passes grow out of its
            // width, and a long thin loop along a wall seeds none.
            .max_by(|(_, a), (_, b)| {
                let half = |discs: &[(P, f64)]| ((discs[0].1 - self.r) / self.cg).round();
                half(a).total_cmp(&half(b)).then(a.len().cmp(&b.len()))
            })
    }

    /// Find an entry in a component unreachable from air. Each planner
    /// consumes the orbit according to its own stock representation.
    fn entry_orbit(&mut self, dm: &Field, free_level: f32) -> Option<(Vec<P>, Vec<(P, f64)>)> {
        let (w, h) = (self.cw, self.ch);
        let mut reachable = std::collections::HashSet::new();
        for n in 0..w * h {
            if self.components[n] != 0 && dm.values[n] >= free_level {
                reachable.insert(self.components[n]);
            }
        }
        let touch = (self.r / self.cg) as f32;
        loop {
            let mut best: Option<(f32, usize)> = None;
            for n in 0..w * h {
                let component = self.components[n];
                if component == 0 || reachable.contains(&component) || dm.values[n] > touch {
                    continue;
                }
                let clearance = self.domain.field.values[n];
                if best.is_none_or(|b| clearance > b.0) {
                    best = Some((clearance, n));
                }
            }
            let (clearance, n) = best?;
            // Use the exact opening only while its centre still touches material
            // in this same inaccessible component.
            let (centre, clearance) = self
                .compact
                .iter()
                .find(|&&(k, _, _)| {
                    self.components[k] == self.components[n] && dm.values[k] <= touch
                })
                .map(|&(_, centre, radius)| (centre, radius))
                .unwrap_or_else(|| {
                    let node = [(n % w) as f64 + 0.5, (n / w) as f64 + 0.5];
                    (self.world(node), f64::from(clearance) * self.cg)
                });
            // Keep the orbit inside the wall by the caller's clearance, so its
            // check of the descent sees the pocket the level above cut and not
            // the uncut skin on the wall.
            let inset = self.wall_clearance.max(WALL_MARGIN + self.cg);
            let room = clearance - inset;
            let orbit = (0.9 * self.r).min(room);
            let (points, discs) = if orbit >= MIN_ORBIT * self.r {
                (round_orbit(centre, orbit), vec![(centre, self.r + orbit)])
            } else if let Some(entry) = self.slot_entry(centre, room, inset) {
                entry
            } else if let Some(entry) = self.slot_entry_elsewhere(dm, n, inset) {
                entry
            } else {
                // Too tight to enter. Block it so the level can finish.
                let component = self.components[n];
                for m in 0..w * h {
                    if self.components[m] == component {
                        self.components[m] = 0;
                    }
                }
                continue;
            };
            return Some((points, discs));
        }
    }

    /// Helix entry into a pocket the tool cannot reach from cleared space.
    fn helix(&mut self, dm: &Field, free_level: f32, pos: Option<P>) -> Option<P> {
        let (points, discs) = self.entry_orbit(dm, free_level)?;
        self.entry_from = self.helix_discs.len();
        for &(at, reach) in &discs {
            let f = self.fine(at);
            self.material.disc_clear(f[0], f[1], reach / self.c);
        }
        self.helix_discs.extend(discs);
        let end = *points.last().expect("helix points");
        if let Some(at) = pos {
            self.out.motions.push(Motion {
                plain: None,
                kind: Kind::Lift,
                points: vec![at, points[0]],
            });
        }
        self.out.motions.push(Motion {
            plain: None,
            kind: Kind::Helix,
            points,
        });
        Some(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hop_planner(rings: &[Vec<P>], wall_clearance: f64) -> Planner {
        let (cw, ch, cg) = (40, 30, 0.2);
        Planner {
            r: 1.,
            w: 0.3,
            standoff: 0.5,
            wall_clearance,
            c: cg / COARSE as f64,
            cg,
            origin: [0.; 2],
            material: Bitmap::new(cw * COARSE, ch * COARSE),
            domain: Domain::new(cw, ch, rings, 1.),
            blocked: vec![false; cw * ch],
            components: Vec::new(),
            cw,
            ch,
            helix_discs: Vec::new(),
            compact: Vec::new(),
            entry_from: 0,
            scratch: link::Scratch::default(),
            rollout: None,
            out: Output::default(),
        }
    }

    #[test]
    fn revisit_keeps_outside_the_loaded_sector_in_previous_sweeps() {
        let mut rings = vec![vec![[0., 5.], [30., 5.], [30., 30.], [0., 30.]]];
        let mut planner = hop_planner(&rings, 0.);
        planner.r = 3.;
        planner.w = 0.9;
        // In mm the domain ends at x=6, y=1.
        let run = [
            [4.2, 1.02],
            [5.32, 1.02],
            [5.8, 1.23],
            [5.98, 1.36],
            [5.98, 2.8],
        ];
        let revisit = |planner: &Planner| {
            let mut points = run.to_vec();
            let mut left = planner.material.clone();
            left.fill_even_odd(&[vec![[0., 0.], [160., 0.], [160., 120.], [0., 120.]]]);
            planner.revisit_corners(&mut points, &mut left)?;
            Some(points)
        };
        let enhanced = revisit(&planner).unwrap();
        let seen = &enhanced[..5];
        // Independent samples along the empty return and each new cut.
        // Even if every unswept point held stock, no contact can occur
        // outside the allowed clockwise sector on the leading half.
        let limit = chipwise_trig::acos(1. - planner.w / planner.r);
        for (j, edge) in enhanced[4..enhanced.len() - 1].windows(2).enumerate() {
            let [x, y] = sub(edge[1], edge[0]);
            let direction = chipwise_trig::atan2(y, x);
            for i in 0..=32 {
                let f = i as f64 / 32.;
                for degree in 0..=180 {
                    let angle = (degree as f64).to_radians();
                    if j > 0 && angle < limit {
                        continue;
                    }
                    let (s, c) =
                        chipwise_trig::sin_cos(direction + angle - std::f64::consts::FRAC_PI_2);
                    let point = [
                        edge[0][0] + x * f + planner.r * c,
                        edge[0][1] + y * f + planner.r * s,
                    ];
                    assert!(seen.iter().any(|&p| dist(p, point) <= planner.r + 1e-10));
                }
            }
        }
        planner.w = 0.1;
        assert!(revisit(&planner).is_none());
        // A small exclusion cuts across the return, away from its ends.
        rings.push(vec![[28.2, 6.4], [28.35, 6.4], [28.35, 6.65], [28.2, 6.65]]);
        planner.w = 0.9;
        planner.domain = Domain::new(planner.cw, planner.ch, &rings, 1.);
        assert!(revisit(&planner).is_none());
    }

    #[test]
    fn roll_in_uses_the_last_clear_bend_and_respects_exclusions() {
        let mut rings = vec![vec![[0., 0.], [38.5, 0.], [38.5, 30.], [0., 30.]]];
        let planner = hop_planner(&rings, 0.65);
        let route = [[1., 1.], [5., 2.], [6., 2.], [7.6, 2.]];
        assert_eq!(planner.roll_in(&route), Some(2));
        assert_eq!(planner.roll_in(&route[..3]), None);
        assert_eq!(planner.roll_in(&[[1., 1.], [2., 2.], [7.6, 2.]]), None);
        // A thin exclusion intersects the last leg between its endpoints.
        rings.push(vec![[34., 9.], [34.2, 9.], [34.2, 11.], [34., 11.]]);
        assert_eq!(hop_planner(&rings, 0.65).roll_in(&route), None);
    }

    /// A hop across a protected island thinner than one coarse cell.
    /// Both ends and the midpoint are in air. Only a full chord check
    /// keeps the unsafe approach separate from the otherwise valid cut.
    #[test]
    fn a_short_hop_across_an_island_stays_replaceable_travel() {
        let (cw, ch) = (40, 30);
        let bitmap = Bitmap::new(cw * COARSE, ch * COARSE);
        let dm = Field {
            width: cw,
            height: ch,
            values: vec![10.; cw * ch],
        };
        let samples = [5., 5.25, 5.5].map(|x| Sample {
            g: [x, 3.],
            n: [0., 1.],
            step: 0.25,
        });
        let marched = Marched {
            points: samples.iter().map(|s| s.g).collect(),
            lambdas: vec![0.; 3],
            removed: vec![0.1; 3],
            advance: vec![0.25; 3],
        };
        for island in [false, true] {
            let mut rings = vec![vec![[0., 0.], [40., 0.], [40., 30.], [0., 30.]]];
            if island {
                // X3.4..3.45, Y2.96..3.04 in mm, between grid nodes.
                rings.push(vec![[17., 14.8], [17.25, 14.8], [17.25, 15.2], [17., 15.2]]);
            }
            let mut planner = hop_planner(&rings, 0.);
            let from = [3., 3.];
            planner.emit(
                &samples,
                false,
                &marched,
                &[true; 3],
                Some(from),
                false,
                &dm,
                1.,
                &bitmap,
            );
            let motions = &planner.out.motions;
            assert_eq!(motions.len(), if island { 2 } else { 1 });
            let cut = motions.last().unwrap();
            assert_eq!(cut.kind, Kind::Cut);
            if island {
                assert_eq!(motions[0].kind, Kind::Link);
                assert_eq!(motions[0].points[0], from);
                assert_eq!(motions[0].points.last(), Some(&cut.points[0]));
                assert!(cut.points.iter().all(|p| p[0] >= 5.));
            } else {
                assert_eq!(cut.points[0], from);
            }
        }
    }

    /// #562: a straight pass along y = 0.7 with a tool of radius 1 over
    /// three strips of stock beside it: a crumb at x 0.5 to 1, the stock it
    /// cuts at x 8 to 12, and a crumb at x 20 to 20.5, each more than three
    /// radii of air apart. The march removes some of each, but only the
    /// middle counts as engagement. The grid keeps both crumbs and loses
    /// only the middle strip's reach; a pass carried on from the one
    /// before is emitted from its first step, so it cuts the first crumb
    /// and the grid loses that too.
    #[test]
    fn a_run_that_is_not_cut_stays_in_the_stock() {
        let (r, c, origin) = (1.0, 0.05, [-3.0, -3.0]);
        let cg = c * COARSE as f64;
        let (cw, ch) = ((40.0 / cg) as usize, (10.0 / cg) as usize);
        let fine = |p: P| [(p[0] - origin[0]) / c, (p[1] - origin[1]) / c];
        let strip = |x0: f64, x1: f64, y0: f64, y1: f64| {
            [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(fine).to_vec()
        };
        let mut before = Bitmap::new(cw * COARSE, ch * COARSE);
        before.fill_even_odd(&[
            strip(0.5, 1.0, 1.6, 1.7),
            strip(8.0, 12.0, 1.5, 2.0),
            strip(20.0, 20.5, 1.6, 1.7),
        ]);
        let has = |stock: &Bitmap, p: P| {
            let f = fine(p);
            stock.disc_count(f[0], f[1], 0.75) > 0
        };
        let samples: Vec<Sample> = (0..=120)
            .map(|k| Sample {
                g: [0.25 * k as f64, 0.0],
                n: [0.0, 1.0],
                step: 0.25,
            })
            .collect();
        // The march: each step clears its disc beyond the last one's.
        let mut marched_stock = before.clone();
        let mut marched = Marched {
            points: Vec::new(),
            lambdas: Vec::new(),
            removed: Vec::new(),
            advance: Vec::new(),
        };
        for (k, s) in samples.iter().enumerate() {
            let p = [s.g[0], 0.7];
            let cells = match marched.points.last() {
                Some(&q) => marched_stock.crescent_clear(fine(p), fine(q), r / c),
                None => marched_stock.disc_clear(fine(p)[0], fine(p)[1], r / c),
            };
            marched.removed.push(cells as f64 * c * c);
            marched.advance.push(if k == 0 { 0.0 } else { 0.25 });
            marched.lambdas.push(0.7);
            marched.points.push(p);
        }
        let near = |x0: f64, x1: f64| {
            let points = &marched.points;
            move |k: usize| (x0 - r..=x1 + r).contains(&points[k][0])
        };
        let (first_crumb, middle, last_crumb) = (near(0.5, 1.0), near(8.0, 12.0), near(20.0, 20.5));
        // Both crumbs lose stock to the march, and only the middle engages.
        let removed = |within: &dyn Fn(usize) -> bool| {
            (0..samples.len())
                .filter(|&k| within(k))
                .map(|k| marched.removed[k])
                .sum::<f64>()
        };
        assert!(removed(&first_crumb) > 0.0 && removed(&last_crumb) > 0.0);
        let engaged: Vec<bool> = (0..samples.len())
            .map(|k| middle(k) && marched.removed[k] > 0.0)
            .collect();
        for carry in [false, true] {
            let mut planner = Planner {
                r,
                w: 0.5,
                standoff: 0.0,
                wall_clearance: 0.0,
                c,
                cg,
                origin,
                material: marched_stock.clone(),
                domain: Domain::new(cw, ch, &[], 1.0),
                blocked: vec![false; cw * ch],
                components: Vec::new(),
                cw,
                ch,
                helix_discs: Vec::new(),
                compact: Vec::new(),
                entry_from: 0,
                scratch: link::Scratch::default(),
                rollout: None,
                out: Output::default(),
            };
            let dm = Field {
                width: cw,
                height: ch,
                values: vec![0.0; cw * ch],
            };
            let pos = carry.then_some([0.0, 0.0]);
            planner.emit(
                &samples, false, &marched, &engaged, pos, carry, &dm, 0.0, &before,
            );
            let stock = &planner.material;
            assert!(has(&before, [0.75, 1.65]) && has(&before, [20.25, 1.65]));
            // The crumb a carried pass ran through is cut; the other stays.
            assert_eq!(has(stock, [0.75, 1.65]), !carry, "carry {carry}");
            assert!(has(stock, [20.25, 1.65]), "carry {carry}");
            // The middle strip is cut within the tool's reach, not beyond.
            assert!(!has(stock, [10.0, 1.6]) && has(stock, [10.0, 1.8]));
            let cuts: Vec<P> = planner
                .out
                .motions
                .iter()
                .filter(|m| m.kind == Kind::Cut)
                .flat_map(|m| m.points.clone())
                .collect();
            // Nothing is emitted within reach of the last crumb, and no step
            // but the engaged ones is loaded.
            assert!(cuts.iter().all(|p| p[0] < 20.0 - r - 0.1), "carry {carry}");
            assert_eq!(cuts.iter().any(|p| p[0] < 1.0 + r), carry);
            let loaded = engaged.iter().filter(|e| **e).count();
            assert_eq!(planner.out.load.len(), loaded);
        }
    }
}
