use camlib::motion::MoveKind;
use chipwise_cam::{Job, Planned, Stock, analyse_step, plan};
use chipwise_gcode::contract::MachineConfig;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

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
fn posted_outside_profile_breaks_through_the_oversize_blank() {
    let part = analyse_step(CUBE).unwrap();
    let planned = plan(&part, Job::default()).unwrap();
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
    let target = blank_bottom - 0.2;
    assert_eq!(op.params["breakthrough_mm"]["value"], 0.2);
    assert_eq!(op.params["depth_z_mm"]["value"], target);
    assert!((deepest_profile_cut(&planned) - target).abs() < 1e-6);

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
fn a_shallow_tool_reports_the_required_second_setup() {
    let part = analyse_step(CUBE).unwrap();
    let planned = plan(
        &part,
        Job {
            stock: Stock::Offsets {
                min: [2., 2., 17.],
                max: [2., 2., 1.],
            },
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
