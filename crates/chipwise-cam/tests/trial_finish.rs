use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{Job, OperationTargets, analyse_step, plan};
use chipwise_gcode::contract::MachineConfig;
use serde_json::json;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn selected_face_ramps_through_remaining_stock_within_tool_limits() {
    let part = analyse_step(CUBE).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let setup = &baseline.plan["setups"][0];
    let deck = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "flat_finish")
        .unwrap();
    let face = deck["faces"][0].as_u64().unwrap();
    let face_z = deck["floor_z"].as_f64().unwrap();
    let mut job = baseline.job;
    for op in &mut job.operations {
        op.enabled = false;
    }
    let tools = chipwise_cam::effective_tool_library(&job).unwrap();
    let mut mill = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "em6")
        .unwrap()
        .clone();
    mill["max_ramp_angle_deg"] = json!(1.5);
    mill["min_ramp_length_mm"] = json!(1.0);
    job.tool_library.tools.push(mill);
    let id = job
        .add_operation(
            "parallel",
            "top",
            OperationTargets {
                faces: vec![face],
                ..Default::default()
            },
            None,
            json!({"tool":"em6","floor_z_mm":face_z-0.07,"plunge_mm_min":80.})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
    let planned = plan(&part, job.clone()).unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|o| o["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");

    // The raw blank stands 1 mm above the selected deck. Its entry travels sideways
    // as it descends, inside the selected face and at the declared entry feed.
    let mut ramps = 0;
    for motion in planned
        .programs
        .iter()
        .flat_map(|p| &p.motions)
        .filter(|m| m.operation == id && m.kind == MoveKind::Plunge)
    {
        let (a, b) = (motion.curve.start(), motion.curve.end());
        let xy = (a[0] - b[0]).hypot(a[1] - b[1]);
        let drop = a[2] - b[2];
        if xy > 1e-9 && drop > 1e-9 {
            assert!(drop.atan2(xy).to_degrees() <= 1.5 + 1e-6);
            assert_eq!(motion.feed_mm_min, Some(80.));
            for p in [a, b] {
                for axis in 0..2 {
                    let lo = setup["part_bounds"]["min"][axis].as_f64().unwrap();
                    let hi = setup["part_bounds"]["max"][axis].as_f64().unwrap();
                    assert!(
                        (lo + 3. - 1e-4..=hi - 3. + 1e-4).contains(&p[axis]),
                        "{p:?}"
                    );
                }
                assert!(p[2] >= face_z - 1e-4);
            }
            ramps += 1;
        }
    }
    assert!(
        ramps > 0,
        "no descending ramp was emitted through the uncut blank"
    );

    for (field, value, reason) in [
        ("max_ramp_angle_deg", json!(0.), "declares no entry"),
        ("center_cutting", json!(false), "center-cutting"),
        (
            "min_ramp_length_mm",
            json!(50.),
            "shorter than min_length_mm",
        ),
        (
            "min_ramp_length_mm",
            json!(null),
            "min_length_mm is not set",
        ),
    ] {
        let mut restricted = job.clone();
        restricted.tool_library.tools[0][field] = value;
        let refused = plan(&part, restricted).unwrap();
        let op = refused
            .operation_outcomes
            .iter()
            .find(|o| o["id"] == id)
            .unwrap();
        assert_eq!(op["status"], "refused", "{op}");
        assert!(op["reason"].as_str().unwrap().contains(reason), "{op}");
        assert!(
            !refused
                .programs
                .iter()
                .flat_map(|p| &p.motions)
                .any(|m| m.operation == id)
        );
    }
    // With the facing pass installed the same row has an air entry, even
    // when the cutter is prohibited from ramping through remaining stock.
    job.tool_library.tools[0]["max_ramp_angle_deg"] = json!(0.);
    job.operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap()
        .enabled = true;
    let faced = plan(&part, job).unwrap();
    let outcome = faced
        .operation_outcomes
        .iter()
        .find(|o| o["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");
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
