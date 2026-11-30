//! Shared piecewise-linear isolines on the original working mesh.

use chipwise_geom::{TriMesh, Vec3};
use serde::Serialize;
use std::collections::BTreeMap;

pub const RESAMPLE_MM: f64 = 0.01;
pub const MIN_FRAGMENT_MM: f64 = 0.10;

#[derive(Debug)]
pub struct Guide {
    pub level: usize,
    pub points: Vec<Vec3>,
    pub closed: bool,
}

#[derive(Debug)]
pub struct LevelSets {
    pub curves: Vec<Guide>,
    pub metrics: LevelMetrics,
}

#[derive(Debug, Default, Serialize)]
pub struct LevelMetrics {
    pub occupied_levels: usize,
    pub pieces_per_level: Vec<usize>,
    pub passes: usize,
    pub closed_passes: usize,
    pub junctions: usize,
    pub dropped_fragments: usize,
    pub dropped_length_mm: f64,
    pub length_mm: f64,
    pub minimum_discrete_radius_mm: Option<f64>,
    pub kinks_above_5_deg: usize,
    pub kinks_above_30_deg: usize,
    pub terminal_patches: usize,
    pub terminal_excess_area_mm2: f64,
    pub largest_terminal_excess_patch_mm2: f64,
    pub largest_terminal_patch_peak_part_mm: Option<[f64; 3]>,
}

type Edge = [u32; 2];

fn edge(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

// Separate the iso-value from coincident vertices to avoid arbitrary topology
// decisions on a level edge or face. Levels still agree to machine precision.
fn iso(level: usize, interval: f64) -> f64 {
    let value = level as f64 * interval;
    value + 32.0 * f64::EPSILON * value.max(1.0)
}

pub fn extract(mesh: &TriMesh, field: &[f64], interval: f64) -> Result<LevelSets, String> {
    if mesh.vertices().len() != field.len() || field.iter().any(|v| !v.is_finite()) {
        return Err("level extraction requires one finite field value per working vertex".into());
    }
    if !interval.is_finite() || interval <= 32.0 * f64::EPSILON {
        return Err("level interval must be positive and numerically resolvable".into());
    }
    let maximum = field.iter().copied().fold(0.0, f64::max);
    let level_count = (maximum / interval).floor() as usize;
    if level_count > 50_000 {
        return Err(format!(
            "field implies {level_count} levels, over the 50,000-level spike limit"
        ));
    }

    let mut segments = vec![Vec::new(); level_count + 1];
    for &[a, b, c] in mesh.triangles() {
        let values = [field[a as usize], field[b as usize], field[c as usize]];
        let minimum = values.into_iter().fold(f64::INFINITY, f64::min);
        let maximum = values.into_iter().fold(f64::NEG_INFINITY, f64::max);
        let first = ((minimum / interval).floor() as usize).max(1);
        let last = ((maximum / interval).floor() as usize).min(level_count);
        for (level, output) in segments.iter_mut().enumerate().take(last + 1).skip(first) {
            let height = iso(level, interval);
            if height < minimum || height >= maximum {
                continue;
            }
            let edges = [edge(a, b), edge(b, c), edge(c, a)];
            let mut hits = edges
                .into_iter()
                .filter(|&[i, j]| (field[i as usize] > height) != (field[j as usize] > height));
            if let (Some(i), Some(j)) = (hits.next(), hits.next()) {
                output.push([i, j]);
            }
        }
    }

    let mut curves = Vec::new();
    let mut metrics = LevelMetrics::default();
    for (level, segments) in segments.iter().enumerate().skip(1) {
        let before = curves.len();
        let chains = chain_segments(segments, &mut metrics.junctions);
        let height = iso(level, interval);
        for chain in chains {
            let closed = chain.first() == chain.last();
            let knots: Vec<_> = chain
                .into_iter()
                .map(|[i, j]| {
                    let i = i as usize;
                    let j = j as usize;
                    let t = (height - field[i]) / (field[j] - field[i]);
                    mesh.vertices()[i].lerp(mesh.vertices()[j], t)
                })
                .collect();
            let length: f64 = knots.windows(2).map(|p| p[0].distance(p[1])).sum();
            if length < MIN_FRAGMENT_MM {
                metrics.dropped_fragments += 1;
                metrics.dropped_length_mm += length;
                continue;
            }
            metrics.length_mm += length;
            metrics.closed_passes += usize::from(closed);
            // Suppress numerically coincident knots from exact vertex hits when
            // measuring angles. The emitted path still runs through each facet.
            let mut directional_knots = knots.clone();
            if closed {
                directional_knots.pop();
            }
            directional_knots.dedup_by(|a, b| a.distance_squared(*b) <= 1e-16);
            if closed
                && directional_knots.len() > 1
                && directional_knots[0].distance_squared(*directional_knots.last().unwrap())
                    <= 1e-16
            {
                directional_knots.pop();
            }
            measure_turns(&directional_knots, closed, &mut metrics);
            curves.push(Guide {
                level,
                points: resample(&knots),
                closed,
            });
        }
        let pieces = curves.len() - before;
        metrics.pieces_per_level.push(pieces);
        metrics.occupied_levels += usize::from(pieces > 0);
    }
    metrics.passes = curves.len();
    measure_terminal_patches(mesh, field, interval, level_count, &mut metrics);
    Ok(LevelSets { curves, metrics })
}

fn chain_segments(segments: &[[Edge; 2]], junctions: &mut usize) -> Vec<Vec<Edge>> {
    let mut adjacency = BTreeMap::<Edge, Vec<usize>>::new();
    for (i, [a, b]) in segments.iter().copied().enumerate() {
        adjacency.entry(a).or_default().push(i);
        adjacency.entry(b).or_default().push(i);
    }
    *junctions += adjacency.values().filter(|arcs| arcs.len() > 2).count();

    let mut used = vec![false; segments.len()];
    let mut output = Vec::new();
    let mut trace = |start: Edge, first: usize| {
        if used[first] {
            return;
        }
        let mut chain = vec![start];
        let mut from = start;
        let mut segment = first;
        loop {
            used[segment] = true;
            let [a, b] = segments[segment];
            let to = if a == from { b } else { a };
            chain.push(to);
            let neighbors = &adjacency[&to];
            if to == start || neighbors.len() != 2 {
                break;
            }
            let Some(next) = neighbors.iter().copied().find(|&i| !used[i]) else {
                break;
            };
            segment = next;
            from = to;
        }
        output.push(chain);
    };

    // Open chains and branches first. A degree > 2 contour intersection has
    // no canonical pairing on this input, so all incident pieces end there.
    for (&point, incident) in &adjacency {
        if incident.len() != 2 {
            for &first in incident {
                trace(point, first);
            }
        }
    }
    for (first, [a, _]) in segments.iter().copied().enumerate() {
        trace(a, first);
    }
    output
}

fn resample(knots: &[Vec3]) -> Vec<Vec3> {
    let mut points = vec![knots[0]];
    for pair in knots.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let count = (a.distance(b) / RESAMPLE_MM).ceil() as usize;
        for i in 1..count {
            points.push(a.lerp(b, i as f64 / count as f64));
        }
        if b != *points.last().unwrap() {
            points.push(b);
        }
    }
    points
}

fn measure_turns(points: &[Vec3], closed: bool, metrics: &mut LevelMetrics) {
    let mut turn = |a: Vec3, b: Vec3, c: Vec3| {
        let incoming = b - a;
        let outgoing = c - b;
        let cross = incoming.cross(outgoing).length();
        let angle = cross.atan2(incoming.dot(outgoing)).to_degrees();
        metrics.kinks_above_5_deg += usize::from(angle > 5.0);
        metrics.kinks_above_30_deg += usize::from(angle > 30.0);

        let product = incoming.length() * outgoing.length();
        let radius = if cross > 1e-10 * product {
            Some(a.distance(c) * product / (2.0 * cross))
        } else if angle > 90.0 {
            Some(0.0)
        } else {
            None
        };
        if let Some(radius) = radius {
            metrics.minimum_discrete_radius_mm = Some(
                metrics
                    .minimum_discrete_radius_mm
                    .map_or(radius, |minimum| minimum.min(radius)),
            );
        }
    };

    for triple in points.windows(3) {
        turn(triple[0], triple[1], triple[2]);
    }
    if closed && points.len() >= 3 {
        let last = points.len() - 1;
        turn(points[last - 1], points[last], points[0]);
        turn(points[last], points[0], points[1]);
    }
}

fn root(parent: &mut [usize], mut node: usize) -> usize {
    while parent[node] != node {
        parent[node] = parent[parent[node]];
        node = parent[node];
    }
    node
}

// For level j, query components of {field > (j+1/2)*interval}. Count an
// entire component only if it has no vertex above level j+1. Such a pocket
// cannot receive the next contour, and the sampled field predicts it is
// more than half a spacing from all lower levels. This is an iso-field area
// proxy, distinct from the independent swept-tool coverage measurement.
fn measure_terminal_patches(
    mesh: &TriMesh,
    field: &[f64],
    interval: f64,
    level_count: usize,
    metrics: &mut LevelMetrics,
) {
    let mut candidates = vec![Vec::new(); level_count + 1];
    let mut neighbors = vec![Vec::new(); field.len()];
    for (i, &[a, b, c]) in mesh.triangles().iter().enumerate() {
        let [a, b, c] = [a as usize, b as usize, c as usize];
        for (v, n) in [(a, b), (b, a), (b, c), (c, b), (c, a), (a, c)] {
            neighbors[v].push(n);
        }
        let vertex = [a, b, c]
            .into_iter()
            .max_by(|&p, &q| field[p].total_cmp(&field[q]))
            .unwrap();
        let maximum = field[vertex];
        let level = (maximum / interval).floor() as usize;
        if maximum > (level as f64 + 0.5) * interval {
            candidates[level].push((i, vertex));
        }
    }
    let mut order: Vec<_> = (0..field.len()).collect();
    order.sort_unstable_by(|&a, &b| field[b].total_cmp(&field[a]).then_with(|| a.cmp(&b)));
    let mut parent = vec![usize::MAX; field.len()];
    let mut active = 0;
    for (level, candidates) in candidates.iter().enumerate().rev() {
        if candidates.is_empty() {
            continue;
        }
        let cutoff = (level as f64 + 0.5) * interval;
        let next = iso(level + 1, interval);
        while active < order.len() && field[order[active]] > cutoff {
            let vertex = order[active];
            parent[vertex] = vertex;
            let mut top = vertex;
            for &neighbor in &neighbors[vertex] {
                if parent[neighbor] == usize::MAX {
                    continue;
                }
                let other = root(&mut parent, neighbor);
                if field[other] > field[top] || field[other] == field[top] && other < top {
                    parent[top] = other;
                    top = other;
                } else {
                    parent[other] = top;
                }
            }
            active += 1;
        }

        let mut patches = BTreeMap::<usize, f64>::new();
        for &(face, vertex) in candidates {
            let top = root(&mut parent, vertex);
            if field[top] > next {
                continue;
            }
            let triangle = mesh.triangles()[face];
            let area = mesh.triangle_area(face as u32).unwrap_or(0.0)
                * clipped_fraction(triangle.map(|i| field[i as usize]), cutoff);
            *patches.entry(top).or_default() += area;
        }
        metrics.terminal_patches += patches.len();
        for (peak, area) in patches {
            metrics.terminal_excess_area_mm2 += area;
            if area > metrics.largest_terminal_excess_patch_mm2 {
                metrics.largest_terminal_excess_patch_mm2 = area;
                metrics.largest_terminal_patch_peak_part_mm =
                    Some(mesh.vertices()[peak].to_array());
            }
        }
    }
}

fn clipped_fraction(mut field: [f64; 3], cutoff: f64) -> f64 {
    field.sort_unstable_by(f64::total_cmp);
    let [lo, mid, hi] = field;
    if cutoff < lo {
        1.0
    } else if cutoff >= hi {
        0.0
    } else if cutoff < mid {
        1.0 - (cutoff - lo) / (mid - lo) * (cutoff - lo) / (hi - lo)
    } else {
        (hi - cutoff) / (hi - lo) * (hi - cutoff) / (hi - mid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint};
    use std::f64::consts::TAU;

    fn mesh(points: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> TriMesh {
        let face = FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        };
        let face_of = vec![face.id; triangles.len()];
        TriMesh::new(
            points,
            triangles,
            face_of,
            vec![face],
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn contour_runs_through_vertex_without_disconnected_segments() {
        let mesh = mesh(
            vec![
                Vec3::ZERO,
                Vec3::X,
                Vec3::X + Vec3::Y,
                Vec3::Y,
                Vec3::splat(0.5).with_z(0.0),
            ],
            vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
        );
        let result = extract(&mesh, &[0.0, 1.0, 1.0, 0.0, 0.5], 0.5).unwrap();
        assert_eq!(result.curves.len(), 1);
        assert_eq!(result.curves[0].level, 1);
        assert!(!result.curves[0].closed);
        assert!((result.metrics.length_mm - 1.0).abs() < 1e-12);
        assert_eq!(result.metrics.kinks_above_5_deg, 0);
    }

    #[test]
    fn cylinder_isoline_is_a_single_closed_guide() {
        let count = 18;
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut field = Vec::new();
        for x in [0.0, 1.0] {
            for i in 0..count {
                let (y, z) = (TAU * f64::from(i) / f64::from(count)).sin_cos();
                points.push(Vec3::new(x, y, z));
                field.push(x);
            }
        }
        for i in 0..count {
            let j = (i + 1) % count;
            triangles.extend([[i, j, i + count], [j, j + count, i + count]]);
        }
        let mesh = mesh(points, triangles);
        let result = extract(&mesh, &field, 0.5).unwrap();
        assert_eq!(result.curves.len(), 1);
        let guide = &result.curves[0];
        assert!(guide.closed);
        assert_eq!(guide.points.first(), guide.points.last());
        assert!(
            guide
                .points
                .windows(2)
                .all(|p| p[0].distance(p[1]) <= RESAMPLE_MM + 1e-12)
        );
    }

    #[test]
    fn terminal_peak_fraction_is_clipped_in_surface_area() {
        let mesh = mesh(vec![Vec3::ZERO, Vec3::X, Vec3::Y], vec![[0, 1, 2]]);
        let result = extract(&mesh, &[0.0, 0.0, 1.75], 1.0).unwrap();
        assert_eq!(result.metrics.terminal_patches, 1);
        let expected = 0.5 * (1.0_f64 / 7.0).powi(2);
        assert!((result.metrics.terminal_excess_area_mm2 - expected).abs() < 1e-12);
    }
}
