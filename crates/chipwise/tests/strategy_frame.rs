//! A host adds conical cutting motion using the ordinary planning and NC release APIs.

use std::{f64::consts::TAU, sync::Arc};

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    strategy::{
        self, AxisPolicy, Chart, OpKind, Pass, Pattern, PatternCtx, PlanChain, PlanError,
        PlannedOperation, Strategy, StrategyError, StrategyInput,
        axis::{AxisCtx, AxisFreedom, AxisRequest, PassPoint},
        chart::{ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
        geom::{GeomError, Point2, Point3, Polyline2, Unit3, Vec2, Vec3},
        link::EntryStyle,
        pattern::PassInfo,
        pipeline::{PlanErrorKind, Projection, Stage},
        toolpath::{MoveKind, Span},
    },
};

const CONE_ORIGIN: Point3 = Point3::new(12.7, 12.7, 27.6);
const RADIUS: f64 = 8.0;
const RADIAL_RATE: f64 = -0.96;
const AXIAL_RATE: f64 = 0.28;
const LEAD: f64 = 0.1;

/// Slant distance and arc length at the reference radius, with depth along
/// the unit cone normal. The ring lies in the stock allowance over the cube.
struct Cone;

impl Cone {
    fn radius(q: Point2, depth: f64) -> f64 {
        RADIUS + q.x * RADIAL_RATE + depth * AXIAL_RATE
    }

    fn chord_bound(from: Point2, to: Point2, depth: f64) -> f64 {
        let delta = to - from;
        let sweep = (delta.y / RADIUS).abs();
        let radius = Self::radius(from, depth).max(Self::radius(to, depth));
        // Bound the linear interpolation error by max |p''| / 8.
        (radius * sweep * sweep + 2.0 * (delta.x * RADIAL_RATE).abs() * sweep) / 8.0
    }
}

impl ChartGeometry for Cone {
    fn to_chart(&self, point: Point3) -> Result<Point2, GeomError> {
        let p = point - CONE_ORIGIN;
        let radius = p.truncate().length();
        if !p.is_finite() || radius <= 0.0 {
            return Err(GeomError::Degenerate {
                what: "cone inverse",
                value_mm: radius,
            });
        }
        Ok(Point2::new(
            (radius - RADIUS) * RADIAL_RATE + p.z * AXIAL_RATE,
            p.y.atan2(p.x).rem_euclid(TAU) * RADIUS,
        ))
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let radius = Self::radius(q, depth);
        if radius <= 0.0 {
            return Err(GeomError::Degenerate {
                what: "cone radius",
                value_mm: radius,
            });
        }
        let (sin, cos) = (q.y / RADIUS).sin_cos();
        let radial = Vec3::new(cos, sin, 0.0);
        let point =
            CONE_ORIGIN + radial * radius + Vec3::Z * (q.x * AXIAL_RATE - depth * RADIAL_RATE);
        if !point.is_finite() {
            return Err(GeomError::NonFinite { what: "cone lift" });
        }
        Ok(ChartPoint {
            point,
            normal: Unit3::new(radial * AXIAL_RATE - Vec3::Z * RADIAL_RATE).unwrap(),
            metric: Metric2 {
                uu: 1.0,
                uv: 0.0,
                vv: (radius / RADIUS).powi(2),
            },
        })
    }

    fn period(&self) -> Option<Vec2> {
        Some(Vec2::new(0.0, TAU * RADIUS))
    }

    fn lift_chord_deviation(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        Ok(Some(Self::chord_bound(from, to, depth)))
    }

    fn lift_speed_bound(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        let direction = to - from;
        Ok(Some(
            self.metric(from, depth)?
                .length(direction)
                .max(self.metric(to, depth)?.length(direction)),
        ))
    }
}

impl Chart for Cone {
    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        tolerance: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Err(GeomError::Degenerate {
                what: "cone lift tolerance",
                value_mm: tolerance,
            });
        }
        let points = path.points();
        let mut vertices = vec![(points[0], self.lift(points[0], depth)?)];
        let mut chord_bound_mm: f64 = 0.0;
        for pair in points.windows(2) {
            let [from, to] = [pair[0], pair[1]];
            let subdivisions = (Self::chord_bound(from, to, depth) / tolerance)
                .sqrt()
                .floor()
                + 1.0;
            if !subdivisions.is_finite() || subdivisions > 100_000.0 {
                return Err(GeomError::OutOfRange {
                    what: "cone lift subdivisions",
                    value: subdivisions,
                    min: 1.0,
                    max: 100_000.0,
                });
            }
            let subdivisions = subdivisions as usize;
            let mut previous = from;
            for i in 1..=subdivisions {
                let q = from.lerp(to, i as f64 / subdivisions as f64);
                let at = self.lift(q, depth)?;
                chord_bound_mm = chord_bound_mm.max(Self::chord_bound(previous, q, depth));
                vertices.push((q, at));
                previous = q;
            }
        }
        if chord_bound_mm > tolerance {
            return Err(GeomError::OutOfRange {
                what: "cone chord deviation",
                value: chord_bound_mm,
                min: 0.0,
                max: tolerance,
            });
        }
        Ok(LiftedPolyline {
            vertices,
            chord_bound_mm,
        })
    }
}

/// Lead circumferentially off the cone normal on the increasing azimuth pass.
struct ConeLead;

impl AxisPolicy for ConeLead {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let radial = (at.guide - CONE_ORIGIN).truncate().normalize().extend(0.0);
        AxisRequest::new(
            Unit3::new(at.chart_normal.get() + LEAD * Vec3::Z.cross(radial)).unwrap(),
            AxisFreedom::Exact,
        )
    }
}

struct ConePass;

impl Pattern for ConePass {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let path = Polyline2::new(vec![Point2::new(-1.0, -4.8), Point2::new(1.0, 4.8)]).map_err(
            |error| {
                PlanError::new(
                    ctx.op,
                    Stage::Pattern,
                    None,
                    PlanErrorKind::InvalidInput,
                    error.to_string(),
                )
            },
        )?;
        // Authored depth and point projection are defined in the replacement frame.
        Ok(vec![Pass::chart_polyline(PassInfo::cut(0, 0.0), path)])
    }
}

struct ConeFacing;

impl Strategy for ConeFacing {
    fn requires_simultaneous_axes(&self) -> bool {
        true
    }

    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        strategy::builtin(OpKind::Facing).plan(input, &|op, mut links| {
            let mut framed = op.with_frame(&Cone, &ConeLead, None)?;
            framed.projection = Projection::CheckOnly;
            links.entry.styles = vec![EntryStyle::FromOutsideStock { max_distance: 14.0 }];
            links.transfers.exterior_row_links = false;
            chain(&framed.with_pattern(&ConePass).as_input(), links)
        })
    }
}

#[test]
fn a_strategy_posts_a_cut_using_a_custom_cone_chart_and_axis_policy() {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let job: Job = serde_json::from_value(serde_json::json!({
        "machine": "xyzbc-head-head", "postprocessor": "iso-tcp",
        "material": "aluminum", "workholding": "none",
        "stock": {"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":3.},
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
          "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing",
          "enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
    }))
    .unwrap();
    let mut fixed = job.clone();
    fixed.machine = "pm728vt".into();
    let fixed = Document::new(part.clone(), fixed);
    let mut indexed = job.clone();
    indexed.operations[0].orientation = Some(
        serde_json::from_value(serde_json::json!({
            "kind":"rotary", "b":0.0
        }))
        .unwrap(),
    );
    let indexed = Document::new(part.clone(), indexed);
    let doc = Document::new(part, job);
    let mut registry = strategy::defaults();
    registry.register(OpKind::Facing, ConeFacing);
    let mut options = EngineOptions::default();
    options.strategies = Some(Arc::new(registry));
    let engine = Engine::new(options);
    let fixed = engine.plan(&fixed, &PlanControl::default()).unwrap();
    assert!(fixed.toolpaths("top").is_empty());
    assert!(fixed.planned().operation_outcomes.iter().any(|row| {
        row["status"] == "refused"
            && row["reason"]
                .as_str()
                .is_some_and(|s| s.contains("active rotary axes"))
    }));
    let pinned = engine.plan(&indexed, &PlanControl::default()).unwrap();
    assert!(pinned.toolpaths("top").is_empty());
    assert!(pinned.planned().operation_outcomes.iter().any(|row| {
        row["status"] == "refused"
            && row["reason"]
                .as_str()
                .is_some_and(|s| s.contains("fixed rotary orientation"))
    }));
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let cuts = plan
        .toolpaths("top")
        .iter()
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .flatten()
        .filter(|sample| sample.kind == MoveKind::Cut)
        .collect::<Vec<_>>();
    assert!(cuts.len() > 3, "warnings {:?}", plan.warnings());
    let last = cuts.last().unwrap();
    assert!(cuts[0].axis.angle_to(&last.axis) > 0.25);
    assert!(last.tip.z - cuts[0].tip.z > 0.5);
    for sample in cuts {
        let q = Cone.to_chart(sample.tip).unwrap();
        let lifted = Cone.lift(q, 0.0).unwrap();
        let radial = (sample.tip - CONE_ORIGIN)
            .truncate()
            .normalize()
            .extend(0.0);
        let expected_axis = Unit3::new(lifted.normal.get() + LEAD * Vec3::Z.cross(radial)).unwrap();
        assert!(sample.tip.distance(lifted.point) < 0.01, "{sample:?}");
        assert!(sample.axis.angle_to(&expected_axis) < 0.01, "{sample:?}");
        assert!(sample.axis.angle_to(&lifted.normal) > 0.08, "{sample:?}");
    }

    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .post(&doc, &plan, &verification, &Default::default())
        .unwrap();
    let [setup] = verification.setups() else {
        panic!("expected one replayed setup");
    };
    assert!(setup.posted());
    assert!(setup.stock().removed_volume_by_line().values().sum::<f64>() > 1.0);
    let [file] = posted.files.as_slice() else {
        panic!("expected one released NC program");
    };
    assert!(
        file.text
            .lines()
            .any(|line| line.starts_with("G1 ") && line.contains(" C"))
    );
}
