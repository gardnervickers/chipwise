//! First-order fast marching on the piecewise-flat working mesh. Bounded hinge
//! unfolding supplies virtual stencils at obtuse corners (Kimmel–Sethian).

use chipwise_camcore::pipeline::CancellationToken;
use chipwise_geom::{Bvh, Point3, TriMesh, Vec2};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Clone, Copy)]
struct Entry {
    value: f64,
    index: usize,
}

impl Eq for Entry {}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .value
            .total_cmp(&self.value)
            .then_with(|| other.index.cmp(&self.index))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn relax(heap: &mut BinaryHeap<Entry>, values: &mut [f64], index: usize, value: f64) {
    if value < values[index] {
        values[index] = value;
        heap.push(Entry { value, index });
    }
}

#[derive(Clone, Copy)]
struct Stencil {
    target: usize,
    supports: [usize; 2],
    lengths: [f64; 2],
    base: f64,
    along: f64,
    height: f64,
}

impl Stencil {
    fn new(target: u32, supports: [u32; 2], a: Vec2, b: Vec2) -> Self {
        let axis = b - a;
        let base = axis.length();
        Self {
            target: target as usize,
            supports: supports.map(|i| i as usize),
            lengths: [a.length(), b.length()],
            base,
            along: (-a).dot(axis) / base,
            height: axis.perp_dot(-a).abs() / base,
        }
    }

    fn update(&self, values: &[f64], accepted: &[bool], scale: Option<&[f64]>) -> f64 {
        let [a, b] = self.supports;
        let center = scale.map_or(1.0, |s| s[self.target]);
        match (accepted[a], accepted[b]) {
            (true, true) => {
                let s = scale.map_or(1.0, |s| (center + s[a] + s[b]) / 3.0);
                let da = values[a];
                let db = values[b];
                let edge_a = da + self.lengths[0] * scale.map_or(1.0, |s| (center + s[a]) / 2.0);
                let edge_b = db + self.lengths[1] * scale.map_or(1.0, |s| (center + s[b]) / 2.0);
                let fallback = edge_a.min(edge_b);
                let tangent = (db - da) / self.base;
                if tangent.abs() >= s {
                    return fallback;
                }
                let normal = (s * s - tangent * tangent).sqrt();
                let foot = self.along - self.height * tangent / normal;
                let candidate = da + tangent * self.along + normal * self.height;
                if (0.0..=self.base).contains(&foot) && candidate + 1e-12 >= da.max(db) {
                    candidate.min(fallback)
                } else {
                    fallback
                }
            }
            (true, false) => {
                values[a] + self.lengths[0] * scale.map_or(1.0, |s| (center + s[a]) / 2.0)
            }
            (false, true) => {
                values[b] + self.lengths[1] * scale.map_or(1.0, |s| (center + s[b]) / 2.0)
            }
            (false, false) => f64::INFINITY,
        }
    }
}

struct Unfolder<'a> {
    mesh: &'a TriMesh,
    across: Vec<[Option<u32>; 3]>,
}

impl<'a> Unfolder<'a> {
    fn split(&self, triangle: u32, at: usize, a: Vec2, b: Vec2) -> Option<(u32, Vec2)> {
        let ids = self.mesh.triangles()[triangle as usize];
        let limits = [
            b.y.atan2(b.x) - std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        ];
        let mut visited = vec![triangle];
        let mut budget = 96;
        self.search(
            triangle,
            at,
            [ids[(at + 1) % 3], ids[(at + 2) % 3]],
            [a, b],
            Vec2::ZERO,
            limits,
            &mut visited,
            &mut budget,
        )
    }

    // Clip the visibility sector by each crossed edge. This prevents a
    // directional edge from jumping outside the traversed triangle corridor.
    #[allow(clippy::too_many_arguments)]
    fn search(
        &self,
        triangle: u32,
        opposite: usize,
        edge: [u32; 2],
        [a, b]: [Vec2; 2],
        previous: Vec2,
        limits: [f64; 2],
        visited: &mut Vec<u32>,
        budget: &mut usize,
    ) -> Option<(u32, Vec2)> {
        let next = self.across[triangle as usize][opposite]?;
        if *budget == 0 || visited.len() >= 32 || visited.contains(&next) {
            return None;
        }
        *budget -= 1;

        let next_ids = self.mesh.triangles()[next as usize];
        let third = *next_ids.iter().find(|id| !edge.contains(id))?;
        let vertex = |i| self.mesh.vertices()[i as usize];
        let pa = vertex(edge[0]);
        let pb = vertex(edge[1]);
        let pc = vertex(third);
        let ab = pb - pa;
        let ac = pc - pa;
        let base = ab.length();
        let along = ab.dot(ac) / base;
        let height = ab.cross(ac).length() / base;
        let direction = (b - a).normalize();
        let old_side = direction.perp_dot(previous - a).signum();
        let c = a + direction * along - direction.perp() * (old_side * height);
        if !c.is_finite() || c.length_squared() == 0.0 {
            return None;
        }
        let angle = c.y.atan2(c.x);
        if (limits[0]..=limits[1]).contains(&angle) {
            return Some((third, c));
        }

        visited.push(next);
        let mut best = None;
        for (indices, positions, old, excluded) in [
            ([edge[0], third], [a, c], b, edge[1]),
            ([third, edge[1]], [c, b], a, edge[0]),
        ] {
            if let Some(narrowed) = intersect_sector(positions, limits) {
                let local = next_ids.iter().position(|&id| id == excluded).unwrap();
                if let Some(candidate) = self.search(
                    next, local, indices, positions, old, narrowed, visited, budget,
                ) {
                    best = Some(candidate);
                    break;
                }
            }
        }
        visited.pop();
        best
    }
}

fn intersect_sector([a, b]: [Vec2; 2], limits: [f64; 2]) -> Option<[f64; 2]> {
    let low = Vec2::new(limits[0].cos(), limits[0].sin());
    let high = Vec2::new(limits[1].cos(), limits[1].sin());
    let mut from = 0.0_f64;
    let mut to = 1.0_f64;
    for (u, v) in [
        (low.perp_dot(a), low.perp_dot(b)),
        (a.perp_dot(high), b.perp_dot(high)),
    ] {
        if u < 0.0 && v < 0.0 {
            return None;
        }
        if u < 0.0 {
            from = from.max(u / (u - v));
        }
        if v < 0.0 {
            to = to.min(u / (u - v));
        }
    }
    if to - from <= 1e-13 {
        return None;
    }
    let first = a.lerp(b, from);
    let last = a.lerp(b, to);
    let first = first.y.atan2(first.x);
    let last = last.y.atan2(last.x);
    let result = [
        first.min(last).max(limits[0]),
        first.max(last).min(limits[1]),
    ];
    (result[1] - result[0] > 1e-13).then_some(result)
}

type Edge = [u32; 2];
const UNUSED: u32 = u32::MAX;

/// Geometry and reverse incidence shared by the physical and weighted marches.
pub(super) struct Marcher<'a> {
    pub(super) mesh: &'a TriMesh,
    pub(super) cancellation: &'a CancellationToken,
    boundary: Vec<Edge>,
    pub(super) components: Vec<u32>,
    stencils: Vec<Stencil>,
    offsets: Vec<usize>,
    watchers: Vec<u32>,
}

impl<'a> Marcher<'a> {
    pub(super) fn new(
        mesh: &'a TriMesh,
        cancellation: &'a CancellationToken,
    ) -> Result<Self, String> {
        check_cancelled(cancellation)?;
        let (across, boundary, components) = topology(mesh, cancellation)?;
        let unfold = Unfolder { mesh, across };
        let mut stencils = Vec::with_capacity(mesh.triangles().len() * 3);
        for (triangle, ids) in mesh.triangles().iter().enumerate() {
            if triangle % 1024 == 0 {
                check_cancelled(cancellation)?;
            }
            let p = ids.map(|i| mesh.vertices()[i as usize]);
            for at in 0..3 {
                let a = (at + 1) % 3;
                let b = (at + 2) % 3;
                let u = p[a] - p[at];
                let v = p[b] - p[at];
                let base = u.length();
                let dot = u.dot(v);
                let pa = Vec2::new(base, 0.0);
                let pb = Vec2::new(dot / base, u.cross(v).length() / base);
                if !pa.is_finite() || !pb.is_finite() || pb.y <= 0.0 {
                    return Err(format!(
                        "Scallop triangle {} is too narrow to resolve the surface distance.",
                        triangle + 1
                    ));
                }
                stencils.push(Stencil::new(ids[at], [ids[a], ids[b]], pa, pb));
                if dot < -1e-14 * base * v.length()
                    && let Some((vertex, point)) = unfold.split(triangle as u32, at, pa, pb)
                    && !ids.contains(&vertex)
                    && point.distance_squared(pa).min(point.distance_squared(pb)) > 1e-28
                {
                    stencils.push(Stencil::new(ids[at], [ids[a], vertex], pa, point));
                    stencils.push(Stencil::new(ids[at], [vertex, ids[b]], point, pb));
                }
            }
        }

        // Virtual supports need not share a mesh edge with the target.
        // The compact reverse incidence avoids one allocation per vertex.
        if stencils.len() > u32::MAX as usize {
            return Err("Scallop needs too many distance stencils. Increase cusp height or split the selection.".into());
        }
        let count = mesh.vertices().len();
        let mut offsets = vec![0; count + 1];
        for stencil in &stencils {
            for support in stencil.supports {
                offsets[support + 1] += 1;
            }
        }
        for i in 0..count {
            offsets[i + 1] += offsets[i];
        }
        let mut watchers = vec![0_u32; offsets[count]];
        let mut next_offset = offsets.clone();
        for (id, stencil) in stencils.iter().enumerate() {
            for support in stencil.supports {
                watchers[next_offset[support]] = id as u32;
                next_offset[support] += 1;
            }
        }
        Ok(Self {
            mesh,
            cancellation,
            boundary,
            components,
            stencils,
            offsets,
            watchers,
        })
    }

    pub(super) fn boundary_edges(&self) -> &[Edge] {
        &self.boundary
    }

    pub(super) fn solve(
        &self,
        seed_vertices: &[u32],
        seed_points: &[Point3],
        scale: Option<&[f64]>,
    ) -> Result<Vec<f64>, String> {
        check_cancelled(self.cancellation)?;
        let count = self.mesh.vertices().len();
        if scale.is_some_and(|s| s.len() != count || s.iter().any(|v| !v.is_finite() || *v <= 0.0))
        {
            return Err(
                "Scallop spacing must give a finite positive distance scale at each vertex.".into(),
            );
        }
        // An unused mesh index has no field but retains its position in the result.
        let mut values: Vec<_> = self
            .components
            .iter()
            .map(|&component| {
                if component == UNUSED {
                    0.0
                } else {
                    f64::INFINITY
                }
            })
            .collect();
        let mut seeded = vec![false; count];
        let mut accepted = vec![false; count];
        let mut heap = BinaryHeap::new();
        for &vertex in seed_vertices {
            let index = vertex as usize;
            let Some(&component) = self.components.get(index).filter(|&&id| id != UNUSED) else {
                return Err(format!(
                    "Scallop start vertex {vertex} is outside the selected surface."
                ));
            };
            seeded[component as usize] = true;
            relax(&mut heap, &mut values, index, 0.0);
        }

        if !seed_points.is_empty() {
            let bvh = Bvh::new(self.mesh);
            for &point in seed_points {
                check_cancelled(self.cancellation)?;
                let hit = bvh
                    .closest_point(point, f64::INFINITY)
                    .ok_or("Scallop cannot locate a start point on the selected surface.")?;
                for &vertex in &self.mesh.triangles()[hit.triangle as usize] {
                    let index = vertex as usize;
                    seeded[self.components[index] as usize] = true;
                    let distance = self.mesh.vertices()[index].distance(hit.point);
                    let slowness = scale.map_or(1.0, |s| s[index]);
                    relax(&mut heap, &mut values, index, distance * slowness);
                }
            }
        }

        let unseeded = self
            .components
            .iter()
            .enumerate()
            .filter(|&(i, &root)| i == root as usize && !seeded[i])
            .count();
        if unseeded > 0 {
            return Err(format!(
                "Scallop cannot start on {unseeded} connected selected region(s). Supply a start point on each region without a source boundary."
            ));
        }

        let mut visit = 0;
        while let Some(Entry { value, index }) = heap.pop() {
            if accepted[index] || values[index] != value {
                continue;
            }
            visit += 1;
            if visit % 1024 == 0 {
                check_cancelled(self.cancellation)?;
            }
            accepted[index] = true;
            for &stencil in &self.watchers[self.offsets[index]..self.offsets[index + 1]] {
                let stencil = &self.stencils[stencil as usize];
                if !accepted[stencil.target] {
                    let trial = stencil.update(&values, &accepted, scale);
                    relax(&mut heap, &mut values, stencil.target, trial);
                }
            }
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err("Scallop distance could not reach all selected triangles.".into());
        }
        Ok(values)
    }
}

type Topology = (Vec<[Option<u32>; 3]>, Vec<Edge>, Vec<u32>);

fn topology(mesh: &TriMesh, cancellation: &CancellationToken) -> Result<Topology, String> {
    if mesh.triangles().is_empty() {
        return Err("Scallop needs a selected surface with triangles.".into());
    }
    let mut sides = Vec::with_capacity(mesh.triangles().len() * 3);
    let mut components = vec![UNUSED; mesh.vertices().len()];
    for (i, &vertices) in mesh.triangles().iter().enumerate() {
        if i % 1024 == 0 {
            check_cancelled(cancellation)?;
        }
        if mesh.triangle_normal(i as u32).is_none() {
            return Err(format!(
                "Scallop cannot march across zero-area triangle {}. Repair the selected surface tessellation.",
                i + 1
            ));
        }
        for vertex in vertices {
            if components[vertex as usize] == UNUSED {
                components[vertex as usize] = vertex;
            }
        }
        for corner in 0..3 {
            let a = vertices[(corner + 1) % 3];
            let b = vertices[(corner + 2) % 3];
            sides.push(([a.min(b), a.max(b)], i as u32, corner));
        }
        let [a, b, c] = vertices.map(|vertex| root(&mut components, vertex));
        components[b as usize] = a;
        components[c as usize] = a;
    }

    sides.sort_unstable();
    let mut across = vec![[None; 3]; mesh.triangles().len()];
    let mut boundary = Vec::new();
    for group in sides.chunk_by(|a, b| a.0 == b.0) {
        match *group {
            [(edge, _, _)] => boundary.push(edge),
            [(_, a, i), (_, b, j)] => {
                across[a as usize][i] = Some(b);
                across[b as usize][j] = Some(a);
            }
            _ => {
                let [a, b] = group[0].0.map(|index| mesh.vertices()[index as usize]);
                let [x, y, z] = a.midpoint(b).to_array();
                return Err(format!(
                    "Scallop found a non-manifold edge near [{x:.3}, {y:.3}, {z:.3}] mm shared by {} selected triangles. Select one sheet or repair its tessellation.",
                    group.len()
                ));
            }
        }
    }

    for i in 0..components.len() {
        if components[i] != UNUSED {
            components[i] = root(&mut components, i as u32);
        }
    }
    Ok((across, boundary, components))
}

fn root(components: &mut [u32], mut v: u32) -> u32 {
    while components[v as usize] != v {
        let parent = components[v as usize];
        let grandparent = components[parent as usize];
        components[v as usize] = grandparent;
        v = grandparent;
    }
    v
}

pub(super) fn check_cancelled(cancellation: &CancellationToken) -> Result<(), String> {
    if cancellation.is_cancelled() {
        Err("Scallop planning was cancelled.".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint};

    fn mesh(points: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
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
    fn wave_crosses_the_inside_of_an_edge_in_either_metric() {
        let mesh = mesh(
            vec![
                Point3::ZERO,
                Point3::new(-1., -1., 0.),
                Point3::new(1., -1., 0.),
            ],
            vec![[0, 1, 2]],
        );
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        assert!((march.solve(&[1, 2], &[], None).unwrap()[0] - 1.0).abs() < 1e-12);
        assert!((march.solve(&[1, 2], &[], Some(&[2.0; 3])).unwrap()[0] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn split_visibility_is_clipped_by_the_crossed_edge() {
        let sector =
            intersect_sector([Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0)], [0.1, 0.6]).unwrap();
        assert!((sector[0] - 0.1).abs() < 1e-12);
        assert!((sector[1] - 0.5_f64.atan()).abs() < 1e-12);
        assert!(
            intersect_sector([Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0)], [0.5, 0.6]).is_none()
        );
    }

    #[test]
    fn obtuse_corner_receives_a_virtual_stencil_through_its_neighbor() {
        let target = Point3::ZERO;
        let source = Point3::new(0.6, 1.2, 0.0);
        let mesh = mesh(
            vec![target, Point3::X, Point3::new(-0.5, 0.866, 0.0), source],
            vec![[0, 1, 2], [2, 1, 3]],
        );
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        let distance = march.solve(&[3], &[], None).unwrap();
        assert!((distance[0] - target.distance(source)).abs() < 1e-12);
    }

    #[test]
    fn folded_sheet_distance_does_not_cross_the_air_gap() {
        let mut points = Vec::new();
        for (x, z) in [(0.0, 0.0), (10.0, 0.0), (10.0, 0.1), (0.0, 0.1)] {
            points.extend([Point3::new(x, 0.0, z), Point3::new(x, 1.0, z)]);
        }
        let mesh = mesh(
            points,
            vec![
                [0, 2, 1],
                [2, 3, 1],
                [2, 4, 3],
                [4, 5, 3],
                [4, 6, 5],
                [6, 7, 5],
            ],
        );
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        let distance = march.solve(&[0, 1], &[], None).unwrap();
        for end in [6, 7] {
            assert!((distance[end] - 20.1).abs() < 1e-12);
        }
    }

    #[test]
    fn each_disconnected_region_needs_a_source() {
        let first = [Point3::ZERO, Point3::X, Point3::Y];
        let second = first.map(|p| p + Point3::Z);
        let mesh = mesh([first, second].concat(), vec![[0, 1, 2], [3, 4, 5]]);
        let cancellation = CancellationToken::default();
        let march = Marcher::new(&mesh, &cancellation).unwrap();
        let error = march.solve(&[0], &[], None).unwrap_err();
        assert!(error.contains("1 connected selected region"), "{error}");
        let seeded = march.solve(&[0], &[Point3::Z], None).unwrap();
        for (distance, expected) in seeded.into_iter().zip([0.0, 1.0, 1.0, 0.0, 1.0, 1.0]) {
            assert!((distance - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn shared_nonmanifold_edge_is_rejected() {
        let mesh = mesh(
            vec![Point3::ZERO, Point3::X, Point3::Y, -Point3::Y, Point3::Z],
            vec![[0, 1, 2], [1, 0, 3], [0, 1, 4]],
        );
        let error = Marcher::new(&mesh, &CancellationToken::default())
            .err()
            .unwrap();
        assert!(error.contains("non-manifold edge"), "{error}");
    }
}
