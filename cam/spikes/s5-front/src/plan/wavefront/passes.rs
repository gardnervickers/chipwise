//! Turn oriented level sets into certified passes through live stock.

use crate::section::{Point, segments};

use super::super::{
    Block, Join, Planner, Shape, Trial,
    contour::Contour,
    geometry::{add, distance, dot, intersection, left, lerp, scale, segment_distance, sub, unit},
};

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
    // The same chord guard owns geometry, climb and engagement. The old
    // paths only inform the link planner when the chosen trial is committed.
    let history = std::mem::take(&mut planner.cut_chords);
    let result = planner.try_chain(chain, Join::Lift(None), finishing, Shape::Front);
    planner.cut_chords = history;
    let mut trial = result?;
    if let Some(block) = trial.blocked {
        return Err(block);
    }
    trial.front = true;
    Ok(trial)
}

pub(super) struct Candidate {
    pub(super) trial: Trial,
    pub(super) lifted_end: bool,
}

pub(super) fn prepare(
    planner: &mut Planner<'_>,
    contour: &Contour,
    finishing: bool,
    wall: bool,
) -> Result<Candidate, Block> {
    let Some(resampled) = contour.resample(planner.spacing, super::super::MAX_VERTICES) else {
        return Err(Block {
            at: centroid(&contour.points),
            reason: "front did not resolve to a usable chain",
        });
    };
    let points = resampled.points;
    if resampled.closed {
        return closed(planner, &points, finishing);
    }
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
                if start.rank + end.rank != rank || start.trim + end.trim + 1 >= points.len() {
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
                                lifted_end: end.rank == 2,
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
    rank: usize,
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
            rank: 0,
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
                rank: 0,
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
                    rank: 1,
                });
            }
        }
    }
    candidates.push(Departure {
        trim: 0,
        route: vec![endpoint],
        rank: 2,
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
    let radius = planner.radius * 0.5;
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
    points: &[Point],
    finishing: bool,
) -> Result<Candidate, Block> {
    let failure = Block {
        at: centroid(points),
        reason: "closed front has no unique cleared seam and certified lead",
    };
    let Some(previous) = planner.current() else {
        return Err(Block {
            at: failure.at,
            reason: "closed wavefront has no predecessor pose for a geometric start",
        });
    };
    let mut stations = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .enumerate()
        .map(|(i, (a, b))| {
            let d = sub(b, a);
            let t = if dot(d, d) > 0.0 {
                (dot(sub(previous, a), d) / dot(d, d)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (i, lerp(a, b, t))
        })
        .collect::<Vec<_>>();
    stations.sort_by(|(_, a), (_, b)| distance(*a, previous).total_cmp(&distance(*b, previous)));
    let Some(&(seam, from)) = stations.first() else {
        return Err(failure);
    };
    let tolerance = planner.radius * 1e-8;
    let nearest = distance(from, previous);
    if stations
        .iter()
        .take_while(|(_, p)| distance(*p, previous) - nearest <= tolerance)
        .any(|(_, p)| distance(*p, from) > tolerance)
    {
        return Err(failure);
    }
    let mut chain = vec![from];
    chain.extend(
        points
            .iter()
            .copied()
            .cycle()
            .skip(seam + 1)
            .take(points.len()),
    );
    chain.push(from);
    prepare(
        planner,
        &Contour {
            points: chain,
            closed: false,
        },
        finishing,
        false,
    )
}

fn centroid(points: &[Point]) -> Point {
    scale(
        points.iter().copied().fold([0.0; 2], add),
        (points.len().max(1) as f64).recip(),
    )
}
