use chipwise_camcore::{chart::Chart, pattern::ChartPath};
use chipwise_geom::{
    Point2,
    plane2d::{Contour2, Plane2dError, Seg2},
};

/// An orientation-preserving Cholesky factor of the level metric. Offsets in
/// this temporary plane have physical millimetre dimensions.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct MetricFrame {
    u: f64,
    shear: f64,
    v: f64,
}

impl MetricFrame {
    pub(super) const IDENTITY: Self = Self {
        u: 1.0,
        shear: 0.0,
        v: 1.0,
    };

    pub(super) fn for_level(chart: &dyn Chart, q: Point2, depth: f64) -> Result<Self, String> {
        if !chart.uniform_metric() {
            return Err(
                "Profile offsets and holding tabs require a uniform metric at each chart level."
                    .into(),
            );
        }
        let metric = chart.metric(q, depth).map_err(|error| error.to_string())?;
        let u = metric.uu.sqrt();
        let shear = metric.uv / u;
        let v = (metric.vv - shear * shear).sqrt();
        let stretch = u.hypot(shear).hypot(v);
        if !(u > 0.0 && v > 0.0 && stretch.is_finite()) {
            return Err("The profile chart has an invalid metric at this depth.".into());
        }
        Ok(Self { u, shear, v })
    }

    pub(super) fn physical(self, q: Point2) -> Point2 {
        Point2::new(self.u * q.x + self.shear * q.y, self.v * q.y)
    }

    pub(super) fn chart(self, point: Point2) -> Point2 {
        let y = point.y / self.v;
        Point2::new((point.x - self.shear * y) / self.u, y)
    }

    fn conformal(self) -> bool {
        self.shear == 0.0 && self.u == self.v
    }

    pub(super) fn to_physical(
        self,
        contour: &Contour2,
        tolerance: f64,
    ) -> Result<(Contour2, f64), Plane2dError> {
        if self == Self::IDENTITY {
            return Ok((contour.clone(), contour.approximation().total_error_mm()));
        }
        let stretch = if self.conformal() {
            self.u
        } else {
            self.u.hypot(self.shear).hypot(self.v)
        };
        let (segments, source_error) = if self.conformal() {
            (
                contour
                    .segments()
                    .iter()
                    .map(|&segment| map(segment, |q| self.physical(q)))
                    .collect(),
                contour.approximation().total_error_mm(),
            )
        } else {
            let flattened = contour.flatten_reported(tolerance / stretch)?;
            let segments = flattened
                .polyline
                .points()
                .windows(2)
                .map(|ends| Seg2::Line {
                    from: self.physical(ends[0]),
                    to: self.physical(ends[1]),
                })
                .collect();
            (segments, flattened.approximation.total_error_mm())
        };
        let physical = Contour2::new(segments, contour.is_closed(), tolerance)?;
        let error = source_error * stretch + physical.approximation().total_error_mm();
        Ok((physical, error))
    }

    pub(super) fn to_chart(self, path: &mut ChartPath, tolerance: f64) -> Result<(), Plane2dError> {
        if self == Self::IDENTITY {
            return Ok(());
        }
        if self.conformal() {
            for segment in &mut path.segments {
                *segment = map(*segment, |point| self.chart(point));
            }
            return Ok(());
        }

        let mut segments = Vec::new();
        let mut depths = path.depths.as_ref().map(|source| vec![source[0]]);
        let mut intents = path.intent.as_ref().map(|_| Vec::new());
        for (index, &segment) in path.segments.iter().enumerate() {
            let append = |edge,
                          fraction,
                          segments: &mut Vec<_>,
                          depths: &mut Option<Vec<_>>,
                          intents: &mut Option<Vec<_>>| {
                segments.push(map(edge, |point| self.chart(point)));
                if let (Some(dest), Some(source)) = (depths, &path.depths) {
                    let [start, end] = [source[index], source[index + 1]];
                    dest.push(if fraction == 1.0 {
                        end
                    } else {
                        start + (end - start) * fraction
                    });
                }
                if let (Some(dest), Some(source)) = (intents, &path.intent) {
                    dest.push(source[index]);
                }
            };
            match segment {
                Seg2::Line { .. } => append(segment, 1.0, &mut segments, &mut depths, &mut intents),
                Seg2::Arc { .. } => {
                    let contour = Contour2::new(vec![segment], false, tolerance)?;
                    let line = contour.flatten(tolerance)?;
                    let count = line.points().len() - 1;
                    for (step, points) in line.points().windows(2).enumerate() {
                        append(
                            Seg2::Line {
                                from: points[0],
                                to: points[1],
                            },
                            (step + 1) as f64 / count as f64,
                            &mut segments,
                            &mut depths,
                            &mut intents,
                        );
                    }
                }
            }
        }
        *path = ChartPath {
            segments,
            depths,
            intent: intents,
        };
        Ok(())
    }
}

fn map(segment: Seg2, point: impl Fn(Point2) -> Point2) -> Seg2 {
    match segment {
        Seg2::Line { from, to } => Seg2::Line {
            from: point(from),
            to: point(to),
        },
        Seg2::Arc {
            from,
            to,
            center,
            ccw,
        } => Seg2::Arc {
            from: point(from),
            to: point(to),
            center: point(center),
            ccw,
        },
    }
}
