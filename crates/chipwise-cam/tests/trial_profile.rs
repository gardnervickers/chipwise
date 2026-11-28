use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{
    Job, Planned, Planner, Stock, UnderPart, Workholding, analyse_step, effective_tool_library,
    plan,
};
use chipwise_gcode::contract::MachineConfig;
use serde_json::json;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

fn blank(workholding: Workholding) -> Job {
    Job {
        workholding: Some(workholding),
        stock: Stock::Offsets {
            min: [2., 2., 0.],
            max: [2., 2., 1.],
        },
        ..Job::default()
    }
}

fn profile(planned: &Planned) -> &chipwise_cam::Operation {
    planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == "outside_profile")
        .expect("oversize blank needs an outside profile")
}

fn deepest_profile_cut(planned: &Planned) -> f64 {
    let profile = profile(planned);
    planned.programs[0]
        .motions
        .iter()
        .filter(|motion| motion.operation == profile.id && motion.kind == MoveKind::Cut)
        .map(|motion| motion.curve.end()[2])
        .reduce(f64::min)
        .expect("profile must cut material")
}

#[test]
fn posted_outside_profile_stops_at_the_blank_bottom_and_enters_from_air() {
    let part = analyse_step(CUBE).unwrap();
    let planned = plan(&part, blank(Workholding::None)).unwrap();
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );

    let op = profile(&planned);
    let setup = &planned.programs[0];
    assert_eq!(setup.operations.last().unwrap().id, op.id);
    let blank_bottom = planned.plan["setups"][0]["stock"]["min"][2]
        .as_f64()
        .unwrap();
    let target = blank_bottom;
    assert_eq!(op.params["breakthrough_mm"]["value"], 0.);
    assert_eq!(op.params["breakthrough_mm"]["source"], "auto");
    assert_eq!(op.params["depth_z_mm"]["value"], target);
    assert!((deepest_profile_cut(&planned) - target).abs() < 1e-6);
    assert!(
        planned
            .warnings
            .iter()
            .any(|note| note.contains("free the part"))
    );

    let profile_motions = || {
        setup
            .motions
            .iter()
            .filter(|motion| motion.operation == op.id)
    };
    let cuts: Vec<_> = profile_motions()
        .filter(|motion| motion.kind == MoveKind::Cut)
        .map(|motion| motion.curve.end()[2])
        .collect();
    assert!(cuts.iter().any(|&z| z > target + 1e-6));
    assert!(profile_motions().any(|motion| motion.kind == MoveKind::Lead));
    let stock = &planned.plan["setups"][0]["stock"];
    let library = effective_tool_library(&planned.job).unwrap();
    let diameter = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == op.params["tool"]["value"])
        .unwrap()["diameter"]
        .as_f64()
        .unwrap();
    let first = profile_motions()
        .find(|motion| motion.kind == MoveKind::Plunge)
        .unwrap();
    let point = first.curve.end();
    assert!((0..2).any(|axis| {
        point[axis] + diameter / 2. < stock["min"][axis].as_f64().unwrap()
            || point[axis] - diameter / 2. > stock["max"][axis].as_f64().unwrap()
    }));

    let ngc = chipwise_post::lookup("linuxcnc")
        .unwrap()
        .post(&setup.program, &planned.effective_post_options)
        .unwrap();
    let section = ngc.operation_lines[&op.id];
    let readback = chipwise_gcode::linuxcnc::interpret(&ngc.text, &MachineConfig::default());
    let posted_floor = readback
        .segments
        .iter()
        .filter(|segment| segment.line > section && segment.is_feed())
        .map(|segment| segment.end_work[2])
        .reduce(f64::min)
        .unwrap();
    assert!((posted_floor - target).abs() < 1e-4);
}

#[test]
fn breakthrough_and_arc_leads_have_checked_constraints() {
    let part = analyse_step(CUBE).unwrap();
    let mut planner = Planner::default();
    let baseline = planner
        .plan_preview(&part, blank(Workholding::Plate))
        .unwrap();
    let mut job = baseline.job.clone();
    job.setups[0].under_part = Some(UnderPart::Spoilboard);
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "outside_profile")
        .unwrap();
    op.overrides.extend(serde_json::from_value::<serde_json::Map<_,_>>(json!({
            "breakthrough_mm":0.2, "lead_in_type":"arc", "lead_out_type":"arc", "start_point":[14.7, -10.]
    })).unwrap());
    let planned = planner.plan_preview(&part, job).unwrap();
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    let op = profile(&planned);
    assert_eq!(op.params["breakthrough_mm"]["source"], "override");
    let target = planned.plan["setups"][0]["stock"]["min"][2]
        .as_f64()
        .unwrap()
        - 0.2;
    let below_part = op.calculated.as_ref().unwrap()["breakthrough"]["below_part_mm"]
        .as_f64()
        .unwrap();
    assert!((below_part - 0.2).abs() < 1e-6);
    assert!(planned.warnings.iter().any(|note| {
        note.contains("Outside profile reaches 0.20 mm below the part bottom")
            && note.contains("spoilboard")
    }));
    assert!((deepest_profile_cut(&planned) - target).abs() < 1e-6);
    let setup = &planned.programs[0];
    let entry = setup
        .motions
        .iter()
        .find(|motion| {
            motion.operation == op.id
                && motion.kind == MoveKind::Lead
                && matches!(motion.curve, Curve::Arc { .. })
        })
        .expect("explicit arc lead");
    assert!((entry.curve.end()[0] - 14.7).abs() < 1e-6);
    let ngc = chipwise_post::lookup("linuxcnc")
        .unwrap()
        .post(&setup.program, &planned.effective_post_options)
        .unwrap();
    assert!(
        ngc.text
            .lines()
            .skip(ngc.operation_lines[&op.id])
            .any(|line| { line.starts_with("G2 ") || line.starts_with("G3 ") })
    );

    let id = op.id.clone();
    let bounds = &planned.plan["setups"][0]["part_bounds"];
    let center = [
        (bounds["min"][0].as_f64().unwrap() + bounds["max"][0].as_f64().unwrap()) / 2.,
        bounds["min"][1].as_f64().unwrap(),
    ];
    let mut job = planned.job;
    job.setups[0].under_part = Some(UnderPart::Parallels);
    job.fixtures = serde_json::from_value(json!({"items":[
        {"id":"support", "name":"Crossbar", "kind":"parallel", "center":center,
            "size":[6.,8.], "height":4., "appliesTo":[id]}
    ]}))
    .unwrap();
    let adjusted = planner.plan_preview(&part, job).unwrap();
    assert!(
        adjusted
            .warnings
            .iter()
            .any(|note| note.contains("profile breakthrough crosses modeled parallels Crossbar")),
        "{:?}",
        adjusted.warnings
    );
}

#[test]
fn containment_splits_the_profile_and_retracts_between_open_segments() {
    let part = analyse_step(CUBE).unwrap();
    let mut planner = Planner::default();
    let initial = planner
        .plan_preview(&part, blank(Workholding::None))
        .unwrap();
    let [lo, hi]: [[f64; 3]; 2] = ["min", "max"].map(|end| {
        serde_json::from_value(initial.plan["setups"][0]["stock"][end].clone()).unwrap()
    });
    let mut job = initial.job;
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "outside_profile")
        .unwrap();
    let id = op.id.clone();
    op.overrides.insert(
        "containment".into(),
        json!({
            "minX":lo[0] + 2., "maxX":hi[0] - 2., "minY":lo[1] - 20., "maxY":hi[1] + 20.,
        }),
    );
    let contained = planner.plan_preview(&part, job).unwrap();
    let outcome = contained
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");
    assert!(
        outcome["reason"]
            .as_str()
            .unwrap()
            .contains("2 open profile segments")
    );
    let motions = &contained.programs[0].motions;
    assert!(motions.iter().any(|motion| {
        motion.operation == id && motion.kind == MoveKind::Cut && motion.curve.end()[1] > 0.
    }));
    assert!(motions.iter().any(|motion| {
        motion.operation == id && motion.kind == MoveKind::Cut && motion.curve.end()[1] < 0.
    }));
    assert!(motions.iter().any(|motion| {
        motion.operation == id
            && motion.kind == MoveKind::Rapid
            && motion.curve.start()[1] * motion.curve.end()[1] < 0.
            && motion.curve.start()[2] > hi[2]
    }));
}

#[test]
fn part_bottom_above_the_blank_bottom_leaves_stock_for_the_second_setup() {
    let part = analyse_step(CUBE).unwrap();
    let planned = plan(
        &part,
        Job {
            stock: Stock::Offsets {
                min: [2., 2., 17.],
                max: [2., 2., 1.],
            },
            workholding: Some(Workholding::None),
            ..Job::default()
        },
    )
    .unwrap();
    let op = profile(&planned);
    let blank_bottom = planned.plan["setups"][0]["stock"]["min"][2]
        .as_f64()
        .unwrap();
    assert!(deepest_profile_cut(&planned) > blank_bottom);
    assert_eq!(op.params["breakthrough_mm"]["value"], 0.);
    assert!(
        planned.warnings.iter().any(|note| {
            note.starts_with(&op.id)
                && note.contains("of stock below the cut")
                && note.contains("Face and finish the outside profile in a second setup")
        }),
        "{:?}",
        planned.warnings
    );
}
