//! Automatic 3+2 angles: the fewest locked orientations that reach the
//! stock a roughing operation has to remove.
//!
//! The stock outside the part is sampled as voxels. From each candidate
//! orientation a voxel is reachable when a flat tool coming down the tool
//! axis can put its tip there without its end touching the part: the
//! part's height above the voxel, taken over a disc of the tool's radius,
//! is below it. Angles are taken greedily, each the one that reaches the
//! most voxels the angles before it did not, until what is left is a small
//! part of the stock. The chosen angles are cut in ascending rotation.
//!
//! The model is a first estimate. Wavefront plans each visit against the
//! real stock, and what no visit reaches is reported as stock left.

use chipwise_geom::Unit3;
use chipwise_kinematics::{Joints, MachineModel, Setup};
use chipwise_ops_rotary::indexed::{self, Orientation};

/// Candidate angles about the rotary axis, in degrees apart.
const STEP_DEG: f64 = 15.0;
/// The most angles chosen.
const MAX_ANGLES: usize = 6;
/// Stop when the next angle would reach less than this share of the
/// stock to remove.
const MIN_GAIN: f64 = 0.01;
/// Voxels across the stock's longest side.
const RESOLUTION: f64 = 72.0;

/// The part and stock, in the part frame.
pub(crate) struct Scene<'a> {
    pub positions: &'a [[f64; 3]],
    pub triangles: &'a [[u32; 3]],
    /// Whether a part-frame point lies in the stock.
    pub stock: &'a dyn Fn([f64; 3]) -> bool,
    pub stock_min: [f64; 3],
    pub stock_max: [f64; 3],
    pub tool_radius: f64,
}

/// One candidate orientation and the tool axis it gives.
pub(crate) struct Candidate {
    pub orientation: Orientation,
    pub axis: [f64; 3],
    pub joints: Joints,
}

/// Orientations about the machine's first rotary axis, every
/// [`STEP_DEG`], that the machine reaches and Wavefront can plan.
pub(crate) fn candidates(
    machine: &MachineModel,
    mount: &Setup,
    plannable: impl Fn([f64; 3]) -> bool,
) -> Vec<Candidate> {
    let Some(rotary) = machine.rotaries().first() else {
        return Vec::new();
    };
    let letter = rotary.name.index();
    let steps = (360.0 / STEP_DEG).round() as usize;
    let mut found: Vec<Candidate> = Vec::new();
    for step in 0..steps {
        let angle = step as f64 * STEP_DEG;
        let orientation = match letter {
            3 => Orientation::Rotary {
                a: Some(angle),
                b: None,
                c: None,
            },
            4 => Orientation::Rotary {
                a: None,
                b: Some(angle),
                c: None,
            },
            _ => Orientation::Rotary {
                a: None,
                b: None,
                c: Some(angle),
            },
        };
        let Ok(index) = indexed::resolve(machine, mount, Some(orientation), [0.0; 6]) else {
            continue;
        };
        let axis = unit(index.axis);
        if !plannable(axis) || found.iter().any(|seen| dot(seen.axis, axis) > 1.0 - 1e-9) {
            continue;
        }
        found.push(Candidate {
            orientation,
            axis,
            joints: index.joints,
        });
    }
    found
}

fn unit(axis: Unit3) -> [f64; 3] {
    axis.get().to_array()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The stock to remove, as voxel centres outside the part.
struct Voxels {
    centres: Vec<[f64; 3]>,
}

impl Voxels {
    fn new(scene: &Scene) -> Self {
        let size = (0..3)
            .map(|i| scene.stock_max[i] - scene.stock_min[i])
            .fold(0.0, f64::max);
        let pitch = (size / RESOLUTION).max(0.25);
        let count: [usize; 3] = std::array::from_fn(|i| {
            (((scene.stock_max[i] - scene.stock_min[i]) / pitch).ceil() as usize).max(1)
        });
        // Each column along Z crosses the part's surface where the part
        // begins and ends: a voxel is in the part when an odd number of
        // crossings lie above it.
        let crossings = column_crossings(scene, pitch, count);
        let mut centres = Vec::new();
        for ix in 0..count[0] {
            for iy in 0..count[1] {
                let column = &crossings[ix * count[1] + iy];
                for iz in 0..count[2] {
                    let p = [
                        scene.stock_min[0] + (ix as f64 + 0.5) * pitch,
                        scene.stock_min[1] + (iy as f64 + 0.5) * pitch,
                        scene.stock_min[2] + (iz as f64 + 0.5) * pitch,
                    ];
                    let above = column.iter().filter(|&&z| z > p[2]).count();
                    if above % 2 == 0 && (scene.stock)(p) {
                        centres.push(p);
                    }
                }
            }
        }
        Self { centres }
    }
}

/// For each XY column centre, the heights where it crosses the part.
fn column_crossings(scene: &Scene, pitch: f64, count: [usize; 3]) -> Vec<Vec<f64>> {
    let mut columns = vec![Vec::new(); count[0] * count[1]];
    for triangle in scene.triangles {
        let [a, b, c] = triangle.map(|i| scene.positions[i as usize]);
        let lo = |i: usize| a[i].min(b[i]).min(c[i]);
        let hi = |i: usize| a[i].max(b[i]).max(c[i]);
        let first =
            |i: usize| (((lo(i) - scene.stock_min[i]) / pitch - 0.5).ceil().max(0.0)) as usize;
        let last = |i: usize| {
            let top = ((hi(i) - scene.stock_min[i]) / pitch - 0.5).floor();
            if top < 0.0 {
                None
            } else {
                Some((top as usize).min(count[i] - 1))
            }
        };
        let (Some(x1), Some(y1)) = (last(0), last(1)) else {
            continue;
        };
        for ix in first(0)..=x1 {
            for iy in first(1)..=y1 {
                let x = scene.stock_min[0] + (ix as f64 + 0.5) * pitch;
                let y = scene.stock_min[1] + (iy as f64 + 0.5) * pitch;
                if let Some(z) = crossing(a, b, c, x, y) {
                    columns[ix * count[1] + iy].push(z);
                }
            }
        }
    }
    columns
}

/// Where the vertical line through (x, y) meets the triangle, counting a
/// point on a shared edge once (half-open edge rule).
fn crossing(a: [f64; 3], b: [f64; 3], c: [f64; 3], x: f64, y: f64) -> Option<f64> {
    let edge = |p: [f64; 3], q: [f64; 3]| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0]);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-12 {
        return None;
    }
    let (w0, w1, w2) = (edge(b, c) / area, edge(c, a) / area, edge(a, b) / area);
    let inside = |w: f64| w > 0.0 || w == 0.0 && area > 0.0;
    (inside(w0) && inside(w1) && inside(w2)).then(|| w0 * a[2] + w1 * b[2] + w2 * c[2])
}

/// Which voxels a flat tool reaches coming down `axis`.
fn reachable(scene: &Scene, voxels: &Voxels, axis: [f64; 3], pitch: f64) -> Vec<bool> {
    // A frame with `w` along the tool axis.
    let helper = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = {
        let c = cross(helper, axis);
        let n = dot(c, c).sqrt();
        c.map(|v| v / n)
    };
    let v = cross(axis, u);
    let project = |p: [f64; 3]| [dot(p, u), dot(p, v), dot(p, axis)];
    let points: Vec<[f64; 3]> = scene.positions.iter().map(|&p| project(p)).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut bottom = f64::INFINITY;
    for p in &points {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
        bottom = bottom.min(p[2]);
    }
    let margin = scene.tool_radius + pitch;
    let origin = [lo[0] - margin, lo[1] - margin];
    let count = [0, 1].map(|i| ((hi[i] - lo[i] + 2.0 * margin) / pitch).ceil() as usize + 1);
    // The part's top over each cell: its highest point there, sampled at
    // vertices and at cell centres inside each triangle.
    let mut top = vec![f64::NEG_INFINITY; count[0] * count[1]];
    let cell = |p: [f64; 3]| {
        let i = ((p[0] - origin[0]) / pitch).floor() as isize;
        let j = ((p[1] - origin[1]) / pitch).floor() as isize;
        (i >= 0 && j >= 0 && (i as usize) < count[0] && (j as usize) < count[1])
            .then(|| i as usize * count[1] + j as usize)
    };
    for triangle in scene.triangles {
        let [a, b, c] = triangle.map(|i| points[i as usize]);
        for p in [a, b, c] {
            if let Some(k) = cell(p) {
                top[k] = top[k].max(p[2]);
            }
        }
        let i0 = ((a[0].min(b[0]).min(c[0]) - origin[0]) / pitch)
            .floor()
            .max(0.0) as usize;
        let i1 =
            (((a[0].max(b[0]).max(c[0]) - origin[0]) / pitch).floor() as usize).min(count[0] - 1);
        let j0 = ((a[1].min(b[1]).min(c[1]) - origin[1]) / pitch)
            .floor()
            .max(0.0) as usize;
        let j1 =
            (((a[1].max(b[1]).max(c[1]) - origin[1]) / pitch).floor() as usize).min(count[1] - 1);
        for i in i0..=i1 {
            for j in j0..=j1 {
                // The triangle's height at the cell's centre and corners,
                // clamped to its own range so that slivers count too.
                for (di, dj) in [(0.5, 0.5), (0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    let x = origin[0] + (i as f64 + di) * pitch;
                    let y = origin[1] + (j as f64 + dj) * pitch;
                    if let Some(z) = crossing(a, b, c, x, y) {
                        let k = i * count[1] + j;
                        top[k] = top[k].max(z);
                    }
                }
            }
        }
    }
    // The tool's end covers a disc: dilate the top by its radius.
    let reach = (scene.tool_radius / pitch).ceil() as isize;
    let disc: Vec<(isize, isize)> = (-reach..=reach)
        .flat_map(|i| (-reach..=reach).map(move |j| (i, j)))
        .filter(|&(i, j)| {
            let d = ((i * i + j * j) as f64).sqrt() * pitch;
            d <= scene.tool_radius + 0.5 * pitch
        })
        .collect();
    let mut covered = vec![f64::NEG_INFINITY; top.len()];
    for i in 0..count[0] as isize {
        for j in 0..count[1] as isize {
            let mut height = f64::NEG_INFINITY;
            for &(di, dj) in &disc {
                let (a, b) = (i + di, j + dj);
                if a >= 0 && b >= 0 && (a as usize) < count[0] && (b as usize) < count[1] {
                    height = height.max(top[a as usize * count[1] + b as usize]);
                }
            }
            covered[i as usize * count[1] + j as usize] = height;
        }
    }
    voxels
        .centres
        .iter()
        .map(|&p| {
            let q = project(p);
            // Wavefront levels stop at the part's lowest point.
            q[2] >= bottom && cell(q).is_none_or(|k| q[2] >= covered[k])
        })
        .collect()
}

/// The angles to rough from, in cutting order, and the share of the stock
/// they reach between them.
pub(crate) fn choose(scene: &Scene, candidates: Vec<Candidate>) -> (Vec<Candidate>, f64) {
    let voxels = Voxels::new(scene);
    let total = voxels.centres.len();
    if total == 0 || candidates.is_empty() {
        return (Vec::new(), 0.0);
    }
    let size = (0..3)
        .map(|i| scene.stock_max[i] - scene.stock_min[i])
        .fold(0.0, f64::max);
    let pitch = (size / RESOLUTION).max(0.25);
    let reach: Vec<Vec<bool>> = candidates
        .iter()
        .map(|candidate| reachable(scene, &voxels, candidate.axis, pitch))
        .collect();
    let mut taken = vec![false; total];
    let mut chosen: Vec<usize> = Vec::new();
    let mut reached = 0;
    while chosen.len() < MAX_ANGLES {
        // The most new stock; a tie goes to the earlier candidate, which is
        // the smaller rotation from zero.
        let best = (0..candidates.len())
            .filter(|index| !chosen.contains(index))
            .map(|index| {
                let gain = reach[index]
                    .iter()
                    .zip(&taken)
                    .filter(|&(&r, &t)| r && !t)
                    .count();
                (index, gain)
            })
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)));
        let Some((index, gain)) = best else {
            break;
        };
        if (gain as f64) < MIN_GAIN * total as f64 {
            break;
        }
        for (t, &r) in taken.iter_mut().zip(&reach[index]) {
            *t |= r;
        }
        reached += gain;
        chosen.push(index);
    }
    // Candidates are in ascending rotation from zero.
    chosen.sort_unstable();
    let mut candidates: Vec<Option<Candidate>> = candidates.into_iter().map(Some).collect();
    let picked = chosen
        .into_iter()
        .filter_map(|index| candidates[index].take())
        .collect();
    (picked, reached as f64 / total as f64)
}
