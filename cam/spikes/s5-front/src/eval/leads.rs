//! Crossings of planar approach and departure chords at the level depth.

use crate::section::{MoveKind, Point};

use super::motion::{Motion, lerp};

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

/// Count chord pairs. Two loaded chords in the same contiguous pass do
/// not contribute, and end-point contacts are not proper intersections.
pub(super) fn cut_crossings(chords: &mut [(usize, &Motion)]) -> usize {
    let min_x = |m: &Motion| m.from[0].min(m.to[0]);
    chords.sort_by(|(_, a), (_, b)| min_x(a).total_cmp(&min_x(b)));
    chords
        .iter()
        .enumerate()
        .map(|(i, &(pass, a))| {
            let max_x = a.from[0].max(a.to[0]);
            chords[i + 1..]
                .iter()
                .take_while(|(_, b)| min_x(b) <= max_x)
                .filter(|&&(other, b)| {
                    pass != other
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
    fn loaded_cut_crossings_count_pairs_from_distinct_passes() {
        use MoveKind::{Cut, Link};
        let motions = timed(&[
            point([-1.0, 0.0], 0.0, Cut),
            point([1.0, 0.0], 0.0, Cut),
            point([0.0, -1.0], 0.0, Link),
            point([0.0, 1.0], 0.0, Cut),
            point([-1.0, -1.0], 0.0, Link),
            point([1.0, 1.0], 0.0, Cut),
            point([1.0, 0.0], 0.0, Link),
            point([2.0, 1.0], 0.0, Cut),
        ]);
        assert_eq!(cut_crossings(&mut [(0, &motions[0]), (1, &motions[2])]), 1);
        assert_eq!(cut_crossings(&mut [(0, &motions[0]), (0, &motions[2])]), 0);
        // The diagonal in motions[4] is excluded when replay found no
        // engagement on that chord. The last chord only shares an endpoint.
        assert_eq!(cut_crossings(&mut [(0, &motions[0]), (1, &motions[6])]), 0);
    }
}
