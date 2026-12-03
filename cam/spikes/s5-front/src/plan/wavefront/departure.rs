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
    motion::{CutReplay, at, lifted_path},
};

const TURN_STEP: f64 = std::f64::consts::PI / 12.0;
const TURN_STEPS: usize = 6;
const LOAD_BIN_DEG: f64 = 0.5;

#[derive(serde::Serialize)]
pub(in crate::plan) struct Receipt {
    from: Point,
    to: Point,
    blocked_end: bool,
    blocked_start: bool,
    roll_off_mm: f64,
    retrace_mm: f64,
    approach_mm: f64,
}

pub(in crate::plan) struct Transfer {
    pub next: usize,
    pub cut: bool,
    pub seconds: f64,
    pub retrace_chords: Vec<usize>,
    pub receipt: Receipt,
}

struct Endpoint {
    pose: PathPoint,
    heading: Point,
}

struct Trial<'a> {
    stock: &'a ClearedColumns,
    section: &'a SectionTravelStock,
    replay: &'a CutReplay,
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

    fn cut(
        &self,
        stock: &ClearedColumns,
        replay: &mut CutReplay,
        a: Point,
        b: Point,
    ) -> Option<f64> {
        if !self.domain.legal(a, b) {
            return None;
        }
        let peak = replay.committed_peak(stock, a, b, self.depth, false).ok()?;
        replay.sweep(a, b, true, false).ok()?;
        Some(peak)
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

    fn roll_off(&self, end: &Endpoint, radius: f64) -> Option<Roll> {
        let mut from = end.pose;
        let mut points = Vec::new();
        let mut stock = self.stock.clone();
        let mut section = self.section.clone();
        let mut replay = self.replay.clone();
        let mut previous_load = f64::INFINITY;
        for b in arc(end.pose.xy(), end.heading, radius, 1.0) {
            let peak = self.cut(&stock, &mut replay, from.xy(), b)?;
            if peak > previous_load + LOAD_BIN_DEG {
                return None;
            }
            previous_load = previous_load.min(peak);
            let to = at(b, self.depth, MoveKind::Cut);
            stock.stamp(from, to);
            section.stamp(from, to);
            points.push(to);
            from = to;
            if stock.clear_link(b, b, self.depth) && section.clear(b, b) {
                return Some(Roll {
                    points,
                    stock,
                    section,
                    replay,
                });
            }
        }
        None
    }

    fn route_to_start(&self, from: Point, start: &Endpoint) -> Option<(Vec<PathPoint>, f64)> {
        let end = start.pose.xy();
        if self.clear(end, end) {
            return Some((self.between(from, end)?, 0.0));
        }
        for radius in [self.radius / 2.0, self.radius] {
            let mut backwards = vec![end];
            for p in arc(end, scale(start.heading, -1.0), radius, -1.0) {
                if !self.domain.legal(*backwards.last()?, p) {
                    break;
                }
                backwards.push(p);
                if !self.clear(p, p) {
                    continue;
                }

                let mut replay = self.replay.clone();
                let mut previous = p;
                let mut cut = Vec::new();
                let mut length = 0.0;
                for b in backwards.iter().rev().copied().skip(1) {
                    if self.cut(self.stock, &mut replay, previous, b).is_none() {
                        break;
                    }
                    length += distance(previous, b);
                    cut.push(at(b, self.depth, MoveKind::Cut));
                    previous = b;
                }
                if previous == end
                    && let Some(mut route) = self.between(from, p)
                {
                    route.extend(cut);
                    return Some((route, length));
                }
            }
        }
        None
    }
}

struct Roll {
    points: Vec<PathPoint>,
    stock: ClearedColumns,
    section: SectionTravelStock,
    replay: CutReplay,
}

fn arc(p: Point, direction: Point, radius: f64, side: f64) -> impl Iterator<Item = Point> {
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
    stock: &mut ClearedColumns,
    domain: &TravelDomain,
    replay: &mut CutReplay,
    section: &mut Option<SectionTravelStock>,
    section_cursor: &mut usize,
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
    let radius = replay.radius();
    let trial = Trial {
        stock,
        section,
        replay,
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

    // Price the same direct lift as the scheduled linker. A target with
    // no axial arrival must be reached by a certified cut.
    let time = |path: &[PathPoint]| {
        std::iter::once(from)
            .chain(path.iter().copied())
            .zip(path.iter().copied())
            .map(|(a, b)| posted_block_seconds(a, b, stock.model))
            .sum::<f64>()
    };
    let lift_seconds = if stock.clear_arrival(to.xy(), depth) {
        let height =
            (stock.clear_height(from.xy(), to.xy(), LINK_MARGIN) + LINK_MARGIN).max(depth + 1.0);
        time(&lifted_path(from, to, stock, height, [to.xy()]))
    } else {
        f64::INFINITY
    };
    let mut retrace = Vec::new();
    let mut retrace_mm = 0.0;
    let mut own_cut = output.windows(2).rev();
    let (path, seconds, roll_off_mm, approach_mm) = loop {
        let p = end.pose.xy();
        if trial.clear(p, p) {
            if let Some((lead, approach_mm)) = trial.route_to_start(p, &start) {
                let mut path = retrace.clone();
                path.extend(lead);
                let seconds = time(&path);
                if seconds < lift_seconds {
                    break (path, seconds, 0.0, approach_mm);
                }
            }
        } else {
            let candidate = [radius / 2.0, radius].into_iter().find_map(|turn_radius| {
                let roll = trial.roll_off(&end, turn_radius)?;
                let released = roll.points.last()?.xy();
                let rolled = Trial {
                    stock: &roll.stock,
                    section: &roll.section,
                    replay: &roll.replay,
                    ..trial
                };
                let (route, approach_mm) = rolled.route_to_start(released, &start)?;
                let roll_off_mm = length(p, &roll.points);
                let mut path = retrace.clone();
                path.extend(roll.points);
                path.extend(route);
                let seconds = time(&path);
                (seconds < lift_seconds).then_some((path, seconds, roll_off_mm, approach_mm))
            });
            if let Some(candidate) = candidate {
                break candidate;
            }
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
            // An exact reversed straight Cut covers exactly its original
            // nominal capsule. The cutter must cover the full axial slab.
            || depth + stock.model.flute_length_mm <= stock.model.blank_max[2] + 0.0001
            || !section.clear_nominal(p, a.xy())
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

    let mut a = from;
    let retrace_chords = (output.len()..output.len() + retrace.len()).collect();
    for b in path {
        if b.kind.is_cut_pass() {
            let _ = replay.sweep(a.xy(), b.xy(), false, false);
            stock.stamp(a, b);
        }
        section.stamp(a, b);
        output.push(b);
        a = b;
    }
    *section_cursor = output.len() - 1;
    Some(Transfer {
        next,
        cut: roll_off_mm > 0.0 || approach_mm > 0.0,
        seconds,
        retrace_chords,
        receipt: Receipt {
            from: from.xy(),
            to: to.xy(),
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
