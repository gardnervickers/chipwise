use camlib::motion::{Curve, Motion, MoveKind, Plane, PreparedCurve};
use serde_json::{Value, json};

/// Feed ranges along the centerline and the two radial edge paths of a cutter.
/// The edge ranges describe the motion geometry, independent of stock contact.
#[derive(Clone, Copy, Default)]
pub struct ArcFeedSummary {
    center: Option<[f64; 2]>,
    outer: Option<[f64; 2]>,
    inner: Option<[f64; 2]>,
}

impl ArcFeedSummary {
    pub fn record(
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
        let radius = (start[0] - center[0]).hypot(start[1] - center[1]);
        let time_min = curve.length_mm() / feed;
        if radius <= tolerance_mm || radius * sweep <= tolerance_mm || time_min <= 0. {
            return;
        }
        record_range(&mut self.center, feed);
        let cutter_radius = cutter_diameter / 2.;
        let inner_radius = radius - cutter_radius;
        // In the near-tangent case, both the radius and edge travel must be resolvable.
        if !cutter_radius.is_finite()
            || cutter_radius <= 0.
            || inner_radius <= tolerance_mm
            || inner_radius * sweep <= tolerance_mm
        {
            return;
        }
        let rise = end[2] - start[2];
        let edge_feed = |r: f64| (r * sweep).hypot(rise) / time_min;
        record_range(&mut self.inner, edge_feed(inner_radius));
        record_range(&mut self.outer, edge_feed(radius + cutter_radius));
    }

    pub fn view(self) -> Option<Value> {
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
                start: [4., 0., 0.],
                end: [4., 0., -2.],
                center: [0., 0., 0.],
                plane: Plane::Xy,
                sweep_rad: sweep,
            },
            feed_mm_min: Some(100.),
        };
        let mut summary = ArcFeedSummary::default();
        summary.record(&motion, &motion.curve.prepare(0.01).unwrap(), 4., 0.01);
        let result = summary.view().unwrap();
        let center_length = (4. * sweep).hypot(2.);
        let outer = 100. * (6. * sweep).hypot(2.) / center_length;
        let inner = 100. * (2. * sweep).hypot(2.) / center_length;
        assert_eq!(result["center"], json!([100., 100.]));
        assert!((result["innerEdge"][0].as_f64().unwrap() - inner).abs() < 1e-9);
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

    #[test]
    fn near_tangent_and_short_inner_edges_are_omitted() {
        for (radius, sweep) in [
            (1.5_f64, std::f64::consts::TAU),
            (2.002, std::f64::consts::TAU),
            (2.5, 0.01),
        ] {
            let motion = Motion {
                id: 1,
                operation: "finish".into(),
                tool: "mill".into(),
                kind: MoveKind::Cut,
                curve: Curve::Arc {
                    start: [radius, 0., -5.],
                    end: [radius * sweep.cos(), radius * sweep.sin(), -5.],
                    center: [0., 0., -5.],
                    plane: Plane::Xy,
                    sweep_rad: sweep,
                },
                feed_mm_min: Some(2000.),
            };
            let mut summary = ArcFeedSummary::default();
            summary.record(&motion, &motion.curve.prepare(0.0001).unwrap(), 4., 0.01);
            let result = summary.view().unwrap();
            assert_eq!(result["center"], json!([2000., 2000.]));
            assert_eq!(result["innerEdge"], Value::Null);
            assert_eq!(result["outerEdge"], Value::Null);
        }
    }
}
