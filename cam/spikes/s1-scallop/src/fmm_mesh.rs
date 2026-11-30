//! First-order fast marching on the piecewise-flat surface. A local unfolding
//! supplies directional virtual stencils at obtuse corners (Kimmel–Sethian 1998).

use crate::{Field, SurfaceField, Timing};
use chipwise_geom::{Bvh, TriMesh, Vec2};
use serde_json::json;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::time::Instant;

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) value: f64,
    pub(crate) index: usize,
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

pub(crate) fn relax(heap: &mut BinaryHeap<Entry>, values: &mut [f64], index: usize, value: f64) {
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
    nonmanifold_edges: usize,
}

impl<'a> Unfolder<'a> {
    fn new(mesh: &'a TriMesh) -> Self {
        let mut across = vec![[None; 3]; mesh.triangles().len()];
        let mut nonmanifold_edges = 0;
        for edge in mesh.edge_adjacency() {
            nonmanifold_edges += usize::from(edge.uses.len() > 2);
            if let [a, b] = edge.uses.as_slice() {
                for (this, other) in [(a, b), (b, a)] {
                    let triangle = mesh.triangles()[this.triangle as usize];
                    let local = (0..3)
                        .find(|&i| !edge.vertices.contains(&triangle[i]))
                        .unwrap();
                    across[this.triangle as usize][local] = Some(other.triangle);
                }
            }
        }
        Self {
            mesh,
            across,
            nonmanifold_edges,
        }
    }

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

pub fn solve(input: SurfaceField<'_>) -> Result<Field, String> {
    let start = Instant::now();
    let SurfaceField { mesh, seeds, scale } = input;
    let count = mesh.vertices().len();
    if scale.is_some_and(|s| s.len() != count || s.iter().any(|v| !v.is_finite() || *v <= 0.0)) {
        return Err("mesh FMM needs finite positive slowness at every vertex".into());
    }
    let unfold = Unfolder::new(mesh);
    let mut stencils = Vec::with_capacity(mesh.triangles().len() * 3);
    let mut obtuse = 0;
    let mut split = 0;
    for (triangle, ids) in mesh.triangles().iter().enumerate() {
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
            stencils.push(Stencil::new(ids[at], [ids[a], ids[b]], pa, pb));
            if dot < -1e-14 * base * v.length() {
                obtuse += 1;
                if let Some((vertex, point)) = unfold.split(triangle as u32, at, pa, pb) {
                    if !ids.contains(&vertex)
                        && point.distance_squared(pa).min(point.distance_squared(pb)) > 1e-28
                    {
                        stencils.push(Stencil::new(ids[at], [ids[a], vertex], pa, point));
                        stencils.push(Stencil::new(ids[at], [vertex, ids[b]], point, pb));
                        split += 1;
                    }
                }
            }
        }
    }

    // Reverse incidence includes directional virtual supports, which need not
    // be connected by a mesh edge. A compact index avoids a small heap
    // allocation at every vertex on the mold.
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
    let setup_ms = start.elapsed().as_secs_f64() * 1000.0;

    let start = Instant::now();
    let mut values = vec![f64::INFINITY; count];
    let mut accepted = vec![false; count];
    let mut heap = BinaryHeap::new();
    for index in seeds
        .vertices
        .iter()
        .copied()
        .chain(seeds.edges.iter().flatten().copied())
    {
        if index as usize >= count {
            return Err(format!("mesh FMM source index {index} is outside the mesh"));
        }
        relax(&mut heap, &mut values, index as usize, 0.0);
    }
    if !seeds.points.is_empty() {
        let bvh = Bvh::new(mesh);
        for point in &seeds.points {
            let hit = bvh
                .closest_point(*point, f64::INFINITY)
                .ok_or("mesh FMM cannot project the source point")?;
            for &vertex in &mesh.triangles()[hit.triangle as usize] {
                let distance = mesh.vertices()[vertex as usize].distance(hit.point);
                let s = scale.map_or(1.0, |s| s[vertex as usize]);
                relax(&mut heap, &mut values, vertex as usize, distance * s);
            }
        }
    }
    if heap.is_empty() {
        return Err("mesh FMM received no sources".into());
    }
    let mut max_queue = heap.len();
    while let Some(Entry { value, index }) = heap.pop() {
        if accepted[index] || values[index] != value {
            continue;
        }
        accepted[index] = true;
        for &stencil in &watchers[offsets[index]..offsets[index + 1]] {
            let stencil = &stencils[stencil as usize];
            if !accepted[stencil.target] {
                let trial = stencil.update(&values, &accepted, scale);
                relax(&mut heap, &mut values, stencil.target, trial);
            }
        }
        max_queue = max_queue.max(heap.len());
    }
    let solve_ms = start.elapsed().as_secs_f64() * 1000.0;
    let unreached = accepted.iter().filter(|&&v| !v).count();

    Ok(Field {
        values,
        timing: Timing {
            setup_ms,
            solve_ms,
            ..Default::default()
        },
        diagnostics: json!({
            "obtuse_corners": obtuse,
            "unfolded_corners": split,
            "obtuse_corners_without_virtual_split": obtuse - split,
            "unfold_depth_limit": 32,
            "unfold_visit_limit": 96,
            "unreached_vertices": unreached,
            "heap_peak_entries": max_queue,
            "nonmanifold_edges": unfold.nonmanifold_edges,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_crosses_the_inside_of_an_edge() {
        let triangle = Stencil::new(0, [1, 2], Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0));
        assert_eq!(
            triangle.update(&[f64::INFINITY, 0.0, 0.0], &[false, true, true], None),
            1.0
        );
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
}
