//! Turn oriented level sets into certified passes through live stock.

use crate::section::{Point, segments};

use super::super::{
    Block, Join, Planner, Shape, Trial,
    contour::Contour,
    geometry::{add, distance, dot, intersection, left, lerp, scale, segment_distance, sub, unit},
};
use super::frame::Frame;

pub(super) fn clip(planner: &Planner<'_>, contour: &Contour) -> Vec<Contour> {
    let points = &contour.points;
    let edges = segments(&planner.level.section.centre_domain_polylines);
    let mut open = Vec::new();
    let mut chain = Vec::new();
    let tolerance = planner.radius * 1e-8;
    let mut broken = false;
    let count = if contour.closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    if count == 0 {
        return open;
    }
    for (a, b) in points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(count)
    {
        let mut cuts = vec![0.0, 1.0];
        cuts.extend(
            edges
                .clone()
                .filter_map(|(c, d)| intersection(a, b, c, d).map(|(t, _)| t)),
        );
        cuts.sort_by(f64::total_cmp);
        for span in cuts.windows(2) {
            let [c, d] = [lerp(a, b, span[0]), lerp(a, b, span[1])];
            if distance(c, d) <= tolerance {
                continue;
            }
            if planner.field.legal(c, d) {
                if chain.last().is_none_or(|&p| distance(p, c) > tolerance) {
                    chain.push(c);
                }
                chain.push(d);
            } else {
                broken = true;
                if chain.len() > 1 {
                    open.push(Contour {
                        points: std::mem::take(&mut chain),
                        closed: false,
                    });
                }
            }
        }
    }
    if chain.len() > 1 {
        if contour.closed && !broken {
            chain.pop();
            open.push(Contour {
                points: chain,
                closed: true,
            });
        } else if contour.closed
            && open
                .first()
                .and_then(|span| span.points.first())
                .zip(chain.last())
                .is_some_and(|(&a, &b)| distance(a, b) <= tolerance)
        {
            chain.extend(open.remove(0).points.into_iter().skip(1));
            open.push(Contour {
                points: chain,
                closed: false,
            });
        } else {
            open.push(Contour {
                points: chain,
                closed: false,
            });
        }
    }
    open
}

pub(super) fn certify(
    planner: &mut Planner<'_>,
    chain: Vec<Point>,
    finishing: bool,
) -> Result<Trial, Block> {
    certify_with_join(planner, chain, finishing, Join::Lift(None))
}

fn certify_with_join(
    planner: &mut Planner<'_>,
    chain: Vec<Point>,
    finishing: bool,
    join: Join,
) -> Result<Trial, Block> {
    // The same chord guard owns geometry, climb and engagement. The old
    // paths only inform the link planner when the chosen trial is committed.
    let history = std::mem::take(&mut planner.cut_chords);
    let result = planner.try_chain(chain, join, finishing, Shape::Front);
    planner.cut_chords = history;
    let mut trial = result?;
    if let Some(block) = trial.blocked {
        return Err(block);
    }
    trial.front = true;
    Ok(trial)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    Cleared,
    Tangent,
    RollOff,
    Lift,
}

impl Ending {
    fn rank(self) -> usize {
        match self {
            Self::Cleared | Self::Tangent => 0,
            Self::RollOff => 1,
            Self::Lift => 2,
        }
    }
}

pub(super) struct Candidate {
    pub(super) trial: Trial,
    pub(super) endings: Option<[Ending; 2]>,
}

pub(super) fn prepare(
    planner: &mut Planner<'_>,
    contour: &Contour,
    finishing: bool,
    wall: bool,
    frame: Frame,
) -> Result<Candidate, Block> {
    if contour.closed {
        return closed(planner, contour, finishing, wall, frame);
    }
    let Some(mut resampled) = contour.resample(planner.spacing, super::super::MAX_VERTICES) else {
        return Err(Block {
            at: centroid(&contour.points),
            reason: "front did not resolve to a usable chain",
        });
    };
    if !wall {
        resampled.smooth(1);
    }
    let points = resampled.points;
    let mut failure = Block {
        at: centroid(&points),
        reason: "front has no certified approach from cleared stock",
    };
    let mut starts = departures(planner, points.iter().rev().copied().collect(), wall, -1.0);
    let ends = departures(planner, points.clone(), wall, 1.0);
    // Exhaust tangent pairs before considering roll-offs or the wall stop.
    for start in &mut starts {
        start.route.reverse();
    }
    for rank in 0..=4 {
        for start in &starts {
            for end in &ends {
                if start.kind.rank() + end.kind.rank() != rank
                    || start.trim + end.trim + 1 >= points.len()
                {
                    continue;
                }
                let mut chain = start.route.clone();
                chain.extend_from_slice(&points[start.trim + 1..points.len() - end.trim - 1]);
                chain.extend_from_slice(&end.route);
                match certify(planner, chain, finishing) {
                    Ok(trial) if !finishing || planner.finish_budget(&trial) => {
                        if planner.pocket_link_clear(trial.chain[0], trial.chain[0]) {
                            return Ok(Candidate {
                                trial,
                                endings: Some([start.kind, end.kind]),
                            });
                        }
                    }
                    Ok(_) => {}
                    Err(block) => failure = block,
                }
            }
        }
    }
    Err(failure)
}

struct Departure {
    trim: usize,
    route: Vec<Point>,
    kind: Ending,
}

fn departures(
    planner: &Planner<'_>,
    points: Vec<Point>,
    wall: bool,
    cleared_side: f64,
) -> Vec<Departure> {
    let mut candidates = Vec::new();
    let Some(&endpoint) = points.last() else {
        return candidates;
    };
    if planner.pocket_link_clear(endpoint, endpoint) {
        return vec![Departure {
            trim: 0,
            route: vec![endpoint],
            kind: Ending::Cleared,
        }];
    }
    let wall_heading = segments(&planner.level.section.centre_domain_polylines)
        .filter(|&(a, b)| segment_distance(endpoint, a, b) <= planner.radius * 1e-6)
        .map(|(a, b)| unit(sub(b, a)))
        .collect::<Vec<_>>();
    for (trim, pair) in points.windows(2).rev().enumerate() {
        let [from, at] = [pair[0], pair[1]];
        let tangent = unit(sub(at, from));
        // A run-out keeps the pre-turn heading. Its projected drift toward
        // any incident wall over one radius must fit a stock raster cell.
        let before_wall_turn = wall
            || wall_heading.iter().all(|&along| {
                dot(tangent, left(along)).abs() <= planner.material.pitch / planner.radius
            });
        if before_wall_turn && let Some(route) = tangent_exit(planner, at, tangent) {
            candidates.push(Departure {
                trim,
                route,
                kind: Ending::Tangent,
            });
        }
    }
    if !wall {
        for (trim, pair) in points.windows(2).rev().enumerate() {
            let [from, at] = [pair[0], pair[1]];
            let tangent = unit(sub(at, from));
            if let Some(route) = roll_off(planner, at, tangent, cleared_side) {
                candidates.push(Departure {
                    trim,
                    route,
                    kind: Ending::RollOff,
                });
            }
        }
    }
    candidates.push(Departure {
        trim: 0,
        route: vec![endpoint],
        kind: Ending::Lift,
    });
    candidates
}

fn tangent_exit(planner: &Planner<'_>, start: Point, tangent: Point) -> Option<Vec<Point>> {
    let mut route = vec![start];
    let mut previous = start;
    for i in 1..=(3.0 * planner.radius / planner.spacing).ceil() as usize {
        let next = add(start, scale(tangent, i as f64 * planner.spacing));
        if !planner.legal(previous, next) {
            return None;
        }
        route.push(next);
        if planner.pocket_link_clear(next, next) {
            return Some(route);
        }
        previous = next;
    }
    None
}

fn roll_off(planner: &Planner<'_>, start: Point, tangent: Point, side: f64) -> Option<Vec<Point>> {
    // Spread the lateral move into the cleared swath over a shallow turn.
    let radius = 2.0 * planner.radius;
    let n = (std::f64::consts::PI * radius / planner.spacing).ceil() as usize;
    let normal = scale(left(tangent), side);
    let mut route = vec![start];
    let mut previous = start;
    for i in 1..=n {
        let angle = std::f64::consts::PI * i as f64 / n as f64;
        let (sine, cosine) = angle.sin_cos();
        let next = add(
            start,
            add(
                scale(tangent, radius * sine),
                scale(normal, radius * (1.0 - cosine)),
            ),
        );
        if !planner.legal(previous, next) {
            return None;
        }
        route.push(next);
        if planner.pocket_link_clear(next, next) {
            return Some(route);
        }
        previous = next;
    }
    None
}

fn closed(
    planner: &mut Planner<'_>,
    contour: &Contour,
    finishing: bool,
    wall: bool,
    frame: Frame,
) -> Result<Candidate, Block> {
    let points = &contour.points;
    let mut failure = Block {
        at: centroid(points),
        reason: "closed front has no certified full lap with cleared leads",
    };
    let axis = frame.primary();
    let extent = points
        .iter()
        .map(|&p| distance(p, frame.centre))
        .fold(0.0_f64, f64::max);
    let target = planner
        .current()
        .unwrap_or_else(|| add(frame.centre, scale(axis, extent)));
    let tolerance = frame.tolerance();
    let key = |p: Point| {
        (
            (distance(p, target) / tolerance).round() as i64,
            frame.key(p),
        )
    };
    let mut stations = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .enumerate()
        .map(|(i, (a, b))| {
            let d = sub(b, a);
            let t = (dot(sub(target, a), d) / dot(d, d)).clamp(0.0, 1.0);
            (i, a, b, t)
        })
        .filter(|&(_, a, b, _)| distance(a, b) > tolerance)
        .flat_map(|(i, a, b, t)| [(i, a, b, t), (i, a, b, 0.5)])
        .collect::<Vec<_>>();
    stations.sort_by_key(|&(_, a, b, t)| key(lerp(a, b, t)));
    for (seam, a, b, t) in stations {
        let at = lerp(a, b, t);
        let mut lap = vec![at];
        lap.extend(
            points
                .iter()
                .copied()
                .cycle()
                .skip(seam + 1)
                .take(points.len()),
        );
        lap.push(at);
        lap.dedup_by(|a, b| distance(*a, *b) <= tolerance);
        let lap = Contour {
            points: lap,
            closed: false,
        };
        let lap = if wall {
            lap
        } else {
            let Some(mut lap) = lap.resample(planner.spacing, super::super::MAX_VERTICES) else {
                continue;
            };
            lap.smooth(1);
            lap
        };
        let Some(first) = lap.points.get(1) else {
            continue;
        };
        if !wall
            && let Some(blend) = blend_lap(planner, &lap.points)
            && let Ok(mut trial) = certify_with_join(planner, blend, finishing, Join::Continue)
            && (!finishing || planner.finish_budget(&trial))
        {
            trial.spiral = true;
            return Ok(Candidate {
                trial,
                endings: None,
            });
        }
        let routes = |heading, side| {
            if planner.pocket_link_clear(at, at) {
                return vec![vec![at]];
            }
            tangent_exit(planner, at, heading)
                .into_iter()
                .chain(roll_off(planner, at, heading, side))
                .collect::<Vec<_>>()
        };
        let starts = routes(unit(sub(at, *first)), -1.0);
        for start in &starts {
            let mut chain = start.iter().rev().copied().collect::<Vec<_>>();
            chain.extend(lap.points.iter().skip(1).copied());
            match certify(planner, chain, finishing) {
                Ok(trial) if !finishing || planner.finish_budget(&trial) => {
                    return Ok(Candidate {
                        trial,
                        endings: None,
                    });
                }
                Ok(_) => {}
                Err(block) => {
                    failure = block;
                    if block.reason == "engagement above normal ceiling"
                        && distance(block.at, at) > planner.radius
                    {
                        return Err(block);
                    }
                }
            }
        }
    }
    Err(failure)
}

fn blend_lap(planner: &Planner<'_>, points: &[Point]) -> Option<Vec<Point>> {
    let current = planner.current()?;
    let incoming = planner.heading()?;
    let start = *points.first()?;
    let next = *points.get(1)?;
    let forward = unit(sub(next, start));
    let leftward = left(forward);
    let offset = sub(current, start);
    let shift = dot(offset, leftward);
    if dot(incoming, forward) < 0.985
        || shift <= 0.0
        || shift > planner.step * 1.6
        || dot(offset, forward).abs() > planner.spacing
    {
        return None;
    }
    let along = sub(offset, scale(leftward, shift));
    let length = 2.0 * planner.radius;
    let mut run = 0.0;
    let mut chain = vec![current];
    for ((&a, &b), &c) in points
        .windows(2)
        .map(|w| (&w[0], &w[1]))
        .zip(points.iter().skip(2).chain([&next]))
    {
        run += distance(a, b);
        let t = (run / length).min(1.0);
        let taper = (1.0 - t).powi(2) * (1.0 + 2.0 * t);
        let normal = left(unit(sub(c, a)));
        chain.push(add(b, scale(add(along, scale(normal, shift)), taper)));
    }
    Some(chain)
}

fn centroid(points: &[Point]) -> Point {
    scale(
        points.iter().copied().fold([0.0; 2], add),
        (points.len().max(1) as f64).recip(),
    )
}
