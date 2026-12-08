//! March through tetrahedra sharing one consistent division of each voxel cube.
//! The exterior layer of empty samples closes contours that meet the stock box.

use super::{AIR, COLLISION, GOUGE, Grid, LEFTOVER, STOCK, StockMesh, check_canceled};
use chipwise_geom::array::{Point, add, cross, dot, scale, sub};
use std::{collections::HashMap, sync::atomic::AtomicBool};

const CUBES: [[usize; 4]; 6] = [
    [0, 5, 1, 7],
    [0, 1, 3, 7],
    [0, 3, 2, 7],
    [0, 2, 6, 7],
    [0, 6, 4, 7],
    [0, 4, 5, 7],
];

pub(super) fn contour(grid: Grid, classes: &[u8], canceled: &AtomicBool) -> Option<StockMesh> {
    contour_bounded(grid, classes, canceled, usize::MAX)
}

pub(super) fn contour_bounded(
    grid: Grid,
    classes: &[u8],
    canceled: &AtomicBool,
    max_triangles: usize,
) -> Option<StockMesh> {
    contour_with(grid, |index| classes[index], canceled, max_triangles)
}

/// Contour the cells whose class is not air into a mesh, with the class of
/// each triangle. `None` when cancelled or past `max_triangles`.
pub fn contour_with(
    grid: Grid,
    class_at: impl Fn(usize) -> u8,
    canceled: &AtomicBool,
    max_triangles: usize,
) -> Option<StockMesh> {
    // Vertices are emitted by cell and tetrahedron traversal. The table is
    // only queried on edge insertion and never contributes iteration order.
    let mut mesh = Mesh::default();
    let dims = grid.dims.map(|dimension| dimension + 2);
    let id = |[x, y, z]: [usize; 3]| x + dims[0] * (y + dims[1] * z);
    for z in 0..=grid.dims[2] {
        check_canceled(canceled).ok()?;
        for y in 0..=grid.dims[1] {
            for x in 0..=grid.dims[0] {
                let points: [[usize; 3]; 8] = std::array::from_fn(|corner| {
                    [
                        x + (corner & 1),
                        y + ((corner >> 1) & 1),
                        z + ((corner >> 2) & 1),
                    ]
                });
                let cell = points.map(|p| {
                    if (0..3).any(|axis| p[axis] == 0 || p[axis] > grid.dims[axis]) {
                        AIR
                    } else {
                        class_at(grid.index(p.map(|value| value - 1)))
                    }
                });
                let solid = cell.map(|class| class == STOCK || class == LEFTOVER);
                if solid.iter().all(|&class| class == solid[0]) {
                    continue;
                }
                let positions = points.map(|p| {
                    std::array::from_fn(|axis| {
                        grid.min[axis] + (p[axis] as f64 - 0.5) * grid.pitch[axis]
                    })
                });
                let ids = points.map(id);
                for tetra in CUBES {
                    let mut inside = [0; 4];
                    let mut outside = [0; 4];
                    let mut count = 0;
                    let mut empty = 0;
                    for j in tetra {
                        if solid[j] {
                            inside[count] = j;
                            count += 1;
                        } else {
                            outside[empty] = j;
                            empty += 1;
                        }
                    }
                    if count == 0 || empty == 0 {
                        continue;
                    }
                    let normal = sub(positions[outside[0]], positions[inside[0]]);
                    let mut edge = |a, b| {
                        let class = if cell[b] == GOUGE || cell[b] == COLLISION {
                            cell[b]
                        } else {
                            cell[a]
                        };
                        mesh.edge(ids[a], ids[b], positions[a], positions[b], class)
                    };
                    let a = edge(inside[0], outside[0]);
                    match count {
                        1 => {
                            let b = edge(inside[0], outside[1]);
                            let c = edge(inside[0], outside[2]);
                            mesh.triangle([a, b, c], normal);
                        }
                        2 => {
                            let b = edge(inside[0], outside[1]);
                            let c = edge(inside[1], outside[1]);
                            let d = edge(inside[1], outside[0]);
                            mesh.triangle([a, b, c], normal);
                            mesh.triangle([a, c, d], normal);
                        }
                        _ => {
                            let b = edge(inside[1], outside[0]);
                            let c = edge(inside[2], outside[0]);
                            mesh.triangle([a, b, c], normal);
                        }
                    }
                }
                if mesh.triangles.len() > max_triangles {
                    return None;
                }
            }
        }
    }
    Some((mesh.positions, mesh.triangles, mesh.colors))
}

struct Mesh {
    vertices: HashMap<(usize, usize), u32, ahash::RandomState>,
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    colors: Vec<u8>,
}

impl Default for Mesh {
    fn default() -> Self {
        Self {
            vertices: HashMap::with_hasher(ahash::RandomState::with_seeds(0, 1, 2, 3)),
            positions: Vec::new(),
            triangles: Vec::new(),
            colors: Vec::new(),
        }
    }
}

impl Mesh {
    fn edge(&mut self, a: usize, b: usize, p: Point, q: Point, class: u8) -> u32 {
        *self
            .vertices
            .entry((a.min(b), a.max(b)))
            .or_insert_with(|| {
                let index = self.positions.len() as u32;
                self.positions
                    .push(scale(add(p, q), 0.5).map(|value| value as f32));
                self.colors.push(class);
                index
            })
    }

    fn triangle(&mut self, mut indices: [u32; 3], outside: Point) {
        let [a, b, c] = indices.map(|index| self.positions[index as usize].map(f64::from));
        if dot(cross(sub(b, a), sub(c, a)), outside) < 0.0 {
            indices.swap(1, 2);
        }
        self.triangles.push(indices);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_mesh_closes_holes_and_outer_boundary() {
        let grid = Grid::new([0.0; 3], [4.0; 3], 1.0).unwrap();
        let mut cells = vec![STOCK; grid.count()];
        for x in 0..4 {
            cells[grid.index([x, 1, 1])] = AIR;
        }
        cells[grid.index([1, 2, 2])] = AIR;
        let (vertices, triangles, _) = contour(grid, &cells, &AtomicBool::new(false)).unwrap();
        assert!(!vertices.is_empty() && !triangles.is_empty());
        let mut uses = HashMap::new();
        for [a, b, c] in triangles {
            for (a, b) in [(a, b), (b, c), (c, a)] {
                let pair = uses.entry((a.min(b), a.max(b))).or_insert((0, 0));
                if a < b { pair.0 += 1 } else { pair.1 += 1 }
            }
        }
        assert!(uses.values().all(|&value| value == (1, 1)));
    }
}
