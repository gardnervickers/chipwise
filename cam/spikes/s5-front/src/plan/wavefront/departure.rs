//! Release a floor pass into ordinary inflated-capsule travel.

use crate::{
    clearance::ClearedColumns,
    eval::{SectionTravelStock, TravelDomain, posted_block_seconds},
    section::{MoveKind, PathPoint, Point},
};

use super::super::{
    EPS, LINK_MARGIN,
    geometry::{add, distance, dot, left, scale, sub, unit},
    link::stock_route::{Router, Search},
    motion::{at, lifted_path},
};

const TURN_STEP: f64 = std::f64::consts::PI / 12.0;
const TURN_STEPS: usize = 6;

#[cfg(test)]
mod tests;

#[derive(serde::Serialize)]
pub(in crate::plan) struct Receipt {
    from: Point,
    to: Point,
    source_chord: usize,
    landing_chord: usize,
    blocked_end: bool,
    blocked_start: bool,
    roll_off_mm: f64,
    retrace_mm: f64,
    approach_mm: f64,
}

pub(in crate::plan) struct Transfer {
    pub next: usize,
    pub seconds: f64,
    pub nominal_chords: Vec<usize>,
    pub receipt: Receipt,
}

struct Endpoint {
    pose: PathPoint,
    heading: Point,
}

struct Trial<'a> {
    stock: &'a ClearedColumns,
    section: &'a SectionTravelStock,
    domain: &'a TravelDomain,
    radius: f64,
    depth: f64,
}

impl Trial<'_> {
    fn clear(&self, a: Point, b: Point) -> bool {
        self.domain.legal(a, b)
            && self.stock.clear_link(a, b, self.depth)
            && self.section.clear(a, b)
    }

    fn nominal_air(&self, a: Point, b: Point) -> bool {
        self.domain.legal(a, b)
            && self.section.fed_travel_clear_at_true_radius(a, b)
            && (self.stock.clear_link(a, b, self.depth)
                || self.stock.clear_fed_strip(a, b, self.depth))
    }

    fn between(&self, from: Point, to: Point) -> Option<Vec<PathPoint>> {
        if from == to {
            return Some(Vec::new());
        }
        let points = if self.clear(from, to) {
            vec![to]
        } else {
            let Search::Found(points) = Router::default().search(
                self.stock,
                self.domain,
                from,
                to,
                self.depth,
                self.radius,
            ) else {
                return None;
            };
            points
        };
        let mut a = from;
        points
            .into_iter()
            .map(|b| {
                if !self.clear(a, b) {
                    return None;
                }
                let kind = if self.stock.outside_blank(a, b) {
                    MoveKind::Rapid
                } else {
                    MoveKind::Link
                };
                a = b;
                Some(at(b, self.depth, kind))
            })
            .collect()
    }

    fn roll_off(&self, end: &Endpoint, radius: f64) -> Option<Vec<PathPoint>> {
        let mut previous = end.pose.xy();
        let mut points = Vec::new();
        for b in arc(end.pose.xy(), end.heading, radius, 1.0) {
            if !self.nominal_air(previous, b) {
                return None;
            }
            points.push(at(b, self.depth, MoveKind::Link));
            if self.clear(b, b) {
                return Some(points);
            }
            previous = b;
        }
        None
    }

    fn route_to_start(
        &self,
        from: Point,
        start: &Endpoint,
    ) -> Option<(Vec<PathPoint>, Vec<PathPoint>)> {
        let end = start.pose.xy();
        if self.clear(end, end) {
            return Some((self.between(from, end)?, Vec::new()));
        }
        for radius in [self.radius / 2.0, self.radius] {
            let mut previous = end;
            let mut reverse = vec![at(end, self.depth, MoveKind::Link)];
            for p in arc(end, scale(start.heading, -1.0), radius, -1.0) {
                if !self.nominal_air(previous, p) {
                    break;
                }
                if self.clear(p, p)
                    && let Some(route) = self.between(from, p)
                {
                    reverse.reverse();
                    return Some((route, reverse));
                }
                reverse.push(at(p, self.depth, MoveKind::Link));
                previous = p;
            }
        }
        None
    }
}

pub(super) fn arc(
    p: Point,
    direction: Point,
    radius: f64,
    side: f64,
) -> impl Iterator<Item = Point> {
    let normal = scale(left(direction), side);
    (1..=TURN_STEPS).map(move |i| {
        let t = TURN_STEP * i as f64;
        add(
            add(p, scale(direction, radius * t.sin())),
            scale(normal, radius * (1.0 - t.cos())),
        )
    })
}

/// Return the next cut only for same-level transfer groups. Native entries
/// and links that already have a clear direct certificate use the linker.
fn target(path: &[PathPoint], first: usize, depth: f64) -> Option<usize> {
    let mut next = first;
    while let Some(b) = path.get(next) {
        match b.kind {
            MoveKind::Link | MoveKind::Rapid | MoveKind::Lead | MoveKind::Retract => {}
            MoveKind::Plunge
                if next >= first + 2
                    && path[next - 1].kind == MoveKind::Rapid
                    && path[next - 2].kind == MoveKind::Retract
                    && path[next - 1].xy() == b.xy()
                    && path[next - 1].z_chart_depth == path[next - 2].z_chart_depth => {}
            _ => break,
        }
        next += 1;
    }
    (next > first
        && path.get(next).is_some_and(|b| b.kind.is_cut_pass())
        && path[next - 1].z_chart_depth == depth
        && path[next].z_chart_depth == depth)
        .then_some(next)
}

pub(in crate::plan) fn connect(
    original: &[PathPoint],
    first: usize,
    output: &mut Vec<PathPoint>,
    stock: &ClearedColumns,
    domain: &TravelDomain,
    section: &mut Option<SectionTravelStock>,
    section_cursor: &mut usize,
    radius: f64,
    tagged_tail_len: impl FnOnce() -> usize,
) -> Option<Transfer> {
    let &[.., previous, from] = output.as_slice() else {
        return None;
    };
    let depth = from.z_chart_depth;
    if !from.kind.is_cut_pass() || previous.z_chart_depth != depth {
        return None;
    }
    let next = target(original, first, depth)?;
    let to = original[next - 1];
    if from.xy() == to.xy() {
        return None;
    }
    let start = Endpoint {
        pose: to,
        heading: unit(sub(original[next].xy(), to.xy())),
    };
    let mut end = Endpoint {
        pose: from,
        heading: unit(sub(from.xy(), previous.xy())),
    };
    if dot(end.heading, end.heading) <= EPS || dot(start.heading, start.heading) <= EPS {
        return None;
    }
    let section = section.as_mut()?;
    for pair in output[*section_cursor..].windows(2) {
        section.stamp(pair[0], pair[1]);
    }
    *section_cursor = output.len() - 1;
    let trial = Trial {
        stock,
        section,
        domain,
        radius,
        depth,
    };
    if trial.clear(from.xy(), to.xy()) {
        return None;
    }
    let blocked_end = !trial.clear(from.xy(), from.xy());
    let blocked_start = !trial.clear(to.xy(), to.xy());
    if !blocked_end && !blocked_start {
        return None;
    }

    let time = |path: &[PathPoint]| {
        std::iter::once(from)
            .chain(path.iter().copied())
            .zip(path.iter().copied())
            .map(|(a, b)| posted_block_seconds(a, b, stock.model))
            .sum::<f64>()
    };
    // Price a lift only after a removal-free alternative exists.
    let mut lift_seconds = None;
    let mut beats_lift = |seconds| {
        seconds
            < *lift_seconds.get_or_insert_with(|| {
                if !stock.clear_arrival(to.xy(), depth) {
                    return f64::INFINITY;
                }
                let height = (stock.clear_height(from.xy(), to.xy(), LINK_MARGIN) + LINK_MARGIN)
                    .max(depth + 1.0);
                time(&lifted_path(from, to, stock, height, [to.xy()]))
            })
    };
    let mut retrace = Vec::new();
    let mut retrace_mm = 0.0;
    let mut own_cut = output.windows(2).rev().take(tagged_tail_len());
    let (path, seconds, roll_off_mm, approach_mm, offered_ranges) = loop {
        let p = end.pose.xy();
        let clear = trial.clear(p, p);
        let mut candidate = |roll: Vec<PathPoint>| {
            let released = roll.last().map_or(p, |point| point.xy());
            let (route, approach) = trial.route_to_start(released, &start)?;
            let roll_off_mm = length(p, &roll);
            let approach_start = route.last().map_or(released, |point| point.xy());
            let approach_mm = length(approach_start, &approach);

            let source_len = retrace.len() + roll.len();
            let approach_at = source_len + route.len();
            let mut path = retrace.clone();
            path.extend(roll);
            path.extend(route);
            path.extend(approach);
            let seconds = time(&path);
            let nominal = [0..source_len, approach_at..path.len()];
            beats_lift(seconds).then_some((path, seconds, roll_off_mm, approach_mm, nominal))
        };
        let offered = if clear {
            candidate(Vec::new())
        } else {
            [radius / 2.0, radius]
                .into_iter()
                .find_map(|turn_radius| candidate(trial.roll_off(&end, turn_radius)?))
        };
        if let Some(offered) = offered {
            break offered;
        }

        let pair = own_cut.next()?;
        let [a, b] = [pair[0], pair[1]];
        let length = distance(a.xy(), p);
        if b.xy() != p
            || !b.kind.is_cut_pass()
            || a.z_chart_depth != depth
            || length <= EPS
            || retrace_mm + length > radius
            || !domain.legal(p, a.xy())
            || !stock.retraces_cut(p, a.xy(), depth)
            // Identical to the committed full-height cut capsule, including
            // any sub-cell stock that the section mask cannot resolve.
            || !stock.station_on_full_sweep(a, b, a.xy(), depth)
            || !stock.station_on_full_sweep(a, b, b.xy(), depth)
            || !section.fed_travel_clear_at_true_radius(p, a.xy())
        {
            return None;
        }
        retrace_mm += length;
        retrace.push(at(a.xy(), depth, MoveKind::Link));
        end = Endpoint {
            pose: a,
            heading: unit(sub(a.xy(), b.xy())),
        };
    };

    let source_chord = output.len() - 1;
    let nominal_chords = offered_ranges
        .into_iter()
        .flatten()
        .map(|i| output.len() + i)
        .collect();
    output.extend(path);
    *section_cursor = output.len() - 1;
    Some(Transfer {
        next,
        seconds,
        nominal_chords,
        receipt: Receipt {
            from: from.xy(),
            to: to.xy(),
            source_chord,
            landing_chord: output.len() - 1,
            blocked_end,
            blocked_start,
            roll_off_mm,
            retrace_mm,
            approach_mm,
        },
    })
}

fn length(start: Point, points: &[PathPoint]) -> f64 {
    std::iter::once(start)
        .chain(points.iter().map(|p| p.xy()))
        .zip(points.iter().map(|p| p.xy()))
        .map(|(a, b)| distance(a, b))
        .sum()
}
