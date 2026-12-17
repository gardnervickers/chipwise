use super::{Boundary, Contour, MetricFrame, TabPlacement, Tabs, rotate_to_nearest};
use chipwise_camcore::{
    chart::StandardChart,
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    Point2, Vec3,
    plane2d::{Contour2, Plane2dError, Seg2},
};

impl Contour {
    /// Counts and spacing apply to each guide. A picked point belongs to
    /// one nominal guide, before compensation, extensions or reversal.
    pub(super) fn tabs_by_boundary(
        &self,
        ctx: &PatternCtx<'_>,
        tolerance: f64,
    ) -> Result<Vec<Option<Tabs>>, PlanError> {
        let Some(tabs) = &self.tabs else {
            return Ok(vec![None; self.boundaries.len()]);
        };
        let TabPlacement::Positions(points) = &tabs.placement else {
            return Ok(vec![Some(tabs.clone()); self.boundaries.len()]);
        };
        if points.is_empty() {
            return Err(self.error(
                ctx,
                PlanErrorKind::HoldingTabPlacement,
                "Pick a position on a contour or enter its X and Y coordinates.",
            ));
        }
        if self.boundaries.len() <= 1 {
            return Ok(vec![Some(tabs.clone()); self.boundaries.len()]);
        }
        let first = &self.boundaries[0];
        let frame =
            MetricFrame::for_level(ctx.chart, first.contour.segments()[0].from(), self.floor)
                .map_err(|message| self.error(ctx, PlanErrorKind::HoldingTabPlacement, &message))?;
        let guides = self
            .boundaries
            .iter()
            .map(|b| {
                frame
                    .to_physical(&b.contour, tolerance)
                    .map(|(path, _)| path)
                    .map_err(|error| b.tab_error(ctx, self.floor, frame, error))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut groups = vec![Vec::new(); guides.len()];
        for (index, &point) in points.iter().enumerate() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let p = frame.physical(point);
            let mut nearest = (f64::INFINITY, 0);
            let mut second = f64::INFINITY;
            for (i, guide) in guides.iter().enumerate() {
                let gap = guide.closest_point(p).distance(p);
                if gap < nearest.0 {
                    second = nearest.0;
                    nearest = (gap, i);
                } else {
                    second = second.min(gap);
                }
            }
            let (distance, owner) = nearest;
            let fail = |reason: &str| {
                self.boundaries[owner].tab_error(
                    ctx,
                    self.floor,
                    frame,
                    Plane2dError::TabSite {
                        number: index + 1,
                        point: p.is_finite().then_some(p),
                        reason: reason.into(),
                    },
                )
            };
            if !distance.is_finite() || distance > tabs.width / 2.0 + tolerance {
                return Err(fail("Pick a position on one of the selected contours."));
            }
            if second <= distance + tolerance {
                return Err(fail(
                    "This position is equally close to two contours. Pick a point on just one.",
                ));
            }
            groups[owner].push(point);
        }
        Ok(groups
            .into_iter()
            .map(|positions| {
                (!positions.is_empty()).then(|| Tabs {
                    placement: TabPlacement::Positions(positions),
                    ..*tabs
                })
            })
            .collect())
    }
}

impl Boundary {
    pub(super) fn part_frame_tab_sites(
        &self,
        ctx: &PatternCtx<'_>,
        depth: f64,
        nominal: &Tabs,
        radius: f64,
        tolerance: f64,
    ) -> Result<Vec<Point2>, PlanError> {
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(self.error(
                ctx,
                depth,
                PlanErrorKind::HoldingTabPlacement,
                "Part-frame holding tabs require a planar chart.".into(),
            ));
        };
        // Reconstruct one in-plane basis from the part axes and the
        // unoriented normal. Opposing setups share this basis even when a
        // chart changes handedness relative to the source guide.
        let matrix = frame.to_matrix();
        let chart_u = matrix.x_axis.truncate();
        let chart_v = matrix.y_axis.truncate();
        let chart_normal = chart_u.cross(chart_v).normalize();
        let dominant = chart_normal.abs().max_element();
        let reverse_chart = chart_normal
            .to_array()
            .into_iter()
            .find(|component| component.abs() >= dominant - 1e-10)
            .is_some_and(|component| component < 0.0);
        let normal = if reverse_chart {
            -chart_normal
        } else {
            chart_normal
        };
        let least = normal.abs().min_element();
        let seed = [Vec3::X, Vec3::Y, Vec3::Z]
            .into_iter()
            .find(|axis| axis.dot(normal).abs() <= least + 1e-10)
            .expect("a unit normal has a least aligned part axis");
        let u = (seed - normal * seed.dot(normal)).normalize();
        let v = normal.cross(u);
        let to_plane = |q: Point2| {
            let point = chart_u * q.x + chart_v * q.y;
            Point2::new(u.dot(point), v.dot(point))
        };
        let to_chart = |q: Point2| {
            let point = u * q.x + v * q.y;
            Point2::new(chart_u.dot(point), chart_v.dot(point))
        };
        let segments = self
            .contour
            .segments()
            .iter()
            .map(|segment| match *segment {
                Seg2::Line { from, to } => Seg2::Line {
                    from: to_plane(from),
                    to: to_plane(to),
                },
                Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw,
                } => Seg2::Arc {
                    from: to_plane(from),
                    to: to_plane(to),
                    center: to_plane(center),
                    ccw: ccw != reverse_chart,
                },
            })
            .collect();
        let tab_error = |error| self.tab_error(ctx, depth, MetricFrame::IDENTITY, error);
        let plane = Contour2::new(segments, true, tolerance).map_err(tab_error)?;
        let canonical = canonical_ring(plane, tolerance).map_err(tab_error)?;
        let mut nominal = nominal.clone();
        // Clearance from an actual lead is checked on its own cutter path.
        nominal.seam_clearance = 0.0;
        let plan = nominal
            .plan(&canonical, radius, tolerance, nominal.placement.clone())
            .map_err(|error| {
                let error = match error {
                    Plane2dError::TabSite {
                        number,
                        point,
                        reason,
                    } => Plane2dError::TabSite {
                        number,
                        point: point.map(to_chart),
                        reason,
                    },
                    error => error,
                };
                tab_error(error)
            })?;
        Ok(plan
            .intervals()
            .iter()
            .map(|interval| {
                to_chart(
                    plan.contour()
                        .point_at(interval.start_mm.midpoint(interval.end_mm)),
                )
            })
            .collect())
    }
}

fn canonical_ring(ring: Contour2, tolerance: f64) -> Result<Contour2, Plane2dError> {
    let ring = if ring.is_ccw() { ring } else { ring.reversed() };
    // The lower support point is attained at a vertex or where an arc
    // reaches its minimum ordinate. Break ties by the smaller abscissa.
    let extrema = ring.segments().iter().flat_map(|&segment| {
        let low = match segment {
            Seg2::Arc { center, from, .. } => {
                segment.closest_point(center - Point2::Y * center.distance(from))
            }
            Seg2::Line { from, .. } => from,
        };
        [segment.from(), low]
    });
    let min_y = extrema
        .clone()
        .map(|point| point.y)
        .fold(f64::INFINITY, f64::min);
    let bounds = ring.bounds();
    let roundoff =
        (bounds.min.abs().max(bounds.max.abs()).max_element() + 1.0) * (64.0 * f64::EPSILON);
    let seam = extrema
        .filter(|point| point.y <= min_y + roundoff)
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .expect("a ring has a support point");
    let rotated = rotate_to_nearest(&ring, seam, roundoff.min(tolerance))?;
    // A host can split an edge to insert its own seam. Once rotated
    // that seam must not turn the same physical side into shorter sides.
    let mut joined = Vec::new();
    for &segment in rotated.segments() {
        if let Some(Seg2::Line { from, to }) = joined.last_mut()
            && let Seg2::Line { to: end, .. } = segment
        {
            let before = *to - *from;
            let after = end - *to;
            if before.dot(after) > 0.0
                && before.perp_dot(after).abs() <= roundoff * (before.length() + after.length())
            {
                *to = end;
                continue;
            }
        }
        joined.push(segment);
    }
    Contour2::new(joined, true, tolerance)
}
