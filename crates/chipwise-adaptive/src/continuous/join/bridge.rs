//! A transition can span much more than the local cut. Leave the
//! surface, transit in air and approach the next cut. Every connection
//! retains the incoming and outgoing chord for pricing and turn checks.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Arm {
    Exit,
    Entry,
}

impl Planner {
    /// The cutter can leave the last cut into either clear side. Keep
    /// multiple landing tangents until the direction across the gap is known.
    /// Reversing the entry preserves which side of that cut is clear.
    fn releases(&self, p: P, tangent: P, arm: Arm, trial: &mut Trial) -> Vec<Vec<P>> {
        let guard = self.guard();
        let mut arms = Vec::new();
        let air = |q| self.available(&[q, q], guard);
        if air(p) {
            arms.push(vec![p])
        }
        let mut within = |route: &[P]| {
            // Generate both ends outwards, but remove material in the
            // cutting direction. A release may take a last controlled bite.
            let mut take = |a, b| {
                self.legal(a, b)
                    && trial
                        .sweep(self.fine(a), self.fine(b), self.r / self.c)
                        .width
                        <= self.width_limit()
            };
            let ok = match arm {
                Arm::Exit => route.windows(2).all(|ab| take(ab[0], ab[1])),
                Arm::Entry => route.windows(2).rev().all(|ab| take(ab[1], ab[0])),
            };
            trial.discard(&self.material);
            ok
        };
        let u = if arm == Arm::Exit {
            tangent
        } else {
            [-tangent[0], -tangent[1]]
        };
        let v = [-tangent[1], tangent[0]];
        let length = (guard + self.cg) * 2.;
        for (along, side) in [
            (1., 1.),
            (1., -1.),
            (0.5, 1.),
            (0.5, -1.),
            (0.25, 1.),
            (0.25, -1.),
        ] {
            let q = offset(offset(p, u, along * length), v, side * length);
            if !air(q) {
                continue;
            }
            let path = cubic(
                p,
                offset(p, u, 0.55 * along * length),
                offset(q, v, -0.55 * side * length),
                q,
                4,
            );
            if within(&path) {
                arms.push(path);
            } else if within(&[p, q]) {
                arms.push(vec![p, q]);
            }
        }
        let initial = guard.max(self.cg);
        for side in [1., -1.] {
            for turn in [initial, initial * 0.5] {
                let mut curve = vec![p];
                let before = arms.len();
                for i in 1..=8 {
                    let theta = i as f64 * std::f64::consts::PI / 6.;
                    let (sin, cos) = (chipwise_trig::sin(theta), chipwise_trig::cos(theta));
                    let q = offset(offset(p, u, turn * sin), v, turn * side * (1. - cos));
                    if !self.legal(*curve.last().unwrap(), q) {
                        break;
                    }
                    curve.push(q);
                    if i >= 4 && i % 2 == 0 {
                        if air(q) && within(&curve) {
                            arms.push(curve.clone());
                            continue;
                        }
                        let tangent = offset([u[0] * cos, u[1] * cos], v, side * sin);
                        let landing = offset(q, tangent, guard);
                        if air(landing) {
                            curve.push(landing);
                            if within(&curve) {
                                arms.push(curve.clone())
                            }
                            curve.pop();
                        }
                    }
                }
                if arms.len() > before {
                    break;
                }
            }
        }
        arms
    }

    /// A short turn can finish inside the travel margin even though its
    /// tangent leads into air. Look for the first guarded landing along
    /// each tangent, including straight ahead. Keep both the turn and the
    /// extension unloaded so this fallback cannot change the cutting front.
    fn extend_release(
        &self,
        p: P,
        outward: P,
        control: &Control<'_>,
    ) -> Result<Vec<Vec<P>>, String> {
        let mut arms = Vec::new();
        // Spend at most a radius per arm, probing at the guide pitch
        // (at most 32 probes even when the caller refines the stock grid).
        let step = self.cg.max(self.r / 32.);
        let guard = self.guard();
        let normal = [-outward[1], outward[0]];
        for side in [1., -1.] {
            let mut turn = vec![p];
            // One guide step per 30 degree bend, up to a half turn.
            for i in 0..=6 {
                if i == 0 && side < 0. {
                    continue;
                }
                control.check()?;
                let (sin, cos) = chipwise_trig::sin_cos(i as f64 * std::f64::consts::PI / 6.);
                let direction = offset([outward[0] * cos, outward[1] * cos], normal, side * sin);
                let start = *turn.last().unwrap();
                let next = offset(start, direction, step);
                if !self.available(&[start, next], 0.) {
                    if i == 0 {
                        continue;
                    }
                    break;
                }
                let remaining = self.r - (turn.len() - 1) as f64 * step;
                for j in 1..=32 {
                    let distance = j as f64 * step;
                    if distance > remaining {
                        break;
                    }
                    let q = offset(start, direction, distance);
                    if self.available(&[q, q], guard) {
                        // Check the whole proposed chord. A blocked prefix
                        // rules out every longer extension on this ray.
                        if j == 1 || self.available(&[start, q], 0.) {
                            let mut path = turn.clone();
                            path.push(q);
                            arms.push(path);
                        }
                        break;
                    }
                }
                if i != 0 {
                    turn.push(next);
                }
            }
        }
        Ok(arms)
    }

    // Round a tight travel bend. Keep the end chords that attach this
    // proposal to the previous and next cuts unchanged.
    fn round_bends(&self, path: &[P]) -> Vec<P> {
        let mut curve = path[..2].to_vec();
        for triple in path[1..path.len() - 1].windows(3) {
            let [a, b, c] = [triple[0], triple[1], triple[2]];
            if bend(a, b, c) > CUT_COSINE {
                curve.push(b);
                continue;
            }
            let radius = 0.42 * dist(a, b).min(dist(b, c)).min(self.r);
            let from = offset(b, unit(sub(a, b)), radius);
            let to = offset(b, unit(sub(c, b)), radius);
            curve.extend(cubic(from, b, b, to, 6));
        }
        curve.extend_from_slice(&path[path.len() - 2..]);
        curve
    }

    fn price_bridge(
        &self,
        mut path: Vec<P>,
        mut first: usize,
        mut last: usize,
        control: &Control<'_>,
    ) -> Option<Transition> {
        let mut turn = worst_turn(&path);
        if turn < TRAVEL_COSINE {
            path = self.round_bends(&path);
            turn = worst_turn(&path);
            if turn < TRAVEL_COSINE {
                return None;
            }
            // Rounding changes both the path and its feed boundaries.
            // The new end pieces must be clear and short. Don't turn
            // a long detour into fed air cutting to make a bend fit.
            let inner = &path[1..path.len() - 1];
            let (s, e) = self.crossing(inner, self.link_margin())?;
            if guide::length(&inner[..=s], false) + guide::length(&inner[e..], false) >= 2. * self.r
                || !self.available(&inner[..=s], 0.)
                || !self.available(&inner[e..], 0.)
            {
                return None;
            }
            first = s + 1;
            last = e + 1;
        } else if !self.available(&path[first..=last], self.link_margin()) {
            return None;
        }
        let cost = (control.seconds)(&path, first..last) * (2. - turn);
        // The score includes one anchor leg on either side. Emit only
        // the interior from the previous cut end to the next start.
        cost.is_finite().then(|| Transition {
            path: path[1..path.len() - 1].to_vec(),
            travel: Some((first - 1, last - 1)),
            cost,
            resume: 0,
        })
    }

    pub(super) fn bridge(
        &mut self,
        points: &[P],
        dm: &Field,
        free: f32,
        trial: &mut Trial,
        control: &Control<'_>,
    ) -> Result<Option<Transition>, String> {
        let tail = &self.out.motions.last().unwrap().points;
        let p = tail[tail.len() - 1];
        let prev = tail[tail.len() - 2];
        let q = points[0];
        let u = unit(sub(p, prev));
        let mut exits = self.releases(p, u, Arm::Exit, trial);
        if exits.is_empty() {
            exits = self.extend_release(p, u, control)?;
            if exits.is_empty() {
                return Ok(None);
            }
        }
        let mut entries = self.releases(q, unit(sub(points[1], q)), Arm::Entry, trial);
        if entries.is_empty() {
            entries = self.extend_release(q, unit(sub(q, points[1])), control)?;
        }
        let (Some(a), Some(b)) = (exits.first(), entries.first()) else {
            return Ok(None);
        };

        // A corner that looked good at either end alone can force a
        // reversal at travel feed. Price the complete connection instead.
        let mut best: Option<Transition> = None;
        for detour in [false, true] {
            let mut middle = vec![];
            if detour {
                let route = self.route_with(
                    *a.last().unwrap(),
                    *b.last().unwrap(),
                    dm,
                    free,
                    |planner, points| !planner.available(points, planner.link_margin()),
                );
                if route.kind != Kind::Link || route.points.len() < 3 {
                    break;
                }
                middle.extend_from_slice(&route.points[1..route.points.len() - 1]);
            }
            for left in &exits {
                control.check()?;
                for right in &entries {
                    let mut path = vec![prev];
                    path.extend_from_slice(left);
                    let first = path.len() - 1;
                    path.extend_from_slice(&middle);
                    let last = path.len();
                    path.extend(right.iter().rev());
                    path.push(points[1]);
                    if let Some(proposal) = self.price_bridge(path, first, last, control)
                        && best.as_ref().is_none_or(|old| proposal.cost < old.cost)
                    {
                        best = Some(proposal);
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        Ok(best)
    }
}
