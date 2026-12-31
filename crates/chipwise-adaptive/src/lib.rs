//! Continuous adaptive clearing of one level. See `DESIGN.md`.

mod bitmap;
mod continuous;
mod field;
mod guide;
mod link;

use bitmap::Bitmap;
pub use continuous::{
    TransitCost, continuous_width, plan_continuous, plan_from_opening, plan_with_entry_error,
};
pub use field::P;
use field::{Domain, Field, distance};
use guide::Guide;

/// Coarse cells are this many fine cells wide.
const COARSE: usize = 4;
/// Offset of guides from cutter contact in coarse cells.
const STANDOFF_CELLS: f64 = 2.5;
/// Guide nodes keep this many coarse cells inside the domain.
const GUIDE_MARGIN_CELLS: f32 = 0.75;
/// Tool centres keep this far (mm) inside the domain.
const WALL_MARGIN: f64 = 0.01;
/// Work limit for generating adaptive passes on a level.
pub const MAX_PASSES: usize = 20_000;
/// The planning window reaches this far past the material: tool radii
/// plus millimetres.
const WINDOW_RADII: f64 = 4.0;
const WINDOW_MM: f64 = 8.0;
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
/// Smallest round entry orbit, in tool radii.
const MIN_ORBIT: f64 = 0.25;
/// Largest round entry orbit, in tool radii.
const MAX_ORBIT: f64 = 0.9;

/// A round entry orbit of 72 chords that ends exactly where it starts. The
/// sine of a whole turn is not quite zero, so a last point worked out from
/// the angle misses the first by a rounding error whenever the centre is
/// near an axis, and the orbit would not be a closed loop.
fn round_orbit(centre: P, orbit: f64) -> Motion {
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
    Motion {
        kind: Kind::Helix,
        lead_ins: Vec::new(),
        points,
        circle: Some(Circle {
            centre,
            radius: orbit,
        }),
    }
}
/// Places tried for a racetrack entry in a pocket whose widest point has
/// no room for one.
const SLOT_ENTRY_TRIES: usize = 64;
/// Smallest half-width of a racetrack entry, mm.
const MIN_SLOT_HALF: f64 = 0.1;
/// How far a racetrack entry runs each way from its centre, in tool radii.
const SLOT_REACH: f64 = 2.0;
/// Link resampling, mm.
const LINK_SPACING: f64 = 0.5;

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
    /// Minimum free width (mm) for cutting guides. With no override,
    /// a front can advance into any legal strip. Independent entries
    /// always use at least the minimum orbit diameter for grouping.
    pub min_clearing_width: Option<f64>,
    /// Requested wall clearance (mm) for stay-down links and entries.
    /// The default applies only the planner's geometric margins.
    pub link_clearance: Option<f64>,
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

/// Source geometry of one counterclockwise lap. Its equally spaced
/// inscribed chords are retained as an independently checked alternative.
#[derive(Clone, Copy, Debug)]
pub struct Circle {
    pub centre: P,
    pub radius: f64,
}

#[derive(Clone)]
pub struct Motion {
    pub kind: Kind,
    pub points: Vec<P>,
    /// Alternative starts for this cut only, relative to the unchanged
    /// prefix. A host may offer a checked arrival and a short cutting
    /// stroke from one of these sites to the first point. A descent on
    /// that stroke must also satisfy its ramp policy. These points grant
    /// no clearance. Only the actual accepted path changes stock.
    pub lead_ins: Vec<P>,
    /// Present only for a round opening certified in the centre domain.
    /// A racetrack or a chord-only opening is also tagged as a helix.
    pub circle: Option<Circle>,
}

fn motion(kind: Kind, points: Vec<P>) -> Motion {
    Motion {
        kind,
        lead_ins: Vec::new(),
        points,
        circle: None,
    }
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
    /// Route searches rejected by the final clearance check.
    pub lifted_for_contact: usize,
    pub cell: f64,
}

struct Sample {
    g: P,
    n: P,
    /// Path length from the previous sample, at full depth.
    step: f64,
}

struct Racetrack {
    points: Vec<P>,
    half_width_cells: usize,
    span_steps: usize,
}

struct Opening {
    orbit: Motion,
    second: Option<P>,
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
    /// Exact opening discs by containing cell, with centre and radius in mm.
    compact: Vec<(usize, P, f64)>,
    scratch: link::Scratch,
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
        // Farthest point as a fraction of the chord tolerance.
        let mut worst = (0.0f64, a);
        for (k, p) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = sub(*p, pa);
            let t = if len2 > 0.0 {
                ((d[0] * e[0] + d[1] * e[1]) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let off = chipwise_trig::hypot(d[0] - t * e[0], d[1] - t * e[1]) / tolerance;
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

/// A lower bound on the enclosing radius of a closed entry in the
/// tool-centre domain. Racetracks may be narrower than a round entry,
/// but must have at least the same perimeter. A convex loop inside a
/// disc cannot be longer than its circumference. This bound omits grid
/// margins and is for ruling out an entry, never for accepting one.
pub fn min_entry_radius(radius: f64, link_clearance: f64) -> f64 {
    MIN_ORBIT * radius + link_clearance
}

/// Conservative round-entry radius for the tool-centre domain at the
/// default pitch. Includes the wall inset and one coarse cell for grid
/// phase. A compact pocket can also qualify by exact inscribed radius.
pub fn min_helix_room(radius: f64, link_clearance: f64) -> f64 {
    let cg = radius / 128.0 * COARSE as f64;
    min_entry_radius(radius, link_clearance.max(WALL_MARGIN + cg)) + cg
}

/// Suggested free width (mm) for callers sizing tools or explicitly
/// limiting guides. [plan_continuous] imposes no such minimum by default.
pub fn min_clearing_width(radius: f64) -> f64 {
    (0.5 * radius).max((0.75 * radius).min(3.0))
}

/// Allow two coarse cells for grid phase when sizing a straight strip
/// for an explicit guide width at the default pitch. Entry fit and
/// engagement still depend on the domain and incoming stock.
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

/// Prepare the entry components before allowing guides into narrower gaps.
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
        w: continuous_width(r, input.width_of_cut),
        standoff: STANDOFF_CELLS * cg,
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
        compact: Vec::new(),
        scratch: link::Scratch::default(),
        out: Output {
            cell: c,
            ..Output::default()
        },
    };
    planner.out.target_area = planner.material.count() as f64 * c * c;
    // Correct subcell openings near the minimum entry size.
    let inset = planner.wall_clearance.max(WALL_MARGIN + cg);
    let minimum = (0.5 * min_width).max(inset + MIN_ORBIT * r);
    let limit = minimum + cg;
    for ring in &input.domain {
        let (lo, hi) = bounds(std::slice::from_ref(ring));
        planner.open_compact(ring, lo, hi, minimum, limit);
    }
    planner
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

    fn stations(&self, guide: &Guide, start: usize, step: f64) -> Vec<Sample> {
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

    /// The nearest grid node can miss a compact pocket's opening by a
    /// fraction of a cell. Try the polygon bounds centre if its inscribed
    /// disc fits the full domain and spans the pocket within one cell.
    fn open_compact(&mut self, ring: &[P], lo: P, hi: P, minimum: f64, limit: f64) {
        if lo[0] > hi[0] || lo[1] > hi[1] {
            return;
        }
        let centre = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        let span = ring.iter().map(|&p| dist(centre, p)).fold(0.0, f64::max);
        if span < minimum || span > limit + self.cg {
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
        if radius < minimum || span > radius + self.cg {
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
            return motion(Kind::Lift, vec![from, to]);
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
                return motion(Kind::Lift, vec![from, to]);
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
        motion(Kind::Link, points)
    }

    /// Entry loop for a pocket too narrow for a round orbit: a racetrack
    /// along the longest clear line through `centre`.
    fn slot_entry(&self, centre: P, room: f64, inset: f64) -> Option<Racetrack> {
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
        Some(Racetrack {
            points,
            // Rank by the swept radius over the cutter radius, rounded
            // to whole cells. Preserve the sum before rounding at ties.
            half_width_cells: ((self.r + half - self.r) / self.cg).round() as usize,
            span_steps: (span / (0.5 * self.cg)).ceil().max(1.0) as usize,
        })
    }

    /// The roomiest racetrack entry anywhere in the pocket of node `n`, for
    /// when its widest point has no room for one: a banana-shaped pocket is
    /// widest in a blob where every line is short, and has its long clear
    /// line somewhere narrower.
    fn slot_entry_elsewhere(&self, dm: &Field, n: usize, inset: f64) -> Option<Racetrack> {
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
            .max_by_key(|entry| (entry.half_width_cells, entry.span_steps))
    }

    /// In a long, wide chamber the first spiral stops at the nearer
    /// walls. A second core at the other end can clear another set of
    /// closed laps instead of repeatedly returning across the chamber.
    /// Prefer the farthest equally roomy spot in this component. Require
    /// room for another cutter diameter beyond the first inscribed disc
    /// and a wide corridor between the two centres.
    fn second_core(&self, n: usize, centre: P, clearance: f64) -> Option<P> {
        if clearance <= 2. * self.r {
            return None;
        }
        let start = self.coarse(centre);
        let mut distance = (clearance + 2. * self.r) / self.cg;
        let mut end = None;
        for (m, &room) in self.domain.field.values.iter().enumerate() {
            if room != self.domain.field.values[n] || self.components[m] != self.components[n] {
                continue;
            }
            let p = [(m % self.cw) as f64 + 0.5, (m / self.cw) as f64 + 0.5];
            let d = dist(start, p);
            if d > distance {
                distance = d;
                end = Some(p);
            }
        }
        let end = end?;
        let margin = (0.5 * clearance).max(self.wall_clearance + MAX_ORBIT * self.r);
        self.domain
            .contains_chord(start, end, margin / self.cg, 0.001 / self.cg)
            .then(|| self.world(end))
    }

    /// Find an entry in a component unreachable from air.
    fn entry_orbit(&mut self, dm: &Field, free_level: f32) -> Option<Opening> {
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
            let orbit = (MAX_ORBIT * self.r).min(room);
            let entry = if orbit >= MIN_ORBIT * self.r {
                round_orbit(centre, orbit)
            } else if let Some(entry) = self.slot_entry(centre, room, inset) {
                motion(Kind::Helix, entry.points)
            } else if let Some(entry) = self.slot_entry_elsewhere(dm, n, inset) {
                motion(Kind::Helix, entry.points)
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
            let second = if room >= MAX_ORBIT * self.r {
                self.second_core(n, centre, clearance)
            } else {
                None
            };
            return Some(Opening {
                orbit: entry,
                second,
            });
        }
    }
}
