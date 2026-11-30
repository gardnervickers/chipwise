//! Independent sampled sweep replay. Only the evaluated guide coordinates cross
//! the boundary from the planner. Residual searches use the cutter solid and
//! true surface normals, with no distance-field or level-set code.

use crate::{CaseId, Sample, Tool, cases::Case, levels::Guide};
use chipwise_cutter::{CutterShape, Profile};
use chipwise_geom::{Aabb3, Bvh, Unit3, Vec3};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::collections::HashMap;

mod mold;
pub use mold::{CoverageCell, CoverageClass};

const POSE_STEP: f64 = 0.025;
const MAX_HEIGHT: f64 = 0.25;
const ROOT_TOLERANCE: f64 = 0.000001;
const HEATMAP_BUDGET: usize = 2_000;

pub struct Evaluation {
    pub metrics: Value,
    pub heatmap: Vec<(Vec3, Option<f64>)>,
    pub coverage: Vec<CoverageCell>,
}

#[derive(Clone, Copy)]
struct Node {
    bounds: Aabb3,
    start: u32,
    end: u32,
    children: Option<[usize; 2]>,
}

/// The tree holds balls by sphere center, bull cutters by the center of their
/// corner-center disk, and region boundary segments by their endpoint box.
struct Tree<T> {
    items: Vec<T>,
    nodes: Vec<Node>,
}

impl<T> Tree<T> {
    fn new(mut items: Vec<T>, bounds: impl Fn(&T) -> Aabb3) -> Self {
        fn build<T>(
            items: &mut [T],
            start: usize,
            bounds: &impl Fn(&T) -> Aabb3,
            nodes: &mut Vec<Node>,
        ) -> usize {
            let bbox = items
                .iter()
                .fold(Aabb3::empty(), |bbox, item| bbox.union(&bounds(item)));
            let index = nodes.len();
            nodes.push(Node {
                bounds: bbox,
                start: start as u32,
                end: (start + items.len()) as u32,
                children: None,
            });
            if items.len() > 8 {
                let extents = bbox.max - bbox.min;
                let axis = extents.max_position();
                let middle = items.len() / 2;
                items.select_nth_unstable_by(middle, |a, b| {
                    let a = bounds(a);
                    let b = bounds(b);
                    (a.min[axis] + a.max[axis]).total_cmp(&(b.min[axis] + b.max[axis]))
                });
                let (left, right) = items.split_at_mut(middle);
                let left = build(left, start, bounds, nodes);
                let right = build(right, start + middle, bounds, nodes);
                nodes[index].children = Some([left, right]);
            }
            index
        }

        let mut nodes = Vec::new();
        if !items.is_empty() {
            build(&mut items, 0, &bounds, &mut nodes);
        }
        Self { items, nodes }
    }

    fn leaf(&self, node: &Node) -> &[T] {
        &self.items[node.start as usize..node.end as usize]
    }
}

fn box_vector(a: &Aabb3, b: &Aabb3) -> Vec3 {
    (a.min - b.max).max(b.min - a.max).max(Vec3::ZERO)
}

fn point_box(p: Vec3) -> Aabb3 {
    Aabb3 { min: p, max: p }
}

fn segment_box(a: Vec3, b: Vec3) -> Aabb3 {
    Aabb3 {
        min: a.min(b),
        max: a.max(b),
    }
}

#[derive(Clone, Copy)]
struct Pose {
    center: Vec3,
    axis: Vec3,
}

#[derive(Clone, Copy)]
struct BullFrame {
    x: Vec3,
    y: Vec3,
    z: Vec3,
}

impl BullFrame {
    fn new(axis: Vec3) -> Self {
        let x = Vec3::X.cross(axis).normalize();
        Self {
            x,
            y: axis.cross(x),
            z: axis,
        }
    }

    fn local(self, p: Vec3) -> Vec3 {
        Vec3::new(p.dot(self.x), p.dot(self.y), p.dot(self.z))
    }
}

struct Sweep {
    tree: Tree<Pose>,
    profile: Profile,
    corner: f64,
    core: f64,
    frame: Option<BullFrame>,
}

impl Sweep {
    fn new(poses: Vec<Pose>, tool: Tool) -> Result<Self, String> {
        let (shape, corner, core, frame) = match tool {
            Tool::Ball { radius } => (
                CutterShape::Ball {
                    diameter: 2.0 * radius,
                },
                radius,
                0.0,
                None,
            ),
            Tool::Bull { radius, corner, .. } => (
                CutterShape::Bull {
                    diameter: 2.0 * radius,
                    corner_radius: corner,
                },
                corner,
                radius - corner,
                Some(BullFrame::new(tool.axis())),
            ),
        };

        // Replay the cutting nose through its equator. The exposed upper flank,
        // shank and holder belong to contact/assembly clearance in WP-27.
        let profile = shape.profile(corner).map_err(|error| error.to_string())?;
        let poses = poses
            .into_iter()
            .map(|pose| match frame {
                Some(frame) => Pose {
                    center: frame.local(pose.center),
                    axis: Vec3::Z,
                },
                None => pose,
            })
            .collect();
        let tree = Tree::new(poses, |pose| point_box(pose.center));
        Ok(Self {
            tree,
            profile,
            corner,
            core,
            frame,
        })
    }

    fn bounds_distance(&self, node: &Node, ray: &Aabb3) -> f64 {
        let delta = box_vector(&node.bounds, ray);
        if self.core == 0.0 {
            return delta.length_squared();
        }
        // Distance to the AABB of disk centers swept by the common core disk
        // and a ball is a conservative lower bound for every cutter in the node.
        let radial = (delta.truncate().length() - self.core).max(0.0);
        radial * radial + delta.z * delta.z
    }

    fn residual(&self, p: Vec3, n: Vec3) -> Residual {
        if self.tree.nodes.is_empty() {
            return Residual::uncovered();
        }
        let (p, n) = match self.frame {
            Some(frame) => (frame.local(p), frame.local(n)),
            None => (p, n),
        };
        let mut result = Residual::uncovered();
        let support = if self.core > 0.0 {
            p.dot(n) + self.corner + self.core * n.truncate().length()
        } else {
            0.0
        };
        self.search(0, p, n, support, &mut result);
        result
    }

    fn search(&self, index: usize, p: Vec3, n: Vec3, support: f64, result: &mut Residual) {
        if result.inside {
            return;
        }
        let node = &self.tree.nodes[index];
        let ray = segment_box(p, p + n * result.height.unwrap_or(MAX_HEIGHT));
        if self.bounds_distance(node, &ray) > self.corner * self.corner + 1e-12 {
            return;
        }
        if self.core > 0.0 {
            // All bull axes are +Z in this frame. The cutting nose is bounded
            // by its equator and by the support plane of its disk-plus-ball.
            let least =
                n.max(Vec3::ZERO).dot(node.bounds.min) + n.min(Vec3::ZERO).dot(node.bounds.max);
            if least > support + result.height.unwrap_or(MAX_HEIGHT) + 1e-12
                || ray.min.z > node.bounds.max.z + 1e-12
                || ray.max.z < node.bounds.min.z - self.corner - 1e-12
            {
                return;
            }
        }
        if let Some([left, right]) = node.children {
            let point = point_box(p);
            let dl = self.bounds_distance(&self.tree.nodes[left], &point);
            let dr = self.bounds_distance(&self.tree.nodes[right], &point);
            let [first, second] = if dl <= dr {
                [left, right]
            } else {
                [right, left]
            };
            self.search(first, p, n, support, result);
            self.search(second, p, n, support, result);
            return;
        }
        for pose in self.tree.leaf(node) {
            let upper = result.height.unwrap_or(MAX_HEIGHT);
            let start = p - pose.center;
            let entry = if self.core == 0.0 {
                ball_entry(start, n, pose.axis, self.corner, upper)
            } else {
                self.bull_entry(start, n, upper)
            };
            if let Some(entry) = entry {
                result.height = Some(entry);
                if entry == 0.0 {
                    let axial = start.dot(pose.axis);
                    let radial = (start - pose.axis * axial).length();
                    // Tangency as well as numeric jitter is common on exactly
                    // flat faces. Reserve "inside" for micrometre penetration.
                    result.inside = self
                        .profile
                        .signed_distance(radial, axial + self.corner)
                        .is_ok_and(|d| d < -ROOT_TOLERANCE);
                    if result.inside {
                        return;
                    }
                }
            }
        }
    }

    fn bull_entry(&self, p: Vec3, n: Vec3, upper: f64) -> Option<f64> {
        let (mut lo, hi) = axial_interval(p.z, n.z, self.corner, upper)?;
        let gap = |t: f64| {
            let q = p + n * t;
            let radial = (q.truncate().length() - self.core).max(0.0);
            radial * radial + q.z * q.z - self.corner * self.corner
        };
        if gap(lo) <= 0.0 {
            return Some(lo);
        }

        let mut hi = hi;
        if gap(hi) > 0.0 {
            // The squared distance to the core disk is convex along a line.
            // If the end is outside, a short entry interval can still lie
            // before it. Locate the stationary point by its monotone derivative.
            let derivative = |t: f64| {
                let q = p + n * t;
                let radial = q.truncate().length();
                let factor = if radial > self.core {
                    1.0 - self.core / radial
                } else {
                    0.0
                };
                factor * (q.x * n.x + q.y * n.y) + q.z * n.z
            };
            if derivative(lo) >= 0.0 || derivative(hi) <= 0.0 {
                return None;
            }
            let mut left = lo;
            let mut right = hi;
            while right - left > ROOT_TOLERANCE {
                let mid = (left + right) * 0.5;
                if derivative(mid) > 0.0 {
                    right = mid;
                } else {
                    left = mid;
                }
            }
            hi = (left + right) * 0.5;
            if gap(hi) > 0.0 {
                return None;
            }
        }
        while hi - lo > ROOT_TOLERANCE {
            let mid = (lo + hi) * 0.5;
            if gap(mid) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(hi)
    }
}

#[derive(Clone, Copy)]
struct Residual {
    height: Option<f64>,
    inside: bool,
}

impl Residual {
    fn uncovered() -> Self {
        Self {
            height: None,
            inside: false,
        }
    }
}

fn axial_interval(z: f64, dz: f64, r: f64, upper: f64) -> Option<(f64, f64)> {
    if dz.abs() < 1e-14 {
        return (-r..=0.0).contains(&z).then_some((0.0, upper));
    }
    let t0 = (-r - z) / dz;
    let t1 = -z / dz;
    let lo = t0.min(t1).max(0.0);
    let hi = t0.max(t1).min(upper);
    (lo <= hi).then_some((lo, hi))
}

fn ball_entry(p: Vec3, n: Vec3, axis: Vec3, radius: f64, upper: f64) -> Option<f64> {
    let along = p.dot(n);
    let transverse_squared = (p.length_squared() - along * along).max(0.0);
    let disc = radius * radius - transverse_squared;
    if disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let (lo, hi) = axial_interval(p.dot(axis), n.dot(axis), radius, upper)?;
    let enter = lo.max(-along - root);
    let exit = hi.min(-along + root);
    (enter <= exit).then_some(enter)
}

fn nearest_boundary(tree: &Tree<[Vec3; 2]>, index: usize, p: Vec3, best: &mut f64) {
    let node = &tree.nodes[index];
    let point = point_box(p);
    if box_vector(&node.bounds, &point).length_squared() > *best {
        return;
    }
    if let Some([a, b]) = node.children {
        nearest_boundary(tree, a, p, best);
        nearest_boundary(tree, b, p, best);
    } else {
        for &[a, b] in tree.leaf(node) {
            let d = b - a;
            let t = ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
            *best = best.min((p - (a + t * d)).length_squared());
        }
    }
}

fn barycentric(p: Vec3, [a, b, c]: [Vec3; 3]) -> [f64; 3] {
    let ab = b - a;
    let ac = c - a;
    let cross = ab.cross(ac);
    let inverse = 1.0 / cross.length_squared();
    let v = (p - a).cross(ac).dot(cross) * inverse;
    let w = ab.cross(p - a).dot(cross) * inverse;
    [1.0 - v - w, v, w]
}

#[derive(Default)]
struct Placement {
    attempted: usize,
    missed: usize,
    max_projection_mm: f64,
}

fn sample_poses(case: &Case, guides: &[Guide], tool: Tool) -> (Vec<Pose>, Placement) {
    let is_mold = case.id == CaseId::Mold;
    let mesh = if is_mold {
        mold::oracle_mesh(case).0
    } else {
        &case.mesh
    };
    let bvh = Bvh::new(mesh);
    let normals: Vec<_> = (0..mesh.vertices().len() as u32)
        .map(|i| mesh.vertex_pseudo_normal(i).map(|n| n.get()))
        .collect();
    let planes = is_mold.then(|| mold::find_planes(mesh));
    let at = |p: Vec3| {
        let (surface, normal) = match (case.project(p), case.normal(p)) {
            (Some(surface), Some(normal)) => (surface, normal),
            _ => {
                let hit = bvh.closest_point(p, 0.05)?;
                let normal = if planes
                    .as_ref()
                    .is_some_and(|faces| faces.contains(&mesh.face_of()[hit.triangle as usize].0))
                {
                    // A flat contact face has an exact normal, including
                    // adjacent to a faceted curved face or a bridged seam.
                    hit.normal.get()
                } else {
                    let triangle = mesh.triangles()[hit.triangle as usize];
                    let weights = barycentric(hit.point, mesh.triangle(hit.triangle)?);
                    triangle
                        .into_iter()
                        .zip(weights)
                        .fold(Vec3::ZERO, |sum, (i, w)| {
                            sum + w * normals[i as usize].unwrap_or_else(|| hit.normal.get())
                        })
                        .try_normalize()
                        .unwrap_or_else(|| hit.normal.get())
                };
                (hit.point, normal)
            }
        };
        let pose = match tool {
            Tool::Ball { radius } => Pose {
                center: surface + radius * normal,
                axis: normal,
            },
            Tool::Bull { radius, corner, .. } => {
                let axis = tool.axis();
                let radial = (axis.dot(normal) * axis - normal)
                    .try_normalize()
                    .unwrap_or_else(|| BullFrame::new(axis).x);
                // Disk center, one corner radius above the programmed tip.
                Pose {
                    center: surface + corner * normal - (radius - corner) * radial,
                    axis,
                }
            }
        };
        Some((pose, surface.distance(p)))
    };
    let rows = guides
        .par_iter()
        .map(|guide| {
            let mut poses = Vec::new();
            let mut placement = Placement::default();
            let mut place = |p| {
                placement.attempted += 1;
                if let Some((pose, shift)) = at(p) {
                    placement.max_projection_mm = placement.max_projection_mm.max(shift);
                    poses.push(pose);
                } else {
                    placement.missed += 1;
                }
            };
            if let Some(&first) = guide.points.first() {
                place(first);
                let mut remaining = POSE_STEP;
                let closure = guide.closed && guide.points.last() != Some(&first);
                let edges = guide
                    .points
                    .windows(2)
                    .map(|w| [w[0], w[1]])
                    .chain(closure.then(|| [*guide.points.last().unwrap(), first]));
                for [a, b] in edges {
                    let length = a.distance(b);
                    while remaining < length {
                        place(a.lerp(b, remaining / length));
                        remaining += POSE_STEP;
                    }
                    remaining -= length;
                }
                if !guide.closed {
                    place(*guide.points.last().unwrap());
                }
            }
            (poses, placement)
        })
        .collect::<Vec<_>>();
    let mut poses = Vec::new();
    let mut placement = Placement::default();
    for (row, info) in rows {
        poses.extend(row);
        placement.attempted += info.attempted;
        placement.missed += info.missed;
        placement.max_projection_mm = placement.max_projection_mm.max(info.max_projection_mm);
    }
    (poses, placement)
}

pub fn evaluate(case: &Case, guides: &[Guide], spacing: f64) -> Result<Evaluation, String> {
    let tool = case.id.tool();
    let (poses, placement) = sample_poses(case, guides, tool);
    let mut result = replay(case, poses, tool, spacing, false)?;
    result.metrics["contact_projection"] = json!({
        "pose_attempts": placement.attempted,
        "missed_poses": placement.missed,
        "max_shift_mm": placement.max_projection_mm,
    });
    Ok(result)
}

fn xy_key(p: Vec3, width: f64) -> [i32; 2] {
    [(p.x / width).floor() as i32, (p.y / width).floor() as i32]
}

fn sphere_raster_samples(case: &Case, step: f64) -> Vec<Sample> {
    let count = (48.0 / step).ceil() as usize;
    let along = count.div_ceil(2);
    let dx = 48.0 / count as f64;
    let dy = 48.0 / along as f64;
    let mut samples = Vec::new();
    for i in 0..count {
        let x = -24.0 + (i as f64 + 0.5) * dx;
        for j in 0..along {
            let y = -24.0 + (j as f64 + 0.5) * dy;
            let Some(p) = case.vertical_sample(x, y) else {
                continue;
            };
            let n = case
                .normal(p)
                .expect("sphere sample has an analytic normal");
            samples.push(Sample {
                p,
                n,
                area: dx * dy / n.z,
                boundary_mm: 30.0 * (0.6_f64.acos() - n.z.acos()).max(0.0),
                key: [i as i32, j as i32],
            });
        }
    }
    samples
}

#[derive(Default)]
struct Distribution {
    items: Vec<(f64, f64)>,
    area: f64,
    no_entry_area: f64,
    inside_area: f64,
    passing_area: f64,
    over_budget_area: f64,
    relative_error_lower_bound: f64,
    sampled_count: usize,
}

impl Distribution {
    fn push(&mut self, residual: Residual, area: f64, target: f64) {
        let height = residual.height.unwrap_or(f64::INFINITY);
        self.area += area;
        self.items.push((height, area));
        self.sampled_count += 1;
        if residual.inside {
            self.inside_area += area;
        }
        if height.is_infinite() {
            self.no_entry_area += area;
        }
        if (0.8 * target..=1.2 * target).contains(&height) {
            self.passing_area += area;
        }
        if height > 1.2 * target {
            self.over_budget_area += area;
        }
        self.relative_error_lower_bound += area * (height.min(MAX_HEIGHT) / target - 1.0).abs();
    }

    fn as_json(mut self) -> Value {
        self.items.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let targets = [0.05, 0.50, 0.95].map(|p| self.area * p);
        let mut seen = 0.0;
        let mut quantiles = [None; 3];
        let mut index = 0;
        let mut max_measured: Option<f64> = None;
        for (height, area) in self.items {
            seen += area;
            let height = height.is_finite().then_some(height);
            while index < targets.len() && seen >= targets[index] {
                quantiles[index] = height;
                index += 1;
            }
            if height.is_some() {
                max_measured = height;
            }
        }
        json!({
            "sample_count": self.sampled_count,
            "area_mm2": self.area,
            "p5_mm": quantiles[0],
            "p50_mm": quantiles[1],
            "p95_mm": quantiles[2],
            "max_mm": (self.no_entry_area == 0.0).then_some(max_measured).flatten(),
            "max_measured_mm": max_measured,
            "no_entry_area_mm2": self.no_entry_area,
            "inside_tool_at_surface_mm2": self.inside_area,
            "over_budget_area_mm2": self.over_budget_area,
            "mean_abs_relative_error": (self.no_entry_area == 0.0 && self.area > 0.0)
                .then_some(self.relative_error_lower_bound / self.area),
            "mean_abs_relative_error_lower_bound": (self.area > 0.0)
                .then_some(self.relative_error_lower_bound / self.area),
            "area_fraction_within_20_percent": (self.area > 0.0)
                .then_some(self.passing_area / self.area),
        })
    }
}

#[derive(Clone, Copy)]
struct ScanSample {
    height: f64,
    area: f64,
    index: usize,
}

struct Ridge {
    height: f64,
    area: f64,
    refine_at: Option<usize>,
}

/// Locate sampled residual valleys with a two-sample exclusion radius. The
/// support of a ridge is the strip from one valley to the next, with half
/// weight at each shared endpoint. The threshold only rejects high local
/// minima, which do not show evidence of a cutter pass.
fn scan_ridges(samples: &[ScanSample], target: f64, output: &mut Vec<Ridge>) {
    let mut previous = None;
    for (i, window) in samples.windows(5).enumerate() {
        let height = window[2].height;
        if height > 0.35 * target
            || window[..2].iter().any(|sample| sample.height <= height)
            || window[3..].iter().any(|sample| sample.height < height)
        {
            continue;
        }
        let valley = i + 2;
        if let Some(start) = previous {
            let span = &samples[start..=valley];
            let mut area = 0.0;
            let mut peak = 0;
            for (i, sample) in span.iter().enumerate() {
                area += if i == 0 || i + 1 == span.len() {
                    0.5 * sample.area
                } else {
                    sample.area
                };
                if sample.height > span[peak].height {
                    peak = i;
                }
            }
            let height = span[peak].height;
            output.push(Ridge {
                height,
                area,
                refine_at: (height.is_finite() && peak > 0 && peak + 1 < span.len())
                    .then_some(span[peak].index),
            });
        }
        previous = Some(valley);
    }
}

fn strip_ridges(
    case: &Case,
    samples: &[Sample],
    residuals: &[Residual],
    sweep: &Sweep,
    spacing: f64,
    target: f64,
    baseline: bool,
) -> Value {
    let is_sphere = matches!(case.id, CaseId::Sphere | CaseId::SphereApex);
    if !(matches!(
        case.id,
        CaseId::Ramp | CaseId::RampTilted | CaseId::Lobe | CaseId::RampPoint | CaseId::LobePoint
    ) || (is_sphere && !baseline))
    {
        return Value::Null;
    }
    let Some(last) = samples.last() else {
        return Value::Null;
    };
    let columns = (last.key[1] + 1) as usize;
    let strips = (0..columns)
        .into_par_iter()
        .map(|column| {
            let mut scan = Vec::with_capacity(samples.len() / columns);
            let mut ridges = Vec::new();
            for i in (column..samples.len()).step_by(columns) {
                let sample = samples[i];
                if sample.boundary_mm <= spacing {
                    scan_ridges(&scan, target, &mut ridges);
                    scan.clear();
                } else {
                    scan.push(ScanSample {
                        height: residuals[i].height.unwrap_or(f64::INFINITY),
                        area: sample.area,
                        index: i,
                    });
                }
            }
            scan_ridges(&scan, target, &mut ridges);
            // The residual at a cusp is continuous but usually not smooth:
            // it switches between support from the two passes. Probe both
            // adjacent midpoints instead of fitting a parabola to the apex.
            for ridge in &mut ridges {
                if let Some(i) = ridge.refine_at {
                    for neighbor in [i - columns, i + columns] {
                        let p = samples[i].p.midpoint(samples[neighbor].p);
                        if let Some(p) = case.project(p)
                            && let Some(n) = case.normal(p)
                        {
                            let probe = sweep.residual(p, n).height.unwrap_or(f64::INFINITY);
                            ridge.height = ridge.height.max(probe);
                        }
                    }
                }
            }
            ridges
        })
        .collect::<Vec<_>>();
    let mut stats = Distribution::default();
    for Ridge { height, area, .. } in strips.into_iter().flatten() {
        stats.push(
            Residual {
                height: height.is_finite().then_some(height),
                inside: false,
            },
            area,
            target,
        );
    }
    let eligible_area: f64 = samples
        .iter()
        .filter(|sample| sample.boundary_mm > spacing)
        .map(|sample| sample.area)
        .sum();
    let bracketed = stats.area;
    let passing = stats.passing_area;
    let mut result = stats.as_json();
    result["eligible_interior_mm2"] = json!(eligible_area);
    result["unbracketed_interior_mm2"] = json!((eligible_area - bracketed).max(0.0));
    result["fraction_interior_bracketed"] =
        json!((eligible_area > 0.0).then_some(bracketed / eligible_area));
    result["fraction_interior_within_20_percent"] =
        json!((eligible_area > 0.0).then_some(passing / eligible_area));
    result
}

fn largest_patch(mut patches: Vec<([i32; 2], f64)>, periodic: Option<i32>) -> f64 {
    patches.sort_unstable_by_key(|(key, _)| *key);
    let mut cells = Vec::<([i32; 2], f64)>::new();
    for (key, area) in patches {
        if let Some(last) = cells.last_mut()
            && last.0 == key
        {
            last.1 += area;
        } else {
            cells.push((key, area));
        }
    }
    let index: HashMap<_, _> = cells
        .iter()
        .enumerate()
        .map(|(i, (key, _))| (*key, i))
        .collect();
    let mut touched = vec![false; cells.len()];
    let mut frontier = Vec::new();
    let mut largest: f64 = 0.0;
    for seed in 0..cells.len() {
        if touched[seed] {
            continue;
        }
        touched[seed] = true;
        frontier.push(seed);
        let mut area = 0.0;
        while let Some(id) = frontier.pop() {
            let ([i, j], weight) = cells[id];
            area += weight;
            for di in -1..=1 {
                for dj in -1..=1 {
                    let column = periodic.map_or(j + dj, |count| (j + dj).rem_euclid(count));
                    if let Some(&neighbor) = index.get(&[i + di, column])
                        && !touched[neighbor]
                    {
                        touched[neighbor] = true;
                        frontier.push(neighbor);
                    }
                }
            }
        }
        largest = largest.max(area);
    }
    largest
}

fn replay(
    case: &Case,
    poses: Vec<Pose>,
    tool: Tool,
    spacing: f64,
    baseline: bool,
) -> Result<Evaluation, String> {
    let count = poses.len();
    let sweep = Sweep::new(poses, tool)?;
    let step = spacing / 11.0;
    let is_mold = case.id == CaseId::Mold;
    let is_sphere = matches!(case.id, CaseId::Sphere | CaseId::SphereApex);
    let mold_radius = if let Tool::Ball { radius } = tool {
        radius
    } else {
        0.0
    };
    let mold_oracle = is_mold.then(|| mold::oracle(case, step, spacing, mold_radius));
    let analytic;
    let samples = if let Some(oracle) = &mold_oracle {
        oracle.samples.as_slice()
    } else {
        analytic = if baseline && is_sphere {
            sphere_raster_samples(case, step)
        } else {
            case.samples(step)
        };
        analytic.as_slice()
    };
    let mut coverage = mold_oracle.as_ref().map(|_| mold::Coverage::default());
    // A deterministic indexed parallel evaluation, then fixed-order reductions.
    let residuals: Vec<_> = samples
        .par_iter()
        .map(|s| sweep.residual(s.p, s.n))
        .collect();
    let target = case.id.cusp();
    let ridges = strip_ridges(case, samples, &residuals, &sweep, spacing, target, baseline);
    let mut boundary = Distribution::default();
    let mut interior = Distribution::default();
    let mut uncovered = Vec::new();
    let mut over_budget = Vec::new();
    let mut tiles = std::collections::BTreeMap::<[i32; 2], (Residual, f64)>::new();
    let mut heatmap = Vec::with_capacity(HEATMAP_BUDGET);
    let area_step = samples.iter().map(|sample| sample.area).sum::<f64>() / HEATMAP_BUDGET as f64;
    let mut seen_area = 0.0;
    let mut next_marker = area_step * 0.5;
    let mut max_column = 0;
    for (i, (&sample, residual)) in samples.iter().zip(residuals).enumerate() {
        if let (Some(coverage), Some(oracle)) = (&mut coverage, &mold_oracle) {
            coverage.push(sample, oracle.fits[i], residual, target, spacing);
        }
        max_column = max_column.max(sample.key[1]);
        seen_area += sample.area;
        if seen_area >= next_marker && heatmap.len() < HEATMAP_BUDGET {
            heatmap.push((sample.p, residual.height));
            next_marker += area_step;
        }
        if sample.boundary_mm <= spacing {
            boundary.push(residual, sample.area, target);
            continue;
        }
        interior.push(residual, sample.area, target);
        if residual.height.is_none() {
            uncovered.push((sample.key, sample.area));
        }
        if residual.height.is_none_or(|height| height > 1.2 * target) {
            over_budget.push((sample.key, sample.area));
        }
        let tile = if is_mold || baseline {
            xy_key(sample.p, spacing)
        } else {
            sample.key.map(|k| k.div_euclid(11))
        };
        let (peak, area) = tiles.entry(tile).or_insert((residual, 0.0));
        if residual.height.unwrap_or(f64::INFINITY) > peak.height.unwrap_or(f64::INFINITY) {
            *peak = residual;
        }
        *area += sample.area;
    }
    let mut peaks = Distribution::default();
    for (_, (mut residual, area)) in tiles {
        // This diagnostic measures the maximum residual in each tile. It
        // does not interpret the tool-inside flag at the maximum as tile-wide.
        residual.inside = false;
        peaks.push(residual, area, target);
    }
    let periodic = (matches!(case.id, CaseId::Lobe | CaseId::LobePoint)
        || (is_sphere && !baseline))
        .then_some(max_column + 1);
    let mut metrics = json!({
        "target_cusp_mm": target,
        "surface_sample_step_mm": step,
        "pose_step_mm": POSE_STEP,
        "pose_count": count,
        "boundary_band_mm": spacing,
        "height_search_limit_mm": MAX_HEIGHT,
        "interior": interior.as_json(),
        "boundary": boundary.as_json(),
        "spacing_scale_peak": peaks.as_json(),
        "scanline_ridge": ridges,
        "largest_uncovered_patch_mm2": largest_patch(uncovered, periodic),
        "largest_over_budget_patch_mm2": largest_patch(over_budget, periodic),
    });
    let (fit, coverage) = coverage.map_or_else(
        || (Value::Null, Vec::new()),
        |c| c.finish(mold_radius, target),
    );
    if !fit.is_null() {
        metrics["fit"] = fit;
    }
    Ok(Evaluation {
        metrics,
        heatmap,
        coverage,
    })
}

/// Exact maximizer of z + sqrt(r² − |XY − q|²) on a triangulated,
/// upward-facing surface. Check the stationary point of the facet and the
/// stationary point or endpoints on each edge. This locates a ball dropped
/// along Z at each fixed raster XY.
struct DropTriangle {
    vertices: [Vec3; 3],
    normal: Vec3,
}

fn drop_edge(a: Vec3, b: Vec3, q: Vec3, radius_squared: f64) -> f64 {
    let d = b - a;
    let xy = d.truncate();
    let length = xy.length();
    let delta = q.truncate() - a.truncate();
    if length <= 1e-13 {
        let disc = radius_squared - delta.length_squared();
        return if disc < 0.0 {
            f64::NEG_INFINITY
        } else {
            a.z.max(b.z) + disc.sqrt()
        };
    }
    let line = xy / length;
    let projected = line.dot(delta);
    let cross = (delta - line * projected).length_squared();
    let remaining = radius_squared - cross;
    if remaining < 0.0 {
        return f64::NEG_INFINITY;
    }
    let reach = remaining.sqrt();
    let lo = (projected - reach).max(0.0);
    let hi = (projected + reach).min(length);
    if lo > hi {
        return f64::NEG_INFINITY;
    }
    let slope = d.z / length;
    let s = (projected + slope * reach / 1.0_f64.hypot(slope)).clamp(lo, hi);
    a.z + slope * s + (remaining - (s - projected).powi(2)).max(0.0).sqrt()
}

fn drop_bound(node: &Node, q: Vec3, radius_squared: f64) -> f64 {
    let off = (node.bounds.min - q)
        .max(q - node.bounds.max)
        .max(Vec3::ZERO);
    let rest = radius_squared - off.truncate().length_squared();
    if rest < 0.0 {
        f64::NEG_INFINITY
    } else {
        node.bounds.max.z + rest.sqrt()
    }
}

fn drop_mesh(tree: &Tree<DropTriangle>, index: usize, q: Vec3, radius: f64, best: &mut f64) {
    let node = &tree.nodes[index];
    let radius_squared = radius * radius;
    if drop_bound(node, q, radius_squared) <= *best {
        return;
    }
    if let Some([a, b]) = node.children {
        let first = drop_bound(&tree.nodes[a], q, radius_squared);
        let second = drop_bound(&tree.nodes[b], q, radius_squared);
        let [first, second] = if first > second { [a, b] } else { [b, a] };
        drop_mesh(tree, first, q, radius, best);
        drop_mesh(tree, second, q, radius, best);
        return;
    }
    for triangle in tree.leaf(node) {
        let [a, b, c] = triangle.vertices;
        let n = triangle.normal;
        let plane_point = q - n * radius;
        let z = a.z - n.truncate().dot(plane_point.truncate() - a.truncate()) / n.z;
        let plane_point = Vec3::new(plane_point.x, plane_point.y, z);
        let flat = z + radius * n.z;
        if flat > *best
            && barycentric(plane_point, triangle.vertices)
                .iter()
                .all(|w| *w >= -1e-10)
        {
            *best = flat;
        }
        for [a, b] in [[a, b], [b, c], [c, a]] {
            *best = best.max(drop_edge(a, b, q, radius_squared));
        }
    }
}

fn ramp_drop(case: &Case, x: f64, y: f64, radius: f64) -> Option<f64> {
    let here = case.vertical_sample(x, y)?;
    // At R=3, the two R=8 fillets keep x -> x + R*n.x strictly increasing.
    // The root is within radius of this raster line, clipped to the ramp.
    let mut lo = (x - radius).max(case.mesh.bounds().min.x);
    let mut hi = (x + radius).min(case.mesh.bounds().max.x);
    for _ in 0..18 {
        let mid = (lo + hi) * 0.5;
        let p = case.vertical_sample(mid, y).unwrap_or(here);
        if p.x + radius * case.normal(p)?.x < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let p = case.vertical_sample((lo + hi) * 0.5, y).unwrap_or(here);
    Some(p.z + radius * case.normal(p)?.z)
}

pub fn parallel(case: &Case, spacing: f64) -> Result<Evaluation, String> {
    let Tool::Ball { radius } = case.id.tool() else {
        return Err("parallel baseline is defined for a ball tool".into());
    };
    let target = case.id.cusp();
    let stepover = 2.0 * (target * (2.0 * radius - target)).sqrt();
    let mesh = if case.id == CaseId::Mold {
        mold::oracle_mesh(case).0
    } else {
        &case.mesh
    };
    let mut bbox = mesh.bounds();
    let sphere_offset_extent = 24.0 * (30.0 + radius) / 30.0;
    if matches!(case.id, CaseId::Sphere | CaseId::SphereApex) {
        // The outer cap normal has a horizontal component of 0.8.
        // Include the projection of the ball centers that can contact the
        // entire cap, including the offset from the nominal cap rim.
        bbox.min.x = -sphere_offset_extent;
        bbox.min.y = -sphere_offset_extent;
        bbox.max.x = sphere_offset_extent;
        bbox.max.y = sphere_offset_extent;
    }
    let rows = ((bbox.max.x - bbox.min.x) / stepover).ceil() as usize;
    let length = ((bbox.max.y - bbox.min.y) / POSE_STEP).ceil() as usize;
    let bvh = Bvh::new(mesh);
    let down = Unit3::new(Vec3::NEG_Z).unwrap();
    let triangles = if case.id == CaseId::Mold {
        (0..mesh.triangles().len() as u32)
            .filter_map(|i| {
                Some(DropTriangle {
                    vertices: mesh.triangle(i)?,
                    normal: mesh.triangle_normal(i)?.get(),
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let drop_tree = Tree::new(triangles, |t| Aabb3::from_points(t.vertices));
    let poses = (0..rows)
        .into_par_iter()
        .map(|i| {
            let x = bbox.min.x + (i as f64 + 0.5) * stepover;
            // The ramp is extruded parallel to the raster direction.
            let ramp_z = (case.id == CaseId::Ramp)
                .then(|| ramp_drop(case, x, 0.0, radius))
                .flatten();
            (0..=length)
                .filter_map(|j| {
                    let y = (bbox.min.y + j as f64 * POSE_STEP).min(bbox.max.y);
                    let z = match case.id {
                        CaseId::Sphere | CaseId::SphereApex => {
                            if x.hypot(y) > sphere_offset_extent {
                                return None;
                            }
                            -18.0 + ((30.0 + radius).powi(2) - x * x - y * y).sqrt()
                        }
                        CaseId::Ramp => ramp_z?,
                        CaseId::Mold => {
                            let origin = Vec3::new(x, y, bbox.max.z + 1.0);
                            let hit = bvh.ray_cast(origin, down, bbox.max.z - bbox.min.z + 2.0)?;
                            let mut z = hit.point.z + radius;
                            drop_mesh(&drop_tree, 0, origin, radius, &mut z);
                            z
                        }
                        _ => return None,
                    };
                    Some(Pose {
                        center: Vec3::new(x, y, z),
                        axis: Vec3::Z,
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if poses.is_empty() {
        return Err("parallel baseline has no valid raster poses".into());
    }
    let mut result = replay(case, poses, Tool::Ball { radius }, spacing, true)?;
    result.metrics["parallel_xy_stepover_mm"] = json!(stepover);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanline_crest_weights_each_valley_bracket() {
        let samples: Vec<_> = [
            0.006, 0.004, 0.0, 0.003, 0.010, 0.004, 0.0, 0.003, 0.007, 0.014, 0.004, 0.0, 0.003,
            0.006,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, height)| ScanSample {
            height,
            area: 1.0,
            index,
        })
        .collect();
        let mut ridges = Vec::new();
        scan_ridges(&samples, 0.01, &mut ridges);
        assert_eq!(ridges.len(), 2);
        assert_eq!(
            (ridges[0].height, ridges[0].area, ridges[0].refine_at),
            (0.010, 4.0, Some(4))
        );
        assert_eq!(
            (ridges[1].height, ridges[1].area, ridges[1].refine_at),
            (0.014, 5.0, Some(9))
        );
    }

    #[test]
    fn plane_ball_matches_closed_form_at_midgap() {
        let radius: f64 = 3.0;
        let stepover: f64 = 0.48;
        let poses = [0.0, stepover]
            .into_iter()
            .flat_map(|x| {
                (-40..=40).map(move |j| Pose {
                    center: Vec3::new(x, j as f64 * POSE_STEP, radius),
                    axis: Vec3::Z,
                })
            })
            .collect();
        let sweep = Sweep::new(poses, Tool::Ball { radius }).unwrap();
        let expected = radius - (radius * radius - (stepover / 2.0).powi(2)).sqrt();
        let actual = sweep.residual(Vec3::new(stepover / 2.0, 0.0, 0.0), Vec3::Z);
        assert!((actual.height.unwrap() - expected).abs() < 1e-12);
        assert!(!actual.inside);
        let profile = CutterShape::Ball {
            diameter: 2.0 * radius,
        }
        .profile(radius)
        .unwrap();
        assert!(
            profile
                .signed_distance(stepover / 2.0, expected)
                .unwrap()
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn tilted_bull_torus_root_matches_profile() {
        let tool = Tool::Bull {
            radius: 5.0,
            corner: 1.0,
            tilt_rad: 20_f64.to_radians(),
        };
        let axis = tool.axis();
        let radial = (axis.dot(Vec3::Z) * axis - Vec3::Z).normalize();
        let sweep = Sweep::new(
            vec![Pose {
                center: Vec3::Z - 4.0 * radial,
                axis,
            }],
            tool,
        )
        .unwrap();
        let near = Vec3::new(0.02, 0.08, 0.0);
        let height = sweep.residual(near, Vec3::Z).height.unwrap();
        let frame = sweep.frame.unwrap();
        let hit = frame.local(near + height * Vec3::Z) - sweep.tree.items[0].center;
        let distance = sweep
            .profile
            .signed_distance(hit.x.hypot(hit.y), hit.z + 1.0)
            .unwrap();
        assert!((-ROOT_TOLERANCE..=0.0).contains(&distance), "{distance}");
    }

    #[test]
    fn triangle_drop_matches_inclined_plane() {
        let slope = 0.6;
        let normal = Vec3::new(-slope, 0.0, 1.0).normalize();
        let t = DropTriangle {
            vertices: [
                Vec3::new(-8.0, -8.0, -8.0 * slope),
                Vec3::new(8.0, -8.0, 8.0 * slope),
                Vec3::new(0.0, 8.0, 0.0),
            ],
            normal,
        };
        let tree = Tree::new(vec![t], |t| Aabb3::from_points(t.vertices));
        let mut z = f64::NEG_INFINITY;
        drop_mesh(&tree, 0, Vec3::Z * 10.0, 3.0, &mut z);
        assert!((z - 3.0 / normal.z).abs() < 1e-12);
    }
}
