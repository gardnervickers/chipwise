//! Junction-deviation timing adapted from S2, using the recorded 3D travel.

use crate::section::{MoveKind, PathPoint, Point};

const CUT_FEED: f64 = 50.0;
const RAPID_FEED: f64 = 200.0;
const ACCEL: f64 = 2000.0;
const CORNER_DEVIATION: f64 = 0.02;

pub(super) const DEPTH_TOL: f64 = 1e-3;
pub(super) const EPS: f64 = 1e-10;

pub(super) struct Motion {
    pub(super) chord_index: usize,
    pub(super) from: Point,
    pub(super) to: Point,
    pub(super) kind: MoveKind,
    pub(super) planar: f64,
    z: [f64; 2],
    length: f64,
    unit: [f64; 3],
    feed: f64,
    accel: f64,
    start_speed: f64,
    end_speed: f64,
}

impl Motion {
    pub(super) fn new(
        chord_index: usize,
        from: &PathPoint,
        to: &PathPoint,
        units_per_mm: f64,
    ) -> Option<Self> {
        let [a, b] = [from.xy(), to.xy()];
        let z = [from.z_chart_depth, to.z_chart_depth];
        let delta = [b[0] - a[0], b[1] - a[1], z[1] - z[0]];
        let planar = delta[0].hypot(delta[1]);
        let length = planar.hypot(delta[2]);
        (length > EPS).then(|| Self {
            chord_index,
            from: a,
            to: b,
            kind: to.kind,
            planar,
            z,
            length,
            unit: delta.map(|d| d / length),
            feed: units_per_mm * if rapid(to.kind) { RAPID_FEED } else { CUT_FEED },
            accel: units_per_mm * ACCEL,
            start_speed: 0.0,
            end_speed: 0.0,
        })
    }

    pub(super) fn heading(&self) -> Point {
        [
            (self.to[0] - self.from[0]) / self.planar,
            (self.to[1] - self.from[1]) / self.planar,
        ]
    }

    pub(super) fn point(&self, t: f64) -> Point {
        lerp(self.from, self.to, t)
    }

    pub(super) fn is_level_link(&self, depth: f64) -> bool {
        self.kind == MoveKind::Link && self.is_planar_at(depth)
    }

    pub(super) fn is_planar_at(&self, depth: f64) -> bool {
        self.planar > EPS
            && self.z.iter().all(|z| (z - depth).abs() <= DEPTH_TOL)
            && (self.z[0] - self.z[1]).abs() <= EPS
    }

    pub(super) fn lifts(&self, depth: f64) -> bool {
        rapid(self.kind) || (self.z[1] - self.z[0] > EPS && self.z[1] > depth + DEPTH_TOL)
    }

    pub(super) fn active_interval(&self, depth: f64) -> Option<(f64, f64)> {
        let plane = depth + DEPTH_TOL;
        match (self.z[0] <= plane, self.z[1] <= plane) {
            (true, true) => Some((0.0, 1.0)),
            (false, false) => None,
            (start_active, _) => {
                let crossing = (plane - self.z[0]) / (self.z[1] - self.z[0]);
                Some(if start_active {
                    (0.0, crossing)
                } else {
                    (crossing, 1.0)
                })
            }
        }
    }

    pub(super) fn length(&self) -> f64 {
        self.length
    }

    pub(super) fn duration(&self, start: f64, end: f64) -> f64 {
        (self.seconds_at(end) - self.seconds_at(start)).max(0.0)
    }

    fn seconds_at(&self, fraction: f64) -> f64 {
        let distance = self.length * fraction;
        let [u, v] = [self.start_speed, self.end_speed];
        let peak = ((2.0 * self.accel * self.length + u * u + v * v) * 0.5)
            .sqrt()
            .min(self.feed);
        let accel_distance = ((peak * peak - u * u) / (2.0 * self.accel)).max(0.0);
        let decel_distance = ((peak * peak - v * v) / (2.0 * self.accel)).max(0.0);
        let cruise_distance = (self.length - accel_distance - decel_distance).max(0.0);
        if distance <= accel_distance {
            ((u * u + 2.0 * self.accel * distance).sqrt() - u) / self.accel
        } else if distance <= accel_distance + cruise_distance {
            (peak - u) / self.accel + (distance - accel_distance) / peak
        } else {
            let full_time = (2.0 * peak - u - v) / self.accel + cruise_distance / peak;
            full_time
                - ((v * v + 2.0 * self.accel * (self.length - distance)).sqrt() - v) / self.accel
        }
    }
}

pub(super) fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

pub(super) fn rapid(kind: MoveKind) -> bool {
    matches!(kind, MoveKind::Rapid | MoveKind::Retract)
}

pub(super) fn cutting(kind: MoveKind) -> bool {
    kind.is_cut_pass() || matches!(kind, MoveKind::Lead | MoveKind::Ramp)
}

pub(super) fn timed(path: &[PathPoint]) -> Vec<Motion> {
    timed_in_units(path, 1.0)
}

pub(super) fn timed_in_units(path: &[PathPoint], units_per_mm: f64) -> Vec<Motion> {
    let mut motions = path
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| Motion::new(index + 1, &pair[0], &pair[1], units_per_mm))
        .collect::<Vec<_>>();
    let mut junctions = vec![0.0_f64; motions.len() + 1];
    for (i, pair) in motions.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        if a.feed == b.feed {
            let dot = a.unit.iter().zip(b.unit).map(|(x, y)| x * y).sum::<f64>();
            let half_turn = dot.clamp(-1.0, 1.0).acos() * 0.5;
            let cosine = half_turn.cos();
            let radius = ((CORNER_DEVIATION * units_per_mm) * cosine / (1.0 - cosine))
                .min(0.5 * a.length.min(b.length) / half_turn.tan());
            junctions[i + 1] = a.feed.min((a.accel * radius).sqrt());
        }
    }
    for (i, segment) in motions.iter().enumerate() {
        let reachable = junctions[i].hypot((2.0 * segment.accel * segment.length).sqrt());
        junctions[i + 1] = junctions[i + 1].min(reachable);
    }
    for (i, segment) in motions.iter_mut().enumerate().rev() {
        let reachable = junctions[i + 1].hypot((2.0 * segment.accel * segment.length).sqrt());
        junctions[i] = junctions[i].min(reachable);
        segment.start_speed = junctions[i];
        segment.end_speed = junctions[i + 1];
    }
    motions
}

thread_local! {
    static POSTED_MODEL: std::cell::Cell<Option<crate::clearance::PostedModel>> = const {
        std::cell::Cell::new(None)
    };
}

pub(crate) fn with_posted_model<T>(
    model: Option<crate::clearance::PostedModel>,
    plan: impl FnOnce() -> T,
) -> T {
    let old = POSTED_MODEL.replace(model);
    let result = plan();
    POSTED_MODEL.set(old);
    result
}

pub(crate) fn posted_model() -> Option<crate::clearance::PostedModel> {
    POSTED_MODEL.get()
}

/// Exact-stop linear-block cost for the bundled XYZ profile used by camcheck.
/// Match its axis-wise 300 mm/s and 1000 mm/s² limits. The model uses the
/// operation's actual commanded feeds and omits post coordinate rounding.
pub(super) fn posted_seconds(path: &[PathPoint]) -> Option<f64> {
    let model = posted_model()?;
    Some(
        path.windows(2)
            .map(|w| posted_block_seconds(w[0], w[1], model))
            .sum(),
    )
}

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

pub(crate) fn exact_stop_block_seconds(a: PathPoint, b: PathPoint, feed_mm_min: f64) -> f64 {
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
