//! Analytic intersections of a cylinder chart with a convex blank.
//!
//! Along each chart generator, a convex blank supplies one axial interval.
//! Partition the angles at changes of the active constraints. This preserves
//! narrow components and avoids tracing them on an axial raster.
use crate::{
    AnalyticStock, CylinderChart, PeriodicComponent, PeriodicLoop, Result, StockBlank, StockError,
    analytic::{linear_angles, radial_angles},
};
use chipwise_geom::{Point2, Vec3};
use std::f64::consts::TAU;

pub(crate) fn components(
    blank: &AnalyticStock,
    chart: CylinderChart,
    limits: [f64; 2],
    tolerance: f64,
) -> Result<Vec<PeriodicComponent>> {
    let origin = chart.origin();
    let axis = chart.axis().get();
    let u = chart.radius() * chart.reference().get();
    let v = axis.cross(u);
    let period = chart.period();
    let mut cuts = Vec::new();
    match blank.blank() {
        StockBlank::Box(bounds) => {
            let mut equations = vec![[limits[0], 0.0, 0.0], [limits[1], 0.0, 0.0]];
            for i in 0..3 {
                for limit in [bounds.min[i], bounds.max[i]] {
                    if axis[i] == 0.0 {
                        linear_angles(origin[i] - limit, u[i], v[i], &mut cuts);
                    } else {
                        equations.push([
                            (limit - origin[i]) / axis[i],
                            -u[i] / axis[i],
                            -v[i] / axis[i],
                        ]);
                    }
                }
            }
            for (i, a) in equations.iter().enumerate() {
                for b in &equations[..i] {
                    linear_angles(a[0] - b[0], a[1] - b[1], a[2] - b[2], &mut cuts);
                }
            }
        }
        StockBlank::Cylinder { start, end, radius } => {
            let delta = end - start;
            let length = delta.length();
            let normal = delta / length;
            let p = origin - start;
            let q = origin - end;
            let axial = axis.dot(normal);
            let cross = axis.cross(normal);
            let project = |point: Vec3| point - normal * point.dot(normal);
            if cross.length() <= 32.0 * f64::EPSILON
                && project(p).length() <= 32.0 * f64::EPSILON * p.length().max(radius)
            {
                if chart.radius() > radius {
                    return Ok(Vec::new());
                }
                let lo = (-p.dot(axis)).min(-q.dot(axis)).max(limits[0]);
                let hi = (-p.dot(axis)).max(-q.dot(axis)).min(limits[1]);
                return Ok(if lo < hi {
                    vec![band(
                        &[Point2::new(lo, 0.0), Point2::new(lo, period)],
                        &[Point2::new(hi, 0.0), Point2::new(hi, period)],
                    )]
                } else {
                    Vec::new()
                });
            }
            if cross.length() > 32.0 * f64::EPSILON {
                // Along the generator, only the cross-axis component of
                // radial distance is fixed. Side roots coalesce at ±radius.
                let n = cross / cross.length();
                for limit in [-radius, radius] {
                    linear_angles(p.dot(n) - limit, u.dot(n), v.dot(n), &mut cuts);
                }
            } else {
                radial_angles(project(p), project(u), project(v), radius, &mut cuts);
            }
            for relative in [p, q] {
                if axial.abs() <= 32.0 * f64::EPSILON {
                    linear_angles(
                        relative.dot(normal),
                        u.dot(normal),
                        v.dot(normal),
                        &mut cuts,
                    );
                } else {
                    // On either cap, intersect the generator first and then
                    // ask if the result lies on the circle.
                    let cap = |w: Vec3| project(w - axis * (w.dot(normal) / axial));
                    radial_angles(cap(relative), cap(u), cap(v), radius, &mut cuts);
                }
                for x in limits {
                    linear_angles(
                        (relative + axis * x).dot(normal),
                        u.dot(normal),
                        v.dot(normal),
                        &mut cuts,
                    );
                }
            }
            for x in limits {
                radial_angles(
                    project(p + axis * x),
                    project(u),
                    project(v),
                    radius,
                    &mut cuts,
                );
            }
        }
    }
    cuts.iter_mut().for_each(|a| *a = a.rem_euclid(TAU));
    cuts.extend([0.0, TAU]);
    cuts.sort_unstable_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= 64.0 * f64::EPSILON);
    // Always retain the exact period endpoint.
    if let Some(last) = cuts.last_mut() {
        *last = TAU;
    }
    let interval = |angle: f64| {
        let (sin, cos) = angle.rem_euclid(TAU).sin_cos();
        let [a, b] = blank.line(origin + cos * u + sin * v, chart.axis())?;
        let [a, b] = [a.max(limits[0]), b.min(limits[1])];
        (a <= b).then_some([a, b])
    };
    let partitions: Vec<_> = cuts
        .windows(2)
        .map(|pair| {
            let [a, b] = [pair[0], pair[1]];
            let material = interval(a.midpoint(b)).is_some_and(|hit| hit[0] < hit[1]);
            (a, b, material)
        })
        .collect();
    let seam = partitions.iter().position(|&(_, _, inside)| !inside);
    let build = |i: usize, lift: f64, traces: &mut Traces| -> Result<()> {
        let (a, b, _) = partitions[i];
        let get = |theta: f64, toward: f64| {
            interval(theta)
                .or_else(|| interval(theta + (toward - theta) * 1e-10))
                .ok_or(StockError::Geometry(
                    "Could not resolve an analytic shell endpoint".into(),
                ))
        };
        let [low, high] = [get(a, b)?, get(b, a)?];
        let evaluate = |t: f64| {
            interval(t).ok_or(StockError::Geometry(
                "Inconsistent analytic shell constraints".into(),
            ))
        };
        let range = [
            Sample {
                angle: a,
                axial: low,
            },
            Sample {
                angle: b,
                axial: high,
            },
        ];
        traces.push(range[0], chart.radius(), lift);
        trace(range, chart.radius(), tolerance, lift, traces, &evaluate)?;
        Ok(())
    };
    if let Some(seam) = seam {
        let mut results = Vec::new();
        let mut traces = Traces::default();
        let mut representative = Point2::ZERO;
        for j in 1..=partitions.len() {
            let i = (j + seam) % partitions.len();
            let (a, b, material) = partitions[i];
            let lift = if j + seam >= partitions.len() {
                period
            } else {
                0.0
            };
            if !material {
                if !traces.low.is_empty() {
                    results.push(traces.patch(representative, period));
                    traces = Traces::default();
                }
                continue;
            }
            if traces.low.is_empty() {
                let s = a.midpoint(b);
                if let Some([lo, hi]) = interval(s) {
                    representative = Point2::new(lo.midpoint(hi), s * chart.radius());
                }
            }
            build(i, lift, &mut traces)?;
        }
        Ok(results)
    } else {
        let mut traces = Traces::default();
        for i in 0..partitions.len() {
            build(i, 0.0, &mut traces)?;
        }
        snap_lift(&mut traces.low, period, 1);
        snap_lift(&mut traces.high, period, 1);
        Ok(vec![band(&traces.low, &traces.high)])
    }
}

#[derive(Clone, Copy)]
struct Sample {
    angle: f64,
    axial: [f64; 2],
}

#[derive(Default)]
struct Traces {
    low: Vec<Point2>,
    high: Vec<Point2>,
}

impl Traces {
    fn push(&mut self, sample: Sample, radius: f64, lift: f64) {
        let s = sample.angle * radius + lift;
        let [lo, hi] = sample.axial;
        for (trace, x) in [(&mut self.low, lo), (&mut self.high, hi)] {
            let p = Point2::new(x, s);
            if trace.last() != Some(&p) {
                trace.push(p);
            }
        }
    }

    fn patch(&mut self, representative: Point2, period: f64) -> PeriodicComponent {
        self.high.extend(self.low.iter().rev().copied());
        let shift = (self.high[0].y / period).floor() * period;
        for point in &mut self.high {
            point.y -= shift;
        }
        self.high.dedup();
        if self.high.last() != self.high.first() {
            self.high.push(self.high[0]);
        }
        PeriodicComponent {
            representative,
            boundaries: vec![PeriodicLoop {
                points: std::mem::take(&mut self.high),
                winding: 0,
            }],
        }
    }
}

fn snap_lift(points: &mut [Point2], period: f64, winding: i32) {
    if let Some((first, tail)) = points.split_first_mut()
        && let Some(last) = tail.last_mut()
    {
        *last = *first + Point2::new(0.0, f64::from(winding) * period);
    }
}

fn band(low: &[Point2], high: &[Point2]) -> PeriodicComponent {
    let period = high.last().map_or(0.0, |p| p.y);
    let mut left: Vec<_> = low
        .iter()
        .rev()
        .map(|p| *p - Point2::new(0.0, period))
        .collect();
    snap_lift(&mut left, period, -1);
    PeriodicComponent {
        representative: Point2::new(low[0].x.midpoint(high[0].x), 0.0),
        boundaries: vec![
            PeriodicLoop {
                points: left,
                winding: -1,
            },
            PeriodicLoop {
                points: high.to_vec(),
                winding: 1,
            },
        ],
    }
}

fn trace(
    [a, b]: [Sample; 2],
    radius: f64,
    tolerance: f64,
    lift: f64,
    out: &mut Traces,
    query: &impl Fn(f64) -> Result<[f64; 2]>,
) -> Result<()> {
    if out.low.len() > 1_000_000 {
        return Err(StockError::LimitExceeded(
            "Analytic shell contour exceeds the sample budget",
        ));
    }
    let angle = a.angle.midpoint(b.angle);
    let middle = Sample {
        angle,
        axial: query(angle)?,
    };
    let mut error: f64 = 0.0;
    for (fraction, z) in [
        (0.25, query(a.angle.midpoint(angle))?),
        (0.5, middle.axial),
        (0.75, query(angle.midpoint(b.angle))?),
    ] {
        for (i, actual) in z.into_iter().enumerate() {
            let chord = a.axial[i] + fraction * (b.axial[i] - a.axial[i]);
            error = error.max((actual - chord).abs());
        }
    }
    if error <= tolerance * 0.5 || angle == a.angle || angle == b.angle {
        out.push(b, radius, lift);
        return Ok(());
    }
    trace([a, middle], radius, tolerance, lift, out, query)?;
    trace([middle, b], radius, tolerance, lift, out, query)
}
