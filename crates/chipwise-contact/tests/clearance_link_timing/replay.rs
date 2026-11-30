use std::{hint::black_box, io::Read, time::Instant};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, ContactError, LinearMove, PoseCurve, SweepOptions,
    SweepStatus, SweptReport, ToolPose, swept_clearance, swept_gouge,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Curve3, Part, Point3, PointIn, Rigid, TriMesh, Unit3, Vec3, glam::DQuat};
use flate2::read::GzDecoder;
use serde::{Deserialize, de::DeserializeOwned};

const BALL_RADIUS: f64 = 3.0;

#[derive(Deserialize)]
struct Fixture {
    up: Vec<RecordedQuery>,
    tilted: Vec<RecordedQuery>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RecordedQuery {
    SweptClearance(RecordedSweep),
    SweptGouge(RecordedSweep),
    PathClear(RecordedPath),
}

impl RecordedQuery {
    fn name(&self) -> &'static str {
        match self {
            Self::SweptClearance(_) => "swept_clearance",
            Self::SweptGouge(_) => "swept_gouge",
            Self::PathClear(_) => "path_clear",
        }
    }

    fn with_tilt(mut self, axis: Unit3, lift: &Rigid<Part, Part>) -> Self {
        match &mut self {
            Self::SweptClearance(sweep) | Self::SweptGouge(sweep) => {
                sweep.motion.axis = axis;
                sweep.motion.curve = sweep.motion.curve.transformed(lift);
                sweep.evaluations = None;
            }
            Self::PathClear(path) => {
                for (tip, direction) in &mut path.poses {
                    *tip = lift.apply_point(PointIn::new(*tip)).into_inner();
                    *direction = axis;
                }
            }
        }
        self
    }
}

#[derive(Clone, Deserialize)]
struct RecordedSweep {
    #[serde(flatten)]
    motion: LinkMotion,
    options: Options,
    status: Status,
    evaluations: Option<usize>,
}

impl RecordedSweep {
    fn check<R>(
        &self,
        report: Result<SweptReport<R>, ContactError>,
        orientation: &str,
        kind: &str,
        index: usize,
    ) -> usize {
        let report = report.unwrap_or_else(|error| {
            panic!("{orientation} {kind} at fixture index {index}: {error}")
        });
        let actual = match report.status {
            SweepStatus::Clear => Status::Clear,
            SweepStatus::Violation { .. } => Status::Violation,
            SweepStatus::Unknown { .. } => Status::Unknown,
        };
        assert_eq!(
            actual, self.status,
            "{orientation} {kind} at fixture index {index}"
        );
        if let Some(recorded) = self.evaluations {
            assert!(
                report.evaluations <= recorded,
                "{orientation} {kind} at fixture index {index} used {} evaluations versus {recorded} recorded",
                report.evaluations,
            );
        }
        report.evaluations
    }
}

#[derive(Clone, Copy, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Clear,
    Violation,
    Unknown,
}

#[derive(Clone, Deserialize)]
struct RecordedPath {
    poses: Vec<(Point3, Unit3)>,
    bounds: Vec<f64>,
    options: Options,
    failed: Option<usize>,
}

#[derive(Clone, Copy, Deserialize)]
struct Options(f64, f64, usize);

impl From<Options> for SweepOptions {
    fn from(Options(tolerance, required_margin, max_evaluations): Options) -> Self {
        Self {
            tolerance,
            required_margin,
            max_evaluations,
        }
    }
}

// Same normalized pose and travel rule as camcore's link::check::Motion.
#[derive(Clone, Deserialize)]
struct LinkMotion {
    axis: Unit3,
    curve: Curve3,
}

impl PoseCurve for LinkMotion {
    fn pose(&self, s: f64) -> ToolPose {
        ToolPose {
            tip: self.curve.point_at(s * self.curve.length()),
            axis: self.axis,
        }
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        let residual = if matches!(self.curve, Curve3::Line { .. }) {
            0.0
        } else {
            2.0e-8
        };
        (self.curve.length() + residual) * (s1 - s0).abs()
    }
}

fn decode<T: DeserializeOwned>(compressed: &[u8]) -> T {
    let mut json = Vec::new();
    GzDecoder::new(compressed).read_to_end(&mut json).unwrap();
    serde_json::from_slice(&json).unwrap()
}

type QueryEvaluations<'a> = dyn Fn(&mut dyn FnMut(usize)) + 'a;
type WorkReporter<'a> = dyn FnMut(usize, &QueryEvaluations<'_>) + 'a;

fn measure<T>(
    orientation: &str,
    name: &str,
    batch: &[T],
    evaluate: impl Fn(&T) -> usize,
    print_work: &mut WorkReporter<'_>,
) {
    let run = |record: &mut dyn FnMut(usize)| {
        for query in batch {
            record(evaluate(query));
        }
    };
    let mut timings = [(0.0, 0.0, 0); 3];
    for timing in &mut timings {
        for query in batch {
            let start = Instant::now();
            timing.2 += black_box(evaluate(query));
            let elapsed = start.elapsed().as_secs_f64() * 1e3;
            timing.0 += elapsed;
            timing.1 = f64::max(timing.1, elapsed);
        }
    }
    timings.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let (total, max, evaluations) = timings[1];
    let n = batch.len();
    print!(
        "{orientation:12} {name:15} {n:2} queries, {:9.4} ms/q (max {max:9.4}), {:6.2} evals/q",
        total / n as f64,
        evaluations as f64 / n as f64,
    );
    print_work(n, &run);
    println!();
}

fn tool_axis(tilt: f64, azimuth: f64) -> Unit3 {
    let (s, c) = tilt.to_radians().sin_cos();
    let (y, x) = azimuth.to_radians().sin_cos();
    Unit3::new(Vec3::new(s * x, s * y, c)).unwrap()
}

fn clear_evaluations<R: std::fmt::Debug>(result: Result<SweptReport<R>, ContactError>) -> usize {
    let report = result.unwrap();
    assert!(
        matches!(report.status, SweepStatus::Clear),
        "{:?}",
        report.status
    );
    report.evaluations
}

fn benchmark_synthetic_sweeps(part: &TriMesh, tool: &Assembly, print_work: &mut WorkReporter<'_>) {
    let mut scene = ClearanceScene::new();
    scene.add_part("part", part, 0.0, 0.0).unwrap();
    let moving: Vec<_> = (0..12)
        .map(|i| {
            let row = f64::from(i);
            let tip = Point3::new(34.0, 23.25 + row / 2.0, 36.0 + f64::from(i % 3) / 2.0);
            let azimuth = 24.0 + row * 30.0;
            LinearMove::new(
                ToolPose {
                    tip,
                    axis: tool_axis(16.0 + row, azimuth),
                },
                ToolPose {
                    tip: tip + Vec3::X * 8.5,
                    axis: tool_axis(44.0 - row / 2.0, azimuth + 12.0),
                },
                tool,
            )
            .unwrap()
        })
        .collect();
    benchmark_clearance(&scene, tool, "moving-axis", &moving, print_work);

    // This mold edge attains the support in the direction tilted 30° toward +Y.
    // Translate parallel to the edge at several offsets and linker-scale lengths.
    let axis = Unit3::new(Vec3::new(0.0, 0.5, 30_f64.to_radians().cos())).unwrap();
    let edge_moves: Vec<_> = (0..12)
        .map(|i| {
            let height = 0.35 + 0.5 * (i / 3) as f64;
            let from = Point3::new(34.0 + 0.25 * i as f64, 40.0, 35.0) + axis.get() * height;
            let to = from + Vec3::X * [0.5, 1.4, 8.4][i % 3];
            LinkMotion {
                axis,
                curve: Curve3::line(from, to).unwrap(),
            }
        })
        .collect();
    benchmark_clearance(&scene, tool, "tool-only-edge", &edge_moves, print_work);
    let options = Options(0.01, 0.0, 4096).into();
    measure(
        "tool-only-edge",
        "swept_gouge",
        &edge_moves,
        |motion| clear_evaluations(swept_gouge(&scene, tool, motion, options)),
        print_work,
    );
}

fn benchmark_clearance(
    scene: &ClearanceScene<'_>,
    tool: &Assembly,
    orientation: &str,
    moves: &[impl PoseCurve],
    print_work: &mut WorkReporter<'_>,
) {
    let options = Options(0.003, 0.0, 4096).into();
    measure(
        orientation,
        "swept_clearance",
        moves,
        |motion| clear_evaluations(swept_clearance(scene, tool, motion, options)),
        print_work,
    );
}

pub(crate) fn benchmark(mut print_work: impl FnMut(usize, &QueryEvaluations<'_>)) {
    let fixture: Fixture = decode(include_bytes!("../fixtures/clearance_link_queries.json.gz"));
    assert_eq!((fixture.up.len(), fixture.tilted.len()), (81, 94));
    let original: TriMesh = decode(include_bytes!(
        "../../../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    ));
    let tool = Assembly::new(
        Cutter::new(
            CutterShape::Ball {
                diameter: 2.0 * BALL_RADIUS,
            },
            40.0,
        )
        .unwrap(),
        AssemblyGeometry {
            stickout: 42.0,
            shank_diameter: 6.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();

    let tilt = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5).normalize(), 30_f64.to_radians());
    // Lift the original tip paths to keep the bottom of the tilted ball
    // at the same world height. Travel lengths stay intact.
    let axis = tool_axis(30.0, 30.0);
    let lift = Vec3::Z * (BALL_RADIUS * (1.0 - axis.get().z));
    let lift = Rigid::from_rotation_translation(DQuat::IDENTITY, lift).unwrap();
    let tool_only = fixture
        .up
        .iter()
        .cloned()
        .map(|query| query.with_tilt(axis, &lift))
        .collect();
    for (orientation, rotation, queries) in [
        ("upright", DQuat::IDENTITY, fixture.up),
        ("tilted", tilt, fixture.tilted),
        ("tool-only", DQuat::IDENTITY, tool_only),
    ] {
        let frame = Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
        let part = original.transformed(&frame).unwrap();
        let mut scene = ClearanceScene::new();
        scene.add_part("part", &part, 0.0, 0.0).unwrap();
        let checker_options = queries
            .iter()
            .find_map(|query| match query {
                RecordedQuery::PathClear(path) => Some(path.options.into()),
                _ => None,
            })
            .unwrap();
        let checker = ClearanceChecker::new(&scene, &tool, checker_options).unwrap();
        let evaluate = |&(index, query): &(usize, &RecordedQuery)| match query {
            RecordedQuery::SweptClearance(sweep) => sweep.check(
                swept_clearance(&scene, &tool, &sweep.motion, sweep.options.into()),
                orientation,
                query.name(),
                index,
            ),
            RecordedQuery::SweptGouge(sweep) => sweep.check(
                swept_gouge(&scene, &tool, &sweep.motion, sweep.options.into()),
                orientation,
                query.name(),
                index,
            ),
            RecordedQuery::PathClear(path) => {
                assert_eq!(SweepOptions::from(path.options), checker_options);
                let actual = checker.path_clear(&path.poses, &path.bounds).err();
                assert_eq!(
                    actual, path.failed,
                    "{orientation} path_clear at fixture index {index}"
                );
                // The captured path bounds are valid, so a failure at span i
                // means its initial pose and the first i+1 endpoints were checked.
                actual.map_or(path.poses.len(), |i| i + 2)
            }
        };

        for name in ["swept_clearance", "swept_gouge", "path_clear"] {
            let batch: Vec<_> = queries
                .iter()
                .enumerate()
                .filter(|(_, query)| query.name() == name)
                .collect();
            measure(orientation, name, &batch, evaluate, &mut print_work);
        }
    }
    benchmark_synthetic_sweeps(&original, &tool, &mut print_work);
}
