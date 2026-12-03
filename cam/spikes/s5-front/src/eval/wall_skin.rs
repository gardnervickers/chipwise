//! Normal thickness of the stock touching the classified walls after replay.

use serde::Serialize;

use crate::section::{EdgeKind, Level, Point, bounds, segments};

use super::{
    grid::{CELLS_PER_RADIUS, Mask},
    lerp,
    verify::contains,
};

const MIN_WALL_SKIN_TOLERANCE_MM: f64 = 0.05;

pub(crate) fn tolerance(radius: f64, mm_per_unit: f64) -> f64 {
    (MIN_WALL_SKIN_TOLERANCE_MM / mm_per_unit).max(radius / CELLS_PER_RADIUS)
}

#[derive(Default, Serialize)]
pub(crate) struct Report {
    stock_to_leave_mm: Option<f64>,
    tolerance_mm: f64,
    p50_mm: Option<f64>,
    p95_mm: Option<f64>,
    max_mm: Option<f64>,
    excess_p50_mm: Option<f64>,
    excess_p95_mm: Option<f64>,
    excess_max_mm: Option<f64>,
    over_tolerance_mm: f64,
    reachable_mm: f64,
    unreachable_mm: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    excess_samples: Vec<ExcessSample>,
}

#[derive(Serialize)]
struct ExcessSample {
    surface_r: Point,
    normal: Point,
    length_mm: f64,
    excess_mm: f64,
}

pub(super) fn measure(
    level: &Level,
    initial: &Mask,
    final_stock: &Mask,
    reachable: &Mask,
    mm_per_unit: f64,
    stock_to_leave_mm: Option<f64>,
) -> Report {
    let pitch = level.tool_radius / CELLS_PER_RADIUS;
    let tolerance_mm = tolerance(level.tool_radius, mm_per_unit) * mm_per_unit;
    let mut report = Report {
        stock_to_leave_mm,
        tolerance_mm,
        ..Report::default()
    };
    let section = &level.section;
    let Some((low, high)) = bounds(&section.stock_polylines) else {
        return report;
    };
    let bank_edges: Vec<_> = segments(&section.removable_polylines).collect();
    let stride = pitch / 2.0;
    // A ray through the stock must leave its bounding box by this distance.
    let ray_steps = (((high[0] - low[0]).hypot(high[1] - low[1]) + pitch) / stride).ceil() as usize;
    let mut samples = Vec::new();
    let trace_geometry = std::env::var_os("S5_TRACE_LEVEL_GEOMETRY").is_some_and(|v| v == "1");
    for edge in section
        .edges
        .iter()
        .filter(|edge| matches!(edge.kind, EdgeKind::Closed))
    {
        for pair in edge.points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let delta = [b[0] - a[0], b[1] - a[1]];
            let length = delta[0].hypot(delta[1]);
            if length == 0.0 {
                continue;
            }
            let normal = [-delta[1] / length, delta[0] / length];
            // Any wall adjoining the stock lies within this box. Clipping the
            // sample range also bounds work when a coupon wall overshoots it.
            let Some([start, end]) = stock_interval(a, b, low, high, pitch) else {
                continue;
            };
            let count = ((end - start) * length / pitch).ceil() as usize;
            let weight = (end - start) * length * mm_per_unit / count.max(1) as f64;
            for i in 0..count {
                let t = start + (end - start) * (i as f64 + 0.5) / count as f64;
                let surface = lerp(a, b, t);
                let ray =
                    |depth: f64| std::array::from_fn(|axis| surface[axis] + depth * normal[axis]);
                // Dump edges can be oriented either as protected material or
                // as removable material. Determine which side carried stock
                // geometrically, including banks thinner than a raster cell.
                let Some(sign) = [pitch / 64.0, pitch / 8.0].into_iter().find_map(|probe| {
                    match (
                        contains(&bank_edges, ray(probe)),
                        contains(&bank_edges, ray(-probe)),
                    ) {
                        (true, false) => Some(1.0),
                        (false, true) => Some(-1.0),
                        _ => None,
                    }
                }) else {
                    continue;
                };
                let at = |step: usize| ray(sign * stride * step as f64);
                let near_wall = [at(1), at(2)];
                if !near_wall
                    .iter()
                    .any(|&p| initial.occupied(p) && reachable.occupied(p))
                {
                    report.unreachable_mm += weight;
                    continue;
                }
                report.reachable_mm += weight;
                // A pixel boundary may fall just outward of the geometric
                // wall. Start at the first stock sample within one cell.
                let first = if initial.occupied(near_wall[0]) { 1 } else { 2 };
                let last = (first..=ray_steps)
                    .find(|&step| !final_stock.occupied(at(step)))
                    .unwrap_or(ray_steps);
                let excess_mm = if last == first {
                    0.0
                } else {
                    (last as f64 - 0.5) * stride * mm_per_unit
                };
                if excess_mm > tolerance_mm {
                    report.over_tolerance_mm += weight;
                    if trace_geometry {
                        report.excess_samples.push(ExcessSample {
                            surface_r: surface.map(|v| v / level.tool_radius),
                            normal: normal.map(|v| sign * v),
                            length_mm: weight,
                            excess_mm,
                        });
                    }
                }
                samples.push((excess_mm, weight));
            }
        }
    }
    samples.sort_unstable_by(|(a, _), (b, _)| a.total_cmp(b));
    let percentile = |fraction| {
        let target = report.reachable_mm * fraction;
        let mut length = 0.0;
        samples.iter().find_map(|&(value, weight)| {
            length += weight;
            (length >= target).then_some(value)
        })
    };
    report.excess_p50_mm = percentile(0.5);
    report.excess_p95_mm = percentile(0.95);
    report.excess_max_mm = samples.last().map(|&(value, _)| value);
    let total = |excess: Option<f64>| {
        excess
            .zip(stock_to_leave_mm)
            .map(|(extra, reserve)| reserve + extra)
    };
    report.p50_mm = total(report.excess_p50_mm);
    report.p95_mm = total(report.excess_p95_mm);
    report.max_mm = total(report.excess_max_mm);
    report
}

fn stock_interval(a: Point, b: Point, low: Point, high: Point, pitch: f64) -> Option<[f64; 2]> {
    let mut start: f64 = 0.0;
    let mut end: f64 = 1.0;
    for axis in 0..2 {
        let delta = b[axis] - a[axis];
        let min = low[axis] - pitch;
        let max = high[axis] + pitch;
        if delta == 0.0 {
            if !(min..=max).contains(&a[axis]) {
                return None;
            }
        } else {
            let t1 = (min - a[axis]) / delta;
            let t2 = (max - a[axis]) / delta;
            start = start.max(t1.min(t2));
            end = end.min(t1.max(t2));
        }
    }
    (end > start).then_some([start, end])
}
