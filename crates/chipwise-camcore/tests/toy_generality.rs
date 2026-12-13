//! Generality slices using the same operation entry point for unrelated charts and machines.

#[path = "toy/contact_policy.rs"]
mod contact_policy;
#[path = "toy/freeform_normals.rs"]
mod freeform_normals;
#[path = "toy/gates.rs"]
mod gates;

use std::{
    f64::consts::{FRAC_PI_2, TAU},
    process::Command,
    sync::Mutex,
    time::Instant,
};

use chipwise_camcore::{
    axis::{AxisPolicy, LeadLean, MachineAdmissible, NormalToAxis},
    chart::{Chart, CylinderChart, PlaneChart},
    pattern::{LineDirection, ParallelLines},
    pipeline::{
        self, CollisionResponse, DirectRetractLinker, Linker, MoveFeeds, OpInput, PlanEnv,
        PlanError, PlanOptions, PlanWork, ResolvedPass,
    },
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, Chart as ChartFrame, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, Region2,
    Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_toolpath::{OpId, PoseSample, Span, ToolId, Toolpath};
use rayon::ThreadPoolBuilder;

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const SPHERE_RADIUS: f64 = 18.0;
const LOBE_RADIUS: f64 = 8.0;
const LEAD: f64 = 0.19;
const STEP: f64 = 0.012;
const LOBE_ARC: f64 = 0.18;
const LOBE_ARC_FACES: u32 = 580;
const BALL_RADIUS: f64 = 0.10;

fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    let id = FaceId(0);
    let face_of = vec![id; triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

// A sampled cap of the same analytic sphere everywhere in the machining
// region. Extra rows around the pass enclose the entire cutter footprint.
fn sphere() -> TriMesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let n = 205;
    // Contact follows the two narrow strips. Outside them the sampled
    // sphere only needs to cover the tool footprint and entry.
    let mut rows: Vec<_> = (0..=20).map(|i| 0.05 * f64::from(i)).collect();
    for center in [0.3, 0.7] {
        rows.retain(|y| (*y - center).abs() > 0.024);
        rows.extend((-3..=3).map(|i| center + 0.008 * f64::from(i)));
    }
    rows.sort_by(f64::total_cmp);
    for (iy, &y) in (0_u32..).zip(&rows) {
        for ix in 0..n {
            let x = (f64::from(ix) - f64::from(n - 1) / 2.0) * STEP;
            let z = (SPHERE_RADIUS * SPHERE_RADIUS - x * x - y * y).sqrt() - SPHERE_RADIUS;
            vertices.push(Point3::new(x, y, z));
            if ix > 0 && iy > 0 {
                let a = (iy - 1) * n + ix - 1;
                triangles.extend([[a, a + 1, a + n + 1], [a, a + n + 1, a + n]]);
            }
        }
    }
    mesh(vertices, triangles)
}

fn lobe_radius(x: f64, angle: f64) -> f64 {
    (LOBE_RADIUS + 0.45 * (2.0 * angle + 0.6).cos() - 0.24 * angle.sin()) * lobe_scale(x)
}

fn lobe_scale(x: f64) -> f64 {
    1.0 + 0.022 * x
}

// The offset lobes make a non-radial normal and the axial taper gives it
// a real component to remove. The cap and wall winding is outward.
fn lobe() -> TriMesh {
    let coarse_faces = 96;
    let n = LOBE_ARC_FACES + coarse_faces;
    let angles =
        (0..LOBE_ARC_FACES)
            .map(|i| -LOBE_ARC + 2.0 * LOBE_ARC * f64::from(i) / f64::from(LOBE_ARC_FACES))
            .chain((0..coarse_faces).map(|i| {
                LOBE_ARC + (TAU - 2.0 * LOBE_ARC) * f64::from(i) / f64::from(coarse_faces)
            }))
            .collect::<Vec<_>>();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for x in [-1.5, 1.5] {
        for &t in &angles {
            let (sin, cos) = t.sin_cos();
            let r = lobe_radius(x, t);
            vertices.push(Point3::new(x, -r * sin, r * cos));
        }
    }
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([[i, j, j + n], [i, j + n, i + n]]);
    }
    for i in 1..n - 1 {
        triangles.extend([[0, i + 1, i], [n, i + n, i + n + 1]]);
    }
    mesh(vertices, triangles)
}

fn assembly() -> Assembly {
    Assembly::new(
        Cutter::new(
            CutterShape::Ball {
                diameter: 2.0 * BALL_RADIUS,
            },
            0.22,
        )
        .unwrap(),
        AssemblyGeometry {
            stickout: 0.24,
            shank_diameter: 2.0 * BALL_RADIUS,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

struct Slice<'a> {
    model: &'a str,
    chart: &'a dyn Chart,
    region: &'a Region2,
    policy: &'a dyn AxisPolicy,
    part: &'a TriMesh,
    angle: f64,
    depth: f64,
}

// Capture the checked pieces passed to the ordinary linker so the tests
// can inspect contact and decisions without running the pipeline twice.
#[derive(Default)]
struct CapturePasses(Mutex<Vec<ResolvedPass>>);

impl Linker for CapturePasses {
    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
        *self.0.lock().unwrap() = passes.to_vec();
        DirectRetractLinker.link(passes, job, env)
    }
}

impl Slice<'_> {
    fn with_job<T: Send>(
        &self,
        threads: usize,
        run: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>) -> T + Send,
    ) -> T {
        let assembly = assembly();
        let bvh = Bvh::new(self.part);
        let mut scene = ClearanceScene::new();
        scene.add_part("coupon", self.part, 0.0, 0.0).unwrap();
        let model = profiles::named(self.model).unwrap();
        let setup = Setup::default();
        let admissible = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let pattern = ParallelLines {
            angle: self.angle,
            stepover: 0.4,
            direction: LineDirection::OneWay,
            extend: 0.0,
        };
        let job = OpInput {
            op: OpId("generality-slice".into()),
            tool: ToolId("ball-nose".into()),
            chart: self.chart,
            region: Some(self.region),
            pattern: &pattern,
            policy: self.policy,
            projection: chipwise_camcore::pipeline::Projection::ToolAxis,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: self.depth,
            feeds: MoveFeeds {
                cut: 120.0,
                lead: 100.0,
                plunge: 80.0,
                ramp: 100.0,
                link: 120.0,
                retract: 200.0,
                rapid: None,
            },
            clearance_margin: 1.25,
            parameters: Default::default(),
        };
        let mut env = PlanEnv {
            pose_obstacles: None,
            part: self.part,
            part_bvh: &bvh,
            scene: &scene,
            assembly: &assembly,
            admissible: &admissible,
            tolerance: BUDGET,
            stock: None,
            cancellation: Default::default(),
            progress: None,
        };
        ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| run(&job, &mut env))
    }

    fn check(&self) -> Vec<ResolvedPass> {
        let (one, path_one, work_one) = self.with_job(1, |job, env| {
            let (passes, path, work) = plan(job, env);
            assert_eq!(passes.len(), 2, "both rows must resolve without splits");
            for pass in &passes {
                assert!(pass.split_before.is_none() && pass.split_after.is_none());
                assert_eq!(pass.axis_decisions.len(), pass.samples.len());
                for (sample, decision) in pass.samples.iter().zip(&pass.axis_decisions) {
                    assert!(env.admissible.contains(sample.axis, 1e-10));
                    assert_eq!(sample.axis, decision.final_axis);
                }
            }
            standard_gates(&path, env);
            (passes, path, work)
        });
        let (many, path_many, work_many) = self.with_job(4, plan);
        assert_eq!(
            serde_json::to_vec(&one).unwrap(),
            serde_json::to_vec(&many).unwrap()
        );
        assert_eq!(
            serde_json::to_vec(&path_one).unwrap(),
            serde_json::to_vec(&path_many).unwrap()
        );
        assert_eq!(work_one, work_many);
        one
    }
}

fn plan(job: &OpInput<'_>, env: &mut PlanEnv<'_>) -> (Vec<ResolvedPass>, Toolpath, PlanWork) {
    let linker = CapturePasses::default();
    let (path, stats) =
        pipeline::plan_with_stats(job, env, &linker, &PlanOptions::default()).unwrap();
    (linker.0.into_inner().unwrap(), path.path, stats.work)
}

fn ball_center(sample: &PoseSample) -> Point3 {
    sample.tip + BALL_RADIUS * sample.axis.get()
}

fn ball_normal(sample: &PoseSample) -> Unit3 {
    Unit3::new(ball_center(sample) - sample.contact.unwrap().point).unwrap()
}

fn standard_gates(path: &Toolpath, env: &PlanEnv<'_>) {
    path.validate(&gates::validate_options(env.assembly, BUDGET))
        .unwrap();
    let fail = |gate, failure: gates::Witness| {
        panic!(
            "{gate} at span {}, sample {}, part tip {}",
            failure.span, failure.item, failure.tip
        )
    };
    if let Err(witness) = gates::gouge_limit(path, env.scene, env.assembly, BUDGET) {
        fail("Dense gouge", witness);
    }
    if let Err(witness) = gates::collision_clear(path, env.scene, env.assembly, BUDGET) {
        fail("Pose or swept clearance", witness);
    }
    if let Err(witness) = gates::rapid_clear(path, env.scene, env.assembly, BUDGET) {
        fail("Rapid clearance", witness);
    }
}

fn sphere_chart() -> PlaneChart {
    PlaneChart::new(
        Rigid::<ChartFrame, Part>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap(),
    )
}

fn sphere_region() -> Region2 {
    Region2::rectangle(Point2::new(-1.05, 0.11), Point2::new(1.05, 0.89)).unwrap()
}

#[test]
fn limits_split_sphere_contact_without_joining_across_the_gap() {
    use chipwise_camcore::{axis::Fixed, pipeline::SplitReason, select::Selection};

    let part = sphere();
    let chart = sphere_chart();
    let region = sphere_region();
    let slice = Slice {
        model: "xyz",
        chart: &chart,
        region: &region,
        policy: &Fixed(Unit3::Z),
        part: &part,
        angle: 0.0,
        depth: -0.055,
    };
    let slope = 0.028..=0.085;
    let height = -0.035..=-0.006;
    let selection = Selection {
        slope: Some((*slope.start(), *slope.end())),
        height: Some((*height.start(), *height.end())),
        ..Selection::default()
    };
    let run = |threads| {
        slice.with_job(threads, |job, env| {
            pipeline::resolve(&job.with_selection(&selection).as_input(), env).unwrap()
        })
    };
    let resolved = run(1);
    assert_eq!(resolved, run(4));
    assert!(
        resolved
            .passes
            .iter()
            .any(|pass| pass.split_after == Some(SplitReason::SlopeLimit))
    );
    assert!(
        resolved
            .passes
            .iter()
            .any(|pass| pass.split_after == Some(SplitReason::HeightLimit))
    );
    for pass in &resolved.passes {
        let reach: f64 = pass
            .samples
            .windows(2)
            .map(|pair| pair[0].tip.distance(pair[1].tip))
            .sum();
        assert!(reach >= 2.0 * BUDGET.share(ToleranceStage::Contact));
        for sample in &pass.samples {
            let contact = sample.contact.unwrap();
            assert!(slope.contains(&contact.normal.angle_to(&Unit3::Z)));
            assert!(height.contains(&contact.point.z));
        }
        let first = pass.samples.first().unwrap();
        let last = pass.samples.last().unwrap();
        if first.tip.y < 0.5 {
            assert!(first.tip.x.signum() == last.tip.x.signum());
        }
    }
}

#[test]
fn lead_lean_sphere_runs_on_table_and_head_chains() {
    let chart = sphere_chart();
    let region = sphere_region();
    let policy = LeadLean {
        lead: LEAD,
        lean: 0.0,
    };
    let part = sphere();
    let assembly = assembly();
    let lever = assembly.reach();
    let angle_tol = BUDGET.share(ToleranceStage::Orientation) / lever;
    for model in ["xyzac-table-table", "xyzbc-head-head", "xyzbc-head-table"] {
        let resolved = Slice {
            model,
            chart: &chart,
            region: &region,
            policy: &policy,
            part: &part,
            angle: 0.0,
            depth: -0.055,
        }
        .check();
        for pass in resolved {
            let first = pass.samples.first().unwrap();
            let last = pass.samples.last().unwrap();
            assert!(first.axis.angle_to(&last.axis) > 0.10);
            for sample in pass.samples {
                let contact = sample.contact.unwrap();
                let n = ball_normal(&sample).get();
                let feed = (Vec3::X - n * n.x).normalize();
                let expected = Unit3::new(n * LEAD.cos() + feed * LEAD.sin()).unwrap();
                assert!(
                    sample.axis.angle_to(&expected) <= angle_tol,
                    "lead direction at {} differs {:.6} rad from the ball-normal oracle",
                    sample.tip,
                    sample.axis.angle_to(&expected),
                );
                let analytic = Unit3::new(contact.point + Vec3::Z * SPHERE_RADIUS).unwrap();
                // A triangle normal can differ from the analytic sphere
                // normal by at most one diagonal grid cell at this radius.
                let mesh_normal_tol = 1.5 * STEP / SPHERE_RADIUS;
                assert!(contact.normal.angle_to(&analytic) <= mesh_normal_tol);
                assert!(
                    (sample.axis.angle_to(&analytic) - LEAD).abs() <= angle_tol,
                    "lead at {} is outside the orientation allocation against the true sphere",
                    sample.tip
                );
            }
        }
    }
}

#[test]
fn projected_normal_tracks_tapered_lobe_ring_slices() {
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, LOBE_RADIUS, Unit3::Z).unwrap();
    let region = Region2::rectangle(Point2::new(-0.36, -1.0), Point2::new(0.36, 1.0)).unwrap();
    let part = lobe();
    let resolved = Slice {
        model: "xyza-table",
        chart: &chart,
        region: &region,
        policy: &NormalToAxis { axis: Unit3::X },
        part: &part,
        angle: FRAC_PI_2,
        depth: 0.12,
    }
    .check();
    let angle_tol = BUDGET.share(ToleranceStage::Orientation) / assembly().reach();
    for pass in resolved {
        let first = pass.samples.first().unwrap().tip;
        let last = pass.samples.last().unwrap().tip;
        assert!(
            first.y > 0.0 && last.y < 0.0,
            "ring slice must cross the seam"
        );
        for sample in pass.samples {
            let contact = sample.contact.unwrap();
            let n = ball_normal(&sample).get();
            assert!(
                n.x.abs() > 0.1,
                "lobe fixture must exercise axial projection"
            );
            let projected = Unit3::new(Vec3::new(0.0, n.y, n.z)).unwrap();
            assert!(sample.axis.angle_to(&projected) <= angle_tol);
            assert!(sample.axis.get().x.abs() < 1e-12);
            let radial = Unit3::new(Vec3::new(0.0, contact.point.y, contact.point.z)).unwrap();
            let t = (-contact.point.y).atan2(contact.point.z);
            let (sin, cos) = t.sin_cos();
            let tangent = Vec3::new(0.0, -cos, -sin);
            let r = lobe_radius(contact.point.x, t);
            let dr_dt = (-0.9 * (2.0 * t + 0.6).sin() - 0.24 * cos) * lobe_scale(contact.point.x);
            let analytic = Unit3::new(radial.get() * r - tangent * dr_dt).unwrap();
            let mesh_normal_tol = 3.0 * LOBE_ARC / f64::from(LOBE_ARC_FACES);
            assert!(sample.axis.angle_to(&analytic) <= angle_tol + mesh_normal_tol);
        }
    }
}

#[test]
#[ignore = "reports LeadLean sphere resolution time and host load"]
fn lead_lean_sphere_timing() {
    let chart = sphere_chart();
    let region = sphere_region();
    let part = sphere();
    let policy = LeadLean {
        lead: LEAD,
        lean: 0.0,
    };
    let output = Command::new("uptime").output().unwrap();
    println!("{}", String::from_utf8_lossy(&output.stdout).trim());
    for model in ["xyzac-table-table", "xyzbc-head-head"] {
        let slice = Slice {
            model,
            chart: &chart,
            region: &region,
            policy: &policy,
            part: &part,
            angle: 0.0,
            depth: -0.055,
        };
        for threads in [1, 4] {
            let (count, elapsed) = slice.with_job(threads, |job, env| {
                let start = Instant::now();
                let resolved = pipeline::resolve(job, env).unwrap();
                let elapsed = start.elapsed();
                let count: usize = resolved.passes.iter().map(|pass| pass.samples.len()).sum();
                (count, elapsed)
            });
            let micros_per_sample = 1.0e6 * elapsed.as_secs_f64() / count as f64;
            println!(
                "{model}, {threads} workers, {count} samples: {micros_per_sample:.2} µs/sample"
            );
        }
    }
}
