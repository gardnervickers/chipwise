//! Chart travel model shared by route selection and replay.
use crate::problem::{Kind, Point};

pub const CUT_FEED: f64 = 50.0;
pub const RAPID_FEED: f64 = 200.0;
const ACCEL_MM_S2: f64 = 2000.0;
const PATH_TOL_MM: f64 = 0.02;
const LIFT_CLEARANCE_MM: f64 = 2.0;

#[derive(Clone, Copy)]
pub struct Segment {
    pub kind: Kind,
    pub length: f64,
    pub direction: Point,
}

impl Segment {
    fn feed(self) -> f64 {
        match self.kind {
            Kind::Entry => 10.0,
            Kind::Cut | Kind::Link => CUT_FEED,
            Kind::Lift => RAPID_FEED,
        }
    }

    pub fn turn_to(self, next: Self) -> f64 {
        let [ax, ay] = self.direction;
        let [bx, by] = next.direction;
        (ax * by - ay * bx).atan2(ax * bx + ay * by)
    }
}

pub fn motion_time(length: f64, u: f64, v: f64, cap: f64) -> f64 {
    if length <= 1e-10 {
        return 0.0;
    }
    let a = ACCEL_MM_S2;
    let peak = ((2.0 * a * length + u * u + v * v) / 2.0).sqrt().min(cap);
    let acceleration_distance = (2.0 * peak * peak - u * u - v * v) / (2.0 * a);
    (2.0 * peak - u - v) / a + (length - acceleration_distance).max(0.0) / peak
}

pub fn estimated_time(segments: &[Segment], lifts: usize) -> f64 {
    let mut junctions = vec![0.0; segments.len() + 1];
    for (i, pair) in segments.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        if a.feed() == b.feed() && a.length > 1e-10 && b.length > 1e-10 {
            let half_turn = a.turn_to(b).abs() * 0.5;
            let cos = half_turn.cos();
            // Circular corner blend with bounded corner deviation and tangent length.
            let radius = (PATH_TOL_MM * cos / (1.0 - cos))
                .min((0.5 * a.length.min(b.length)) / half_turn.tan());
            junctions[i + 1] = a.feed().min(b.feed()).min((ACCEL_MM_S2 * radius).sqrt());
        }
    }
    for (i, seg) in segments.iter().enumerate() {
        let reachable = junctions[i].hypot((2.0 * ACCEL_MM_S2 * seg.length).sqrt());
        junctions[i + 1] = junctions[i + 1].min(reachable);
    }
    for (i, seg) in segments.iter().enumerate().rev() {
        let reachable = junctions[i + 1].hypot((2.0 * ACCEL_MM_S2 * seg.length).sqrt());
        junctions[i] = junctions[i].min(reachable);
    }
    let travel = segments
        .iter()
        .enumerate()
        .map(|(i, seg)| motion_time(seg.length, junctions[i], junctions[i + 1], seg.feed()))
        .sum::<f64>();
    travel + lifts as f64 * lift_seconds([0.0; 2])
}

/// Price a connection from rest to rest. Full replay can also blend into
/// adjacent cutting at a same-feed junction.
pub fn link_seconds(start: Point, route: &[Point]) -> f64 {
    if let [end] = route {
        return motion_time(
            (end[0] - start[0]).hypot(end[1] - start[1]),
            0.,
            0.,
            CUT_FEED,
        );
    }
    let mut previous = start;
    let segments: Vec<_> = route
        .iter()
        .filter_map(|&end| {
            let direction = [end[0] - previous[0], end[1] - previous[1]];
            previous = end;
            let length = direction[0].hypot(direction[1]);
            (length > 1e-10).then_some(Segment {
                kind: Kind::Link,
                length,
                direction,
            })
        })
        .collect();
    estimated_time(&segments, 0)
}

pub fn lift_seconds(displacement: Point) -> f64 {
    motion_time(displacement[0].hypot(displacement[1]), 0., 0., RAPID_FEED)
        + 2. * motion_time(LIFT_CLEARANCE_MM, 0., 0., RAPID_FEED)
}

#[test]
fn link_choice_crosses_over_with_distance() {
    for end in [[1., 0.], [5., 0.]] {
        assert!(link_seconds([0.; 2], &[end]) <= lift_seconds(end));
    }
    let end = [30., 0.];
    assert!(link_seconds([0.; 2], &[end]) > lift_seconds(end));
}
