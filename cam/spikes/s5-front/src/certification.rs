//! Stock and geometry certificates used by the level linker.

mod domain;
mod frame;
mod grid;
mod travel_stock;

pub(crate) use domain::TravelDomain;
use frame::Frame;
pub(crate) use grid::{CELLS_PER_RADIUS, capsule_x_span};
use grid::{Lattice, Mask};
pub(crate) use travel_stock::SectionTravelStock;

use crate::section::{MoveKind, PathPoint, Point};

const DEPTH_TOL: f64 = 1e-3;
const EPS: f64 = 1e-10;
const ANGLE_STEP: f64 = 0.5;
const ANGLE_BINS: usize = 360;
pub(crate) type EngagementAngles = [Point; ANGLE_BINS];

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn overlaps_protected(edges: &[(Point, Point)], point: Point, radius: f64) -> bool {
    // Raster cell centres can fall on the wrong side of a tangent cutter.
    // Test the sampled pose against the dumped polylines directly.
    let radius_sq = (radius - EPS).max(0.0).powi(2);
    let [x, y] = point;
    let mut winding = 0;
    for &(a, b) in edges {
        let edge = [b[0] - a[0], b[1] - a[1]];
        let offset = [x - a[0], y - a[1]];
        if x > a[0].min(b[0]) - radius
            && x < a[0].max(b[0]) + radius
            && y > a[1].min(b[1]) - radius
            && y < a[1].max(b[1]) + radius
        {
            let t = (dot(offset, edge) / dot(edge, edge)).clamp(0.0, 1.0);
            let delta = [offset[0] - edge[0] * t, offset[1] - edge[1] * t];
            if dot(delta, delta) < radius_sq {
                return true;
            }
        }
        if (a[1] > y) != (b[1] > y) && a[0] + offset[1] * edge[0] / edge[1] > x {
            winding += if b[1] > a[1] { 1 } else { -1 };
        }
    }
    winding != 0
}

/// The same physical gauge can probe either replay stock or planner stock.
pub(crate) fn engagement_angles() -> EngagementAngles {
    std::array::from_fn(|i| {
        let angle = (-90.0 + (i as f64 + 0.5) * ANGLE_STEP).to_radians();
        let (sine, cosine) = angle.sin_cos();
        [cosine, sine]
    })
}

pub(crate) fn engagement_degrees(sides: [usize; 2]) -> f64 {
    (sides[0] + sides[1]) as f64 * ANGLE_STEP
}

pub(crate) fn forward_engagement(
    occupied: impl Fn(Point) -> bool,
    p: Point,
    heading: Point,
    angles: &EngagementAngles,
    radius: f64,
    pitch: f64,
) -> [usize; 2] {
    let mut sides = [0, 0];
    let outer = radius;
    let inner = radius - pitch;
    for (bin, &[cosine, sine]) in angles.iter().enumerate() {
        let x = heading[0] * cosine - heading[1] * sine;
        let y = heading[1] * cosine + heading[0] * sine;
        if occupied([p[0] + x * outer, p[1] + y * outer])
            || occupied([p[0] + x * inner, p[1] + y * inner])
        {
            // Negative angular offsets are right of travel in chart x/y.
            sides[usize::from(bin >= ANGLE_BINS / 2)] += 1;
        }
    }
    sides
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn rapid(kind: MoveKind) -> bool {
    matches!(kind, MoveKind::Rapid | MoveKind::Retract)
}

/// Exact-stop block cost for the bundled XYZ machine profile.
pub(crate) fn posted_block_seconds(
    a: PathPoint,
    b: PathPoint,
    model: crate::clearance::PostedModel,
) -> f64 {
    let feed = if rapid(b.kind) {
        f64::INFINITY
    } else if b.kind.is_entry() {
        model.entry_feed_mm_min
    } else {
        model.cut_feed_mm_min
    };
    exact_stop_block_seconds(a, b, feed)
}

pub(crate) fn posted_rapid_seconds(a: PathPoint, b: PathPoint) -> f64 {
    exact_stop_block_seconds(a, b, f64::INFINITY)
}

fn exact_stop_block_seconds(a: PathPoint, b: PathPoint, feed_mm_min: f64) -> f64 {
    let delta = [
        (b.x - a.x).abs(),
        (b.y - a.y).abs(),
        (b.z_chart_depth - a.z_chart_depth).abs(),
    ];
    let travel = delta[0].hypot(delta[1]).hypot(delta[2]);
    if travel <= EPS {
        return 0.0;
    }
    let max_axis = delta.into_iter().fold(0.0, f64::max);
    let acceleration = 1000.0 / max_axis;
    let feed = feed_mm_min / (60.0 * travel);
    let peak = (300.0 / max_axis).min(feed).min(acceleration.sqrt());
    1.0 / peak + peak / acceleration
}
