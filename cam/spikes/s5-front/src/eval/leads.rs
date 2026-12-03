//! Proper intersections of cutting and transit chords at the level depth.

use crate::section::{MoveKind, Point};

use super::motion::{Motion, lerp};

pub(super) const CROSSING_LOAD_DEG: f64 = 5.0;

struct Chord<'a> {
    motion: &'a Motion,
    pass: usize,
    min_x: f64,
    max_x: f64,
    crossed: bool,
}

pub(super) fn crossings(motions: &[Motion], depth: f64) -> (usize, Vec<Point>) {
    let is_cut = |motion: &Motion| motion.kind.is_cut_pass() && motion.is_planar_at(depth);
    let is_transition = |motion: &Motion| {
        matches!(motion.kind, MoveKind::Lead | MoveKind::Link) && motion.is_planar_at(depth)
    };
    let mut chords = Vec::new();
    let mut i = 0;
    let mut next_pass = 0;
    let mut previous_pass = None;
    while i < motions.len() {
        if is_cut(&motions[i]) {
            previous_pass = Some(next_pass);
            next_pass += 1;
            while motions.get(i).is_some_and(is_cut) {
                i += 1;
            }
            continue;
        }
        let first = i;
        while motions.get(i).is_some_and(is_transition) {
            i += 1;
        }
        if i == first {
            previous_pass = None;
            i += 1;
            continue;
        }
        let incoming = motions.get(i).is_some_and(is_cut).then_some(next_pass);
        let transition = &motions[first..i];
        let first_link = transition.iter().position(|m| m.kind == MoveKind::Link);
        for (j, motion) in transition.iter().enumerate() {
            // A level link belongs to its destination when there is one.
            // Leads before that link and adjacent to a source cut are exits.
            let pass = if first_link.is_some_and(|link| j < link) {
                previous_pass.or(incoming)
            } else {
                incoming.or(previous_pass)
            };
            if let Some(pass) = pass {
                chords.push(Chord {
                    motion,
                    pass,
                    min_x: motion.from[0].min(motion.to[0]),
                    max_x: motion.from[0].max(motion.to[0]),
                    crossed: false,
                });
            }
        }
        previous_pass = None;
    }

    chords.sort_by(|a, b| a.min_x.total_cmp(&b.min_x));
    let mut points = Vec::new();
    for i in 0..chords.len() {
        let (current, following) = chords[i..].split_first_mut().unwrap();
        for other in following
            .iter_mut()
            .take_while(|other| other.min_x <= current.max_x)
        {
            if current.pass != other.pass
                && let Some(at) = proper_intersection(current.motion, other.motion)
            {
                current.crossed = true;
                other.crossed = true;
                points.push(at);
            }
        }
    }
    (chords.iter().filter(|chord| chord.crossed).count(), points)
}

/// Both chords must have passed the replay's load threshold. A pair may
/// belong to the same pass, but must intersect away from their endpoints.
pub(super) fn loaded_cut_crossings(chords: &mut [&Motion]) -> usize {
    count_crossings(chords, |m| m, |_, _| true)
}

/// Geometric diagnostic retained for comparisons across different passes.
pub(super) fn between_pass_cut_crossings(chords: &mut [(usize, &Motion)]) -> usize {
    count_crossings(chords, |(_, m)| m, |(pass, _), (other, _)| pass != other)
}

/// Count a clear in-plane transit crossing a previously cut centre chord.
/// Stock clearance is measured during chronological replay, before travel.
pub(super) fn clear_transit_cut_crossings(
    motions: &[Motion],
    clear_transits: &[&Motion],
    depth: f64,
) -> usize {
    if clear_transits.is_empty() {
        return 0;
    }
    let mut chords: Vec<_> = motions
        .iter()
        .filter(|m| m.kind.is_cut_pass() && m.is_planar_at(depth))
        .map(|m| (false, m))
        .chain(clear_transits.iter().map(|&m| (true, m)))
        .collect();
    count_crossings(
        &mut chords,
        |(_, m)| m,
        |(a_transit, a), (b_transit, b)| match (a_transit, b_transit) {
            (true, false) => b.chord_index < a.chord_index,
            (false, true) => a.chord_index < b.chord_index,
            _ => false,
        },
    )
}

fn count_crossings<'a, T: Copy>(
    chords: &mut [T],
    motion: impl Fn(T) -> &'a Motion,
    eligible: impl Fn(T, T) -> bool,
) -> usize {
    let min_x = |m: &Motion| m.from[0].min(m.to[0]);
    chords.sort_by(|&a, &b| min_x(motion(a)).total_cmp(&min_x(motion(b))));
    chords
        .iter()
        .enumerate()
        .map(|(i, &current)| {
            let a = motion(current);
            let max_x = a.from[0].max(a.to[0]);
            chords[i + 1..]
                .iter()
                .take_while(|&&other| min_x(motion(other)) <= max_x)
                .filter(|&&other| {
                    let b = motion(other);
                    eligible(current, other)
                        && a.from[1].min(a.to[1]) <= b.from[1].max(b.to[1])
                        && b.from[1].min(b.to[1]) <= a.from[1].max(a.to[1])
                        && proper_intersection(a, b).is_some()
                })
                .count()
        })
        .sum()
}

fn proper_intersection(a: &Motion, b: &Motion) -> Option<Point> {
    let delta = |from: Point, to: Point| [to[0] - from[0], to[1] - from[1]];
    let cross = |u: Point, v: Point| u[0] * v[1] - u[1] * v[0];
    let u = delta(a.from, a.to);
    let v = delta(b.from, b.to);
    let determinant = cross(u, v);
    if determinant.abs() <= 1e-10 * a.planar * b.planar {
        return None;
    }
    let offset = delta(a.from, b.from);
    let t = cross(offset, v) / determinant;
    let s = cross(offset, u) / determinant;
    let interior = 1e-7..(1.0 - 1e-7);
    (interior.contains(&t) && interior.contains(&s)).then(|| lerp(a.from, a.to, t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{eval::motion::timed, section::PathPoint};

    fn point([x, y]: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
        PathPoint {
            x,
            y,
            z_chart_depth,
            kind,
        }
    }

    #[test]
    fn crossing_chords_count_once_each_and_require_another_pass_at_depth() {
        use MoveKind::{Cut, Lead, Link, Plunge, Rapid, Retract};

        let path = [
            point([-1.0, 0.0], 0.0, Lead),
            point([1.0, 0.0], 0.0, Lead),
            point([2.0, 0.0], 0.0, Cut),
            point([2.0, 0.0], 1.0, Retract),
            point([-0.5, -1.0], 1.0, Rapid),
            point([-0.5, -1.0], 0.0, Plunge),
            point([-0.5, 1.0], 0.0, Lead),
            point([0.5, 1.0], 0.0, Lead),
            point([0.5, -1.0], 0.0, Link),
            point([0.5, -2.0], 0.0, Cut),
            point([0.5, -2.0], 1.0, Retract),
            point([0.0, -1.0], 1.0, Rapid),
            point([0.0, 1.0], 1.0, Lead),
            point([0.0, 1.0], 0.0, Plunge),
            point([0.0, 2.0], 0.0, Cut),
        ];
        let (count, points) = crossings(&timed(&path), 0.0);
        assert_eq!(count, 3);
        assert_eq!(points, vec![[-0.5, 0.0], [0.5, 0.0]]);
    }

    #[test]
    fn an_exit_before_a_level_link_has_the_source_pass() {
        use MoveKind::{Cut, Lead, Link};

        let path = [
            point([-2.0, 0.0], 0.0, Cut),
            point([-1.0, 0.0], 0.0, Cut),
            point([1.0, 0.0], 0.0, Lead),
            point([1.0, 1.0], 0.0, Link),
            point([-1.0, -1.0], 0.0, Lead),
            point([-1.0, -2.0], 0.0, Cut),
        ];
        assert_eq!(crossings(&timed(&path), 0.0), (2, vec![[0.0, 0.0]]));
    }

    #[test]
    fn loaded_cut_crossings_include_crossings_inside_one_pass() {
        use MoveKind::{Cut, Link};
        let motions = timed(&[
            point([-1.0, 0.0], 0.0, Cut),
            point([1.0, 0.0], 0.0, Cut),
            point([0.0, -1.0], 0.0, Cut),
            point([0.0, 1.0], 0.0, Cut),
            point([-1.0, -1.0], 0.0, Link),
            point([1.0, 1.0], 0.0, Cut),
            point([1.0, 0.0], 0.0, Link),
            point([2.0, 1.0], 0.0, Cut),
        ]);
        assert_eq!(
            loaded_cut_crossings(&mut [&motions[0], &motions[1], &motions[2]]),
            1
        );
        assert_eq!(
            between_pass_cut_crossings(&mut [(0, &motions[0]), (0, &motions[2])]),
            0
        );
        // Replay can omit the low-load diagonal in motions[4]. The last
        // chord shares only an endpoint and is not a proper intersection.
        assert_eq!(loaded_cut_crossings(&mut [&motions[0], &motions[6]]), 0);
    }

    #[test]
    fn clear_transit_counts_only_preceding_cut_chords() {
        use MoveKind::{Cut, Lead, Link, Rapid, Retract};
        let motions = timed(&[
            point([-1.0, 0.0], 0.0, Cut),
            point([1.0, 0.0], 0.0, Cut),
            point([0.0, -1.0], 0.0, Rapid),
            point([0.0, 1.0], 0.0, Lead),
            point([-1.0, -0.5], 0.0, Link),
            point([1.0, -0.5], 0.0, Cut),
            point([1.0, -0.5], 1.0, Retract),
            point([0.5, -1.0], 1.0, Rapid),
            point([0.5, 1.0], 1.0, Lead),
        ]);
        // The first lead crosses the earlier cut and the late cut. Replay
        // omits the following link when its capsule still contains stock.
        assert_eq!(
            clear_transit_cut_crossings(&motions, &[&motions[2]], 0.0),
            1
        );
    }
}
