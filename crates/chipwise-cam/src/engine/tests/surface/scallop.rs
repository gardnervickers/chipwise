//! Constant-cusp finishing through contact, linking, posting and replay.

use chipwise_camcheck::coupon::{
    blade::{AIRFOIL_FACES, BladeParams, prepared_ball_case},
    scallop::{self, BALL_RADIUS_MM, CUSP_MM, FACE, RIM_MM, Surface},
};
use chipwise_camcore::{
    axis::{AxisCtx, AxisRequest, PassPoint},
    chart::{ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
    link::{LeadStyle, StockLinking},
    select::Target,
};
use chipwise_geom::{GeomError, Vec2};
use chipwise_ops_surface::scallop::Scallop;

use super::*;
use crate::engine::{
    NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation,
    environment::{self, assembly, import_library},
    next_surface,
};

fn enforce_plan_budget() -> bool {
    std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1")
}

fn selected(faces: impl IntoIterator<Item = FaceId>, slope: Option<f64>) -> Selection {
    Selection {
        target: Target::Faces(faces.into_iter().collect()),
        slope: slope.map(|degrees| (0.0, degrees.to_radians())),
        ..Selection::default()
    }
}

#[test]
fn scallop_sphere_plan_budget_and_crest() {
    check_cusp(Surface::Sphere, false);
}

#[test]
fn scallop_45_degree_plane_crest() {
    check_cusp(Surface::Plane, false);
}

#[test]
fn scallop_lead_lean_on_an_oblique_chart() {
    let case = scallop::build(Surface::Plane).unwrap();
    let chart = chart(DQuat::from_rotation_x(std::f64::consts::FRAC_PI_4), 2.1);
    let policy = LeadLean {
        lead: 2.0_f64.to_radians(),
        lean: 1.0_f64.to_radians(),
    };
    let pattern = Scallop::new(&case.part, CUSP_MM).with_cusp_metric(&policy, None);
    let selection = selected(case.face_sets[FACE].iter().copied(), None);
    let op = operation(&case, "scallop-lead-lean", &chart, &pattern, &policy, -0.1);
    let op = op.with_selection(&selection);
    let path = verified(run_once(
        &case,
        &op.as_input(),
        "xyzbc-head-head",
        Setup::default(),
        &[FACE],
        OrderingMode::AsGiven,
    ));
    let mut axes = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::Simultaneous { samples, .. } => samples.as_slice(),
            _ => &[],
        })
        .filter(|sample| sample.kind == MoveKind::Cut)
        .map(|sample| sample.axis);
    let first = axes.next().expect("simultaneous scallop orientations");
    assert!(axes.any(|axis| axis.angle_to(&first) > 0.03));
}

#[test]
fn scallop_uniform_spacing_fails_spherical_crest_gate() {
    check_cusp(Surface::Sphere, true);
}

const SCALLOP_FINISH: &str = "scallop_finish";

#[test]
fn explicitly_registered_scallop_can_still_be_studied() {
    use crate::{
        Job, OperationTargets, Planner, SetupFixture, Stock, analyse_step,
        engine::{NextRegistry, environment::part_mesh},
    };
    use chipwise_toolpath::ValidateOptions;
    use serde_json::json;

    let part = analyse_step(crate::engine::tests::SAMPLE).unwrap();
    let mesh = part_mesh(&part).unwrap();
    let face = mesh
        .faces()
        .iter()
        .find(|face| {
            let indices = mesh.face_triangle_ranges(face.id);
            !indices.is_empty()
                && indices.iter().flat_map(|range| range.clone()).all(|i| {
                    mesh.triangle(i)
                        .unwrap()
                        .iter()
                        .all(|p| (p.z - part.bbox.max[2]).abs() < 1e-6)
                })
        })
        .expect("cube top face")
        .id;
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(
                    &part,
                    Job {
                        stock: Stock::grown([0.0, 0.0, 0.0], [0.0, 0.0, 0.04]),
                        default_setup_fixture: Some(SetupFixture::None),
                        ..Job::default()
                    },
                )
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let id = job
        .add_operation(
            SCALLOP_FINISH,
            "top",
            OperationTargets {
                faces: vec![u64::from(face.0)],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"max_cusp_height_mm": 0.05})).unwrap(),
        )
        .unwrap();
    let mut registry = NextRegistry::with_builtin_strategies();
    registry.register(
        SCALLOP_FINISH,
        crate::engine::next_surface::FinishingPlanner,
    );
    let planned = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    assert!(registry.supports(SCALLOP_FINISH));
    let path = registry.plan_operation(&planned, &id).unwrap();
    assert!(path.cutting_length() > 25.0);
    path.validate(&ValidateOptions {
        budget: ToleranceBudget::finishing()
            .scaled_to(planned.job.finish_tolerance_mm)
            .unwrap(),
        ..Default::default()
    })
    .unwrap();
}

const MOLD_FACES: [u32; 10] = [2, 6, 7, 8, 17, 18, 19, 20, 21, 22];

/// A ball scallop finish on the mold cavity through the app planner
/// measures its ridges. The mold measures over the nominal cusp, so the
/// spacing is not replanned.
#[test]
fn app_ball_scallop_measures_mold_ridges_without_replanning() {
    use crate::{Job, OperationTargets, Planner, SetupFixture, engine::NextRegistry};
    use serde_json::json;

    const CUSP_MM: f64 = 0.02;
    let part = crate::analyse_step(crate::engine::tests::MOLD).unwrap();
    let mut job = Planner::default()
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(
                    &part,
                    Job {
                        default_setup_fixture: Some(SetupFixture::None),
                        ..Job::default()
                    },
                )
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    // A long-reach 3 mm ball keeps its shank above the cavity.
    job.tool_library.tools.push(json!({
        "id":"mold-ball3-long", "name":"3 mm long-reach ball end mill", "number":64,
        "type":"ball_mill", "diameter":3.0, "flute_length":15.0, "shank_diameter":3.0,
        "overall_length":55.0, "stickout":22.0, "flutes":2, "tool_material":"carbide",
        "holder_length":35.0, "holder_diameter":16.0,
    }));
    let id = job
        .add_operation(
            SCALLOP_FINISH,
            "top",
            OperationTargets {
                faces: MOLD_FACES.map(u64::from).to_vec(),
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({
                "tool": "mold-ball3-long", "max_cusp_height_mm": CUSP_MM,
            }))
            .unwrap(),
        )
        .unwrap();
    let mut registry = NextRegistry::default();
    registry.register(SCALLOP_FINISH, MoldFloorRemnant);
    let planned = Planner::default()
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            &registry,
        )
        .unwrap();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.id == id)
        .unwrap();
    let path = registry.plan_operation(&planned, &id).unwrap();
    let tune = &operation.readouts["scallop"]["autoTune"];
    eprintln!(
        "mold ball scallop cutting length {:.1} mm, auto-tune {tune}",
        path.cutting_length()
    );
    assert!(tune.is_object(), "{operation:?}");
    assert!(
        tune["worstRidgeMm"].as_f64().unwrap() > 0.9 * CUSP_MM,
        "{tune}"
    );
    assert_eq!(tune["plans"], 1, "{tune}");
    assert_eq!(tune["targetCuspMm"], CUSP_MM, "{tune}");
}

// The production finishing planner, chained against a thin remnant over the
// recessed mold floor instead of the full stock block. The complete mold is
// retained for contact and clearance.
struct MoldFloorRemnant;

impl NextPlanner for MoldFloorRemnant {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let mesh = environment::part_mesh(input.part).unwrap();
        let library =
            import_library(&crate::effective_tool_library(input.job().raw()).unwrap()).unwrap();
        let floor = Aabb3::from_points(
            mesh.face_triangle_ranges(FaceId(8))
                .iter()
                .flat_map(|range| range.clone())
                .flat_map(|i| mesh.triangle(i).unwrap()),
        );
        let tolerance = ToleranceBudget::finishing()
            .scaled_to(input.job().finish_tolerance_mm())
            .unwrap();
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: floor.min - 0.10 * Vec3::Z,
                max: floor.max + 0.15 * Vec3::Z,
            }),
            tolerance.total(),
        )
        .unwrap();
        let machine = profiles::named("xyz").unwrap();
        let started = Instant::now();
        let planned = next_surface::FinishingPlanner.plan(input, &|op, link_options| {
            let tool = environment::tool_definition(&library, operation.raw(), &op.tool.0).unwrap();
            let assembly = assembly(&library, &tool).unwrap();
            let planned = draft_and_link(
                op,
                PlanInput {
                    part: &mesh,
                    fixtures: &[],
                    assembly: &assembly,
                    machine: &machine,
                    setup: &Setup::default(),
                    tolerance,
                    stock: &stock,
                    link_options,
                    cancellation: Default::default(),
                },
            )
            .map_err(|error| NextPlanError::Strategy {
                operation: operation.id().to_owned(),
                stage: "chain".into(),
                location: None,
                message: error.to_string(),
            })?;
            Ok(PlannedOperation::with_path(planned.path, op.allowance))
        });
        eprintln!(
            "mold ball scallop finishing plan {:.3} s",
            started.elapsed().as_secs_f64()
        );
        planned
    }
}

#[test]
fn scallop_mold_preview_plan_budget() {
    let part = crate::analyse_step(crate::engine::tests::MOLD).unwrap();
    let mesh = crate::engine::environment::part_mesh(&part).unwrap();
    let floor = FaceId(8);
    let bounds = Aabb3::from_points(
        mesh.face_triangle_ranges(floor)
            .iter()
            .flat_map(|range| range.clone())
            .flat_map(|i| mesh.triangle(i).unwrap()),
    );
    assert!((bounds.min.z - 23.0).abs() < 0.01, "{bounds:?}");
    // A thin remnant left over the recessed floor after roughing. The
    // complete mold is retained for the contact and clearance checks.
    let mut case = Case::from_mesh(
        "wp27/mold-cavity",
        "Mold cavity with roughed floor stock",
        mesh,
        StockShape::Box {
            min: (bounds.min - 0.10 * Vec3::Z).to_array(),
            max: (bounds.max + 0.15 * Vec3::Z).to_array(),
        },
    );
    case.tolerance_mm = 0.10;
    let mut ball = finishing_tool(ToolKind::BallEndmill);
    // The 1 mm ball fits the cavity blends. The 6 mm ball used for the
    // floor refinement mutation leaves broad bands on those blends.
    let radius = 0.5;
    ball.definition.geometry.diameter = Some(2.0 * radius);
    ball.definition.geometry.shank_diameter = Some(2.0 * radius);
    ball.definition.geometry.flute_length = Some(30.0);
    ball.definition.stickout = Some(40.0);
    case.tools.push(ball);
    case.face_sets.insert("floor".into(), [floor].into());
    let chart = chart(DQuat::IDENTITY, 100.0);
    let policy = Fixed(Unit3::Z);
    let pattern = Scallop::new(&case.part, 0.06).with_cusp_metric(&policy, None);
    let selection = selected(MOLD_FACES.map(FaceId), Some(50.0));
    let mut op = operation(&case, "scallop-mold", &chart, &pattern, &policy, 21.0);
    op.projection = Projection::ToolAxis;
    let op = op.with_selection(&selection);
    let op = op.as_input();
    let link_options = {
        let mut policy = links(OrderingMode::AsGiven);
        policy.schedule.ordering = OrderingMode::AsGiven;
        policy.stock.linking = StockLinking::Incoming;
        policy
    };
    let assembly = case.tools[0].assembly().unwrap();
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let StockShape::Box { min, max } = case.stock else {
        unreachable!()
    };
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        tolerance.total(),
    )
    .unwrap();
    let started = Instant::now();
    let planned = draft_and_link(
        &op,
        PlanInput {
            part: &case.part,
            fixtures: &[],
            assembly: &assembly,
            machine: &profiles::named("xyz").unwrap(),
            setup: &Setup::default(),
            tolerance,
            stock: &stock,
            link_options: link_options.clone(),
            cancellation: Default::default(),
        },
    );
    let elapsed = started.elapsed().as_secs_f64();
    let stats = pattern
        .diagnostics()
        .expect("mold scallop plan stage measurements");
    let field_guides = (stats.field_time + stats.guide_time).as_secs_f64();
    eprintln!(
        "mold scallop field+guides {field_guides:.3} s, preview plan {elapsed:.3} s, coverage {stats:?}"
    );
    if enforce_plan_budget() {
        assert!(field_guides < 0.8 && elapsed < 5.0);
    }
    let path = planned.unwrap().path;
    let sweep = SweptBall::from_path(&path, radius, 0.25);
    let mut areas = BTreeMap::<FaceId, (f64, f64)>::new();
    for face in MOLD_FACES.map(FaceId) {
        let (mut covered, mut area) = (0.0, 0.0);
        for i in case
            .part
            .face_triangle_ranges(face)
            .iter()
            .flat_map(|range| range.clone())
        {
            let normal = case.part.triangle_normal(i).unwrap();
            if normal.angle_to(&Unit3::Z) > 50.0_f64.to_radians() {
                continue;
            }
            let [a, b, c] = case.part.triangle(i).unwrap();
            let facet_area = case.part.triangle_area(i).unwrap();
            // Face 8's original facets are large enough for their vertices
            // to conceal a broad uncut interior in the unrefined field.
            let steps = (a.distance(b).max(b.distance(c)).max(c.distance(a)) / 0.25).ceil() as u32;
            let sample_area = facet_area / f64::from(steps * (steps + 1) / 2);
            for row in 0..steps {
                for column in 0..steps - row {
                    let p = a
                        + (b - a) * ((f64::from(row) + 1.0 / 3.0) / f64::from(steps))
                        + (c - a) * ((f64::from(column) + 1.0 / 3.0) / f64::from(steps));
                    area += sample_area;
                    if sweep.residual(p, normal).is_some() {
                        covered += sample_area;
                    }
                }
            }
        }
        areas.insert(face, (covered, area));
    }
    let total = areas.values().fold((0.0, 0.0), |(covered, area), (c, a)| {
        (covered + c, area + a)
    });
    let floor = areas[&floor];
    eprintln!(
        "mold cavity cutter coverage {:.3}/{:.3} mm², floor {:.3}/{:.3} mm²",
        total.0, total.1, floor.0, floor.1
    );
    assert!(total.0 >= 0.95 * total.1, "{areas:?}");
    assert!(floor.0 >= 0.95 * floor.1);
    verified(GateRun::run(&Slice {
        preparation: &[],
        case: &case,
        operation: &op,
        machine: "xyz",
        dialect: "iso-tcp",
        setup: Setup::default(),
        target_faces: &["floor".into()],
        spacing_mm: 0.12,
        link_options,
        assembly: None,
    }));
}

fn check_cusp(surface: Surface, uniform: bool) {
    let case = scallop::build(surface).unwrap();
    let chart = chart(DQuat::IDENTITY, 2.1);
    let policy = Fixed(Unit3::Z);
    let pattern = Scallop::new(&case.part, CUSP_MM);
    let pattern = if uniform {
        pattern.with_uniform_spacing((8.0 * BALL_RADIUS_MM * CUSP_MM).sqrt())
    } else {
        pattern.with_cusp_metric(&policy, None)
    };
    let selection = selected(case.face_sets[FACE].iter().copied(), None);
    let mut op = operation(&case, "scallop", &chart, &pattern, &policy, -1.2);
    op.projection = Projection::ToolAxis;
    let op = op.with_selection(&selection);
    let op = op.as_input();
    let ordering = OrderingMode::AsGiven;
    let path = if matches!(surface, Surface::Sphere) && !uniform {
        let started = Instant::now();
        let path = timed_plan(&case, &op, ordering, "xyz");
        let elapsed = started.elapsed().as_secs_f64();
        let stats = pattern
            .diagnostics()
            .expect("scallop plan stage measurements");
        let field_guides = (stats.field_time + stats.guide_time).as_secs_f64();
        eprintln!("sphere scallop field+guides {field_guides:.3} s, plan {elapsed:.3} s");
        if enforce_plan_budget() {
            assert!(field_guides < 0.5 && elapsed < 5.0);
        }
        path
    } else {
        timed_plan(&case, &op, ordering, "xyz")
    };
    let residual = SweptBall::from_path(&path, BALL_RADIUS_MM, 0.10);
    let measured = crests(surface, &residual);
    eprintln!(
        "{} uniform={uniform}: {} inter-pass crests [{:.6}, {:.6}] mm, {:.2}% in band, {:.2}% coverage, penetration {:.6} mm",
        case.id,
        measured.heights.len(),
        measured.heights.first().unwrap(),
        measured.heights.last().unwrap(),
        measured.in_band() * 100.0,
        measured.coverage * 100.0,
        measured.penetration,
    );
    assert!(measured.coverage >= 0.95);
    assert!(measured.penetration <= case.tolerance_mm);
    if uniform {
        assert!(
            measured.in_band() < 0.80,
            "uniform stepover passed the crest gate"
        );
    } else {
        assert!(
            measured.in_band() >= 0.95,
            "inter-pass crests fall outside ±20%"
        );
        verified(run(&case, &op, "xyz", Setup::default(), &[FACE], ordering));
    }
}

struct CrestReport {
    heights: Vec<f64>,
    coverage: f64,
    penetration: f64,
}

impl CrestReport {
    fn in_band(&self) -> f64 {
        let band = 0.8 * CUSP_MM..=1.2 * CUSP_MM;
        self.heights.iter().filter(|h| band.contains(h)).count() as f64 / self.heights.len() as f64
    }
}

fn crests(surface: Surface, sweep: &SweptBall) -> CrestReport {
    let mut heights = Vec::new();
    let mut covered = 0.0;
    let mut total = 0.0;
    let mut penetration: f64 = 0.0;
    for ray in 0..32 {
        let angle = TAU * (f64::from(ray) + 0.25) / 32.0;
        let mut previous = None::<(f64, u32)>;
        let mut maximum: f64 = f64::NEG_INFINITY;
        for i in 0..900 {
            let radius = RIM_MM * (f64::from(i) + 0.5) / 900.0;
            let (point, normal) = surface.point_normal(radius, angle);
            // Radial quadrature with the metric of the curve meridian.
            let weight = radius / normal.get().z;
            total += weight;
            let sample = sweep.residual(point, normal);
            if let Some((height, pass)) = sample {
                if height <= 2.0 * CUSP_MM {
                    covered += weight;
                }
                penetration = penetration.max(-height);
                if let Some((prior, prior_pass)) = previous
                    && prior_pass != pass
                {
                    // A maximum counts only where its bounding passes both
                    // sweep the ray. Tiny crossings can be subdivisions of
                    // one contour at a selection edge or a mesh vertex.
                    let crest = prior.max(height);
                    if crest >= CUSP_MM * 0.5 {
                        maximum = maximum.max(crest);
                    }
                }
                // Consecutive switches in a narrow overlap are one crest.
                if height < CUSP_MM * 0.5 && maximum.is_finite() {
                    heights.push(maximum);
                    maximum = f64::NEG_INFINITY;
                }
            }
            previous = sample;
        }
    }
    assert!(
        heights.len() >= 64,
        "found only {} bounded crests",
        heights.len()
    );
    heights.sort_by(f64::total_cmp);
    CrestReport {
        heights,
        coverage: covered / total,
        penetration,
    }
}

#[derive(Clone, Copy)]
struct BallSegment {
    start: Point3,
    end: Point3,
    direction: Vec3,
    length: f64,
    pass: u32,
}

struct SweptBall {
    radius: f64,
    limit: f64,
    cells: BTreeMap<(i32, i32), Vec<BallSegment>>,
}

impl SweptBall {
    fn from_path(path: &Toolpath, radius: f64, limit: f64) -> Self {
        let mut sweep = Self {
            radius,
            limit,
            cells: BTreeMap::new(),
        };
        for (axis, motion) in cuts(path) {
            let Curve3::Line { from, to } = motion.curve else {
                panic!("crest oracle requires linear canonical cuts");
            };
            let start = from + radius * axis.get();
            let end = to + radius * axis.get();
            let length = start.distance(end);
            let segment = BallSegment {
                start,
                end,
                length,
                direction: (end - start) / length,
                pass: motion.tag.pass.expect("cut pass provenance"),
            };
            let padding = Vec3::splat(radius + limit);
            let (x0, y0) = sweep.cell(start.min(end) - padding);
            let (x1, y1) = sweep.cell(start.max(end) + padding);
            for x in x0..=x1 {
                for y in y0..=y1 {
                    sweep.cells.entry((x, y)).or_default().push(segment);
                }
            }
        }
        sweep
    }

    fn cell(&self, p: Point3) -> (i32, i32) {
        (
            (p.x / self.radius).floor() as i32,
            (p.y / self.radius).floor() as i32,
        )
    }

    fn residual(&self, point: Point3, normal: Unit3) -> Option<(f64, u32)> {
        self.cells
            .get(&self.cell(point))?
            .iter()
            .filter_map(|segment| {
                let h = segment.contact(point, normal.get(), self.radius)?;
                (h.abs() <= self.limit).then_some((h, segment.pass))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

impl BallSegment {
    fn contact(self, point: Point3, normal: Vec3, radius: f64) -> Option<f64> {
        // Intersect the surface-normal line with the capsule swept by the ball.
        // Candidates come from the two end spheres and the finite cylinder.
        let quadratic = |offset: Vec3, ray: Vec3| {
            let a = ray.length_squared();
            let b = offset.dot(ray);
            let c = offset.length_squared() - radius.powi(2);
            let discriminant = b * b - a * c;
            (a > 1e-12 && discriminant >= 0.0).then(|| (-b - discriminant.sqrt()) / a)
        };
        let offset = point - self.start;
        let ray_along = normal.dot(self.direction);
        let offset_along = offset.dot(self.direction);
        let cylinder = quadratic(
            offset - offset_along * self.direction,
            normal - ray_along * self.direction,
        )
        .filter(|height| (0.0..=self.length).contains(&(offset_along + height * ray_along)));
        [
            quadratic(offset, normal),
            quadratic(point - self.end, normal),
            cylinder,
        ]
        .into_iter()
        .flatten()
        .min_by(f64::total_cmp)
    }
}

// The chart expresses the continuous normal field of the analytic blade as
// well as its unwrapped section angle. Contact still resolves on the mesh.
struct BladeChart(BladeParams);

impl ChartGeometry for BladeChart {
    fn to_chart(&self, point: Point3) -> Result<Point2, GeomError> {
        let station = (point.z / self.0.span_mm).clamp(0.0, 1.0);
        Ok(Point2::new(station, self.0.section_angle(station, point)))
    }

    fn lift(&self, location: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let normal = self.0.normal(location.x, location.y);
        let at = |p: Point2| self.0.surface(p.x, p.y) + depth * self.0.normal(p.x, p.y).get();
        let step = 1e-5;
        let du = (at(location + Vec2::X * step) - at(location - Vec2::X * step)) / (2.0 * step);
        let dv = (at(location + Vec2::Y * step) - at(location - Vec2::Y * step)) / (2.0 * step);
        Ok(ChartPoint {
            point: at(location),
            normal,
            metric: Metric2 {
                uu: du.length_squared(),
                uv: du.dot(dv),
                vv: dv.length_squared(),
            },
        })
    }
}

impl Chart for BladeChart {
    fn nominal_axis(&self, location: Point2, _: f64) -> Result<Unit3, GeomError> {
        Ok(self.0.normal(location.x, location.y))
    }

    fn lift_polyline(&self, _: &Polyline2, _: f64, _: f64) -> Result<LiftedPolyline, GeomError> {
        unreachable!("scallop supplies part-frame blade guides")
    }
}

// The analytic chart is the coupon's normal reference. Contact location
// and collision checks still run against the full tessellated part.
struct ChartLeadLean(LeadLean);

impl AxisPolicy for ChartLeadLean {
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        self.0.axis(at, ctx)
    }
}

#[test]
#[ignore = "prepared AC/ISO finish exceeds 1800 s at 2353.62 s exact-stop and 2973.02 s jerk-limited"]
fn scallop_blade_lead_lean_posts_and_replays() {
    let mut case = prepared_ball_case().unwrap();
    // The authored Ball4 finish is replaced by the scallop under test.
    let (_, preparation) = case.operations.split_last().unwrap();
    case.cusp.clear();
    let chart = BladeChart(BladeParams::default());
    let policy = ChartLeadLean(LeadLean {
        lead: 2.0_f64.to_radians(),
        lean: -5.0_f64.to_radians(),
    });
    // The framework's chart silhouette requires orthogonal chart metrics.
    // The twisted blade supplies a part-frame airfoil patch directly while
    // the full solid remains in the framework's contact and clearance scene.
    let faces: Vec<_> = AIRFOIL_FACES
        .iter()
        .flat_map(|name| case.face_sets[*name].iter().copied())
        .collect();
    let airfoil = chipwise_geom::region::restrict_faces(&case.part, &faces)
        .materialize(&case.part)
        .unwrap();
    let pattern = Scallop::new(&airfoil, 0.08)
        .with_cusp_metric(&policy, None)
        .with_smoothed_contact_guides();
    let mut op = operation(&case, "scallop-blade", &chart, &pattern, &policy, 0.0);
    op.allowance = 0.015;
    op.feeds.cut = 600.0;
    op.collision_response = CollisionResponse::TiltAway {
        max_tilt: 20.0_f64.to_radians(),
        directions: 8,
    };
    // Enter and leave the remaining finishing allowance on fed ramps.
    let ramp = LeadStyle::Ramp {
        length: 1.5,
        angle: 35.0_f64.to_radians(),
    };
    let report = GateRun::run(&Slice {
        preparation,
        case: &case,
        operation: &op,
        machine: "xyzac-table-table",
        dialect: "iso-tcp",
        setup: Setup::default(),
        target_faces: &AIRFOIL_FACES.map(str::to_owned),
        spacing_mm: 0.22,
        link_options: {
            let mut policy = links(OrderingMode::AsGiven);
            policy.stock.linking = StockLinking::Incoming;
            policy.stock.allow_rapids_inside_stock_bound = true;
            policy.leads.cutting = true;
            policy.leads.inbound = vec![ramp, LeadStyle::None];
            policy.leads.outbound = vec![ramp, LeadStyle::None];
            policy
        },
        assembly: None,
    });
    if let Some(lowered) = &report.lowered {
        let mut by_kind = BTreeMap::<_, (usize, f64)>::new();
        for motion in lowered.moves() {
            let (count, seconds) = by_kind.entry(format!("{:?}", motion.semantic)).or_default();
            *count += 1;
            *seconds += motion.achievable_duration_s();
        }
        eprintln!("blade scallop achievable time by move kind: {by_kind:?}");
    }
    verified(report);
}

mod research_levels {
    use crate::Planned;
    include!("../../../../tests/support/level_share.rs");
}

#[test]
fn steep_and_shallow_moves_cutting_to_levels_as_the_crossover_drops() {
    use crate::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};
    use serde_json::json;
    let mut registry = NextRegistry::with_builtin_strategies();
    registry.register(
        crate::spec::OpKind::SteepShallowFinish.as_str(),
        crate::engine::next_surface::FinishingPlanner,
    );
    let part = analyse_step(include_bytes!(
        "../../../../../../cam/fixtures/coupons/dome.step"
    ))
    .unwrap();
    // The suggested job, unplanned and switched off, with only the new finish
    // on the dome coupon's cap: level at the apex and about 32° at the rim, so
    // a 60° crossover leaves it all to the rows and a 30° one puts the rim on
    // levels.
    let mut job = Planner::default()
        .plan_preview_with_registry(
            &part,
            Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let shares: Vec<_> = [60.0, 30.0]
        .into_iter()
        .map(|crossover| {
            let mut job = job.clone();
            let id = job
                .add_operation(
                    "steepShallow",
                    "top",
                    OperationTargets {
                        // Face 6 is the spherical cap.
                        faces: vec![6],
                        ..Default::default()
                    },
                    None,
                    serde_json::from_value(json!({"crossover_slope_deg": crossover})).unwrap(),
                )
                .unwrap();
            let planned = Planner::default()
                .plan_preview_with_registry(&part, job, &registry)
                .unwrap();
            let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
            let outcome = outcomes
                .as_array()
                .unwrap()
                .iter()
                .find(|outcome| outcome["id"] == id.as_str())
                .unwrap();
            assert_eq!(outcome["status"], "planned", "{outcome}");
            research_levels::level_share(&planned, &id)
        })
        .collect();
    assert!(
        shares[0] < shares[1],
        "level share at 60° and 30°: {shares:?}"
    );
}
