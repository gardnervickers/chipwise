//! Jittered, staggered samples and constrained Delaunay flips in the exact
//! unrolled chart. The lobe is triangulated periodically before lifting.

use super::{LOBE_R, LOBE_X, RAMP_CUTS, RAMP_R, RAMP_WIDTH, RawMesh, ramp_at};
use chipwise_geom::{SurfaceHint, TriMesh, Vec2, Vec3};
use std::collections::{HashMap, VecDeque};
use std::f64::consts::TAU;

const SAG_MM: f64 = 0.003;

pub(super) fn ramp(refinement: usize) -> Result<TriMesh, String> {
    let mut raw = RawMesh::default();
    for (face, bounds) in RAMP_CUTS.windows(2).enumerate() {
        let [start, end] = [bounds[0], bounds[1]];
        let length = end - start;
        let curved = matches!(face, 1 | 3);
        let columns = (length / if curved { 0.35 } else { 0.61 }).ceil() as usize;
        let chart = Chart {
            length: Vec2::new(length, RAMP_WIDTH),
            intervals: [columns * refinement, 64 * refinement],
            periodic: false,
            curvature: curved.then_some((0, RAMP_R)),
            seed: face as u64,
        };
        let (points, triangles) = chart.triangulate();
        let vertices = points
            .into_iter()
            .map(|point| {
                let s = if point.x == length {
                    end
                } else {
                    start + point.x
                };
                let mut position = ramp_at(s).0;
                position.y = point.y - RAMP_WIDTH / 2.0;
                position
            })
            .collect();
        raw.add(vertices, triangles, SurfaceHint::Freeform);
    }
    raw.build()
}

pub(super) fn lobe(refinement: usize) -> Result<TriMesh, String> {
    let period = TAU * LOBE_R;
    let chart = Chart {
        length: Vec2::new(LOBE_X, period),
        intervals: [
            40 * refinement,
            2 * (period / 0.74).ceil() as usize * refinement,
        ],
        periodic: true,
        curvature: Some((1, LOBE_R)),
        seed: 5,
    };
    let (points, mut triangles) = chart.triangulate();
    let vertices = points
        .into_iter()
        .map(|p| {
            let (s, c) = (p.y / LOBE_R).sin_cos();
            Vec3::new(p.x, 2.0 + LOBE_R * c, LOBE_R * s)
        })
        .collect();
    for triangle in &mut triangles {
        triangle.swap(1, 2);
    }
    let mut raw = RawMesh::default();
    raw.add(vertices, triangles, SurfaceHint::Freeform);
    raw.build()
}

struct Chart {
    length: Vec2,
    intervals: [usize; 2],
    periodic: bool,
    curvature: Option<(usize, f64)>,
    seed: u64,
}

impl Chart {
    fn triangulate(&self) -> (Vec<Vec2>, Vec<[u32; 3]>) {
        let [nu, nv] = self.intervals;
        let rows = nv + usize::from(!self.periodic);
        let mut points = Vec::with_capacity((nu + 1) * rows);
        let mut triangles = Vec::with_capacity(2 * nu * nv);
        for i in 0..=nu {
            for j in 0..rows {
                points.push(self.sample(i, j));
            }
        }
        let index = |i, j| (i * rows + j) as u32;
        for i in 0..nu {
            for j in 0..nv {
                let k = (j + 1) % rows;
                let [a, b, c, d] = [index(i, j), index(i + 1, j), index(i, k), index(i + 1, k)];
                if (i + j) % 2 == 0 {
                    triangles.extend([[a, b, d], [a, d, c]]);
                } else {
                    triangles.extend([[a, b, c], [b, d, c]]);
                }
            }
        }
        debug_assert!(
            triangles
                .iter()
                .all(|t| self.orientation(&points, *t) > 0.0)
        );
        self.flip_edges(&points, &mut triangles);
        (points, triangles)
    }

    fn sample(&self, i: usize, j: usize) -> Vec2 {
        let [nu, nv] = self.intervals;
        let u_boundary = i == 0 || i == nu;
        let v_boundary = !self.periodic && (j == 0 || j == nv);
        let step = self.length / Vec2::new(nu as f64, nv as f64);
        let mut result = Vec2::new(i as f64, j as f64) * step;
        let u_curved = matches!(self.curvature, Some((0, _)));
        let random_u = jitter(self.seed, i, j, 0);
        let random_v = jitter(self.seed, i, j, 1);

        if u_boundary {
            // Ramp patch boundaries retain identical transverse sampling.
            result.x = if i == 0 { 0.0 } else { self.length.x };
        } else if self.periodic {
            result.x += step.x * (0.22 * stagger(j) + 0.17 * random_u);
        } else {
            result.x += step.x * if u_curved { 0.11 } else { 0.18 } * random_u;
        }
        if v_boundary {
            result.y = if j == 0 { 0.0 } else { self.length.y };
        } else if self.periodic {
            result.y = (result.y + step.y * 0.105 * random_v).rem_euclid(self.length.y);
        } else if !u_boundary {
            result.y += step.y * (0.23 * stagger(i) + 0.16 * random_v);
        }
        result
    }

    fn near(&self, anchor: Vec2, mut point: Vec2) -> Vec2 {
        if self.periodic {
            let diff = point.y - anchor.y;
            point.y -= self.length.y * (diff / self.length.y).round();
        }
        point
    }

    fn orientation(&self, points: &[Vec2], [a, b, c]: [u32; 3]) -> f64 {
        let base = points[a as usize];
        let b = self.near(base, points[b as usize]);
        let c = self.near(base, points[c as usize]);
        (b - base).perp_dot(c - base)
    }

    fn flip_edges(&self, points: &[Vec2], triangles: &mut [[u32; 3]]) {
        let max_arc = self
            .curvature
            .map(|(axis, radius)| (axis, 2.0 * radius * (1.0 - SAG_MM / radius).acos()));
        let mut edges = HashMap::with_capacity(3 * triangles.len() / 2);
        let mut queue = VecDeque::new();
        for (index, triangle) in triangles.iter().enumerate() {
            add_edges(&mut edges, &mut queue, *triangle, index as u32);
        }
        while let Some(edge @ [a, b]) = queue.pop_front() {
            let Some(&[t0, t1]) = edges.get(&edge) else {
                continue;
            };
            if t1 == MISSING {
                continue;
            }
            let [old0, old1] = [triangles[t0 as usize], triangles[t1 as usize]];
            let [c, d] = [old0, old1]
                .map(|triangle| triangle.into_iter().find(|&v| v != a && v != b).unwrap());
            if edges.contains_key(&ordered(c, d)) {
                continue;
            }
            let pa = points[a as usize];
            let [pb, pc, pd] = [b, c, d].map(|v| self.near(pa, points[v as usize]));
            if max_arc.is_some_and(|(axis, limit)| (pd - pc)[axis].abs() > limit) {
                continue;
            }
            let orient_a = (pd - pc).perp_dot(pa - pc);
            let orient_b = (pd - pc).perp_dot(pb - pc);
            if orient_a * orient_b >= 0.0 {
                continue;
            }
            // In an unfolded convex quadrilateral the cotangent sum is
            // negative precisely when the alternate diagonal is Delaunay.
            let cot = |p| {
                let u: Vec2 = pa - p;
                let v = pb - p;
                u.dot(v) / u.perp_dot(v).abs()
            };
            if cot(pc) + cot(pd) >= -1e-10 {
                continue;
            }
            let [new0, new1] = if orient_a > 0.0 {
                [[c, d, a], [d, c, b]]
            } else {
                [[d, c, a], [c, d, b]]
            };
            remove_edges(&mut edges, old0, t0);
            remove_edges(&mut edges, old1, t1);
            add_edges(&mut edges, &mut queue, new0, t0);
            add_edges(&mut edges, &mut queue, new1, t1);
            triangles[t0 as usize] = new0;
            triangles[t1 as usize] = new1;
        }
    }
}

fn stagger(index: usize) -> f64 {
    if index % 2 == 0 { -1.0 } else { 1.0 }
}

fn jitter(seed: u64, i: usize, j: usize, axis: u64) -> f64 {
    // SplitMix64, with disjoint index ranges for the bounded coupon sizes.
    let mut n = ((seed << 48) | ((i as u64) << 24) | ((j as u64) << 1) | axis)
        .wrapping_add(0x9e3779b97f4a7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^= n >> 31;
    ((n >> 11) as f64) * (2.0 / (1_u64 << 53) as f64) - 1.0
}

type Edge = [u32; 2];
type EdgeFaces = HashMap<Edge, [u32; 2]>;
const MISSING: u32 = u32::MAX;

fn ordered(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

fn triangle_edges([a, b, c]: [u32; 3]) -> [Edge; 3] {
    [ordered(a, b), ordered(b, c), ordered(c, a)]
}

fn add_edges(edges: &mut EdgeFaces, queue: &mut VecDeque<Edge>, triangle: [u32; 3], index: u32) {
    for edge in triangle_edges(triangle) {
        let pair = edges.entry(edge).or_insert([MISSING; 2]);
        if pair[0] == MISSING {
            pair[0] = index;
        } else {
            debug_assert_eq!(pair[1], MISSING);
            pair[1] = index;
            queue.push_back(edge);
        }
    }
}

fn remove_edges(edges: &mut EdgeFaces, triangle: [u32; 3], index: u32) {
    for edge in triangle_edges(triangle) {
        let pair = edges.get_mut(&edge).unwrap();
        if pair[0] == index {
            pair.swap(0, 1);
        } else {
            debug_assert_eq!(pair[1], index);
        }
        pair[1] = MISSING;
        if pair[0] == MISSING {
            edges.remove(&edge);
        }
    }
}
