//! A transition begins with the last loaded chord and ends with the first
//! new bite. Nothing in between may depend on stock removed by that bite.
use super::*;
mod bridge;

// Keep the cutting seam within 60 degrees. Cleared routes may take a
// tighter bend, but never reverse at a junction.
const CUT_COSINE: f64 = 0.5;
const TRAVEL_COSINE: f64 = 0.05;

fn cubic(a: P, b: P, c: P, d: P, n: usize) -> Vec<P> {
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let u = 1. - t;
            let mix = |k: usize| {
                (u * u * u) * a[k] + 3. * u * t * (u * b[k] + t * c[k]) + (t * t * t) * d[k]
            };
            [mix(0), mix(1)]
        })
        .collect()
}

fn bend(a: P, b: P, c: P) -> f64 {
    dot(unit(sub(b, a)), unit(sub(c, b)))
}

/// Round the two changes of direction separately. Tangents at the edge of
/// a long return need not force a wide arc across the whole cleared region.
fn rollout(a: P, u: P, b: P, v: P, guard: f64, arm: f64) -> Option<Vec<P>> {
    let d = dist(a, b);
    if d < guard * 3. {
        return None;
    }
    let axis = unit(sub(b, a));
    let advance = guard * 1.12;
    let width = guard * arm;
    let start = offset(offset(a, u, width), axis, advance);
    let end = offset(offset(b, v, -width), axis, -advance);
    let tangent = unit(sub(end, start));
    if dot(tangent, axis) < 0.7 {
        return None;
    }
    let mut path = cubic(
        a,
        offset(a, u, width * 0.55),
        offset(start, tangent, -advance * 0.55),
        start,
        3,
    );
    path.extend(cubic(
        end,
        offset(end, tangent, advance * 0.55),
        offset(b, v, -width * 0.55),
        b,
        3,
    ));
    Some(path)
}

fn worst_turn(path: &[P]) -> f64 {
    path.windows(3)
        .map(|p| bend(p[0], p[1], p[2]))
        .fold(1., f64::min)
}

struct Transition {
    path: Vec<P>,
    fast: Option<(usize, usize)>,
    cost: f64,
    resume: usize,
}

impl Transition {
    fn into_motions(mut self, head: &[P]) -> Vec<Motion> {
        self.path.extend_from_slice(&head[self.resume + 1..]);
        if let Some((a, b)) = self.fast {
            vec![
                motion(Kind::Cut, self.path[..=a].to_vec()),
                motion(Kind::Link, self.path[a..=b].to_vec()),
                motion(Kind::Cut, self.path[b..].to_vec()),
            ]
        } else {
            vec![motion(Kind::Cut, self.path)]
        }
    }
}

impl Planner {
    fn link_margin(&self) -> f64 {
        LINK_MARGIN_SHARE * self.standoff
    }
    fn guard(&self) -> f64 {
        self.wall_clearance.max(self.link_margin())
    }

    fn available(&self, path: &[P], margin: f64) -> bool {
        let r = (self.r + margin) / self.c;
        let inset = if margin > 0. {
            self.wall_clearance.max(WALL_MARGIN)
        } else {
            WALL_MARGIN
        };
        path.windows(2).all(|p| {
            self.domain.contains_chord(
                self.coarse(p[0]),
                self.coarse(p[1]),
                inset / self.cg,
                0.001 / self.cg,
            ) && self
                .material
                .contact(self.fine(p[0]), self.fine(p[1]), r)
                .cells
                == 0
        })
    }

    /// A free middle may travel faster. Keep the roll off and the approach
    /// at cutting feed until the travel clearance holds on the entire chord.
    fn crossing(&self, path: &[P], margin: f64) -> Option<(usize, usize)> {
        let mut start = 0;
        let mut best = None;
        let mut length = 0.;
        let mut longest = self.standoff;
        for (i, pair) in path.windows(2).enumerate() {
            if self.available(pair, margin) {
                length += dist(pair[0], pair[1]);
                if length > longest {
                    best = Some((start, i + 1));
                    longest = length;
                }
            } else {
                length = 0.;
                start = i + 1;
            }
        }
        best
    }

    /// A return may replace the approach and a prefix of the next bite.
    /// Test its actual chronology, then require that it covers the original
    /// prefix. Every remaining chord sees a subset of its trial material.
    fn covers(&self, path: &[P], replaced: &[P], trial: &mut Trial) -> bool {
        if replaced.len() < 2 {
            return self.available(path, 0.);
        }
        let radius = self.r / self.c;
        let ok = path.windows(2).all(|p| {
            self.legal(p[0], p[1])
                && trial.sweep(self.fine(p[0]), self.fine(p[1]), radius).width <= self.width_limit()
        }) && replaced.windows(2).all(|p| {
            trial
                .stock
                .contact(self.fine(p[0]), self.fine(p[1]), radius)
                .cells
                == 0
        });
        trial.discard(&self.material);
        ok
    }

    fn nearby(
        &self,
        tail: &[P],
        head: &[P],
        first: usize,
        control: &Control<'_>,
        trial: &mut Trial,
    ) -> Option<Transition> {
        let a = tail[tail.len() - 1];
        let prev = tail[tail.len() - 2];
        let u = unit(sub(a, prev));
        let mut best: Option<Transition> = None;
        // Price through the same chord after re-engagement, regardless of
        // where we resume. Test tangent rolls, whole curves and direct joins.
        let horizon = (first + 3).min(head.len() - 1);
        let mut options = [
            first,
            (first + 1).min(horizon - 1),
            first.saturating_sub(1),
            0,
        ];
        options.sort_unstable();
        for (index, &resume) in options.iter().enumerate().rev() {
            if index > 0 && options[index - 1] == resume {
                continue;
            }
            if resume < first && best.is_some() {
                break;
            }
            let b = head[resume];
            let v = unit(sub(head[resume + 1], b));
            let d = dist(a, b);
            if d > self.r * 3. || d < 1e-7 {
                continue;
            }
            let guard = self.guard();
            let mut offer = |path: Vec<P>, crossing: Option<(usize, usize)>| {
                let mut priced = vec![prev];
                priced.extend_from_slice(&path);
                priced.extend_from_slice(&head[resume + 1..=horizon]);
                let worst = worst_turn(&priced);
                if worst < CUT_COSINE
                    || !self.covers(&path, &head[first.min(resume)..=resume], trial)
                {
                    return;
                }
                let mut seconds = (control.seconds)(&priced, 0..0);
                let fast = crossing
                    .or_else(|| self.crossing(&path, guard))
                    .filter(|&(i, j)| {
                        let alternative = (control.seconds)(&priced, i + 1..j + 1);
                        if alternative < seconds {
                            seconds = alternative;
                            true
                        } else {
                            false
                        }
                    });
                let cost = seconds * (1. + (1. - worst) * 0.35);
                if cost.is_finite() && best.as_ref().is_none_or(|old| cost < old.cost) {
                    best = Some(Transition {
                        path,
                        fast,
                        cost,
                        resume,
                    });
                }
            };
            offer(vec![a, b], None);
            for arm in [0.4, 0.75, 1.4] {
                if let Some(path) = rollout(a, u, b, v, guard, arm)
                    && self.available(&path[3..=4], guard)
                {
                    offer(path, Some((3, 4)));
                }
            }
            for factor in [0.22, 0.45] {
                offer(
                    cubic(
                        a,
                        offset(a, u, d * factor),
                        offset(b, v, -d * factor),
                        b,
                        10,
                    ),
                    None,
                );
            }
        }
        best
    }

    pub(super) fn emit_continuous(&mut self, motion: Motion) {
        if motion.points.len() < 2 {
            return;
        }
        if motion.kind == Kind::Cut
            && let Some(m) = self
                .out
                .motions
                .last_mut()
                .filter(|m| m.kind == Kind::Cut && m.points.last() == motion.points.first())
        {
            m.points.extend_from_slice(&motion.points[1..]);
        } else {
            self.out.motions.push(motion);
        }
    }

    pub(super) fn connect(
        &mut self,
        run: &advance::Run,
        control: &Control<'_>,
        dm: &Field,
        free: f32,
        trial: &mut Trial,
    ) -> Result<Vec<Motion>, String> {
        let points = &run.points[..(run.last + 2).min(run.points.len())];
        let Some(tail) = self.out.motions.last() else {
            return Ok(vec![motion(Kind::Cut, points.to_vec())]);
        };
        if tail.points.last() == points.first() {
            return Ok(vec![motion(Kind::Cut, points.to_vec())]);
        }
        let local = self.nearby(&tail.points, points, run.first, control, trial);
        control.check()?;
        if let Some(join) = local {
            return Ok(join.into_motions(points));
        }
        self.bridge(&points[run.first..], dm, free, trial, control)
    }
}

fn motion(kind: Kind, points: Vec<P>) -> Motion {
    Motion {
        kind,
        points,
        plain: None,
    }
}
