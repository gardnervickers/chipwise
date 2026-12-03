//! Sampled signed distance and the near-wall vector evaluation.

use clipper2_rust::{EndType, JoinType, PointD, inflate_paths_d};

use crate::section::{Point, bounds, segments};

use super::{EPS, Planner, WALL_MARGIN};
use crate::plan::{
    contour::{Contour, marching_squares},
    fronts_pde::area,
    geometry::{distance, dot, lerp, segment_distance, sub},
    pocket::contains,
};

pub(in crate::plan) struct WallRegion<'a> {
    pub(super) outer: &'a [Point],
    walls: Vec<&'a [Point]>,
    pub(in crate::plan) open: bool,
}

impl<'a> WallRegion<'a> {
    pub(in crate::plan) fn new(planner: &Planner<'a>, index: usize) -> Self {
        let section = &planner.level.section;
        let outer = &section.centre_domain_polylines[index];
        // The open envelope is a computational stock boundary. It has no
        // corresponding wall-offset ring in the section dump.
        let open = !section.local_refinement
            && outer.iter().any(|&p| {
                !planner.field.inside_stock(p)
                    && !segments(&section.wall_offset_polylines)
                        .any(|(a, b)| segment_distance(p, a, b) < WALL_MARGIN)
            });
        let mut walls = Vec::new();
        if !open {
            walls.push(outer.as_slice());
        }
        walls.extend(
            section
                .centre_domain_polylines
                .iter()
                .filter(|ring| area(ring) < 0.0 && contains(outer, ring[0]))
                .map(Vec::as_slice),
        );
        Self { outer, walls, open }
    }

    pub(in crate::plan) fn parallel_boundary(&self, offset: f64) -> Vec<Contour> {
        // Offset the same oriented wall set used by the distance raster.
        // Near zero vector evaluation retains corridors below one cell.
        let paths = self
            .walls
            .iter()
            .map(|ring| {
                let mut path: Vec<_> = ring.iter().map(|&[x, y]| PointD::new(x, y)).collect();
                if self.open {
                    path.reverse();
                }
                path
            })
            .collect();
        let delta = if self.open { offset } else { -offset };
        inflate_paths_d(
            &paths,
            delta,
            JoinType::Round,
            EndType::Polygon,
            2.0,
            5,
            0.006,
        )
        .into_iter()
        .map(|ring| {
            let mut points: Vec<_> = ring.into_iter().map(|p| [p.x, p.y]).collect();
            if self.open {
                points.reverse();
            }
            if points.first() == points.last() {
                points.pop();
            }
            Contour {
                points,
                closed: true,
            }
        })
        .collect()
    }
}

pub(super) struct DistanceGrid {
    values: Vec<f64>,
    width: usize,
    height: usize,
    start: [usize; 2],
    pub(super) loaded_width: f64,
}

impl DistanceGrid {
    pub(super) fn new(planner: &Planner<'_>, region: &WallRegion<'_>) -> Option<Self> {
        let field = &planner.field;
        let (lo, hi) = bounds(&[region.outer.to_vec()])?;
        let index = |p: f64, axis: usize| ((p - field.origin[axis]) / field.pitch).floor() as usize;
        let x0 = index(lo[0], 0).saturating_sub(2);
        let y0 = index(lo[1], 1).saturating_sub(2);
        let x1 = (index(hi[0], 0) + 4).min(field.width);
        let y1 = (index(hi[1], 1) + 4).min(field.height);
        let walls = WallDistance::new(region.walls.iter().flat_map(|ring| {
            ring.iter()
                .copied()
                .zip(ring.iter().copied().cycle().skip(1))
                .take(ring.len())
        }))?;
        let wall_mask = field.wall_mask(&region.walls);
        let mut values = Vec::with_capacity((x1 - x0) * (y1 - y0));
        let mut loaded_width = 0.0_f64;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = field.point(x, y);
                let (_, d) = walls.nearest(p);
                // A nearest-wall segment cannot cross another wall of this
                // component. The open stock envelope is a convex crop.
                let cell = y * field.width + x;
                let inside = wall_mask[cell] != region.open;
                values.push(if inside { d } else { -d });
                if inside
                    && field.distance[cell] <= planner.radius + 0.25 * field.pitch
                    && (!region.open || field.clearance[cell] >= -field.pitch)
                {
                    loaded_width = loaded_width.max(d);
                }
            }
        }
        Some(Self {
            values,
            width: x1 - x0,
            height: y1 - y0,
            start: [x0, y0],
            loaded_width,
        })
    }

    pub(super) fn contours(&self, planner: &Planner<'_>, d: f64) -> Vec<Contour> {
        let [x0, y0] = self.start;
        marching_squares(self.width, self.height, &self.values, d, |x, y| {
            planner.field.point(x0 + x, y0 + y)
        })
    }
}

pub(in crate::plan) struct WallDistance {
    edges: Vec<WallEdge>,
    tree: WallTree,
}

impl WallDistance {
    pub(in crate::plan) fn new(edges: impl Iterator<Item = (Point, Point)>) -> Option<Self> {
        let mut edges = edges
            .filter(|&(a, b)| distance(a, b) > EPS)
            .map(|(a, b)| WallEdge { a, b })
            .collect::<Vec<_>>();
        let tree = WallTree::new(&mut edges)?;
        Some(Self { edges, tree })
    }

    pub(in crate::plan) fn nearest(&self, point: Point) -> (Point, f64) {
        let (foot, gap, _) = self.nearest_edge(point);
        (foot, gap)
    }

    pub(in crate::plan) fn nearest_edge(&self, point: Point) -> (Point, f64, Point) {
        self.tree
            .nearest(&self.edges, point, (point, f64::INFINITY, [0.0; 2]))
    }
}

#[derive(Clone, Copy)]
struct WallEdge {
    a: Point,
    b: Point,
}

struct WallTree {
    lo: Point,
    hi: Point,
    split: Option<Box<[WallTree; 2]>>,
    mid: usize,
}

impl WallTree {
    fn new(edges: &mut [WallEdge]) -> Option<Self> {
        if edges.is_empty() {
            return None;
        }
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for edge in edges.iter() {
            for i in 0..2 {
                lo[i] = lo[i].min(edge.a[i]).min(edge.b[i]);
                hi[i] = hi[i].max(edge.a[i]).max(edge.b[i]);
            }
        }
        let axis = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
        let mid = edges.len() / 2;
        let split = if edges.len() <= 8 {
            None
        } else {
            edges.select_nth_unstable_by(mid, |a, b| {
                (a.a[axis] + a.b[axis]).total_cmp(&(b.a[axis] + b.b[axis]))
            });
            let (a, b) = edges.split_at_mut(mid);
            Some(Box::new([Self::new(a)?, Self::new(b)?]))
        };
        Some(Self { lo, hi, split, mid })
    }

    fn bound(&self, p: Point) -> f64 {
        distance(
            p,
            [
                p[0].clamp(self.lo[0], self.hi[0]),
                p[1].clamp(self.lo[1], self.hi[1]),
            ],
        )
    }

    fn nearest(
        &self,
        edges: &[WallEdge],
        p: Point,
        mut best: (Point, f64, Point),
    ) -> (Point, f64, Point) {
        if self.bound(p) >= best.1 {
            return best;
        }
        if let Some(children) = &self.split {
            let (a, b) = edges.split_at(self.mid);
            let order = usize::from(children[1].bound(p) < children[0].bound(p));
            let halves = [a, b];
            best = children[order].nearest(halves[order], p, best);
            children[1 - order].nearest(halves[1 - order], p, best)
        } else {
            edges.iter().fold(best, |best, e| {
                let edge = sub(e.b, e.a);
                let squared = dot(edge, edge);
                let closest = if squared < 1e-16 {
                    e.a
                } else {
                    lerp(e.a, e.b, (dot(sub(p, e.a), edge) / squared).clamp(0.0, 1.0))
                };
                let gap = distance(p, closest);
                if gap < best.1 {
                    (closest, gap, edge)
                } else {
                    best
                }
            })
        }
    }
}
