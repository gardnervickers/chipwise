use camlib::{
    finishing::ParallelPlan,
    motion::{Curve, MoveKind},
    pocket::Operation,
    stock::Stock,
    stream::StreamManifest,
    tool::CutterShape,
};
use chipwise_cam::{Job, OperationTargets, analyse_step, plan};
use chipwise_gcode::contract::MachineConfig;
use serde_json::json;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn bull_nose_finish_follows_an_analytic_valley() {
    let mut manifest: StreamManifest = serde_json::from_str(include_str!(
        "../../../cam/vendor/camlib/fixtures/operations/parallel.json"
    ))
    .unwrap();
    let Operation::Parallel(mut op) = manifest.operations.remove(0) else {
        panic!("expected a parallel operation");
    };
    let tool = &mut manifest.tools[0];
    let radius = tool.cutter.diameter_mm / 2.;
    let corner = 0.75;
    tool.cutter.shape = CutterShape::Bull {
        corner_radius_mm: corner,
    };
    let slope = 1. / 3.;
    let height = |x: f64| 2. + slope * (x - 12.).abs();
    op.surface.triangles = [(0., 12.), (12., 24.)]
        .into_iter()
        .flat_map(|(x0, x1)| {
            let (z0, z1) = (height(x0), height(x1));
            let (a, b, c, d) = ([x0, 0., z0], [x1, 0., z1], [x1, 16., z1], [x0, 16., z0]);
            [[a, b, c], [a, c, d]]
        })
        .collect::<Vec<_>>()
        .into();
    op.surface.surface_error_mm = 0.;
    op.stock_to_leave_mm = 0.;
    let offset = op.safety_margin_mm;
    let path_error = op.path_error_mm;
    let spec = manifest.stock.height().unwrap();
    let mut stock = Stock::new(spec.clone()).unwrap();
    let mut plan =
        ParallelPlan::prepare(op, tool, spec, manifest.initial_position_mm, 1, &|| false).unwrap();
    let tool = tool.prepare().unwrap();
    let mut samples = [0usize; 2];
    let normal_length = (1. + slope * slope).sqrt();
    while let Some(motion) = plan.next_motion_with_stock(&stock, &|| false).unwrap() {
        if motion.kind == MoveKind::Cut {
            let a = motion.curve.start();
            let b = motion.curve.end();
            for i in 0..=16 {
                let t = i as f64 / 16.;
                let [x, y, z] = std::array::from_fn(|k| a[k] + t * (b[k] - a[k]));
                // Here the unconstrained cutter contact lies on the finite ramp.
                if (3. ..=21.).contains(&x) && (3. ..=13.).contains(&y) {
                    let target =
                        height(x) + (radius - corner) * slope + corner * (normal_length - 1.);
                    let excess = z - target;
                    assert!(
                        (-1e-8..=offset * normal_length + path_error + 1e-8).contains(&excess),
                        "{x}, {y}: finishing excess {excess} mm"
                    );
                    samples[usize::from(x >= 12.)] += 1;
                }
            }
        }
        let delta = stock
            .preview_sweep(&tool, &motion, 1., manifest.sweep, &|| false)
            .unwrap();
        stock.apply_delta(&delta).unwrap();
    }
    plan.finish_report(&|| false).unwrap();
    assert!(samples.into_iter().all(|count| count > 100), "{samples:?}");
    assert_eq!(plan.report().rows_completed, plan.report().rows);
    let report = plan.report();
    // Leave headroom for floating-point differences near the clearance
    // guard while bounding expensive searches independently of the host.
    assert!(
        report.work.distance_tests <= 2 * report.cut_segments,
        "{} nested clearance searches for {} cutting segments",
        report.work.distance_tests,
        report.cut_segments,
    );
}

#[test]
fn standalone_floor_finish_enters_solid_stock_safely() {
    let part = analyse_step(CUBE).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let mut job = baseline.job;
    for op in &mut job.operations {
        op.enabled = op.kind == "flat_finish" && op.setup == "top";
    }
    let id = job
        .operations
        .iter()
        .find(|op| op.enabled)
        .unwrap()
        .id
        .clone();
    let planned = plan(&part, job).unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");
    let stock = &planned.plan["setups"][0]["stock"];
    let stock_top = stock["max"][2].as_f64().unwrap();
    let floor = planned.plan["setups"][0]["part_bounds"]["max"][2]
        .as_f64()
        .unwrap();
    assert!(
        stock_top - floor > 0.1,
        "test needs solid stock above the floor"
    );
    let motion = planned.programs[0]
        .motions
        .iter()
        .find(|motion| motion.operation == id && motion.curve.end()[2] < stock_top - 1e-6)
        .expect("solid stock should be cut");
    let (start, end) = (motion.curve.start(), motion.curve.end());
    assert!(start[2] > end[2], "{motion:?}");
    match motion.kind {
        MoveKind::Rapid => {
            assert_eq!(start[..2], end[..2]);
            let offset = |axis: usize| {
                let min = stock["min"][axis].as_f64().unwrap();
                let max = stock["max"][axis].as_f64().unwrap();
                (min - end[axis]).max(end[axis] - max).max(0.)
            };
            assert!(offset(0).hypot(offset(1)) >= 6., "{motion:?}");
        }
        MoveKind::EntryRamp => {
            let run = (end[0] - start[0]).hypot(end[1] - start[1]);
            assert!(run >= 12., "{motion:?}");
            assert!(
                (start[2] - end[2]) / run <= 3_f64.to_radians().tan() + 1e-8,
                "{motion:?}"
            );
        }
        _ => panic!("expected a checked outside entry or bounded ramp: {motion:?}"),
    }
}

#[test]
fn contained_parallel_finish_ramps_into_solid_stock() {
    let part = analyse_step(CUBE).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let setup = &baseline.plan["setups"][0];
    let floor = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "flat_finish")
        .unwrap();
    let backup_floor = floor["floor_z"].as_f64().unwrap() - 0.05;
    let face = floor["faces"][0].as_u64().unwrap();
    let mut job = baseline.job;
    for op in &mut job.operations {
        op.enabled = false;
    }
    let id = job
        .add_operation(
            "parallel",
            "top",
            OperationTargets {
                faces: vec![face],
                ..Default::default()
            },
            None,
            json!({"tool":"em6", "floor_z_mm":backup_floor})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
    let planned = plan(&part, job).unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");
    let top = setup["stock"]["max"][2].as_f64().unwrap();
    let entry = planned.programs[0]
        .motions
        .iter()
        .find(|motion| motion.operation == id && motion.curve.end()[2] < top - 1e-6)
        .expect("solid stock should be cut");
    let (start, end) = (entry.curve.start(), entry.curve.end());
    assert_eq!(entry.kind, MoveKind::EntryRamp, "{entry:?}");
    assert!(start[2] > end[2] && start[..2] != end[..2], "{entry:?}");
}

#[test]
fn authored_parallel_finish_accepts_a_flat_mill_with_face_and_depth_limits() {
    let part = analyse_step(CUBE).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let setup = &baseline.plan["setups"][0];
    let floor = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "flat_finish")
        .expect("cube has an automatically recognized top finish");
    let face = floor["faces"][0].as_u64().unwrap();
    let face_z = floor["floor_z"].as_f64().unwrap();
    let mut job = baseline.job;
    let insert_after = job
        .operations
        .iter()
        .find(|op| op.kind == "flat_finish")
        .unwrap()
        .id
        .clone();
    let depth_limit = face_z - 0.05;
    let id = job
        .add_operation(
            "parallel",
            "top",
            OperationTargets {
                faces: vec![face],
                ..Default::default()
            },
            Some(&insert_after),
            json!({"tool":"em6", "floor_z_mm":depth_limit})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
    let planned = plan(&part, job).unwrap();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(
        operation.params["floor_z_mm"],
        json!({"value":depth_limit,"source":"override","valid":true,"unit":"mm"})
    );
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");
    let program = &planned.programs[0];
    let cuts = program
        .motions
        .iter()
        .filter(|motion| motion.operation == id && motion.kind == MoveKind::Cut)
        .filter_map(|motion| match motion.curve {
            Curve::Line { start, end } if start[..2] != end[..2] => Some((start, end)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(!cuts.is_empty());
    let bounds = setup["stock"]["min"].as_array().unwrap();
    let stock_min = bounds[0].as_f64().unwrap();
    let bounds = setup["stock"]["max"].as_array().unwrap();
    let stock_max = bounds[0].as_f64().unwrap();
    let midpoint = (stock_min + stock_max) / 2.;
    let half_width = (part.bbox.max[0] - part.bbox.min[0]) / 2.;
    let scoped = |point: &[f64; 3]| {
        (point[0] - midpoint).abs() + 3. <= half_width + 1e-4 && point[2] >= depth_limit - 1e-4
    };
    assert!(cuts.iter().flat_map(|(a, b)| [a, b]).all(scoped));

    let ngc = chipwise_post::lookup("linuxcnc")
        .unwrap()
        .post(&program.program, &planned.effective_post_options)
        .unwrap();
    let begin = ngc.operation_lines[&id];
    let end = ngc
        .operation_lines
        .values()
        .copied()
        .filter(|&line| line > begin)
        .min()
        .unwrap_or(usize::MAX);
    let readback = chipwise_gcode::linuxcnc::interpret(&ngc.text, &MachineConfig::default());
    let mut segments = readback
        .segments
        .iter()
        .filter(|segment| {
            segment.line > begin
                && segment.line < end
                && segment.is_feed()
                && segment.start_work[..2] != segment.end_work[..2]
        })
        .peekable();
    assert!(segments.peek().is_some());
    assert!(segments.all(|segment| scoped(&segment.start_work) && scoped(&segment.end_work)));
}
