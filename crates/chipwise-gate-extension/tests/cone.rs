use std::f64::consts::TAU;

use chipwise_camcheck::{Case, Fixture, ToolDefinition};
use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, PassPoint},
    chart::{Chart, ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
    link::LinkOptions,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::{
    ToolPose,
    level::{AxisField, Fibre, FibreDirection, LevelContact},
};
use chipwise_cutter::{
    Assembly, AssemblyGeometry, Cutter, CutterShape, Profile, ProfilePoint, ProfileSegment,
    SegmentRole,
};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{
    Aabb3, Bvh, FaceId, GeomError, Point2, Point3, Polyline2, Unit3, Vec2, Vec3,
    tolerance::ToleranceBudget,
};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId};
use chipwise_tools::{Geometry, Tool, ToolKind};

mod voxel;

const RADIUS: f64 = 2.0;
const RADIAL_RATE: f64 = -0.8;
const AXIAL_RATE: f64 = 0.6;
const STOCK_HALF_Y: f64 = 0.4;
const DEPTH: f64 = 0.0;
const BUDGET: ToleranceBudget = ToleranceBudget::roughing();
const TEST_RING: Ring = Ring {
    meridian: 0.25,
    azimuth: [-2.4, 2.4],
};

/// A right cone whose coordinates are slant distance and arc length at the
/// reference radius. Depth offsets along the cone normal.
struct ConeChart;

impl ConeChart {
    fn radius(q: Point2, depth: f64) -> f64 {
        RADIUS + q.x * RADIAL_RATE + depth * AXIAL_RATE
    }

    fn chord_bound(from: Point2, to: Point2, depth: f64) -> f64 {
        let delta = to - from;
        let sweep = (delta.y / RADIUS).abs();
        let radius = Self::radius(from, depth).max(Self::radius(to, depth));
        // The linear interpolation error is at most max |p''| / 8.
        (radius * sweep * sweep + 2.0 * (delta.x * RADIAL_RATE).abs() * sweep) / 8.0
    }
}

impl ChartGeometry for ConeChart {
    fn to_chart(&self, point: Point3) -> Result<Point2, GeomError> {
        let radius = point.truncate().length();
        let q = Point2::new(
            (radius - RADIUS) * RADIAL_RATE + point.z * AXIAL_RATE,
            point.y.atan2(point.x).rem_euclid(TAU) * RADIUS,
        );
        if radius > 0.0 && q.is_finite() {
            Ok(q)
        } else {
            Err(GeomError::Degenerate {
                what: "cone inverse",
                value_mm: radius,
            })
        }
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let radius = Self::radius(q, depth);
        let (sin, cos) = (q.y.rem_euclid(TAU * RADIUS) / RADIUS).sin_cos();
        let radial = Vec3::new(cos, sin, 0.0);
        let point = radial * radius + Vec3::Z * (q.x * AXIAL_RATE - depth * RADIAL_RATE);
        if !point.is_finite() {
            return Err(GeomError::NonFinite { what: "cone lift" });
        }
        if radius <= 0.0 {
            return Err(GeomError::Degenerate {
                what: "cone level at or past the apex",
                value_mm: radius,
            });
        }
        Ok(ChartPoint {
            point,
            normal: Unit3::new(radial * AXIAL_RATE - Vec3::Z * RADIAL_RATE)
                .expect("cone normal is nonzero"),
            metric: Metric2 {
                uu: 1.0,
                uv: 0.0,
                vv: (radius / RADIUS).powi(2),
            },
        })
    }

    fn period(&self) -> Option<Vec2> {
        Some(Vec2::new(0.0, RADIUS * TAU))
    }

    fn lift_speed_bound(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        // The radius is affine and positive, so stretch peaks at an endpoint.
        let delta = to - from;
        Ok(Some(
            self.metric(from, depth)?
                .length(delta)
                .max(self.metric(to, depth)?.length(delta)),
        ))
    }
}

impl Chart for ConeChart {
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
            // Leave room for rounding when a subdivision hits the limit exactly.
            let pieces = (Self::chord_bound(from, to, depth) / tolerance)
                .sqrt()
                .floor()
                + 1.0;
            if !pieces.is_finite() || pieces > 100_000.0 {
                return Err(GeomError::OutOfRange {
                    what: "cone lift subdivisions",
                    value: pieces,
                    min: 1.0,
                    max: 100_000.0,
                });
            }
            let pieces = pieces as usize;
            let mut previous = from;
            for i in 1..=pieces {
                let q = if i == pieces {
                    to
                } else {
                    from.lerp(to, i as f64 / pieces as f64)
                };
                let lifted = self.lift(q, depth)?;
                chord_bound_mm = chord_bound_mm.max(Self::chord_bound(previous, q, depth));
                vertices.push((q, lifted));
                previous = q;
            }
        }
        if chord_bound_mm > tolerance {
            return Err(GeomError::OutOfRange {
                what: "cone chord bound",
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

/// Follow the cone normal with a small positive lead along travel.
struct LeadNormal;

impl AxisPolicy for LeadNormal {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let desired = Unit3::new(at.chart_normal.get() + 0.12 * at.feed_direction.get())
            .expect("the lead is shorter than the normal");
        AxisRequest::new(desired, AxisFreedom::Exact)
    }
}

#[derive(Clone, Copy)]
struct Ring {
    meridian: f64,
    azimuth: [f64; 2],
}

impl Ring {
    fn passes(
        self,
        ctx: &PatternCtx<'_>,
        intervals: impl IntoIterator<Item = [f64; 2]>,
    ) -> Result<Vec<Pass>, PlanError> {
        intervals
            .into_iter()
            .enumerate()
            .map(|(id, [from, to])| {
                let path = Polyline2::new(vec![
                    Point2::new(self.meridian, from),
                    Point2::new(self.meridian, to),
                ])
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                })?;
                Ok(Pass::chart_polyline(
                    PassInfo::cut(id as u32, ctx.depth),
                    path,
                ))
            })
            .collect()
    }
}

/// A fixture with a prescribed chart interval and no stock or contact queries.
struct AuthoredRing(Ring);

impl Pattern for AuthoredRing {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        self.0.passes(ctx, [self.0.azimuth])
    }
}

struct RingSections {
    /// Ordered intervals of remaining stock on the ring.
    stock: Vec<[f64; 2]>,
    /// Retained-part forbidden intervals for the ring tip and axis field.
    contact: Fibre,
}

impl RingSections {
    fn cut_intervals(self, [start, end]: [f64; 2]) -> Result<Vec<[f64; 2]>, &'static str> {
        if !self.contact.unresolved.is_empty() {
            return Err("cone contact fibre has uncertified intervals");
        }
        let mut free = Vec::new();
        let mut cursor = start;
        for [low, high] in self.contact.blocked {
            if low >= end {
                break;
            }
            if cursor < low {
                free.push([cursor, low]);
            }
            cursor = cursor.max(high);
        }
        if cursor < end {
            free.push([cursor, end]);
        }
        // Keep the free run-in and run-out around material that needs cutting.
        free.retain(|[a, b]| self.stock.iter().any(|[low, high]| a < high && low < b));
        Ok(free)
    }
}

struct MaterialRing<'a> {
    ring: Ring,
    contact: &'a LevelContact<'a>,
    policy: &'a dyn AxisPolicy,
}

impl Pattern for MaterialRing<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let pattern_error = |reason| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                reason,
            )
        };
        let stock = ctx
            .stock
            .ok_or_else(|| pattern_error("A material-selected ring requires incoming stock"))?;
        let intervals = ring_sections(
            ctx.chart,
            stock,
            self.contact,
            self.policy,
            &AxisCtx {
                cutter: ctx.cutter,
                tolerance: ctx.tolerance,
                env: None,
            },
            ctx.depth,
            self.ring,
        )
        .and_then(|sections| sections.cut_intervals(self.ring.azimuth))
        .map_err(pattern_error)?;
        self.ring.passes(ctx, intervals)
    }
}

fn ring_sections(
    chart: &dyn Chart,
    stock: &dyn StockView,
    contact: &LevelContact<'_>,
    policy: &dyn AxisPolicy,
    axis_ctx: &AxisCtx<'_>,
    depth: f64,
    ring: Ring,
) -> Result<RingSections, &'static str> {
    let stock = stock
        .material_intervals_on(chart, depth, ring.meridian, ring.azimuth, 0.01)
        .map_err(|_| "cone stock fibre query failed")?;
    let axis = |q: Point2, at: ChartPoint| {
        let tangent =
            Unit3::new(Vec3::new(-at.point.y, at.point.x, 0.0)).ok_or(GeomError::Degenerate {
                what: "cone ring tangent",
                value_mm: 0.0,
            })?;
        let point = PassPoint {
            guide: at.point,
            guide_parameter: (q.y - ring.azimuth[0]) * at.metric.vv.sqrt(),
            pass: PassInfo::cut(0, depth),
            previous_axis: None,
            tip: None,
            chart_point: Some(q),
            chart_normal: at.normal,
            feed_direction: tangent,
            contact_normal: None,
        };
        Ok(policy.axis(&point, axis_ctx).desired)
    };
    // LeadNormal co-rotates with the normal and feed tangent about Z.
    let axis_field = AxisField::Varying {
        axis: &axis,
        max_angular_rate: 1.0 / RADIUS,
    };
    let contact = contact
        .chart_fibre(
            chart,
            depth,
            axis_field,
            FibreDirection::Y,
            ring.meridian,
            ring.azimuth,
        )
        .map_err(|_| "cone retained-part fibre query failed")?;
    Ok(RingSections { stock, contact })
}

fn fixture() -> (Case, AnalyticStock, Assembly) {
    let min = Point3::new(-3.0, -STOCK_HALF_Y, -1.0);
    let top = Point3::new(3.0, STOCK_HALF_Y, 0.0);
    let max = Point3::new(3.0, STOCK_HALF_Y, 0.3);
    let part = Fixture::box_from_bounds("cone test plate", min, top)
        .unwrap()
        .mesh;
    let mut case = Case::from_mesh(
        "extension/cone-ring",
        "Cone ring across stock on a plate",
        part,
        StockShape::Box {
            min: min.to_array(),
            max: max.to_array(),
        },
    );
    case.face_sets.insert("top".into(), [FaceId(1)].into());
    case.tools.push(ToolDefinition {
        definition: Tool {
            id: "generic-ball".into(),
            kind: ToolKind::BallEndmill,
            geometry: Geometry {
                diameter: Some(1.0),
                flute_length: Some(2.0),
                shank_diameter: Some(1.0),
                ..Geometry::default()
            },
            stickout: Some(6.0),
            ..Tool::default()
        },
        tool_number: 1,
        holder: None,
    });
    let stock = AnalyticStock::new(StockBlank::Box(Aabb3 { min, max }), 0.01).unwrap();
    let profile = Profile::new(vec![
        ProfileSegment::Arc {
            start: ProfilePoint::new(0.0, 0.0),
            end: ProfilePoint::new(0.5, 0.5),
            center: ProfilePoint::new(0.0, 0.5),
            ccw: true,
            role: SegmentRole::Cutting,
        },
        ProfileSegment::Line {
            start: ProfilePoint::new(0.5, 0.5),
            end: ProfilePoint::new(0.5, 2.0),
            role: SegmentRole::Cutting,
        },
    ])
    .unwrap();
    let generic = Assembly::new(
        Cutter::new(CutterShape::Generic(profile), 2.0).unwrap(),
        AssemblyGeometry {
            stickout: 6.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: Some(6.0),
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    // Replay only supports named tools. Verify the catalog ball models exactly
    // the same cutter and assembly as the Generic used for planning.
    let replay = case.tools[0].assembly().unwrap();
    assert_eq!(generic.profile(), replay.profile());
    assert_eq!(generic.gauge_length(), replay.gauge_length());
    (case, stock, generic)
}

#[test]
fn cone_lift_generic_contact_and_stock_point_queries() {
    let (case, stock, assembly) = fixture();
    assert!(matches!(assembly.cutter().shape(), CutterShape::Generic(_)));
    let bvh = Bvh::new(&case.part);
    let contact = LevelContact::new(&bvh, assembly.cutter(), 0.0, &BUDGET).unwrap();
    let [start, end] = TEST_RING
        .azimuth
        .map(|v| Point2::new(TEST_RING.meridian, v));
    let path = Polyline2::new(vec![start, end]).unwrap();
    let lifted = ConeChart.lift_polyline(&path, DEPTH, 0.001).unwrap();
    assert!(lifted.vertices.len() > 2);
    assert!(lifted.chord_bound_mm <= 0.001);
    for edge in lifted.vertices.windows(2) {
        let [(a, first), (b, second)] = [edge[0], edge[1]];
        let midpoint = ConeChart.lift(a.lerp(b, 0.5), DEPTH).unwrap().point;
        assert!(midpoint.distance(first.point.lerp(second.point, 0.5)) <= lifted.chord_bound_mm);
    }

    let mut axes = Vec::new();
    let mut guide_parameter = 0.0;
    let mut previous = lifted.vertices[0].1.point;
    for (q, at) in lifted.vertices {
        guide_parameter += previous.distance(at.point);
        previous = at.point;
        let inverse = ConeChart.unwrap_near(ConeChart.to_chart(at.point).unwrap(), q);
        assert!(inverse.distance(q) < 1e-12);
        let axis = LeadNormal
            .axis(
                &PassPoint {
                    guide: at.point,
                    guide_parameter,
                    pass: PassInfo::cut(0, DEPTH),
                    previous_axis: None,
                    tip: None,
                    chart_point: Some(q),
                    chart_normal: at.normal,
                    feed_direction: Unit3::new(Vec3::new(-at.point.y, at.point.x, 0.0)).unwrap(),
                    contact_normal: None,
                },
                &AxisCtx {
                    cutter: assembly.cutter(),
                    tolerance: &BUDGET,
                    env: None,
                },
            )
            .desired;
        axes.push(axis);
        let in_stock = at.point.y.abs() <= STOCK_HALF_Y;
        assert_eq!(stock.occupied(at.point).unwrap().inside, in_stock);
        assert!(
            !contact
                .blocked_at(ToolPose {
                    tip: at.point,
                    axis
                })
                .unwrap()
        );
        if in_stock {
            assert!(
                contact
                    .blocked_at(ToolPose {
                        tip: at.point - 0.5 * Vec3::Z,
                        axis,
                    })
                    .unwrap()
            );
        }
    }
    assert!(axes[0].angle_to(axes.last().unwrap()) > 0.4);
}

#[test]
fn ring_passes_keep_free_runs_containing_stock() {
    let sections = RingSections {
        stock: vec![[-0.6, -0.4], [0.5, 0.7]],
        contact: Fibre {
            blocked: vec![[-0.5, 0.1], [0.3, 0.4]],
            unresolved: vec![],
        },
    };
    assert_eq!(
        sections.cut_intervals([-0.8, 0.8]).unwrap(),
        vec![[-0.8, -0.5], [0.4, 0.8]],
    );
    let uncertain = RingSections {
        stock: vec![[-0.8, 0.8]],
        contact: Fibre {
            blocked: vec![],
            unresolved: vec![[0.5, 0.8]],
        },
    };
    assert!(uncertain.cut_intervals([-0.8, 0.8]).is_err());
}

#[test]
fn authored_cone_ring_through_posted_replay() {
    let (case, _, assembly) = fixture();
    let report = verify_ring(&case, &assembly, &AuthoredRing(TEST_RING))
        .expect("authored cone ring should pass the shared gate");
    assert!(report.canonical.unwrap().spans.iter().any(|span| {
        matches!(span, Span::Simultaneous { samples, .. }
            if samples.windows(2).any(|pair|
                pair[1].kind == MoveKind::Cut && pair[0].axis.angle_to(&pair[1].axis) > 1e-4))
    }));
}

#[test]
fn stock_selected_cone_ring_through_posted_replay() {
    let (case, _, assembly) = fixture();
    let bvh = Bvh::new(&case.part);
    let contact = LevelContact::new(&bvh, assembly.cutter(), 0.0, &BUDGET).unwrap();
    let pattern = MaterialRing {
        ring: TEST_RING,
        contact: &contact,
        policy: &LeadNormal,
    };
    verify_ring(&case, &assembly, &pattern)
        .expect("stock-selected cone ring should pass the shared gate");
}

fn verify_ring(case: &Case, assembly: &Assembly, pattern: &dyn Pattern) -> Result<GateRun, String> {
    verify_ring_on(case, assembly, pattern, None)
}

fn verify_ring_on(
    case: &Case,
    assembly: &Assembly,
    pattern: &dyn Pattern,
    stock: Option<&dyn StockView>,
) -> Result<GateRun, String> {
    let operation = OpInput {
        op: OpId("cone-ring".into()),
        tool: ToolId(case.tools[0].id().into()),
        chart: &ConeChart,
        region: None,
        pattern,
        policy: &LeadNormal,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: DEPTH,
        feeds: MoveFeeds {
            cut: 100.0,
            lead: 80.0,
            plunge: 40.0,
            ramp: 60.0,
            link: 100.0,
            retract: 100.0,
            rapid: None,
        },
        clearance_margin: 3.0,
        parameters: Default::default(),
    };
    let run = Slice {
        preparation: &[],
        case,
        operation: &operation,
        machine: "xyzbc-head-head",
        dialect: "iso-tcp",
        setup: Default::default(),
        target_faces: &["top".into()],
        spacing_mm: 0.15,
        link_options: LinkOptions::default(),
        assembly: Some(assembly),
    };
    match stock {
        Some(stock) => GateRun::verify_with_stock(&run, stock),
        None => GateRun::verify_twice(&run),
    }
}

/// The stock-selected ring planned and linked against a stock model that
/// lives in this crate, then through the same posted replay and gates.
#[test]
fn stock_selected_cone_ring_plans_against_an_outside_stock_model() {
    let (case, analytic, assembly) = fixture();
    let StockBlank::Box(blank) = analytic.blank() else {
        unreachable!("the fixture stock is a box")
    };
    let stock = voxel::VoxelStock::new(blank, 0.05);
    let bvh = Bvh::new(&case.part);
    let contact = LevelContact::new(&bvh, assembly.cutter(), 0.0, &BUDGET).unwrap();
    let pattern = MaterialRing {
        ring: TEST_RING,
        contact: &contact,
        policy: &LeadNormal,
    };
    let outside = verify_ring_on(&case, &assembly, &pattern, Some(&stock))
        .expect("the ring should pass the shared gate on the voxel stock");
    let builtin = verify_ring(&case, &assembly, &pattern).unwrap();
    assert_eq!(outside.canonical, builtin.canonical);
    assert_eq!(outside.posted_text, builtin.posted_text);
    // A snapshot that is not the case blank is refused before planning.
    let mut larger = blank;
    larger.max.z += 1.0;
    let misuse = verify_ring_on(
        &case,
        &assembly,
        &pattern,
        Some(&voxel::VoxelStock::new(larger, 0.05)),
    );
    assert!(
        misuse.is_err_and(|error| error.contains("reaches outside the case blank")),
        "a planning stock taller than the blank should be refused"
    );
}
