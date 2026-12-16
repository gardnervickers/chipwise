use super::*;

#[derive(Default)]
pub(super) struct Run {
    pub points: Vec<P>,
    pub complete: bool,
    pub cells: u64,
    /// Anchor before the first loaded move and endpoint of the last one.
    pub first: usize,
    pub last: usize,
}

impl Planner {
    /// A long chord may replace collinear stations before we cut them.
    /// The guide only nominates a span. Stock and domain still decide
    /// whether the shortcut works. Keep ramping in at the original pitch.
    fn stride(&self, samples: &[Sample], lambda: f64) -> usize {
        if samples.len() < 3 || lambda < self.standoff {
            return 1;
        }
        let a = &samples[0];
        // Bound both the turning of the guide and its deviation from a
        // chord. Across a straight span we can take one long step. Where a
        // tight bend puts the stock on the inside we keep every station.
        let tolerance = self.c.min(self.w * 0.1);
        let mut end = 1;
        for (j, b) in samples.iter().enumerate().skip(2) {
            let delta = sub(b.g, a.g);
            let along = dot(delta, [a.n[1], -a.n[0]]).abs();
            if along > 8. * self.r
                || dot(delta, a.n).abs() > tolerance * 3.
                || dot(b.n, a.n) < 0.9975
            {
                break;
            }
            end = j;
        }
        end
    }

    fn advance_to(
        &self,
        stock: &Bitmap,
        p: P,
        s: &Sample,
        lambda: f64,
        step: f64,
    ) -> Option<(P, f64)> {
        let radius = self.r / self.c;
        let width = self.width_limit();
        let cap = self.standoff + 2. * self.w;
        let at = |l| offset(s.g, s.n, l);
        let from = self.fine(p);
        let ok = |l| stock.contact(from, self.fine(at(l)), radius).width <= width;
        let mut upper = (lambda + step).min(cap);
        let clear = self.domain.clearance(self.coarse(at(upper))) * self.cg >= WALL_MARGIN;
        if !clear {
            let (mut lo, mut hi) = (0., upper);
            for _ in 0..18 {
                let mid = (lo + hi) / 2.;
                if self.domain.clearance(self.coarse(at(mid))) * self.cg >= WALL_MARGIN + 0.0015 {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            upper = lo;
        }
        let l = if ok(upper) {
            upper
        } else {
            let lambda = lambda.min(upper);
            let (mut l, mut hi) = (0., upper);
            if ok(lambda) {
                l = lambda
            } else {
                hi = lambda
            }
            for _ in 0..8 {
                let mid = (l + hi) / 2.;
                if ok(mid) { l = mid } else { hi = mid }
            }
            if l == 0. && !ok(l) {
                return None;
            }
            l
        };
        let q = at(l);
        self.legal(p, q).then_some((q, l))
    }

    /// A front can meet a wall nearly head on. Replace the end of its last
    /// linear bite with a tangent roll into swept space. Recheck engagement
    /// from *before* that bite. Any tiny residual change is real material
    /// when the next front is extracted.
    pub(super) fn roll_exit(&self, run: &mut Run, trial: &mut Trial) {
        if run.last < run.first + 2 || run.last + 1 < run.points.len() {
            return;
        }
        let b = run.points[run.last];
        let a = run.points[run.last - 1];
        let u = unit(sub(b, a));
        let radius = self.r / self.c;
        let reach = (self.r * self.c).sqrt();
        let room = |q| self.domain.clearance(self.coarse(q)) * self.cg;
        if room(b) > reach || room(offset(b, u, reach)) > WALL_MARGIN {
            return;
        }
        let gradient = |axis| room(offset(b, axis, self.c)) - room(offset(b, axis, -self.c));
        let inward = unit([gradient([1., 0.]), gradient([0., 1.])]);
        let v = [inward[1], -inward[0]];
        if dot(inward, u) > -0.5 {
            return;
        }
        let span = reach.min(2. * self.cg).min(dist(a, b));
        let from = offset(b, u, -span);
        for pair in run.points[..run.last].windows(2) {
            trial.sweep(self.fine(pair[0]), self.fine(pair[1]), radius);
        }
        let mut path = vec![a];
        if dist(a, from) > self.c * 0.25 {
            path.push(from)
        }
        let p = *path.last().unwrap();
        let to = offset(b, v, span);
        for j in 1..=4 {
            let t = j as f64 / 4.;
            let along =
                |k: usize| (1. - t).powi(2) * p[k] + 2. * t * (1. - t) * b[k] + t * t * to[k];
            path.push([along(0), along(1)]);
        }
        let ok = path.windows(2).all(|ab| {
            self.legal(ab[0], ab[1])
                && trial
                    .sweep(self.fine(ab[0]), self.fine(ab[1]), radius)
                    .width
                    <= self.width_limit()
        }) && trial
            .stock
            .contact(self.fine(a), self.fine(b), radius - COARSE as f64)
            .cells
            == 0;
        trial.discard(&self.material);
        if ok {
            run.points.pop();
            run.points.extend_from_slice(&path[1..]);
            run.last = run.points.len() - 1;
        }
    }

    pub(super) fn advance(
        &self,
        trial: &mut Trial,
        samples: &[Sample],
        carry: Option<P>,
        control: &Control<'_>,
    ) -> Result<Run, String> {
        let mut run = Run::default();
        let radius = self.r / self.c;
        let mut p = carry.unwrap_or(samples[0].g);
        if trial
            .stock
            .contact(self.fine(p), self.fine(p), radius)
            .cells
            != 0
        {
            return Ok(run);
        }
        let mut lambda =
            dot(sub(p, samples[0].g), samples[0].n).clamp(0., self.standoff + 2. * self.w);
        run.points.push(p);
        let mut i = 0;
        while i + 1 < samples.len() {
            control.check()?;
            let mut stride = if i == 0 {
                1
            } else {
                self.stride(&samples[i..], lambda)
            };
            let candidate = loop {
                let s = &samples[i + stride];
                let leg = self.advance_to(&trial.stock, p, s, lambda, s.step);
                // A straight front can span an opening. If a long chord
                // misses the stock, inspect the interior before declaring
                // this part of the front finished.
                if stride == 1
                    || leg.is_some_and(|(q, l)| {
                        (l - lambda).abs() <= self.c * 3.
                            && trial
                                .stock
                                .contact(self.fine(p), self.fine(q), radius)
                                .cells
                                > 0
                    })
                {
                    break leg;
                }
                stride /= 2;
            };
            i += stride;
            let Some((q, l)) = candidate else {
                let g = samples[i].g;
                if run.cells == 0
                    && trial
                        .stock
                        .contact(self.fine(g), self.fine(g), radius)
                        .cells
                        == 0
                {
                    p = g;
                    run.points.clear();
                    run.points.push(p);
                    lambda = 0.;
                    continue;
                }
                break;
            };
            lambda = l;
            if dist(p, q) < self.c * 0.25 {
                continue;
            }
            let previous = run.points.iter().rev().nth(1).copied().or_else(|| {
                if carry != Some(p) {
                    return None;
                }
                self.out.motions.last()?.points.iter().rev().nth(1).copied()
            });
            if let Some(prev) = previous
                && dot(unit(sub(p, prev)), unit(sub(q, p))) < 0.35
            {
                if run.cells > 0 {
                    break;
                }
                if carry == Some(p) {
                    continue;
                }
            }
            let contact = trial.sweep(self.fine(p), self.fine(q), radius);
            if contact.cells > 0 {
                if run.cells == 0 {
                    run.first = run.points.len() - 1
                }
                run.last = run.points.len();
                run.cells += contact.cells;
            }
            run.points.push(q);
            p = q;
        }
        run.complete = i + 1 == samples.len();
        Ok(run)
    }
}
