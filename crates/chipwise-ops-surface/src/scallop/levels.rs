//! Marching triangles and an area-weighted check against the extracted guides.

use super::field::{Marcher, check_cancelled};
use chipwise_geom::{Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use std::collections::{BTreeMap, HashMap};

type Edge = [u32; 2];

const MAX_LEVELS: usize = 50_000;
const MAX_SEGMENTS: usize = 4_000_000;

pub(super) struct Guide {
    pub(super) level: usize,
    pub(super) component: u32,
    pub(super) points: Vec<Point3>,
    pub(super) closed: bool,
}

pub(super) struct Levels {
    pub(super) guides: Vec<Guide>,
    pub(super) coverage: f64,
    pub(super) face_coverage: BTreeMap<FaceId, f64>,
}

fn edge(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

fn iso(level: usize, interval: f64) -> f64 {
    // Start half a step from the boundary or point source. Perturb in the
    // direction of increasing distance to avoid ambiguous level vertices.
    let value = (level as f64 + 0.5) * interval;
    value + 32.0 * f64::EPSILON * value
}

pub(super) fn extract(
    march: &Marcher<'_>,
    field: &[f64],
    interval: f64,
    nominal_stepover_mm: f64,
    scale: Option<&[f64]>,
) -> Result<Levels, String> {
    check_cancelled(march.cancellation)?;
    let mesh = march.mesh;
    if mesh.vertices().len() != field.len() || field.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Err(
            "Scallop guide extraction needs a valid distance for each working vertex.".into(),
        );
    }
    if !interval.is_finite()
        || interval <= 32.0 * f64::EPSILON
        || !nominal_stepover_mm.is_finite()
        || nominal_stepover_mm <= 0.0
        || scale.is_some_and(|scale| {
            scale.len() != field.len()
                || scale
                    .iter()
                    .any(|&s| !s.is_finite() || s <= 0.0 || !(interval / s).is_finite())
        })
    {
        return Err("Scallop contour spacing is outside the supported numerical range.".into());
    }

    let maximum = field.iter().copied().fold(0.0, f64::max);
    let level_count = (maximum / interval + 0.5).floor() as usize;
    if level_count > MAX_LEVELS {
        return Err(format!(
            "Scallop would need more than {MAX_LEVELS} levels. Increase cusp height or split the selection."
        ));
    }

    let mut segments = vec![Vec::new(); level_count];
    let mut segment_count = 0;
    for (triangle, &[a, b, c]) in mesh.triangles().iter().enumerate() {
        if triangle % 1024 == 0 {
            check_cancelled(march.cancellation)?;
        }
        let values = [a, b, c].map(|i| field[i as usize]);
        let minimum = values.into_iter().fold(f64::INFINITY, f64::min);
        let maximum = values.into_iter().fold(0.0, f64::max);
        // Allow for the tiny perturbation on the lower bound.
        let first = (minimum / interval - 0.5).floor() as usize;
        let end = ((maximum / interval + 0.5).floor() as usize).min(level_count);
        for (level, output) in segments.iter_mut().enumerate().take(end).skip(first) {
            let height = iso(level, interval);
            if height < minimum || height >= maximum {
                continue;
            }
            let mut hits = [edge(a, b), edge(b, c), edge(c, a)]
                .into_iter()
                .filter(|&[i, j]| (field[i as usize] > height) != (field[j as usize] > height));
            if let (Some(i), Some(j)) = (hits.next(), hits.next()) {
                output.push([i, j]);
                segment_count += 1;
                if segment_count > MAX_SEGMENTS {
                    return Err(format!(
                        "Scallop would need more than {MAX_SEGMENTS} guide segments. Increase cusp height or split the selection."
                    ));
                }
            }
        }
    }

    let mut guides = Vec::new();
    for (level, segments) in segments.iter().enumerate() {
        check_cancelled(march.cancellation)?;
        let height = iso(level, interval);
        for chain in chain_segments(segments)? {
            let closed = chain.first() == chain.last();
            let component = march.components[chain[0][0] as usize];
            let mut points: Vec<_> = chain
                .into_iter()
                .map(|[i, j]| {
                    let i = i as usize;
                    let j = j as usize;
                    let t = (height - field[i]) / (field[j] - field[i]);
                    mesh.vertices()[i].lerp(mesh.vertices()[j], t)
                })
                .collect();
            let coincident = (nominal_stepover_mm * 1e-9).powi(2);
            points.dedup_by(|a, b| a.distance_squared(*b) <= coincident);
            if closed && points.len() > 1 {
                if points[0].distance_squared(*points.last().unwrap()) <= coincident {
                    points.pop();
                }
                points.push(points[0]);
            }
            if points.len() >= if closed { 4 } else { 2 } {
                guides.push(Guide {
                    level,
                    component,
                    points,
                    closed,
                });
            }
        }
    }

    let (coverage, face_coverage) = measure_coverage(march, field, interval, scale, &guides)?;
    Ok(Levels {
        guides,
        coverage,
        face_coverage,
    })
}

fn chain_segments(segments: &[[Edge; 2]]) -> Result<Vec<Vec<Edge>>, String> {
    const NONE: usize = usize::MAX;
    let mut adjacency = HashMap::<Edge, [usize; 2]>::with_capacity(segments.len());
    for (i, endpoints) in segments.iter().enumerate() {
        for &point in endpoints {
            let arcs = adjacency.entry(point).or_insert([NONE; 2]);
            let Some(next) = arcs.iter_mut().find(|arc| **arc == NONE) else {
                return Err("Scallop found an ambiguous junction when joining guide segments. Repair the selected surface tessellation.".into());
            };
            *next = i;
        }
    }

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
            let Some(next) = adjacency[&to].into_iter().find(|&i| i != NONE && !used[i]) else {
                break;
            };
            segment = next;
            from = to;
        }
        output.push(chain);
    };

    // Walk endpoints first so open chains are emitted whole. Both sweeps use
    // the indexed triangle traversal order and never iterate the hash table.
    for (first, endpoints) in segments.iter().enumerate() {
        for &point in endpoints {
            if adjacency[&point][1] == NONE {
                trace(point, first);
            }
        }
    }
    for (first, &[a, _]) in segments.iter().enumerate() {
        trace(a, first);
    }
    Ok(output)
}

type Coverage = (f64, BTreeMap<FaceId, f64>);

fn measure_coverage(
    march: &Marcher<'_>,
    field: &[f64],
    interval: f64,
    scale: Option<&[f64]>,
    guides: &[Guide],
) -> Result<Coverage, String> {
    // A collapsed triangle supplies each segment's bounding box to the
    // geometry BVH. All distances below use the actual straight segment.
    let mut vertices = Vec::new();
    let mut segments = Vec::new();
    let mut labels = Vec::new();
    for guide in guides {
        let start = vertices.len() as u32;
        vertices.extend_from_slice(&guide.points);
        for i in start..vertices.len() as u32 - 1 {
            segments.push([i, i + 1, i + 1]);
            labels.push((guide.component, iso(guide.level, interval)));
        }
    }
    let placeholder = FaceInfo {
        id: FaceId(0),
        hint: SurfaceHint::Freeform,
    };
    let assignments = vec![placeholder.id; segments.len()];
    let segments = TriMesh::new(
        vertices,
        segments,
        assignments,
        vec![placeholder],
        MeshBuildOptions::default(),
    )
    .map_err(|err| format!("Scallop could not index guide coverage: {err}"))?;
    let bvh = Bvh::new(&segments);

    // Three equal-area quadrature points per working facet. A 20% margin
    // on the half step allows for field discretization and guide chords.
    // Check physical distance as well as field phase so a large all-source
    // facet cannot claim coverage merely because every arrival is zero.
    let mut candidates = Vec::new();
    let mut by_face = BTreeMap::<FaceId, (f64, f64)>::new();
    let mut total = 0.0;
    let mut covered = 0.0;
    for (triangle, indices) in march.mesh.triangles().iter().enumerate() {
        if triangle % 1024 == 0 {
            check_cancelled(march.cancellation)?;
        }
        let area = march.mesh.triangle_area(triangle as u32).unwrap();
        let face = march.mesh.face_of()[triangle];
        let component = march.components[indices[0] as usize];
        let points = indices.map(|i| march.mesh.vertices()[i as usize]);
        let values = indices.map(|i| field[i as usize]);
        let slowness = indices.map(|i| scale.map_or(1.0, |s| s[i as usize]));
        let center = points[0] + ((points[1] - points[0]) + (points[2] - points[0])) / 3.0;
        let mean_value = values.iter().sum::<f64>() / 3.0;
        let mean_slowness = slowness.iter().sum::<f64>() / 3.0;
        let mut hits = 0;
        for i in 0..3 {
            let point = center.midpoint(points[i]);
            let value = mean_value.midpoint(values[i]);
            let radius = interval * 0.60 / mean_slowness.midpoint(slowness[i]);
            let bounds = Aabb3 {
                min: point - radius,
                max: point + radius,
            };
            bvh.triangles_in_aabb(&bounds, &mut candidates)
                .map_err(|err| format!("Scallop could not sample guide coverage: {err}"))?;
            let radius_squared = radius * radius;
            if candidates.iter().any(|&index| {
                let (guide_component, height) = labels[index as usize];
                if guide_component != component || (height - value).abs() > 0.75 * interval {
                    return false;
                }
                let [start, end, _] = segments.triangle(index).unwrap();
                let edge = end - start;
                let t = ((point - start).dot(edge) / edge.length_squared()).clamp(0.0, 1.0);
                point.distance_squared(start + edge * t) <= radius_squared
            }) {
                hits += 1;
            }
        }

        let hit_area = area * f64::from(hits) / 3.0;
        let receipt = by_face.entry(face).or_default();
        receipt.0 += area;
        receipt.1 += hit_area;
        total += area;
        covered += hit_area;
    }

    Ok((
        covered / total,
        by_face
            .into_iter()
            .map(|(face, (area, covered))| (face, covered / area))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_camcore::pipeline::CancellationToken;
    use std::f64::consts::TAU;

    fn mesh(points: Vec<Point3>, triangles: Vec<[u32; 3]>, assignments: Vec<FaceId>) -> TriMesh {
        let faces = [FaceId(0), FaceId(1)].map(|id| FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        });
        TriMesh::new(
            points,
            triangles,
            assignments,
            faces.to_vec(),
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn contour_runs_through_a_vertex_as_one_open_guide() {
        let mesh = mesh(
            vec![
                Point3::ZERO,
                Point3::X,
                Point3::X + Point3::Y,
                Point3::Y,
                Point3::new(0.5, 0.5, 0.0),
            ],
            vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
            vec![FaceId(0); 4],
        );
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        let result = extract(&march, &[0.0, 1.0, 1.0, 0.0, 0.5], 1.0, 1.0, None).unwrap();
        assert_eq!(result.guides.len(), 1);
        let guide = &result.guides[0];
        assert_eq!(guide.level, 0);
        assert!(!guide.closed);
        assert!(guide.points.iter().all(|p| (p.x - 0.5).abs() < 1e-12));
        assert!((guide.points[0].distance(*guide.points.last().unwrap()) - 1.0).abs() < 1e-12);
        assert_eq!(result.coverage, 1.0);
    }

    #[test]
    fn cylinder_isoline_closes_without_a_chart_seam() {
        let count = 18;
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut field = Vec::new();
        for x in [0.0, 1.0] {
            for i in 0..count {
                let (y, z) = (TAU * f64::from(i) / f64::from(count)).sin_cos();
                points.push(Point3::new(x, y, z));
                field.push(x);
            }
        }
        for i in 0..count {
            let j = (i + 1) % count;
            triangles.extend([[i, j, i + count], [j, j + count, i + count]]);
        }
        let mesh = mesh(points, triangles, vec![FaceId(0); 2 * count as usize]);
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        let result = extract(&march, &field, 1.0, 1.0, None).unwrap();
        assert_eq!(result.guides.len(), 1);
        let guide = &result.guides[0];
        assert!(guide.closed);
        assert_eq!(guide.points.first(), guide.points.last());
        assert!(guide.points.iter().all(|p| (p.x - 0.5).abs() < 1e-12));
    }

    #[test]
    fn coverage_does_not_credit_a_source_plateau_on_another_sheet() {
        let square = [Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::Y];
        let other = square.map(|p| p + 0.001 * Point3::Z);
        let mesh = mesh(
            [square, other].concat(),
            vec![[0, 1, 2], [2, 3, 0], [4, 5, 6], [6, 7, 4]],
            vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)],
        );
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        let result = extract(
            &march,
            &[0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            1.0,
            1.0,
            None,
        )
        .unwrap();
        assert_eq!(result.face_coverage[&FaceId(0)], 1.0);
        assert_eq!(result.face_coverage[&FaceId(1)], 0.0);
        assert_eq!(result.coverage, 0.5);
    }
}
