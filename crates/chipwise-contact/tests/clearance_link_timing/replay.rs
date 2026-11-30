use std::{hint::black_box, io::Read, time::Instant};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, ContactError, PoseCurve, SweepOptions, SweepStatus,
    SweptReport, ToolPose, swept_clearance, swept_gouge,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Curve3, Part, Point3, Rigid, TriMesh, Unit3, Vec3, glam::DQuat};
use flate2::read::GzDecoder;
use serde::{Deserialize, de::DeserializeOwned};

#[derive(Deserialize)]
struct Fixture {
    up: Vec<RecordedQuery>,
    tilted: Vec<RecordedQuery>,
}

#[derive(Deserialize)]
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
}

#[derive(Deserialize)]
struct RecordedSweep {
    #[serde(flatten)]
    motion: LinkMotion,
    options: Options,
    status: Status,
    evaluations: usize,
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
        assert!(
            report.evaluations <= self.evaluations,
            "{orientation} {kind} at fixture index {index} used {} evaluations versus {} recorded",
            report.evaluations,
            self.evaluations,
        );
        report.evaluations
    }
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Clear,
    Violation,
    Unknown,
}

#[derive(Deserialize)]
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
#[derive(Deserialize)]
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

pub(crate) fn benchmark(mut print_work: impl FnMut(usize, &dyn Fn() -> usize)) {
    let fixture: Fixture = decode(include_bytes!("../fixtures/clearance_link_queries.json.gz"));
    assert_eq!((fixture.up.len(), fixture.tilted.len()), (81, 94));
    let original: TriMesh = decode(include_bytes!(
        "../../../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    ));
    let tool = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 6.0 }, 40.0).unwrap(),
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
    for (orientation, rotation, queries) in [
        ("upright", DQuat::IDENTITY, fixture.up),
        ("tilted", tilt, fixture.tilted),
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
        let evaluate = |(index, query): (usize, &RecordedQuery)| match query {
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
            let run = || batch.iter().map(|&query| black_box(evaluate(query))).sum();
            let mut timings = [(0.0, 0.0, 0); 3];
            for timing in &mut timings {
                for &query in &batch {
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
                "{orientation:7} {name:15} {n:2} queries, {:9.4} ms/q (max {max:9.4}), {:6.2} evals/q",
                total / n as f64,
                evaluations as f64 / n as f64,
            );
            print_work(n, &run);
            println!();
        }
    }
}
