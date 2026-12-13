//! March through tetrahedra sharing one consistent division of each voxel cube.
//! The exterior layer of empty samples closes contours that meet the stock box.

use super::{AIR, COLLISION, GOUGE, Grid, LEFTOVER, STOCK, StockMesh, check_canceled};
use chipwise_geom::array::{Point, add, cross, dot, scale, sub};
use rayon::prelude::*;
use std::{collections::HashMap, ops::Range, sync::atomic::AtomicBool};

const CUBES: [[usize; 4]; 6] = [
    [0, 5, 1, 7],
    [0, 1, 3, 7],
    [0, 3, 2, 7],
    [0, 2, 6, 7],
    [0, 6, 4, 7],
    [0, 4, 5, 7],
];

fn is_solid(class: u8) -> bool {
    matches!(class, STOCK | LEFTOVER)
}

// Adjacent cells in X share a column of four samples. The right
// column supplies the odd corners, then becomes the next cell's even
// corners. Keep the full classes for the color of each crossing.
fn row_cells(
    grid: Grid,
    class_at: &impl Fn(usize) -> u8,
    y: usize,
    z: usize,
) -> impl Iterator<Item = (usize, usize, [u8; 8])> + '_ {
    let [nx, ny, nz] = grid.dims;
    let mut left = [AIR; 4];
    let mut even = 0;
    (0..=nx).map(move |x| {
        let right: [u8; 4] = std::array::from_fn(|i| {
            let y = y + (i & 1);
            let z = z + (i >> 1);
            if x == nx || y == 0 || y > ny || z == 0 || z > nz {
                AIR
            } else {
                class_at(grid.index([x, y - 1, z - 1]))
            }
        });
        let [a, b, c, d] = left;
        let [e, f, g, h] = right;
        let odd = (usize::from(is_solid(e)) << 1)
            | (usize::from(is_solid(f)) << 3)
            | (usize::from(is_solid(g)) << 5)
            | (usize::from(is_solid(h)) << 7);
        let mask = even | odd;
        even = odd >> 1;
        left = right;
        (x, mask, [a, e, b, f, c, g, d, h])
    })
}

// All six tetrahedra share the 0-7 diagonal. When the ends agree,
// each opposite ring vertex adds one triangle in each of two tetrahedra.
// Otherwise every tetrahedron emits one triangle, plus a second at each
// change around the ring. In a closed ring, twice the number of 1-to-0
// steps counts all changes. Each bit is one independent cube.
fn triangle_count(words: [u64; 8]) -> usize {
    let cross = words[0] ^ words[7];
    let different = CUBES.map(|[_, i, _, _]| words[i] ^ words[0]);
    let mut count = 6 * cross.count_ones();
    for i in 0..6 {
        count += 2 * (different[i] & !(cross & different[(i + 1) % 6])).count_ones();
    }
    count as usize
}

fn layer_triangles(
    grid: Grid,
    class_at: &(impl Fn(usize) -> u8 + Sync),
    layers: Range<usize>,
) -> usize {
    let [nx, ny, nz] = grid.dims;
    layers
        .into_par_iter()
        .map(|z| {
            let mut count = 0;
            for x in (0..=nx).step_by(64) {
                // Sample right corners once per row. The left corners
                // include one neighbour from the preceding word, even
                // for the closing air column at an exact word boundary.
                let pair = |y: usize, z: usize| {
                    if y == ny || z == 0 || z > nz {
                        return [0; 2];
                    }
                    let offset = ((z - 1) * ny + y) * nx + x;
                    let carry = u64::from(x > 0 && is_solid(class_at(offset - 1)));
                    let mut right = 0;
                    for i in 0..(nx - x).min(64) {
                        right |= u64::from(is_solid(class_at(offset + i))) << i;
                    }
                    [(right << 1) | carry, right]
                };
                let mut last = [[0; 2]; 2];
                for y in 0..=ny {
                    let next = [pair(y, z), pair(y, z + 1)];
                    let [[a, b], [e, f]] = last;
                    let [[c, d], [g, h]] = next;
                    count += triangle_count([a, b, c, d, e, f, g, h]);
                    last = next;
                }
            }
            count
        })
        .sum()
}

/// Check a run of native layers against its remaining triangle budget.
/// The caller holds the same immutable sample planes used for contouring.
pub(super) fn layers_fit(
    grid: Grid,
    class_at: &(impl Fn(usize) -> u8 + Sync),
    layers: Range<usize>,
    limit: usize,
) -> bool {
    let [nx, ny, _] = grid.dims;
    // Small runs cannot exhaust the budget even at two triangles per tetrahedron.
    if (nx + 1) * (ny + 1) * layers.len() <= limit / (2 * CUBES.len()) {
        return true;
    }
    layer_triangles(grid, class_at, layers) <= limit
}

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

/// Contour a fixed lattice of sample classes. Shared corners can be read
/// once for adjacent cells. `None` when cancelled or past `max_triangles`.
///
/// Slabs of cell layers are contoured in parallel and joined in order, so
/// the mesh is the one a single pass through every cell would give: the
/// same vertices, numbered in the order the pass first meets them, and the
/// same triangles in the same order.
pub fn contour_with(
    grid: Grid,
    class_at: impl Fn(usize) -> u8 + Sync,
    canceled: &AtomicBool,
    max_triangles: usize,
) -> Option<StockMesh> {
    let slabs = 4 * rayon::current_num_threads();
    contour_in_slabs(grid, &class_at, canceled, max_triangles, slabs)
}

fn contour_in_slabs(
    grid: Grid,
    class_at: &(impl Fn(usize) -> u8 + Sync),
    canceled: &AtomicBool,
    max_triangles: usize,
    slabs: usize,
) -> Option<StockMesh> {
    let layers = grid.dims[2] + 1;
    let slabs = slabs.clamp(1, layers);
    let bounds: Vec<_> = (0..slabs)
        .map(|slab| slab * layers / slabs..(slab + 1) * layers / slabs)
        .collect();
    let parts = bounds
        .into_par_iter()
        .map(|layers| contour_layers(grid, class_at, canceled, max_triangles, layers))
        .collect::<Option<Vec<_>>>()?;
    join(grid, parts, max_triangles)
}

/// One slab of the single pass: the cells whose lowest corner is in
/// `layers`. Vertices are numbered in the order the slab first meets them.
pub(super) fn contour_layers(
    grid: Grid,
    class_at: &impl Fn(usize) -> u8,
    canceled: &AtomicBool,
    max_triangles: usize,
    layers: Range<usize>,
) -> Option<Slab> {
    contour_layers_until(
        grid,
        class_at,
        &|| check_canceled(canceled).is_err(),
        max_triangles,
        layers,
    )
    .ok()
}

#[derive(Debug)]
pub(super) enum ContourError {
    Stopped,
    Budget,
}

pub(super) fn contour_layers_until(
    grid: Grid,
    class_at: &impl Fn(usize) -> u8,
    stopped: &impl Fn() -> bool,
    max_triangles: usize,
    layers: Range<usize>,
) -> Result<Slab, ContourError> {
    // Vertices are emitted by cell and tetrahedron traversal. The table is
    // only queried on edge insertion and never contributes iteration order.
    let mut mesh = Mesh::default();
    let dims = grid.dims.map(|dimension| dimension + 2);
    let id = |[x, y, z]: [usize; 3]| x + dims[0] * (y + dims[1] * z);
    let top = layers.end;
    for z in layers {
        if stopped() {
            return Err(ContourError::Stopped);
        }
        for y in 0..=grid.dims[1] {
            for (x, mask, cell) in row_cells(grid, class_at, y, z) {
                if mask == 0 || mask == 255 {
                    continue;
                }
                let solid = cell.map(is_solid);
                let points: [[usize; 3]; 8] = std::array::from_fn(|corner| {
                    [
                        x + (corner & 1),
                        y + ((corner >> 1) & 1),
                        z + ((corner >> 2) & 1),
                    ]
                });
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
                    return Err(ContourError::Budget);
                }
            }
        }
    }
    Ok(Slab {
        top,
        edges: mesh.order,
        positions: mesh.positions,
        triangles: mesh.triangles,
        colors: mesh.colors,
    })
}

/// A slab's mesh, with the lattice edge each of its vertices lies on.
pub(super) struct Slab {
    /// The layer of lattice points the slab shares with the next one.
    top: usize,
    edges: Vec<(usize, usize)>,
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    colors: Vec<u8>,
}

impl Slab {
    pub(super) fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub(super) fn private_bytes(&self) -> usize {
        self.edges.capacity() * size_of::<(usize, usize)>()
            + self.positions.capacity() * size_of::<[f32; 3]>()
            + self.triangles.capacity() * size_of::<[u32; 3]>()
            + self.colors.capacity()
    }
}

/// Join slabs in layer order. A vertex on an edge that lies in the layer
/// two slabs share was met first by the lower slab and keeps its number;
/// every other vertex is new where its slab meets it.
pub(super) fn join(
    grid: Grid,
    slabs: Vec<impl std::borrow::Borrow<Slab>>,
    max_triangles: usize,
) -> Option<StockMesh> {
    let plane = (grid.dims[0] + 2) * (grid.dims[1] + 2);
    let total: usize = slabs.iter().map(|slab| slab.borrow().triangles.len()).sum();
    if total > max_triangles {
        return None;
    }
    let mut positions =
        Vec::with_capacity(slabs.iter().map(|slab| slab.borrow().positions.len()).sum());
    let mut colors = Vec::with_capacity(positions.capacity());
    let mut triangles = Vec::with_capacity(total);
    // Vertices of the previous slab on edges in its top layer.
    let mut shared: HashMap<(usize, usize), u32, ahash::RandomState> =
        HashMap::with_hasher(ahash::RandomState::with_seeds(0, 1, 2, 3));
    for slab in slabs {
        let slab = slab.borrow();
        let numbers: Vec<u32> = slab
            .edges
            .iter()
            .enumerate()
            .map(|(local, edge)| {
                shared.get(edge).copied().unwrap_or_else(|| {
                    let number = positions.len() as u32;
                    positions.push(slab.positions[local]);
                    colors.push(slab.colors[local]);
                    number
                })
            })
            .collect();
        triangles.extend(
            slab.triangles
                .iter()
                .map(|triangle| triangle.map(|local| numbers[local as usize])),
        );
        // The next slab meets again only edges with both ends in this
        // slab's top layer. Keep those, and forget the layer below.
        shared.clear();
        for (edge, &number) in slab.edges.iter().zip(&numbers) {
            if edge.0 / plane == slab.top && edge.1 / plane == slab.top {
                shared.insert(*edge, number);
            }
        }
    }
    Some((positions, triangles, colors))
}

struct Mesh {
    vertices: HashMap<(usize, usize), u32, ahash::RandomState>,
    /// The lattice edge of each vertex, in vertex order.
    order: Vec<(usize, usize)>,
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    colors: Vec<u8>,
}

impl Default for Mesh {
    fn default() -> Self {
        Self {
            vertices: HashMap::with_hasher(ahash::RandomState::with_seeds(0, 1, 2, 3)),
            order: Vec::new(),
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
                self.order.push((a.min(b), a.max(b)));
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
    fn packed_triangle_counts_match_emission_at_word_and_slab_edges() {
        let canceled = AtomicBool::new(false);
        for nx in [63, 64, 65, 127, 128, 129] {
            let grid = Grid::new([0.; 3], [nx as f64, 3., 5.], 1.).unwrap();
            let labels = [AIR, STOCK, GOUGE, LEFTOVER, COLLISION];
            let classes: Vec<_> = (0..grid.count())
                .map(|i| {
                    let [x, y, z] = grid.xyz(i);
                    if x + 1 == nx || (x == 63 && y == 1) {
                        STOCK
                    } else {
                        labels[(x + 3 * y + 2 * z) % labels.len()]
                    }
                })
                .collect();
            for layers in [0usize..1, 1..4, 4..6, 0..6] {
                // A partial native patch has no samples outside these planes.
                let lo = layers.start.saturating_sub(1usize) * nx * 3;
                let hi = layers.end.min(5) * nx * 3;
                let read = |i: usize| classes[lo..hi][i - lo];
                let actual = contour_layers(grid, &read, &canceled, usize::MAX, layers.clone())
                    .unwrap()
                    .triangle_count();
                assert_eq!(layer_triangles(grid, &read, layers.clone()), actual);
                assert!(layers_fit(grid, &read, layers.clone(), actual));
                assert!(!layers_fit(grid, &read, layers, actual - 1));
            }
        }
    }

    #[test]
    fn solid_words_keep_the_closing_air_column() {
        let canceled = AtomicBool::new(false);
        for nx in [64usize, 128] {
            let grid = Grid::new([0.; 3], [nx as f64, 3., 5.], 1.).unwrap();
            let solid = |i| {
                assert!(i < grid.count());
                STOCK
            };
            // Each face cube emits eight triangles. The four edge cubes
            // around a cross section emit 8+8+4+4. At a cap each pair of
            // opposite edges gives 8+4 per step and the corners 6+2+2+2.
            let cap = 8 * (nx - 1) * 2 + 12 * (nx - 1 + 2) + 12;
            let middle = 16 * (nx - 1 + 2) + 24;
            for (layers, expected) in [
                (0..1, cap),
                (2..3, middle),
                (5..6, cap),
                (0..6, 2 * cap + 4 * middle),
            ] {
                let actual = contour_layers(grid, &solid, &canceled, usize::MAX, layers.clone())
                    .unwrap()
                    .triangle_count();
                assert_eq!(actual, expected);
                assert_eq!(layer_triangles(grid, &solid, layers.clone()), expected);
                assert!(layers_fit(grid, &solid, layers.clone(), expected));
                assert!(!layers_fit(grid, &solid, layers, expected - 1));
            }
        }
    }

    #[test]
    fn layer_budget_matches_emission_at_every_cube_mask_and_slab_boundary() {
        let grid = Grid::new([0.; 3], [2.; 3], 1.).unwrap();
        let canceled = AtomicBool::new(false);
        for mask in 0..256 {
            let classes: [u8; 8] = std::array::from_fn(|i| match (mask & (1 << i) != 0, i % 2) {
                (true, 0) => STOCK,
                (true, _) => LEFTOVER,
                (false, 0) => AIR,
                (false, _) => GOUGE,
            });
            let read = |i| classes[i];
            let (_, observed, corners) = row_cells(grid, &read, 1, 1).nth(1).unwrap();
            assert_eq!(observed, mask);
            assert_eq!(corners, classes);
            for layers in [0..1, 1..2, 2..3, 0..3] {
                let actual = contour_layers(grid, &read, &canceled, usize::MAX, layers.clone())
                    .unwrap()
                    .triangle_count();
                assert!(
                    layers_fit(grid, &read, layers.clone(), actual),
                    "mask {mask} {layers:?}"
                );
                if actual > 0 {
                    assert!(
                        !layers_fit(grid, &read, layers.clone(), actual - 1),
                        "mask {mask} {layers:?}"
                    );
                }
            }
        }
        assert!(layers_fit(
            grid,
            &|_| panic!("a run guaranteed to fit needs no reads"),
            0..3,
            27 * 12
        ));
    }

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

    /// Lattices of every class, contoured in one pass and in slabs of every
    /// thickness, give the same mesh to the bit.
    #[test]
    fn slabs_give_the_mesh_of_one_pass() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let classes = [AIR, STOCK, LEFTOVER, GOUGE, COLLISION];
        let mut meshed = 0;
        for dims in [[1, 1, 1], [5, 4, 3], [9, 2, 17], [6, 7, 8]] {
            let grid = Grid::new(
                [-1.25, 0.5, 2.0],
                [
                    dims[0] as f64 * 0.75 - 1.25,
                    dims[1] as f64 * 0.75 + 0.5,
                    dims[2] as f64 * 0.75 + 2.0,
                ],
                0.75,
            )
            .unwrap();
            assert_eq!(grid.dims, dims);
            for _ in 0..4 {
                // Clustered stock, so most cells are wholly in or out.
                let cells: Vec<u8> = (0..grid.count())
                    .map(|index| {
                        let [x, y, z] = grid.xyz(index);
                        let r = next();
                        if (x + y + z) % 3 == 0 || r % 5 == 0 {
                            classes[(r >> 8) as usize % classes.len()]
                        } else {
                            STOCK
                        }
                    })
                    .collect();
                let class_at = |index: usize| cells[index];
                // Independent eight-corner lookup, including the padded
                // exterior. Colors matter even when solidity agrees.
                for z in 0..=dims[2] {
                    for y in 0..=dims[1] {
                        for (x, mask, corners) in row_cells(grid, &class_at, y, z) {
                            let expected = std::array::from_fn(|i| {
                                let p = [x + (i & 1), y + ((i >> 1) & 1), z + ((i >> 2) & 1)];
                                if (0..3).any(|axis| p[axis] == 0 || p[axis] > dims[axis]) {
                                    AIR
                                } else {
                                    cells[grid.index(p.map(|value| value - 1))]
                                }
                            });
                            assert_eq!(corners, expected);
                            for (i, c) in expected.into_iter().enumerate() {
                                assert_eq!(mask & (1 << i) != 0, c == STOCK || c == LEFTOVER);
                            }
                        }
                    }
                }
                let canceled = AtomicBool::new(false);
                let whole = contour_in_slabs(grid, &class_at, &canceled, usize::MAX, 1).unwrap();
                for slabs in [2, 3, 5, dims[2] + 1, 64] {
                    let sliced =
                        contour_in_slabs(grid, &class_at, &canceled, usize::MAX, slabs).unwrap();
                    let bits = |mesh: &StockMesh| {
                        (
                            mesh.0
                                .iter()
                                .map(|p| p.map(f32::to_bits))
                                .collect::<Vec<_>>(),
                            mesh.1.clone(),
                            mesh.2.clone(),
                        )
                    };
                    assert_eq!(bits(&sliced), bits(&whole), "{dims:?} in {slabs} slabs");
                }
                if let Some(limit) = whole.1.len().checked_sub(1) {
                    meshed += 1;
                    assert!(!layers_fit(grid, &class_at, 0..dims[2] + 1, limit));
                    assert!(layers_fit(grid, &class_at, 0..dims[2] + 1, limit + 1));
                    assert!(contour_in_slabs(grid, &class_at, &canceled, limit, 3).is_none());
                    assert!(contour_in_slabs(grid, &class_at, &canceled, limit + 1, 3).is_some());
                }
            }
        }
        assert!(meshed >= 12, "{meshed} lattices held stock");
    }
}
