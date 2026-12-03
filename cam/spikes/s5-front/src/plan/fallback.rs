//! Bounded geometry proposals. Engagement and connection checks happen at commit.

use std::f64::consts::{PI, TAU};

use crate::section::{Edge, EdgeKind, Point};

use super::{
    contour::Contour,
    field::Field,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
};

/// Propose straight rails where many rays from a classified open edge hit
/// the same front. The caller clips each rail and proves the actual cut.
pub(super) fn open_edge_rails(
    field: &Field,
    edges: &[Edge],
    radius: f64,
    radial: f64,
    spacing: f64,
    max_vertices: usize,
) -> Vec<Contour> {
    let mut rails = Vec::new();
    for edge in edges
        .iter()
        .filter(|edge| matches!(edge.kind, EdgeKind::Open))
    {
        for pair in edge.points.windows(2) {
            let [mut a, mut b] = [pair[0], pair[1]];
            let length = distance(a, b);
            if length < 2.0 * radius {
                continue;
            }
            let mut heading = unit(sub(b, a));
            let mut normal = scale(left(heading), -1.0);
            let mid = lerp(a, b, 0.5);
            let probe = scale(normal, 0.25 * field.pitch);
            match (
                field.inside_stock(add(mid, probe)),
                field.inside_stock(sub(mid, probe)),
            ) {
                (true, false) => {}
                (false, true) => {
                    std::mem::swap(&mut a, &mut b);
                    heading = scale(heading, -1.0);
                    normal = scale(normal, -1.0);
                }
                _ => continue,
            }
            let intervals = (length / radius).ceil().clamp(5.0, 32.0) as usize;
            let inset = radius.min(0.20 * length);
            let mut offsets = (0..=intervals)
                .filter_map(|i| {
                    let station = inset + (length - 2.0 * inset) * i as f64 / intervals as f64;
                    let at = add(a, scale(heading, station));
                    first_crossing(field, at, normal, radius, radial)
                })
                .collect::<Vec<_>>();
            offsets.sort_unstable_by(f64::total_cmp);

            let mut support = Vec::new();
            let mut start = 0;
            while start + 1 < offsets.len() {
                let end = offsets.partition_point(|&t| t <= offsets[start] + 0.5 * field.pitch);
                if end - start >= 2 {
                    support.push((end - start, offsets[(start + end - 1) / 2]));
                }
                start = end;
            }
            support.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)));
            for &(_, offset) in support.iter().take(3) {
                let d = scale(normal, offset);
                let tangent = scale(heading, radius);
                let rail = Contour {
                    points: vec![add(sub(a, tangent), d), add(add(b, tangent), d)],
                    closed: false,
                };
                if let Some(rail) = rail.resample(spacing, max_vertices) {
                    rails.push(rail);
                }
            }
        }
    }
    rails
}

fn first_crossing(
    field: &Field,
    at: Point,
    inward: Point,
    radius: f64,
    radial: f64,
) -> Option<f64> {
    let iso = (radius - radial).max(0.25 * field.pitch);
    let sample = |t| field.sample_distance(add(at, scale(inward, t))) - iso;
    let mut offset = -radius - field.pitch;
    let mut value = sample(offset);
    for _ in 0..512 {
        let next = offset + (0.5 * value).max(0.5 * field.pitch);
        if next > 12.0 * radius {
            return None;
        }
        let next_value = sample(next);
        if value > 0.0 && next_value <= 0.0 {
            let hit = offset + (next - offset) * value / (value - next_value);
            let point = add(at, scale(inward, hit));
            return field.legal(point, point).then_some(hit);
        }
        offset = next;
        value = next_value;
    }
    None
}

pub(super) fn trochoid(
    field: &Field,
    at: Point,
    heading: Point,
    min_radius: f64,
    pitch: f64,
    revolutions: usize,
    spacing: f64,
    max_vertices: usize,
    side: f64,
) -> Option<Vec<Point>> {
    let heading = unit(heading);
    if heading == [0.0; 2] || !(pitch > 0.0 && spacing > 0.0) || !(1..=8).contains(&revolutions) {
        return None;
    }
    let advance = pitch / TAU;
    // At the slowest point of a drifting circle the local curvature radius
    // is (radius - advance)^2 / radius. Solve for the geometric radius.
    let radius = 0.5
        * (min_radius + 2.0 * advance + (min_radius * (min_radius + 4.0 * advance)).sqrt())
        + 0.02 * field.pitch;
    let extent = pitch * revolutions as f64;
    let normal = left(heading);
    let start = ridge(field, at, normal, radius, 2.0 * min_radius)?;
    // The second local cross-section estimates a straight ridge tangent.
    // Extend the measuring baseline beyond a small pitch to avoid amplifying
    // raster quantization when the engagement solver reduces the advance.
    let look = extent.max(4.0 * field.pitch);
    let next = ridge(
        field,
        add(start, scale(heading, look)),
        normal,
        radius,
        radius,
    )?;
    let axis = unit(sub(next, start));
    if dot(axis, heading) < 0.75 {
        return None;
    }

    let per_turn = (TAU * (radius + advance) / spacing).ceil().max(24.0);
    if per_turn > max_vertices.saturating_sub(1) as f64 / revolutions as f64 {
        return None;
    }
    let points = trochoid_points(
        start,
        axis,
        radius,
        advance,
        per_turn as usize,
        revolutions,
        side,
    );
    legal(field, &points).then_some(points)
}

fn ridge(field: &Field, at: Point, normal: Point, radius: f64, reach: f64) -> Option<Point> {
    let step = 0.5 * field.pitch;
    let count = (reach / step).ceil().min(128.0) as isize;
    let at_offset = |i: isize| add(at, scale(normal, i as f64 * step));
    let values = (-count - 1..=count + 1)
        .map(|i| field.sample_clearance(at_offset(i)))
        .collect::<Vec<_>>();
    (-count..=count)
        .filter(|&i| {
            let j = (i + count + 1) as usize;
            let [a, b, c] = [values[j - 1], values[j], values[j + 1]];
            b + 0.75 * field.pitch >= radius && b >= a && b >= c && (b > a || b > c)
        })
        .min_by_key(|&i| (i.abs(), i))
        .map(at_offset)
}

fn trochoid_points(
    at: Point,
    heading: Point,
    radius: f64,
    advance: f64,
    per_turn: usize,
    revolutions: usize,
    side: f64,
) -> Vec<Point> {
    let normal = left(heading);
    (0..=per_turn * revolutions)
        .map(|i| {
            let phi = TAU * i as f64 / per_turn as f64;
            let (sine, cosine) = phi.sin_cos();
            // Start tangentially on the chosen side of the ridge.
            add(
                at,
                add(
                    scale(heading, advance * phi + radius * sine),
                    scale(normal, side * radius * cosine),
                ),
            )
        })
        .collect()
}

pub(super) fn corner_arcs(
    field: &Field,
    a: Point,
    b: Point,
    c: Point,
    min_radius: f64,
    stepover: f64,
    spacing: f64,
    max_vertices: usize,
) -> Vec<Vec<Point>> {
    let incoming = unit(sub(b, a));
    let outgoing = unit(sub(c, b));
    let turn = dot(left(incoming), outgoing).atan2(dot(incoming, outgoing));
    if !(0.05..PI - 0.05).contains(&turn) || spacing <= 0.0 {
        return Vec::new();
    }
    [2.0, 1.0, 0.0]
        .into_iter()
        .filter_map(|step| {
            // A larger fillet lies farther into the already cleared side of
            // the corner. Progressively smaller fillets approach the wall.
            let radius = min_radius + step * stepover;
            let trim = radius * (0.5 * turn).tan();
            let intervals = (radius * turn / spacing).ceil().max(3.0);
            if trim > 3.0 * min_radius || intervals > max_vertices.saturating_sub(1) as f64 {
                return None;
            }
            let from = sub(b, scale(incoming, trim));
            let normal = left(incoming);
            let centre = add(from, scale(normal, radius));
            let points = (0..=intervals as usize)
                .map(|i| {
                    let (sine, cosine) = (turn * i as f64 / intervals).sin_cos();
                    add(
                        centre,
                        add(
                            scale(incoming, radius * sine),
                            scale(normal, -radius * cosine),
                        ),
                    )
                })
                .collect::<Vec<_>>();
            legal(field, &points).then_some(points)
        })
        .collect()
}

fn legal(field: &Field, points: &[Point]) -> bool {
    points.windows(2).all(|pair| field.legal(pair[0], pair[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::contour::signed_curvature;
    use crate::section::{Level, Orientation, Section};

    #[test]
    fn drifting_loops_turn_clockwise_without_losing_the_minimum_radius() {
        let path = trochoid_points([0., 0.], [1., 0.], 3.5, 0.25, 48, 2, 1.0);
        for v in path.windows(3) {
            let curvature = signed_curvature(v[0], v[1], v[2]);
            assert!(curvature < 0.0 && curvature >= -1.0 / 3.0);
        }
        assert!((path[96][0] - 0.5 * TAU).abs() < 1e-9);
        assert!((path[96][1] - path[0][1]).abs() < 1e-9);
    }

    #[test]
    fn open_rail_orients_against_reverse_classified_edge() {
        let rectangle =
            |x: [f64; 2], y: [f64; 2]| vec![[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
        let stock = rectangle([0.0, 30.0], [0.0, 20.0]);
        let level = Level {
            level: 0,
            top: 1.0,
            depth: 0.0,
            tool_radius: 2.0,
            stepover: 0.6,
            max_engagement_rad: 0.8,
            toolpath_tolerance_mm: None,
            section: Section {
                orientation: Orientation::CcwOuterCwHoles,
                protected_geometry: None,
                wall_geometry: None,
                domain_geometry: None,
                removable_polylines: vec![stock.clone()],
                stock_polylines: vec![stock],
                centre_domain_polylines: vec![rectangle([-4.0, 34.0], [-4.0, 24.0])],
                wall_offset_polylines: Vec::new(),
                protected_polylines: Vec::new(),
                approach_stock_polylines: None,
                local_refinement: false,
                edges: vec![Edge {
                    kind: EdgeKind::Open,
                    points: vec![[0.0, 0.0], [30.0, 0.0]],
                }],
            },
            before_path: Vec::new(),
        };
        let field = Field::new(&level, false).unwrap();
        let rails = open_edge_rails(&field, &level.section.edges, 2.0, 0.6, 0.25, 200);
        assert_eq!(rails.len(), 1);
        let points = &rails[0].points;
        assert_eq!(points[0][0], 32.0);
        assert_eq!(points.last().unwrap()[0], -2.0);
        assert!(points.iter().all(|p| p[1] == points[0][1]));
        assert!((points[0][1] + 1.4).abs() <= field.pitch);
    }
}
