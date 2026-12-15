//! A short final front in a corner may be too small to march on its own.
//! Revisit a two-chord turn only where the existing pass itself proves the
//! return is empty and bounds engagement on the new cut.

use super::*;

fn offset(p: P, d: P, s: f64) -> P {
    [p[0] + s * d[0], p[1] + s * d[1]]
}

fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

impl Planner {
    pub(super) fn revisit_corners(&self, points: &mut Vec<P>, left: &mut Bitmap) -> Option<Vec<P>> {
        let mut plain = None;
        let mut i = 0;
        while let Some(&[before, p, mid, q, after]) = points[i..].first_chunk::<5>() {
            i += 1;
            let Some(path) = self.corner_loop(before, p, mid, q, after) else {
                continue;
            };
            // A later pass may already reach this corner. Consult whole-level
            // accounting for useful work only, never as clearance evidence.
            let rc = self.r / self.c;
            if !path[2..5].iter().any(|&x| {
                let [u, v] = self.fine(x);
                left.disc_count(u, v, rc) as f64 * self.c * self.c >= MIN_CLOSE_AREA
            }) {
                continue;
            }
            for &x in &path {
                let [u, v] = self.fine(x);
                left.disc_clear(u, v, rc);
            }
            // Keep the original sweep through q and the start of its exit.
            // Resume at q in the original direction. Do not simplify again.
            plain.get_or_insert_with(|| points.clone());
            points.splice(i + 3..i + 3, path);
            i += 3 + path.len();
        }
        plain
    }

    fn corner_loop(&self, before: P, p: P, mid: P, q: P, after: P) -> Option<[P; 6]> {
        if dist(p, q) > CORNER_CHORD || dist(q, after) <= STEP {
            return None;
        }
        let incoming = unit(sub(p, before));
        let outgoing = unit(sub(after, q));
        let turn = cross(incoming, outgoing);
        if turn < 0.5 {
            return None;
        }
        let clearance = |x| self.domain.clearance(self.coarse(x)) * self.cg;
        let wall = clearance(p).max(clearance(q));
        if wall > WALL_BAND || clearance(mid) < wall + CORNER_DEPTH {
            return None;
        }
        // Intersect the two wall runs to get a quadratic control point.
        // Never drive the cutter to that intersection.
        let across = sub(q, p);
        let a = cross(across, outgoing) / turn;
        let b = cross(incoming, across) / turn;
        if a < CORNER_DEPTH || b < CORNER_DEPTH || a.max(b) > CORNER_CHORD {
            return None;
        }
        let control = offset(p, incoming, a);
        let curve = |t: f64| {
            offset(
                offset(control, incoming, -a * (1. - t).powi(2)),
                outgoing,
                b * t * t,
            )
        };
        let exit = offset(q, outgoing, STEP);
        let path = [exit, p, curve(0.25), curve(0.5), curve(0.75), q];
        // Include the shared exit, since the disc at its far end is a
        // witness. The original marched endpoints can sit very close to
        // WALL_MARGIN. Reduce the minimum proof step, never the margin.
        if !path
            .windows(2)
            .chain(std::iter::once([q, exit].as_slice()))
            .all(|w| {
                self.domain.contains_chord(
                    self.coarse(w[0]),
                    self.coarse(w[1]),
                    WALL_MARGIN / self.cg,
                    WALL_TOLERANCE * 0.01 / self.cg,
                )
            })
        {
            return None;
        }
        // Return across the bend. The end discs have already been cut.
        // Split the connecting rectangle along its centreline. A single
        // previous disc covering all four vertices covers that whole half.
        let d = unit(sub(p, exit));
        let left = [-d[1], d[0]];
        let covers = |c: P, x: P| dist(c, x) < self.r - WALL_TOLERANCE;
        for s in [-self.r, self.r] {
            if ![before, mid, q].iter().any(|&c| {
                [exit, p]
                    .iter()
                    .all(|&x| covers(c, x) && covers(c, offset(x, left, s)))
            }) {
                return None;
            }
        }
        // Leave only the programmed climb sector exposed, from the right
        // normal towards travel. The rest of the leading semicircle must
        // be inside one prior cutter disc. Two equal discs intersect on
        // the circumference in a single arc shorter than a semicircle, so
        // covering the two limiting radii covers every direction between.
        // For each direction the point travels on a straight line inside
        // that same convex disc between the ends of this chord.
        let cos = (1. - self.w / self.r).clamp(0., 1.);
        let sin = (1. - cos * cos).sqrt();
        for w in path[1..].windows(2) {
            let [x, y] = unit(sub(w[1], w[0]));
            let side = [-y, x];
            let limit = [x * sin + y * cos, y * sin - x * cos];
            if ![q, exit].iter().any(|&c| {
                w.iter().all(|&at| {
                    covers(c, offset(at, side, self.r)) && covers(c, offset(at, limit, self.r))
                })
            }) {
                return None;
            }
        }
        Some(path)
    }
}
