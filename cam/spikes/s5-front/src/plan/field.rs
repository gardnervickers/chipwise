//! Working stock raster. Distances through the sweep-update band are exact
//! distances to cell centres. Polygon tests separately guard the centre domain.

use std::rc::Rc;

use crate::section::{EdgeKind, Level, Point, bounds, segments};

use super::exact_fit::{self, ExactFit};

const NO_SITE: usize = usize::MAX;
const EPS: f64 = 1e-9;

pub(super) struct Component {
    pub(super) seed: Point,
    pub(super) cells: Vec<usize>,
}

#[derive(Clone)]
pub(super) struct Field {
    /// Cell-centre coordinates, with x varying fastest in the flat arrays.
    pub(super) origin: Point,
    pub(super) pitch: f64,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) original: Vec<bool>,
    pub(super) remaining: Vec<bool>,
    pub(super) distance: Vec<f64>,
    pub(super) clearance: Vec<f64>,
    nearest: Vec<usize>,
    dirty_tiles: Vec<usize>,
    dirty_mask: Vec<bool>,
    tile_side: usize,
    tile_columns: usize,
    band: f64,
    /// Overestimates residual material. A cell is clear only when it was
    /// initially empty or a committed capsule contained the whole cell.
    possible_stock: Vec<bool>,
    domain: Rc<Polygon>,
    protected: Rc<Polygon>,
    walls: Rc<Polygon>,
    exact_fit: Rc<Vec<ExactFit>>,
    stock: Rc<Polygon>,
    open_edges: Vec<(Point, Point)>,
    exterior_centres: Vec<bool>,
}

impl Field {
    pub(super) fn new(level: &Level, geometry_chart: bool) -> Result<Self, String> {
        let section = &level.section;
        let pitch = (level.tool_radius / 16.0).min(level.stepover / 3.0);
        let band = level.tool_radius + 2.0 * level.stepover;
        let (low, high) = [
            &section.centre_domain_polylines,
            &section.stock_polylines,
            &section.removable_polylines,
        ]
        .into_iter()
        .filter_map(|rings| bounds(rings))
        .reduce(|(a, b), (c, d)| {
            (
                [a[0].min(c[0]), a[1].min(c[1])],
                [b[0].max(d[0]), b[1].max(d[1])],
            )
        })
        .unwrap_or(([0.0; 2], [0.0; 2]));
        let (origin, high) = if geometry_chart && !section.local_refinement {
            let origin = std::array::from_fn(|axis| {
                let span = high[axis] - low[axis];
                let intervals = ((span + 2.0 * band) / pitch).ceil();
                low[axis] + 0.5 * (span - intervals * pitch)
            });
            // Leave a half-cell after the final station. Both ends then use
            // the same padding even when the extent is not a pitch multiple.
            let end: Point = std::array::from_fn(|axis| low[axis] + high[axis] - origin[axis]);
            (
                origin,
                std::array::from_fn(|axis| end[axis] - band + 0.5 * pitch),
            )
        } else {
            (low.map(|v| v - band - pitch), high)
        };
        let refinement = section
            .local_refinement
            .then(|| bounds(&section.centre_domain_polylines))
            .flatten();
        let (origin, high) = refinement.map_or((origin, high), |(lo, hi)| {
            // Keep the full stock lattice's stations. A band wider than the
            // cutter keeps all local trial and link queries inside this window.
            let first = |axis: usize| {
                origin[axis]
                    + (((lo[axis] - band - pitch - origin[axis]) / pitch)
                        .floor()
                        .max(0.0))
                        * pitch
            };
            ([first(0), first(1)], hi)
        });
        let width = ((high[0] + band - origin[0]) / pitch).ceil() as usize;
        let height = ((high[1] + band - origin[1]) / pitch).ceil() as usize;
        if pitch <= 0.0 || width < 2 || height < 2 || width.saturating_mul(height) > 4_000_000 {
            return Err(format!(
                "unsupported planner raster size {width} × {height}"
            ));
        }
        let stock = Polygon::new(&section.stock_polylines);
        let domain = Polygon::new(&section.centre_domain_polylines);
        let removable = Polygon::new(&section.removable_polylines);
        let protected = Polygon::new(&section.protected_polylines);
        let open_edges = section
            .edges
            .iter()
            .filter(|edge| matches!(edge.kind, EdgeKind::Open))
            .flat_map(|edge| edge.points.windows(2).map(|pair| (pair[0], pair[1])))
            .collect();
        let tile_side = (band / pitch).ceil() as usize;
        let tile_columns = width.div_ceil(tile_side);
        let mut field = Self {
            origin,
            pitch,
            width,
            height,
            original: Vec::new(),
            remaining: Vec::new(),
            distance: Vec::new(),
            clearance: Vec::new(),
            nearest: Vec::new(),
            dirty_tiles: Vec::new(),
            dirty_mask: vec![false; tile_columns * height.div_ceil(tile_side)],
            tile_side,
            tile_columns,
            band,
            possible_stock: Vec::new(),
            domain: Rc::new(domain),
            protected: Rc::new(protected),
            walls: Rc::new(Polygon::new(&section.wall_offset_polylines)),
            exact_fit: Rc::new(exact_fit::enclosed_cavities(section, level.tool_radius)),
            stock: Rc::new(stock),
            open_edges,
            exterior_centres: Vec::new(),
        };
        let grid = field.full_grid();
        let centres_inside = field.rasterize(&field.domain);
        let in_stock = field.rasterize(&field.stock);
        let in_removable = field.rasterize(&removable);
        let in_protected = field.rasterize(&field.protected);
        field.original = (0..width * height)
            .map(|i| {
                in_stock[i]
                    && in_removable[i]
                    && !in_protected[i]
                    && (!section.local_refinement
                        || field.can_reach(field.index_point(i), level.tool_radius))
            })
            .collect();
        // Centre corridors disconnected from an open boundary are enclosed.
        // A narrow interior wall can require a tighter join than an open
        // stock edge, even when both use the same cutter and engagement aim.
        field.exterior_centres = vec![false; width * height];
        let mut queue = std::collections::VecDeque::new();
        for i in 0..width * height {
            if centres_inside[i] && !in_stock[i] {
                field.exterior_centres[i] = true;
                queue.push_back(i);
            }
        }
        while let Some(i) = queue.pop_front() {
            let neighbors = [
                (i % width > 0).then(|| i - 1),
                (i % width + 1 < width).then(|| i + 1),
                (i >= width).then(|| i - width),
                (i + width < width * height).then(|| i + width),
            ];
            for j in neighbors.into_iter().flatten() {
                if centres_inside[j] && !field.exterior_centres[j] {
                    field.exterior_centres[j] = true;
                    queue.push_back(j);
                }
            }
        }
        field.remaining = field.original.clone();
        // Use the removable polygon as an upper bound. Dilate its boundary by
        // the cell circumradius to catch even sub-cell pieces of stock.
        field.possible_stock = in_removable;
        let half_diagonal = field.half_diagonal();
        for &(a, b) in &removable.edges {
            let rect = field.capsule_rect(a, b, half_diagonal);
            for (x, y) in rect.cells() {
                if point_segment_distance2(field.point(x, y), a, b) <= half_diagonal.powi(2) {
                    field.possible_stock[y * width + x] = true;
                }
            }
        }

        let (distances, owners) = transform(&field.remaining, width, grid, true);
        field.distance.reserve(distances.len());
        field.nearest.reserve(owners.len());
        for (squared, owner) in distances.into_iter().zip(owners) {
            let (distance, site) = field.clip_distance(squared, owner);
            field.distance.push(distance);
            field.nearest.push(site);
        }

        let (to_inside, _) = transform(&centres_inside, width, grid, true);
        let (to_outside, _) = transform(&centres_inside, width, grid, false);
        let extent = (width as f64).hypot(height as f64) * pitch;
        field.clearance = centres_inside
            .iter()
            .zip(to_inside.into_iter().zip(to_outside))
            .map(|(&inside, (inner, outer))| {
                let squared = if inside { outer } else { inner };
                // Move the estimated interface half a cell towards the sample.
                // The analytic polygon checks remain authoritative at the edge.
                let distance = (squared.sqrt() * pitch - 0.5 * pitch).min(extent);
                if inside { distance } else { -distance }
            })
            .collect();
        Ok(field)
    }

    pub(super) fn point(&self, x: usize, y: usize) -> Point {
        [
            self.origin[0] + x as f64 * self.pitch,
            self.origin[1] + y as f64 * self.pitch,
        ]
    }

    pub(super) fn index_point(&self, i: usize) -> Point {
        self.point(i % self.width, i / self.width)
    }

    pub(super) fn nearest_raster_sites(&self, sites: &[bool]) -> (Vec<f64>, Vec<usize>) {
        transform(
            sites,
            self.width,
            Rect {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            },
            true,
        )
    }

    pub(super) fn cell(&self, point: Point) -> Option<usize> {
        let [x, y] = self.grid_coordinates(point).map(f64::round);
        (x >= 0.0 && y >= 0.0 && x < self.width as f64 && y < self.height as f64)
            .then(|| y as usize * self.width + x as usize)
    }

    pub(super) fn sample_distance(&self, point: Point) -> f64 {
        self.sample(&self.distance, point).unwrap_or(self.band)
    }

    pub(super) fn sample_clearance(&self, point: Point) -> f64 {
        self.sample(&self.clearance, point).unwrap_or(-self.band)
    }

    pub(super) fn enclosed_at(&self, point: Point) -> bool {
        self.cell(point).is_some_and(|i| !self.exterior_centres[i])
    }

    pub(super) fn gradient(&self, [x, y]: Point) -> Point {
        let h = self.pitch;
        [
            (self.sample_distance([x + h, y]) - self.sample_distance([x - h, y])) / (2.0 * h),
            (self.sample_distance([x, y + h]) - self.sample_distance([x, y - h])) / (2.0 * h),
        ]
    }

    pub(super) fn legal(&self, a: Point, b: Point) -> bool {
        self.exact_fit_at(a).is_none()
            && self.exact_fit_at(b).is_none()
            && self.domain.contains_chord(a, b)
    }

    pub(super) fn legal_wall(
        &self,
        a: Point,
        b: Point,
        radius: f64,
        band: f64,
        inside: bool,
    ) -> bool {
        let roundoff = crate::tolerance::chart_roundoff(radius);
        let minimum = (radius - band).max(0.0);
        let on_wall = self.walls.any_edge_in(
            a[1].min(b[1]) - roundoff,
            a[1].max(b[1]) + roundoff,
            |c, d| crate::tolerance::on_wall_chord(a, b, c, d, radius),
        );
        if on_wall {
            return (inside
                || (self.exact_fit_at(a).is_none()
                    && self.exact_fit_at(b).is_none()
                    && self.domain.contains_chord_with_tolerance(a, b, band)))
                && self.clears_protected_chord(a, b, minimum);
        }
        // A transition must stay inside the centre domain and keep at least
        // the protected-stock clearance of its endpoint on the dumped wall.
        inside
            && [a, b].into_iter().any(|p| {
                if !self.walls.near_boundary(p, roundoff) {
                    return false;
                }
                let clearance = self
                    .protected
                    .edges_in(p[1] - radius, p[1] + radius)
                    .iter()
                    .map(|&(c, d)| point_segment_distance2(p, c, d))
                    .fold(radius * radius, f64::min)
                    .sqrt();
                self.clears_protected_chord(a, b, minimum.max(clearance - roundoff))
            })
    }

    pub(super) fn exact_fit_at(&self, point: Point) -> Option<usize> {
        self.exact_fit
            .iter()
            .position(|region| region.cavity.contains(point))
    }

    pub(super) fn exact_fit_clearance(&self, index: usize) -> f64 {
        self.exact_fit[index].clearance_in_radii
    }

    pub(super) fn clears_protected(&self, a: Point, b: Point, radius: f64) -> bool {
        self.clears_protected_chord(a, b, radius - 0.000_001)
    }

    fn clears_protected_chord(&self, a: Point, b: Point, radius: f64) -> bool {
        !self
            .protected
            .any_edge_in(a[1].min(b[1]) - radius, a[1].max(b[1]) + radius, |c, d| {
                boxes_overlap(a, b, c, d, radius)
                    && (intersection_parameters(a, b, c, d).is_some()
                        || [
                            point_segment_distance2(a, c, d),
                            point_segment_distance2(b, c, d),
                            point_segment_distance2(c, a, b),
                            point_segment_distance2(d, a, b),
                        ]
                        .into_iter()
                        .any(|squared| squared < radius.powi(2)))
            })
    }

    pub(super) fn can_reach(&self, point: Point, radius: f64) -> bool {
        self.domain.bounds.is_some_and(|(low, high)| {
            boxes_overlap(point, point, low, high, radius + EPS)
                && (self.domain.contains(point)
                    || self
                        .domain
                        .any_edge_in(point[1] - radius, point[1] + radius, |a, b| {
                            boxes_overlap(point, point, a, b, radius)
                                && point_segment_distance2(point, a, b) <= radius.powi(2)
                        }))
        })
    }

    pub(super) fn inside_stock(&self, point: Point) -> bool {
        self.stock.contains(point)
    }

    pub(super) fn stock_clear(&self, a: Point, b: Point, radius: f64) -> bool {
        !self.inside_stock(a)
            && !self.inside_stock(b)
            && self.stock.edges.iter().all(|&(c, d)| {
                !boxes_overlap(a, b, c, d, radius)
                    || (intersection_parameters(a, b, c, d).is_none()
                        && [
                            point_segment_distance2(a, c, d),
                            point_segment_distance2(b, c, d),
                            point_segment_distance2(c, a, b),
                            point_segment_distance2(d, a, b),
                        ]
                        .into_iter()
                        .all(|squared| squared >= radius.powi(2)))
            })
    }

    pub(super) fn near_open(&self, p: Point, radius: f64) -> bool {
        self.open_edges
            .iter()
            .any(|&(a, b)| point_segment_distance2(p, a, b) <= radius.powi(2))
    }

    /// The enlarged link capsule is checked against possible residual cells.
    /// Call with the cutter radius plus the requested link margin.
    pub(super) fn clear_link(&self, a: Point, b: Point, radius: f64) -> bool {
        if !self.legal(a, b) {
            return false;
        }
        let conservative_radius = radius + self.half_diagonal();
        !self
            .capsule_rect(a, b, conservative_radius)
            .cells()
            .any(|(x, y)| {
                self.possible_stock[y * self.width + x]
                    && point_segment_distance2(self.point(x, y), a, b)
                        <= conservative_radius.powi(2)
            })
    }

    pub(super) fn swept_cells(
        &self,
        a: Point,
        b: Point,
        radius: f64,
    ) -> impl Iterator<Item = usize> + '_ {
        self.capsule_rect(a, b, radius)
            .cells()
            .filter_map(move |(x, y)| {
                let i = y * self.width + x;
                (self.remaining[i]
                    && point_segment_distance2(self.point(x, y), a, b) <= radius * radius)
                    .then_some(i)
            })
    }

    /// Stamp an analytic capsule. The material EDT can be read again after
    /// calling update, while the cell masks are current immediately.
    pub(super) fn stamp(&mut self, a: Point, b: Point, radius: f64) -> usize {
        let inner = (radius - self.half_diagonal()).max(0.0);
        let rect = self.capsule_rect(a, b, radius);
        let mut removed = 0;
        for (x, y) in rect.cells() {
            let i = y * self.width + x;
            if !self.remaining[i] && !self.possible_stock[i] {
                continue;
            }
            let squared = point_segment_distance2(self.point(x, y), a, b);
            if squared <= radius.powi(2) && self.remaining[i] {
                self.remaining[i] = false;
                let tile = (y / self.tile_side) * self.tile_columns + x / self.tile_side;
                if !self.dirty_mask[tile] {
                    self.dirty_mask[tile] = true;
                    self.dirty_tiles.push(tile);
                }
                removed += 1;
            }
            if inner > 0.0 && squared <= inner.powi(2) {
                self.possible_stock[i] = false;
            }
        }
        removed
    }

    pub(super) fn update(&mut self) {
        let dirty = std::mem::take(&mut self.dirty_tiles);
        let reach = self.tile_side;
        let columns = self.tile_columns;
        let rows = self.height.div_ceil(reach);
        let mut candidates = Vec::new();
        for &tile in &dirty {
            let (x, y) = (tile % columns, tile / columns);
            for row in y.saturating_sub(1)..(y + 2).min(rows) {
                for col in x.saturating_sub(1)..(x + 2).min(columns) {
                    candidates.push(row * columns + col);
                }
            }
            self.dirty_mask[tile] = false;
        }
        candidates.sort_unstable();
        candidates.dedup();
        for tile in candidates {
            let (x, y) = (tile % columns, tile / columns);
            let rect = Rect {
                left: x * reach,
                top: y * reach,
                right: ((x + 1) * reach).min(self.width),
                bottom: ((y + 1) * reach).min(self.height),
            };
            let invalid: Vec<_> = rect
                .cells()
                .filter(|&(x, y)| {
                    let site = self.nearest[y * self.width + x];
                    site != NO_SITE && !self.remaining[site]
                })
                .collect();
            let Some(recompute) = invalid.iter().fold(None, |rect: Option<Rect>, &(x, y)| {
                Some(rect.map_or(Rect::cell(x, y), |r| r.include(x, y)))
            }) else {
                continue;
            };
            // Only cells whose old nearest site was removed are written.
            // They were at most one distance band from that site. Read one
            // halo to supply candidate replacement sites for those cells.
            let window = self.expand(recompute, reach);
            let (distances, owners) = transform(&self.remaining, self.width, window, true);
            for (x, y) in invalid {
                let out = y * self.width + x;
                let from = (y - window.top) * window.width() + x - window.left;
                let (distance, site) = self.clip_distance(distances[from], owners[from]);
                self.distance[out] = distance;
                self.nearest[out] = site;
            }
        }
        self.dirty_tiles = dirty;
        self.dirty_tiles.clear();
    }

    pub(super) fn components(&self) -> Vec<Component> {
        let mut visited = self.remaining.clone();
        let mut components = Vec::new();
        for start in 0..visited.len() {
            if !visited[start] {
                continue;
            }
            let mut cells = vec![start];
            visited[start] = false;
            let mut next = 0;
            while next < cells.len() {
                let i = cells[next];
                next += 1;
                let x = i % self.width;
                let y = i / self.width;
                let neighbors = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < self.width).then(|| i + 1),
                    (y > 0).then(|| i - self.width),
                    (y + 1 < self.height).then(|| i + self.width),
                ];
                for neighbor in neighbors.into_iter().flatten() {
                    if visited[neighbor] {
                        visited[neighbor] = false;
                        cells.push(neighbor);
                    }
                }
            }
            components.push(Component {
                seed: self.index_point(start),
                cells,
            });
        }
        components
    }

    fn grid_coordinates(&self, point: Point) -> Point {
        [
            (point[0] - self.origin[0]) / self.pitch,
            (point[1] - self.origin[1]) / self.pitch,
        ]
    }

    fn sample(&self, raster: &[f64], point: Point) -> Option<f64> {
        let [x, y] = self.grid_coordinates(point);
        if x < 0.0 || y < 0.0 || x > (self.width - 1) as f64 || y > (self.height - 1) as f64 {
            return None;
        }
        let ix = (x.floor() as usize).min(self.width - 2);
        let iy = (y.floor() as usize).min(self.height - 2);
        let i = iy * self.width + ix;
        let tx = x - ix as f64;
        let ty = y - iy as f64;
        let bottom = raster[i] * (1.0 - tx) + raster[i + 1] * tx;
        let top = raster[i + self.width] * (1.0 - tx) + raster[i + self.width + 1] * tx;
        Some(bottom * (1.0 - ty) + top * ty)
    }

    fn half_diagonal(&self) -> f64 {
        self.pitch * std::f64::consts::FRAC_1_SQRT_2
    }

    fn full_grid(&self) -> Rect {
        Rect {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        }
    }

    fn expand(&self, rect: Rect, halo: usize) -> Rect {
        Rect {
            left: rect.left.saturating_sub(halo),
            top: rect.top.saturating_sub(halo),
            right: (rect.right + halo).min(self.width),
            bottom: (rect.bottom + halo).min(self.height),
        }
    }

    fn capsule_rect(&self, a: Point, b: Point, radius: f64) -> Rect {
        let [left, top] = self.grid_coordinates([a[0].min(b[0]) - radius, a[1].min(b[1]) - radius]);
        let [right, bottom] =
            self.grid_coordinates([a[0].max(b[0]) + radius, a[1].max(b[1]) + radius]);
        Rect {
            left: (left.ceil() as usize).min(self.width),
            top: (top.ceil() as usize).min(self.height),
            right: ((right.floor() + 1.0) as usize).min(self.width),
            bottom: ((bottom.floor() + 1.0) as usize).min(self.height),
        }
    }

    pub(super) fn wall_mask(&self, rings: &[&[Point]]) -> Vec<bool> {
        let rings = rings.iter().map(|ring| ring.to_vec()).collect::<Vec<_>>();
        self.rasterize(&Polygon::new(&rings))
    }

    fn rasterize(&self, polygon: &Polygon) -> Vec<bool> {
        let mut result = vec![false; self.width * self.height];
        let mut crossings = Vec::new();
        for row in 0..self.height {
            let y = self.point(0, row)[1];
            crossings.clear();
            for &(a, b) in &polygon.edges {
                if (a[1] > y) != (b[1] > y) {
                    let t = (y - a[1]) / (b[1] - a[1]);
                    crossings.push((a[0] + t * (b[0] - a[0]), if b[1] > a[1] { 1 } else { -1 }));
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding != 0 {
                    let column = |x: f64| {
                        (((x - self.origin[0]) / self.pitch).ceil() as usize).min(self.width)
                    };
                    let start = row * self.width + column(pair[0].0);
                    let end = row * self.width + column(pair[1].0);
                    result[start..end].fill(true);
                }
            }
        }
        result
    }

    fn clip_distance(&self, squared: f64, site: usize) -> (f64, usize) {
        let distance = squared.sqrt() * self.pitch;
        if distance <= self.band {
            (distance, site)
        } else {
            (self.band, NO_SITE)
        }
    }
}

#[derive(Clone, Copy)]
struct Rect {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Rect {
    fn cell(x: usize, y: usize) -> Self {
        Self {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        }
    }

    fn include(self, x: usize, y: usize) -> Self {
        Self {
            left: self.left.min(x),
            top: self.top.min(y),
            right: self.right.max(x + 1),
            bottom: self.bottom.max(y + 1),
        }
    }

    fn width(self) -> usize {
        self.right - self.left
    }

    fn cells(self) -> impl Iterator<Item = (usize, usize)> {
        (self.top..self.bottom).flat_map(move |y| (self.left..self.right).map(move |x| (x, y)))
    }
}

/// Separable squared Euclidean transform. Binary row costs are handled by
/// nearest-neighbour scans. Column costs use the lower envelope of parabolas.
fn transform(mask: &[bool], stride: usize, rect: Rect, site_value: bool) -> (Vec<f64>, Vec<usize>) {
    let width = rect.width();
    let height = rect.bottom - rect.top;
    let mut row_cost = vec![f64::INFINITY; width * height];
    let mut row_owner = vec![NO_SITE; width * height];
    for row in 0..height {
        let offset = (rect.top + row) * stride + rect.left;
        let local = row * width;
        let mut site = None;
        for column in 0..width {
            if mask[offset + column] == site_value {
                site = Some(column);
            }
            if let Some(at) = site {
                row_cost[local + column] = ((column - at) as f64).powi(2);
                row_owner[local + column] = offset + at;
            }
        }
        site = None;
        for column in (0..width).rev() {
            if mask[offset + column] == site_value {
                site = Some(column);
            }
            if let Some(at) = site {
                let cost = ((at - column) as f64).powi(2);
                if cost < row_cost[local + column] {
                    row_cost[local + column] = cost;
                    row_owner[local + column] = offset + at;
                }
            }
        }
    }

    let mut cost = vec![f64::INFINITY; width * height];
    let mut owner = vec![NO_SITE; width * height];
    let mut envelope = Vec::<(usize, f64)>::with_capacity(height);
    for column in 0..width {
        let at = |row| row_cost[row * width + column];
        envelope.clear();
        for row in 0..height {
            let next: f64 = at(row);
            if !next.is_finite() {
                continue;
            }
            let mut start = f64::NEG_INFINITY;
            while let Some(&(prior, boundary)) = envelope.last() {
                let (q, v) = (row as f64, prior as f64);
                start = ((next - at(prior)) + (q - v) * (q + v)) / (2.0 * (q - v));
                if start > boundary {
                    break;
                }
                envelope.pop();
            }
            if envelope.is_empty() {
                start = f64::NEG_INFINITY;
            }
            envelope.push((row, start));
        }
        if envelope.is_empty() {
            continue;
        }
        let mut site = 0;
        for row in 0..height {
            while envelope
                .get(site + 1)
                .is_some_and(|&(_, start)| start < row as f64)
            {
                site += 1;
            }
            let nearest_row = envelope[site].0;
            let out = row * width + column;
            cost[out] = at(nearest_row) + (row.abs_diff(nearest_row) as f64).powi(2);
            owner[out] = row_owner[nearest_row * width + column];
        }
    }
    (cost, owner)
}

#[derive(Clone)]
pub(super) struct Polygon {
    edges: Vec<(Point, Point)>,
    bounds: Option<(Point, Point)>,
    rows: Vec<Vec<(Point, Point)>>,
    row_starts: Vec<Vec<(Point, Point)>>,
    min_y: f64,
    row_height: f64,
}

impl Polygon {
    pub(super) fn near_boundary(&self, p: Point, radius: f64) -> bool {
        self.any_edge_in(p[1] - radius, p[1] + radius, |a, b| {
            boxes_overlap(p, p, a, b, radius) && point_segment_distance2(p, a, b) <= radius.powi(2)
        })
    }

    pub(super) fn new(rings: &[Vec<Point>]) -> Self {
        let edges: Vec<_> = segments(rings).collect();
        let Some((lo, hi)) = bounds(rings) else {
            return Self {
                edges,
                bounds: None,
                rows: Vec::new(),
                row_starts: Vec::new(),
                min_y: 0.0,
                row_height: 1.0,
            };
        };
        let count = (edges.len() / 4).clamp(1, 64);
        let min_y = lo[1] - EPS;
        let row_height = ((hi[1] + EPS - min_y) / count as f64).max(EPS);
        let mut polygon = Self {
            edges,
            bounds: Some((lo, hi)),
            rows: vec![Vec::new(); count],
            row_starts: vec![Vec::new(); count],
            min_y,
            row_height,
        };
        for &(a, b) in &polygon.edges {
            let start = polygon.row(a[1].min(b[1]) - EPS);
            let end = polygon.row(a[1].max(b[1]) + EPS);
            polygon.row_starts[start].push((a, b));
            for row in &mut polygon.rows[start..=end] {
                row.push((a, b));
            }
        }
        polygon
    }

    fn row(&self, y: f64) -> usize {
        (((y - self.min_y) / self.row_height) as usize).min(self.rows.len() - 1)
    }

    fn edges_in(&self, low_y: f64, high_y: f64) -> &[(Point, Point)] {
        if !self.rows.is_empty() {
            let low = self.row(low_y - EPS);
            if low == self.row(high_y + EPS) {
                return &self.rows[low];
            }
        }
        &self.edges
    }

    fn any_edge_in(
        &self,
        low_y: f64,
        high_y: f64,
        mut test: impl FnMut(Point, Point) -> bool,
    ) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let low = self.row(low_y - EPS);
        let high = self.row(high_y + EPS);
        // The first row owns edges beginning below the query. Later
        // rows contribute only new edges, even for tall wall segments.
        self.rows[low]
            .iter()
            .chain(self.row_starts[low + 1..high + 1].iter().flatten())
            .any(|&(a, b)| test(a, b))
    }

    pub(super) fn contains(&self, p: Point) -> bool {
        let mut winding = 0;
        for &(a, b) in self.edges_in(p[1], p[1]) {
            if p[1] < a[1].min(b[1]) - EPS || p[1] > a[1].max(b[1]) + EPS {
                continue;
            }
            if p[0] >= a[0].min(b[0]) - EPS
                && p[0] <= a[0].max(b[0]) + EPS
                && point_segment_distance2(p, a, b) <= EPS.powi(2)
            {
                return true;
            }
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if x > p[0] {
                    winding += if b[1] > a[1] { 1 } else { -1 };
                }
            }
        }
        winding != 0
    }

    pub(super) fn contains_ring(&self, ring: &[Point]) -> bool {
        ring.len() >= 3
            && ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .all(|(&a, &b)| self.contains_chord(a, b))
    }

    pub(super) fn contains_chord(&self, a: Point, b: Point) -> bool {
        self.contains_chord_with_tolerance(a, b, 0.0)
    }

    fn contains_chord_with_tolerance(&self, a: Point, b: Point, tolerance: f64) -> bool {
        let contains =
            |p| self.contains(p) || (tolerance > 0.0 && self.near_boundary(p, tolerance));
        let span_inside = |from: Point, to: Point| {
            self.contains(lerp(from, to, 0.5))
                || (tolerance > 0.0
                    && self.any_edge_in(
                        from[1].min(to[1]) - tolerance,
                        from[1].max(to[1]) + tolerance,
                        |c, d| {
                            // A segment capsule is convex. Both endpoints
                            // inside it prove the whole outside span fits.
                            [from, to]
                                .into_iter()
                                .all(|p| point_segment_distance2(p, c, d) <= tolerance.powi(2))
                        },
                    ))
        };
        if a == b {
            return contains(a);
        }
        if !contains(a) || !contains(b) {
            return false;
        }
        let mut crossings = Vec::new();
        for &(c, d) in self.edges_in(a[1].min(b[1]), a[1].max(b[1])) {
            if boxes_overlap(a, b, c, d, EPS)
                && let Some([first, last]) = intersection_parameters(a, b, c, d)
            {
                crossings.extend(
                    [first, last]
                        .into_iter()
                        .filter(|&t| t > EPS && t < 1.0 - EPS),
                );
            }
        }
        if crossings.is_empty() {
            // Chords joining two boundary vertices may lie entirely outside.
            return span_inside(a, b);
        }
        crossings.extend([0.0, 1.0]);
        crossings.sort_unstable_by(f64::total_cmp);
        crossings
            .windows(2)
            .all(|ts| ts[1] - ts[0] <= EPS || span_inside(lerp(a, b, ts[0]), lerp(a, b, ts[1])))
    }
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn difference(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn point_segment_distance2(p: Point, a: Point, b: Point) -> f64 {
    let dir = difference(b, a);
    let delta = difference(p, a);
    let squared = dot(dir, dir);
    if squared == 0.0 {
        return dot(delta, delta);
    }
    let t = (dot(delta, dir) / squared).clamp(0.0, 1.0);
    let perpendicular = [delta[0] - dir[0] * t, delta[1] - dir[1] * t];
    dot(perpendicular, perpendicular)
}

fn boxes_overlap(a: Point, b: Point, c: Point, d: Point, pad: f64) -> bool {
    (0..2).all(|i| a[i].min(b[i]) <= c[i].max(d[i]) + pad && c[i].min(d[i]) <= a[i].max(b[i]) + pad)
}

/// Intersection parameters on the first chord, including both ends of any
/// collinear overlap. Degenerate first chords are treated as point queries.
pub(super) fn intersection_parameters(a: Point, b: Point, c: Point, d: Point) -> Option<[f64; 2]> {
    let u = difference(b, a);
    let v = difference(d, c);
    let w = difference(c, a);
    let denominator = cross(u, v);
    let u_length = dot(u, u).sqrt();
    let v_length = dot(v, v).sqrt();
    if u_length <= EPS {
        return (point_segment_distance2(a, c, d) <= EPS.powi(2)).then_some([0.0, 0.0]);
    }
    if denominator.abs() > EPS * u_length * v_length {
        let t = cross(w, v) / denominator;
        let other = cross(w, u) / denominator;
        return ((-EPS..=1.0 + EPS).contains(&t) && (-EPS..=1.0 + EPS).contains(&other))
            .then(|| [t.clamp(0.0, 1.0); 2]);
    }
    if cross(w, u).abs() > EPS * u_length || cross(difference(d, a), u).abs() > EPS * u_length {
        return None;
    }
    let first = dot(w, u) / dot(u, u);
    let last = dot(difference(d, a), u) / dot(u, u);
    let lo = first.min(last).max(0.0);
    let hi = first.max(last).min(1.0);
    (lo <= hi).then_some([lo, hi])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::{Orientation, Section};

    fn rectangle(x: [f64; 2], y: [f64; 2]) -> Vec<Point> {
        vec![[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]]
    }

    #[test]
    fn transform_matches_direct_nearest_site_search() {
        let stride = 9;
        let mut mask = vec![false; stride * 8];
        let sites = [(2usize, 2usize), (4, 2), (3, 4), (6, 6)];
        for (x, y) in sites {
            mask[y * stride + x] = true;
        }
        let window = Rect {
            left: 1,
            top: 1,
            right: 8,
            bottom: 7,
        };
        let (cost, owner) = transform(&mask, stride, window, true);
        for (i, (x, y)) in window.cells().enumerate() {
            let expected = sites
                .into_iter()
                .map(|(sx, sy)| x.abs_diff(sx).pow(2) + y.abs_diff(sy).pow(2))
                .min()
                .unwrap();
            let (ox, oy) = (owner[i] % stride, owner[i] / stride);
            assert!(mask[owner[i]]);
            assert_eq!(cost[i], expected as f64);
            assert_eq!(x.abs_diff(ox).pow(2) + y.abs_diff(oy).pow(2), expected);
        }
    }

    #[test]
    fn localized_updates_match_rebuilt_distance_after_multiple_sweeps() {
        let stock = vec![rectangle([-8.0, 8.0], [-2.0, 2.0])];
        let section = Section {
            orientation: Orientation::CcwOuterCwHoles,
            protected_geometry: None,
            wall_geometry: None,
            domain_geometry: None,
            removable_polylines: stock.clone(),
            centre_domain_polylines: vec![rectangle([-9.0, 9.0], [-3.0, 3.0])],
            stock_polylines: stock,
            protected_polylines: Vec::new(),
            wall_offset_polylines: Vec::new(),
            approach_stock_polylines: None,
            local_refinement: false,
            edges: Vec::new(),
        };
        let mut field = Field::new(
            &Level {
                level: 0,
                top: 1.0,
                depth: 0.0,
                tool_radius: 1.0,
                stepover: 0.4,
                max_engagement_rad: 0.8,
                toolpath_tolerance_mm: None,
                section,
                before_path: Vec::new(),
            },
            false,
        )
        .unwrap();
        assert!(!field.clear_link([-1.0, -1.0], [1.0, 1.0], 1.05));
        for sweep in [
            [([-3.0, -1.0], [1.0, 1.0]), ([3.0, 1.0], [3.0, -1.0])],
            [([-6.0, 0.0], [-1.0, 0.0]), ([0.0, 1.2], [6.0, 1.2])],
        ] {
            for (a, b) in sweep {
                assert!(field.stamp(a, b, 1.0) > 0);
            }
            field.update();
            let (global, sites) = transform(&field.remaining, field.width, field.full_grid(), true);
            for (i, (squared, site)) in global.into_iter().zip(sites).enumerate() {
                let wanted = field.clip_distance(squared, site).0;
                assert_eq!(field.distance[i], wanted);
                if field.nearest[i] != NO_SITE {
                    assert!(field.remaining[field.nearest[i]]);
                }
            }
        }
        assert!(field.clear_link([-1.5, 0.5], [-0.5, 0.5], 0.2));
    }

    #[test]
    fn wall_tolerance_accepts_a_dump_chord_but_cannot_cross_a_hole() {
        let radius = 6.0;
        let tolerance =
            crate::tolerance::band(&crate::coupons::exact_width_fixture().section, radius);
        let outer = rectangle([-4.0, 4.0], [-4.0, 4.0]);
        let mut hole = rectangle([-1.0, 1.0], [-1.0, 1.0]);
        hole.reverse();
        let domain = Polygon::new(&[outer, hole]);
        let near = 4.0 + tolerance * 0.8;
        let far = 4.0 + tolerance * 1.2;

        assert!(!domain.contains_chord([-3.0, near], [3.0, near]));
        assert!(domain.contains_chord_with_tolerance([-3.0, near], [3.0, near], tolerance));
        assert!(!domain.contains_chord_with_tolerance([-3.0, far], [3.0, far], tolerance));
        assert!(!domain.contains_chord_with_tolerance([-3.0, 0.0], [3.0, 0.0], tolerance));
    }

    #[test]
    fn legal_chords_cannot_cross_a_hole_between_legal_endpoints() {
        let outer = rectangle([-5.0, 5.0], [-5.0, 5.0]);
        let mut hole = rectangle([-1.0, 1.0], [-1.0, 1.0]);
        hole.reverse();
        let domain = Polygon::new(&[outer, hole]);
        assert!(domain.contains_chord([-3.0, 1.0], [3.0, 1.0]));
        assert!(!domain.contains_chord([-3.0, 0.5], [3.0, 0.5]));
        assert!(!domain.contains_chord([-1.0, -1.0], [1.0, 1.0]));
        assert!(domain.contains_chord([-4.0, 1.0], [-3.0, 0.0]));
    }
}
