//! A clearance certificate for every fixed-axis move at one tip height.
//!
//! Roughing cuts thousands of short moves at a handful of heights. A swept
//! report answers each one from scratch. At one height and one axis the
//! question has two dimensions: each band of the tool is a cylinder, an
//! obstacle only matters to a band over the band's axial extent, and the band
//! clears it wherever the tool centre keeps the band's radius, plus what the
//! rule demands, from the obstacle's shadow over that extent.
//!
//! The certificate holds, on a grid across the axis, a lower bound on that
//! spare distance. It is built once per height. A move is certified when the
//! bound covers every sample along it and the half step between samples. The
//! bound errs low, so a certified move is clear. Near the obstacles, where
//! the grid's rounding is coarser than the spare distance, the shadows
//! themselves answer: a move is certified when its centre's path keeps each
//! band's reach from every shadow polygon. A move neither can certify is
//! left to the swept reports, which alone produce a verdict and a witness.

use chipwise_geom::{Point3, Unit3, Vec3};
use rayon::prelude::*;

use super::{pose_query::Query, scene::ClearanceScene, solid::Prepared, sweep::SweepOptions};

/// Grid pitch across the axis, mm.
const PITCH: f64 = 0.25;
/// Largest grid, in cells. A scene too large for it gets no certificate.
const MAX_CELLS: usize = 16_000_000;
/// Slack on heights and distances for arithmetic, mm.
const SLACK: f64 = 1e-4;

/// Lower bounds on spare clearance for tool centres at one height.
pub struct LevelCertificate<'scene> {
    scene: &'scene ClearanceScene<'scene>,
    /// A point of each band, by obstacle, as an offset along the axis from
    /// the tip. A swept band no boundary comes near is wholly inside or
    /// wholly outside the obstacle; this point says which.
    probes: Vec<(usize, f64)>,
    axis: Vec3,
    u: Vec3,
    v: Vec3,
    height: f64,
    min: [f64; 2],
    width: usize,
    rows: usize,
    /// Spare distance at each cell centre, less the cell's half diagonal:
    /// a lower bound for every point of the cell.
    spare: Vec<f32>,
    /// The shadow polygons, across the axis, of each reach a band of the
    /// tool must keep from them.
    shadows: Vec<(f64, Vec<Shadow>)>,
}

/// One clipped obstacle triangle seen along the axis, and its box.
struct Shadow {
    points: Vec<[f64; 2]>,
    low: [f64; 2],
    high: [f64; 2],
}

/// One band of the tool against one obstacle.
struct Rule {
    obstacle: usize,
    low: f64,
    high: f64,
    /// Band radius plus the distance the rule demands.
    reach: f64,
}

impl<'scene> LevelCertificate<'scene> {
    pub(super) fn build(
        scene: &'scene ClearanceScene<'scene>,
        solids: &Prepared,
        options: SweepOptions,
        axis: Unit3,
        height: f64,
    ) -> Option<Self> {
        if scene.authorized_removal().has_cylinders() || !height.is_finite() {
            return None;
        }
        let axis = axis.get().normalize();
        let seed = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let u = axis.cross(seed).normalize();
        let v = axis.cross(u);
        let mut rules = Vec::new();
        let mut meshes = Vec::new();
        let mut probes = Vec::new();
        for (scene_index, obstacle) in scene.obstacles.iter().enumerate() {
            let Some(bounds) = obstacle.source.bounds() else {
                continue;
            };
            let mesh = obstacle.source.fingerprint_mesh()?;
            if !bounds.min.is_finite() || !bounds.max.is_finite() {
                return None;
            }
            let index = meshes.len();
            meshes.push(mesh);
            for (solids, gouge) in Query::All.solids(solids, obstacle.kind) {
                let demanded = if gouge {
                    obstacle.allowance - options.tolerance
                } else {
                    obstacle.required_clearance
                };
                let need = (demanded + options.required_margin).max(0.0) + SLACK;
                for band in solids.iter().flat_map(|solid| &solid.cylinders) {
                    probes.push((scene_index, 0.5 * (band.z_low + band.z_high)));
                    rules.push(Rule {
                        obstacle: index,
                        low: height + band.z_low - need,
                        high: height + band.z_high + need,
                        reach: band.r_max + need,
                    });
                }
            }
        }
        let reach = rules.iter().map(|rule| rule.reach).fold(0.0, f64::max);
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for mesh in &meshes {
            let b = mesh.bounds();
            for corner in 0..8 {
                let p = Vec3::new(
                    if corner & 1 == 0 { b.min.x } else { b.max.x },
                    if corner & 2 == 0 { b.min.y } else { b.max.y },
                    if corner & 4 == 0 { b.min.z } else { b.max.z },
                );
                for (k, e) in [u, v].into_iter().enumerate() {
                    min[k] = min[k].min(p.dot(e));
                    max[k] = max[k].max(p.dot(e));
                }
            }
        }
        if rules.is_empty() || !min[0].is_finite() {
            // Nothing can be touched at any centre.
            return Some(Self {
                scene,
                probes,
                axis,
                u,
                v,
                height,
                min: [0.0; 2],
                width: 0,
                rows: 0,
                spare: Vec::new(),
                shadows: Vec::new(),
            });
        }
        // Past the grid every obstacle is farther than any rule reaches.
        let pad = reach + 2.0 * PITCH;
        let min = [min[0] - pad, min[1] - pad];
        let width = ((max[0] + pad - min[0]) / PITCH).ceil() as usize + 1;
        let rows = ((max[1] + pad - min[1]) / PITCH).ceil() as usize + 1;
        if width.checked_mul(rows)? > MAX_CELLS {
            return None;
        }
        // Rules over the same extent of the same obstacle share a shadow.
        let mut extents: Vec<(usize, f64, f64, f64)> = Vec::new();
        for rule in &rules {
            match extents.iter_mut().find(|(obstacle, low, high, _)| {
                *obstacle == rule.obstacle && *low == rule.low && *high == rule.high
            }) {
                Some(extent) => extent.3 = extent.3.max(rule.reach),
                None => extents.push((rule.obstacle, rule.low, rule.high, rule.reach)),
            }
        }
        let half_diagonal = PITCH * std::f64::consts::FRAC_1_SQRT_2;
        // Extents a tool reaches equally far into share one distance field:
        // the distance to the union of their shadows is the least of their
        // distances, so one transform of the union gives the same bound.
        let mut reaches: Vec<f64> = extents.iter().map(|extent| extent.3).collect();
        reaches.sort_by(f64::total_cmp);
        reaches.dedup();
        let fields: Vec<(Vec<f32>, (f64, Vec<Shadow>))> = reaches
            .par_iter()
            .map(|&reach| {
                let mut shadow = vec![false; width * rows];
                let mut polygons = Vec::new();
                for &(obstacle, low, high, _) in extents.iter().filter(|extent| extent.3 == reach) {
                    let mesh = meshes[obstacle];
                    let vertices = mesh.vertices();
                    for triangle in mesh.triangles() {
                        let corners = triangle.map(|i| vertices[i as usize]);
                        let heights = corners.map(|p| p.dot(axis));
                        if heights.iter().all(|h| *h < low) || heights.iter().all(|h| *h > high) {
                            continue;
                        }
                        let polygon: Vec<[f64; 2]> = clip(&corners, &heights, low, high)
                            .into_iter()
                            .map(|p| [p.dot(u), p.dot(v)])
                            .collect();
                        stamp(&polygon, min, width, rows, half_diagonal, &mut shadow);
                        if !polygon.is_empty() {
                            polygons.push(Shadow::new(polygon));
                        }
                    }
                }
                // Distance from each cell centre to the shadow, less the
                // half diagonal the stamp may have missed by, the reach
                // and the half diagonal of the cell itself.
                let field = distance(&shadow, width, rows)
                    .into_iter()
                    .map(|cells| (f64::from(cells) * PITCH - reach - 2.0 * half_diagonal) as f32)
                    .collect();
                (field, (reach, polygons))
            })
            .collect();
        let (fields, shadows): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
        let mut spare = vec![f32::INFINITY; width * rows];
        for field in &fields {
            for (cell, value) in spare.iter_mut().zip(field) {
                *cell = cell.min(*value);
            }
        }
        Some(Self {
            scene,
            probes,
            axis,
            u,
            v,
            height,
            min,
            width,
            rows,
            spare,
            shadows,
        })
    }

    /// Whether the straight move between two tips at this height, with the
    /// tool along this certificate's axis, is certified clear. False leaves
    /// it unresolved.
    pub fn move_clear(&self, from: Point3, to: Point3) -> bool {
        if (from.dot(self.axis) - self.height).abs() > SLACK
            || (to.dot(self.axis) - self.height).abs() > SLACK
            || !from.is_finite()
            || !to.is_finite()
        {
            return false;
        }
        // No boundary comes near the swept bands (checked below), so each is
        // inside or outside its obstacle throughout; it must be outside.
        if self.probes.iter().any(|&(obstacle, offset)| {
            self.scene.obstacles[obstacle]
                .source
                .contains(from + self.axis * offset)
        }) {
            return false;
        }
        let a = [from.dot(self.u), from.dot(self.v)];
        let b = [to.dot(self.u), to.dot(self.v)];
        let length = norm(b[0] - a[0], b[1] - a[1]);
        let steps = (length / PITCH).ceil().max(1.0) as usize;
        // A sample's bound holds within half a step of it along the move.
        let cover = (0.5 * length / steps as f64 + SLACK) as f32;
        let gridded = (0..=steps).all(|k| {
            let t = k as f64 / steps as f64;
            let p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
            let column = ((p[0] - self.min[0]) / PITCH).floor();
            let row = ((p[1] - self.min[1]) / PITCH).floor();
            if column < 0.0 || row < 0.0 || column >= self.width as f64 || row >= self.rows as f64 {
                return true;
            }
            self.spare[row as usize * self.width + column as usize] >= cover
        });
        gridded
            || self.shadows.iter().all(|(reach, polygons)| {
                let keep = reach + SLACK;
                let low = [a[0].min(b[0]) - keep, a[1].min(b[1]) - keep];
                let high = [a[0].max(b[0]) + keep, a[1].max(b[1]) + keep];
                polygons.iter().all(|shadow| {
                    (0..2).any(|k| shadow.high[k] < low[k] || shadow.low[k] > high[k])
                        || segment_polygon_distance(a, b, &shadow.points) > keep
                })
            })
    }
}

impl Shadow {
    fn new(points: Vec<[f64; 2]>) -> Self {
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for p in &points {
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        Self { points, low, high }
    }
}

/// The distance between a segment and a convex polygon, which may project
/// to a segment or a point.
fn segment_polygon_distance(a: [f64; 2], b: [f64; 2], polygon: &[[f64; 2]]) -> f64 {
    let n = polygon.len();
    if n >= 3 && within(polygon, a, 0.0) {
        return 0.0;
    }
    (0..n)
        .map(|i| segment_distance(a, b, polygon[i], polygon[(i + 1) % n]))
        .fold(f64::INFINITY, f64::min)
}

/// The distance between two segments.
fn segment_distance(a: [f64; 2], b: [f64; 2], p: [f64; 2], q: [f64; 2]) -> f64 {
    let cross = |o: [f64; 2], x: [f64; 2], y: [f64; 2]| {
        (x[0] - o[0]) * (y[1] - o[1]) - (x[1] - o[1]) * (y[0] - o[0])
    };
    if cross(a, b, p) * cross(a, b, q) < 0.0 && cross(p, q, a) * cross(p, q, b) < 0.0 {
        return 0.0;
    }
    [
        point_segment_distance(a, p, q),
        point_segment_distance(b, p, q),
        point_segment_distance(p, a, b),
        point_segment_distance(q, a, b),
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min)
}

fn point_segment_distance(x: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let e = [b[0] - a[0], b[1] - a[1]];
    let d = [x[0] - a[0], x[1] - a[1]];
    let len2 = e[0] * e[0] + e[1] * e[1];
    let t = if len2 > 0.0 {
        ((d[0] * e[0] + d[1] * e[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    norm(d[0] - t * e[0], d[1] - t * e[1])
}

/// Length of a planar vector. Correctly rounded operations only, so the
/// result is the same on every platform.
fn norm(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

/// The part of a triangle between two heights along the axis.
fn clip(corners: &[Vec3; 3], heights: &[f64; 3], low: f64, high: f64) -> Vec<Vec3> {
    let mut polygon: Vec<(Vec3, f64)> = corners
        .iter()
        .copied()
        .zip(heights.iter().copied())
        .collect();
    for (bound, keep_above) in [(low, true), (high, false)] {
        let inside = |h: f64| if keep_above { h >= bound } else { h <= bound };
        let mut next = Vec::with_capacity(polygon.len() + 2);
        for (i, &(p, hp)) in polygon.iter().enumerate() {
            let (q, hq) = polygon[(i + 1) % polygon.len()];
            if inside(hp) {
                next.push((p, hp));
            }
            if inside(hp) != inside(hq) {
                let t = (bound - hp) / (hq - hp);
                next.push((p + (q - p) * t, bound));
            }
        }
        polygon = next;
        if polygon.is_empty() {
            break;
        }
    }
    polygon.into_iter().map(|(p, _)| p).collect()
}

/// Marks every cell whose centre is within `near` of the polygon, which
/// includes every cell the polygon enters.
fn stamp(
    polygon: &[[f64; 2]],
    min: [f64; 2],
    width: usize,
    rows: usize,
    near: f64,
    shadow: &mut [bool],
) {
    if polygon.is_empty() {
        return;
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in polygon {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let cell = |value: f64, origin: f64, count: usize| {
        (((value - origin) / PITCH).floor().max(0.0) as usize).min(count - 1)
    };
    let (c0, c1) = (
        cell(lo[0] - near, min[0], width),
        cell(hi[0] + near, min[0], width),
    );
    let (r0, r1) = (
        cell(lo[1] - near, min[1], rows),
        cell(hi[1] + near, min[1], rows),
    );
    for row in r0..=r1 {
        for column in c0..=c1 {
            let centre = [
                min[0] + (column as f64 + 0.5) * PITCH,
                min[1] + (row as f64 + 0.5) * PITCH,
            ];
            if !shadow[row * width + column] && within(polygon, centre, near) {
                shadow[row * width + column] = true;
            }
        }
    }
}

/// Whether a point is inside a convex polygon or within `near` of its edge.
/// A polygon that projects to a line or a point has only its edge.
fn within(polygon: &[[f64; 2]], p: [f64; 2], near: f64) -> bool {
    let n = polygon.len();
    let mut signs = [false; 2];
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[(i + 1) % n]);
        let e = [b[0] - a[0], b[1] - a[1]];
        let d = [p[0] - a[0], p[1] - a[1]];
        let len2 = e[0] * e[0] + e[1] * e[1];
        let t = if len2 > 0.0 {
            ((d[0] * e[0] + d[1] * e[1]) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if norm(d[0] - t * e[0], d[1] - t * e[1]) <= near {
            return true;
        }
        let cross = e[0] * d[1] - e[1] * d[0];
        if cross > 0.0 {
            signs[0] = true;
        } else if cross < 0.0 {
            signs[1] = true;
        }
    }
    // Strictly on one side of every edge: inside, whichever way it winds.
    n >= 3 && signs[0] != signs[1]
}

/// Exact Euclidean distance, in cells, from every cell centre to the
/// nearest marked cell centre (Felzenszwalb and Huttenlocher's two passes).
fn distance(marked: &[bool], width: usize, rows: usize) -> Vec<f32> {
    const FAR: f32 = 1.0e9;
    let mut columns = vec![FAR; width * rows];
    for i in 0..width {
        let mut run = FAR;
        for j in 0..rows {
            run = if marked[j * width + i] {
                0.0
            } else {
                run + 1.0
            };
            columns[j * width + i] = run;
        }
        run = FAR;
        for j in (0..rows).rev() {
            run = if marked[j * width + i] {
                0.0
            } else {
                run + 1.0
            };
            let cell = &mut columns[j * width + i];
            *cell = cell.min(run);
        }
    }
    let mut values = vec![0.0f32; width * rows];
    values
        .par_chunks_mut(width)
        .zip(columns.par_chunks(width))
        .for_each(|(out, row)| {
            let f = |q: usize| {
                let g = f64::from(row[q].min(1.0e4));
                g * g
            };
            let mut hull = vec![0usize; width];
            let mut bounds = vec![0.0f64; width + 1];
            let mut k = 0usize;
            bounds[0] = f64::NEG_INFINITY;
            bounds[1] = f64::INFINITY;
            for q in 1..width {
                loop {
                    let p = hull[k];
                    let s = ((f(q) + (q * q) as f64) - (f(p) + (p * p) as f64))
                        / (2.0 * (q as f64 - p as f64));
                    if s <= bounds[k] && k > 0 {
                        k -= 1;
                    } else {
                        k += 1;
                        hull[k] = q;
                        bounds[k] = s;
                        bounds[k + 1] = f64::INFINITY;
                        break;
                    }
                }
            }
            k = 0;
            for (q, value) in out.iter_mut().enumerate() {
                while bounds[k + 1] < q as f64 {
                    k += 1;
                }
                let p = hull[k];
                let d = q as f64 - p as f64;
                // Round down: the certificate needs a lower bound.
                *value = ((d * d + f(p)).sqrt() * (1.0 - 1e-6)) as f32;
            }
        });
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_keeps_the_part_of_a_triangle_between_two_heights() {
        let corners = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 10.0),
            Vec3::new(0.0, 10.0, 10.0),
        ];
        let heights = corners.map(|p| p.z);
        let band = clip(&corners, &heights, 2.0, 4.0);
        assert_eq!(band.len(), 4);
        assert!(band.iter().all(|p| (2.0..=4.0).contains(&p.z)));
        assert!(clip(&corners, &heights, 11.0, 12.0).is_empty());
        assert_eq!(clip(&corners, &heights, -1.0, 20.0).len(), 3);
    }

    #[test]
    fn a_stamp_covers_every_cell_its_polygon_enters() {
        let (width, rows) = (40, 40);
        let mut shadow = vec![false; width * rows];
        let polygon = [[1.03, 1.02], [6.9, 1.4], [3.1, 7.7]];
        stamp(
            &polygon,
            [0.0, 0.0],
            width,
            rows,
            PITCH * std::f64::consts::FRAC_1_SQRT_2,
            &mut shadow,
        );
        // Dense points of the triangle all fall in marked cells.
        for i in 0..=200 {
            for j in 0..=(200 - i) {
                let (a, b) = (i as f64 / 200.0, j as f64 / 200.0);
                let p = [
                    polygon[0][0]
                        + a * (polygon[1][0] - polygon[0][0])
                        + b * (polygon[2][0] - polygon[0][0]),
                    polygon[0][1]
                        + a * (polygon[1][1] - polygon[0][1])
                        + b * (polygon[2][1] - polygon[0][1]),
                ];
                let cell = (p[1] / PITCH) as usize * width + (p[0] / PITCH) as usize;
                assert!(shadow[cell], "{p:?}");
            }
        }
        // A segment is stamped too.
        let mut line = vec![false; width * rows];
        stamp(
            &[[1.0, 1.0], [8.0, 8.0]],
            [0.0, 0.0],
            width,
            rows,
            0.2,
            &mut line,
        );
        assert!(line[(4.0 / PITCH) as usize * width + (4.0 / PITCH) as usize]);
    }

    /// The field of a union of marked sets is the least of their fields,
    /// bit for bit, which lets shadows with one reach share a transform.
    #[test]
    fn the_distance_to_a_union_is_the_least_distance() {
        let (width, rows) = (47, 31);
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut marks = |count: usize| {
            let mut marked = vec![false; width * rows];
            for _ in 0..count {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                marked[(seed % (width * rows) as u64) as usize] = true;
            }
            marked
        };
        let sets = [marks(3), marks(9), marks(1), vec![false; width * rows]];
        let union: Vec<bool> = (0..width * rows)
            .map(|cell| sets.iter().any(|set| set[cell]))
            .collect();
        let fields: Vec<_> = sets.iter().map(|set| distance(set, width, rows)).collect();
        for (cell, value) in distance(&union, width, rows).into_iter().enumerate() {
            let least = fields
                .iter()
                .map(|field| field[cell])
                .fold(f32::INFINITY, f32::min);
            assert_eq!(value.to_bits(), least.to_bits(), "cell {cell}");
        }
    }

    /// A segment's distance to a shadow polygon is never more than any
    /// distance between their points, and within a hair of the least.
    #[test]
    fn a_segment_keeps_its_distance_from_a_shadow() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = |low: f64, high: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            low + (high - low) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        let lerp =
            |a: [f64; 2], b: [f64; 2], t: f64| [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
        for case in 0..400 {
            let mut point = || [random(-5.0, 5.0), random(-5.0, 5.0)];
            let (a, b) = (point(), point());
            // A triangle, a segment or a point, as clipped triangles project.
            let polygon: Vec<[f64; 2]> = (0..[3, 2, 1][case % 3]).map(|_| point()).collect();
            let got = segment_polygon_distance(a, b, &polygon);
            let n = polygon.len();
            let mut least = f64::INFINITY;
            for i in 0..=200 {
                let p = lerp(a, b, i as f64 / 200.0);
                for k in 0..n {
                    let (q0, q1) = (polygon[k], polygon[(k + 1) % n]);
                    for j in 0..=200 {
                        let q = lerp(q0, q1, j as f64 / 200.0);
                        least = least.min(norm(p[0] - q[0], p[1] - q[1]));
                    }
                }
                if n >= 3 && within(&polygon, p, 0.0) {
                    least = 0.0;
                }
            }
            assert!(got <= least + 1e-12, "case {case}: {got} over {least}");
            assert!(got >= least - 0.1, "case {case}: {got} under {least}");
        }
    }

    #[test]
    fn distances_never_exceed_the_true_distance() {
        let (width, rows) = (30, 20);
        let mut marked = vec![false; width * rows];
        marked[5 * width + 7] = true;
        marked[15 * width + 22] = true;
        let field = distance(&marked, width, rows);
        for j in 0..rows {
            for i in 0..width {
                let exact = [(7.0f64, 5.0f64), (22.0, 15.0)]
                    .into_iter()
                    .map(|(x, y)| norm(i as f64 - x, j as f64 - y))
                    .fold(f64::INFINITY, f64::min);
                let got = f64::from(field[j * width + i]);
                assert!(
                    got <= exact + 1e-9 && got >= exact - 1e-3,
                    "{i},{j}: {got} {exact}"
                );
            }
        }
    }
}
