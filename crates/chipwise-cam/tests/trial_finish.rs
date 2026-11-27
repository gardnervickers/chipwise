use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{Job, OperationTargets, analyse_step, plan};
use chipwise_gcode::contract::MachineConfig;
use serde_json::json;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn standalone_floor_finish_ramps_into_solid_stock() {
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
    let stock_top = planned.plan["setups"][0]["stock"]["max"][2]
        .as_f64()
        .unwrap();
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
    let run = (end[0] - start[0]).hypot(end[1] - start[1]);
    assert_eq!(motion.kind, MoveKind::Lead, "{motion:?}");
    assert!(run > 0.01 && start[2] > end[2], "{motion:?}");
    assert!(
        (start[2] - end[2]) / run <= 3_f64.to_radians().tan() + 1e-8,
        "{motion:?}"
    );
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
    assert_eq!(entry.kind, MoveKind::Lead, "{entry:?}");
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
