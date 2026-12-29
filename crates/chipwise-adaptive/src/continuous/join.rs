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
    travel: Option<(usize, usize)>,
    cost: f64,
    resume: usize,
}

impl Transition {
    fn into_motions(mut self, head: &[P]) -> Vec<Motion> {
        self.path.extend_from_slice(&head[self.resume + 1..]);
        if let Some((a, b)) = self.travel {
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

    /// A free middle can use the return feed. Keep the roll off and approach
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
                // Clearance defines the leg's role before timing ranks the
                // paths. A slower return feed cannot turn travel into a cut.
                let travel = crossing.or_else(|| self.crossing(&path, guard));
                let legs = travel.map_or(0..0, |(i, j)| i + 1..j + 1);
                let seconds = (control.seconds)(&priced, legs);
                let cost = seconds * (1. + (1. - worst) * 0.35);
                if cost.is_finite() && best.as_ref().is_none_or(|old| cost < old.cost) {
                    best = Some(Transition {
                        path,
                        travel,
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
        let from = *tail.points.last().unwrap();
        if let Some(bridge) = self.bridge(&points[run.first..], dm, free, trial, control)? {
            return Ok(bridge.into_motions(&points[run.first..]));
        }
        // A lift has no priced bridge into the first bite. Keep the
        // checked approach from the guide so the descent lands back in
        // cleared space. The last unloaded station can graze a cell edge
        // and fail the host's stock check. Replay the whole approach at
        // cutting feed along with the rest of this run.
        Ok(vec![
            motion(Kind::Lift, vec![from, points[0]]),
            motion(Kind::Cut, points.to_vec()),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unloaded_return_is_travel_even_when_requested_slower_than_cutting() {
        let input = Input {
            radius: 1.,
            width_of_cut: 0.3,
            domain: vec![vec![[0., 0.], [9., 0.], [9., 7.], [0., 7.]]],
            material: vec![vec![[6.5, 1.], [8., 1.], [8., 4.], [6.5, 4.]]],
            cell: Some(0.05),
            min_clearing_width: None,
            link_clearance: Some(0.2),
        };
        let planner = prepare(&input, window(&input).unwrap(), 0.);
        let mut trial = Trial::new(&planner.material);
        let tail = [[1., 3.], [2., 3.]];
        let head = [[5., 3.], [6., 3.]];
        for factor in [0.5, 1., 2.] {
            let control = Control {
                cancelled: &|| false,
                seconds: &|points, link| {
                    points
                        .windows(2)
                        .enumerate()
                        .map(|(i, p)| {
                            dist(p[0], p[1]) * if link.contains(&i) { factor } else { 1. }
                        })
                        .sum()
                },
            };
            let join = planner
                .nearby(&tail, &head, 0, &control, &mut trial)
                .unwrap();
            let motions = join.into_motions(&head);
            let link = motions
                .iter()
                .find(|m| m.kind == Kind::Link)
                .unwrap_or_else(|| panic!("missing travel at cost factor {factor}"));
            assert!(planner.available(&link.points, planner.guard()));
            assert_eq!(motions.last().unwrap().points.last(), head.last());
        }
    }

    #[test]
    fn a_lift_preserves_the_checked_approach_to_the_first_bite() {
        // Two disconnected narrow centre domains force the tool to lift.
        // At the first loaded chord the tool is tangent to a stock corner.
        // Its guide starts further back, with room for the descent.
        let input = Input {
            radius: 1.,
            width_of_cut: 0.3,
            domain: vec![
                vec![[0., -0.2], [2., -0.2], [2., 0.2], [0., 0.2]],
                vec![[9., -0.2], [14., -0.2], [14., 0.2], [9., 0.2]],
            ],
            material: vec![vec![[12.6, -2.], [15., -2.], [15., -0.8], [12.6, -0.8]]],
            cell: Some(0.025),
            min_clearing_width: None,
            link_clearance: Some(0.3),
        };
        let mut planner = prepare(&input, window(&input).unwrap(), 0.);
        planner.emit_continuous(motion(Kind::Cut, vec![[0.5, 0.], [1., 0.]]));
        let control = Control {
            cancelled: &|| false,
            seconds: &|_, _| 1.,
        };
        let run = advance::Run {
            points: vec![[10., 0.], [12., 0.], [13., 0.]],
            first: 1,
            last: 2,
            ..Default::default()
        };
        let mut trial = Trial::new(&planner.material);
        let dm = planner.distance_to_domain();
        let moves = planner
            .connect(&run, &control, &dm, 0., &mut trial)
            .unwrap();
        let [lift, cut] = moves.as_slice() else {
            panic!("expected lift and cut")
        };
        assert_eq!(lift.kind, Kind::Lift);
        assert_eq!(lift.points, [[1., 0.], [10., 0.]]);
        assert_eq!(cut.kind, Kind::Cut);
        assert_eq!(cut.points, run.points);
    }

    #[test]
    fn both_arms_must_leave_their_slots_before_crossing_the_hall() {
        // The centre can leave each narrow slot straight ahead. The hall
        // between them has just 0.08 radii of width left after both travel
        // margins. Moving the far wall in closes it to guarded travel.
        for (radius, offset) in [(1., 0.578), (1.5, 0.625)] {
            let point = |x: f64, y: f64| {
                if radius == 1. {
                    [x, y]
                } else {
                    [-radius * y, radius * x]
                }
            };
            for (width, stock) in [(0.4, false), (0.31, false), (0.4, true)] {
                // A fleck at the left rim of the outgoing cut. Both ends
                // of the extended chord are clear, but it cannot cross
                // this stock unloaded or take a right-sided bite there.
                let material = if stock {
                    [(0.142, 0.992), (0.152, 0.992), (0.152, 1.01), (0.142, 1.01)]
                } else {
                    [(2., 2.), (3., 2.), (3., 3.), (2., 3.)]
                };
                let input = Input {
                    radius,
                    width_of_cut: 0.25 * radius,
                    domain: vec![vec![
                        point(-0.3, 0.055),
                        point(offset, 0.055),
                        point(offset, 0.4),
                        point(offset + width, 0.4),
                        point(offset + width, -4.4),
                        point(offset, -4.4),
                        point(offset, -4.055),
                        point(-0.3, -4.055),
                        point(-0.3, -3.945),
                        point(offset, -3.945),
                        point(offset, -0.055),
                        point(-0.3, -0.055),
                    ]],
                    material: vec![material.map(|(x, y)| point(x, y)).to_vec()],
                    cell: Some(0.01 * radius),
                    min_clearing_width: None,
                    link_clearance: Some(0.16 * radius),
                };
                let mut planner = prepare(&input, window(&input).unwrap(), 0.);
                let from = point(0., 0.);
                let to = point(0., -4.);
                if stock {
                    let landing = point(offset + width / 2., 0.);
                    assert!(planner.available(&[from, from], 0.));
                    assert!(planner.available(&[landing, landing], planner.guard()));
                    assert!(!planner.available(&[from, landing], 0.));
                }
                planner.emit_continuous(motion(Kind::Cut, vec![point(-0.2, 0.), from]));
                let head = [to, point(-0.2, -4.)];
                let mut trial = Trial::new(&planner.material);
                let dm = planner.distance_to_domain();
                let control = Control {
                    cancelled: &|| false,
                    seconds: &|path, _| guide::length(path, false),
                };
                let join = planner
                    .bridge(&head, &dm, 0., &mut trial, &control)
                    .unwrap();
                if width < 0.32 || stock {
                    assert!(join.is_none());
                    continue;
                }
                let join = join.expect("both slots open into a guarded crossing");
                let (i, j) = join.travel.unwrap();
                assert_eq!(join.path.first(), Some(&from));
                assert_eq!(join.path.last(), Some(&to));
                assert!(planner.available(&join.path, 0.));
                assert!(planner.available(&join.path[i..=j], planner.guard()));
                assert!(worst_turn(&join.path) >= CUT_COSINE);
            }
        }
    }

    #[test]
    fn short_approaches_check_the_full_chord_for_subcell_islands() {
        // Neither endpoint nor the midpoint touches this 0.05 mm island
        // between grid nodes. Check the air approach at both feed rates.
        let mut input = Input {
            radius: 1.,
            width_of_cut: 0.3,
            domain: vec![vec![[0., 0.], [8., 0.], [8., 6.], [0., 6.]]],
            material: vec![vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]]],
            cell: Some(0.05),
            min_clearing_width: None,
            link_clearance: None,
        };
        let approach = [[3., 3.], [5., 3.]];
        for island in [false, true] {
            if island {
                input
                    .domain
                    .push(vec![[3.4, 2.96], [3.45, 2.96], [3.45, 3.04], [3.4, 3.04]]);
            }
            let planner = prepare(&input, window(&input).unwrap(), 0.5);
            for margin in [0., planner.link_margin()] {
                assert_eq!(planner.available(&approach, margin), !island);
            }
        }
    }
}
