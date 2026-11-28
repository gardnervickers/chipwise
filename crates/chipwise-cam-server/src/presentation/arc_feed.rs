use camlib::motion::{Curve, Motion, MoveKind, Plane, PreparedCurve};
use serde_json::{Value, json};

/// Feed ranges along the centerline and the two radial edge paths of a cutter.
/// The edge ranges describe the motion geometry, independent of stock contact.
#[derive(Clone, Copy, Default)]
pub(super) struct ArcFeedSummary {
    center: Option<[f64; 2]>,
    outer: Option<[f64; 2]>,
    inner: Option<[f64; 2]>,
}

impl ArcFeedSummary {
    pub(super) fn record(
        &mut self,
        motion: &Motion,
        curve: &PreparedCurve,
        cutter_diameter: f64,
        tolerance_mm: f64,
    ) {
        let (start, end, center, sweep) = match motion.curve {
            Curve::Arc {
                start,
                end,
                center,
                plane: Plane::Xy,
                sweep_rad,
            }
            | Curve::Helix {
                start,
                end,
                center,
                plane: Plane::Xy,
                sweep_rad,
            } => (start, end, center, sweep_rad.abs()),
            _ => return,
        };
        if !matches!(
            motion.kind,
            MoveKind::Cut | MoveKind::Lead | MoveKind::Plunge
        ) {
            return;
        }
        let Some(feed) = motion
            .feed_mm_min
            .filter(|feed| *feed > 0. && feed.is_finite())
        else {
            return;
        };
        let time_min = curve.length_mm() / feed;
        let radius = (start[0] - center[0]).hypot(start[1] - center[1]);
        // At machine tolerance this circle is unresolved. Dividing the swept
        // cutter circumference by its almost-zero travel time is misleading.
        if radius <= tolerance_mm || time_min <= 0. || cutter_diameter <= 0. {
            return;
        }
        let cutter_radius = cutter_diameter / 2.;
        let rise = end[2] - start[2];
        let edge_feed = |r: f64| (r * sweep).hypot(rise) / time_min;
        record_range(&mut self.center, feed);
        record_range(&mut self.outer, edge_feed(radius + cutter_radius));
        if radius > cutter_radius {
            record_range(&mut self.inner, edge_feed(radius - cutter_radius));
        }
    }

    pub(super) fn view(self) -> Option<Value> {
        Some(json!({"center":self.center?, "outerEdge":self.outer, "innerEdge":self.inner}))
    }
}

fn record_range(range: &mut Option<[f64; 2]>, value: f64) {
    *range = Some(range.map_or([value; 2], |[min, max]| [min.min(value), max.max(value)]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helix_edge_feed_keeps_axial_travel_and_matches_the_centerline_time() {
        let sweep = std::f64::consts::TAU;
        let motion = Motion {
            id: 1,
            operation: "bore".into(),
            tool: "mill".into(),
            kind: MoveKind::Cut,
            curve: Curve::Helix {
                start: [1., 0., 0.],
                end: [1., 0., -2.],
                center: [0., 0., 0.],
                plane: Plane::Xy,
                sweep_rad: sweep,
            },
            feed_mm_min: Some(100.),
        };
        let mut summary = ArcFeedSummary::default();
        summary.record(&motion, &motion.curve.prepare(0.01).unwrap(), 4., 0.01);
        let result = summary.view().unwrap();
        let outer = 100. * (3. * sweep).hypot(2.) / sweep.hypot(2.);
        assert_eq!(result["center"], json!([100., 100.]));
        assert_eq!(result["innerEdge"], Value::Null);
        assert!((result["outerEdge"][0].as_f64().unwrap() - outer).abs() < 1e-9);
    }

    #[test]
    fn unresolved_circles_do_not_inflate_arc_edge_feed() {
        let motion = Motion {
            id: 1,
            operation: "finish".into(),
            tool: "mill".into(),
            kind: MoveKind::Cut,
            curve: Curve::Arc {
                start: [0.001, 0., -5.],
                end: [0.001, 0., -5.],
                center: [0., 0., -5.],
                plane: Plane::Xy,
                sweep_rad: std::f64::consts::TAU,
            },
            feed_mm_min: Some(305.3),
        };
        let mut summary = ArcFeedSummary::default();
        summary.record(&motion, &motion.curve.prepare(0.01).unwrap(), 4., 0.01);
        assert!(summary.view().is_none());
    }
}
