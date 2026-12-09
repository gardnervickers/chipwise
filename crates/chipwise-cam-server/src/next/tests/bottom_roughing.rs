use std::{collections::BTreeMap, fs, path::Path};

use chipwise_cam::{
    Job, Part, Planned, Planner, SetupProgram, analyse_step,
    engine::environment::{assembly_for_machine, fixture_meshes, part_mesh, setup_mount},
};
use chipwise_camcheck::{
    Case, Fixture, Operation, ToolDefinition,
    posted::{PostedCase, PostedReplay},
};
use chipwise_dexel::{
    part::PartMesh,
    stock::{Settings, StockShape, StockTransfer},
    tool::Component,
};
use chipwise_sim::verdict::{RegionKind, simulate_poses_with_transfer};
use serde_json::{Value, json};

use crate::{geometry, output, presentation::DiagnosticLabels, program::LoweredSetup};

// Roughing plans only with Adaptive Wavefront.
#[cfg(feature = "prepared-native")]
#[test]
#[ignore = "saved smoke job settings and whole-stock posted replay"]
fn smoke_roughing_clearance_posted_replay() {
    let cases = [
        (
            "bracket.step",
            include_bytes!("../../../../../cam/samples/bracket.step").as_slice(),
            json!({"params":{"clearance":15}}),
            15.0,
        ),
        (
            "challenge-16653068502039449290.step",
            include_bytes!("../../../../../cam/fixtures/challenge-16653068502039449290.step")
                .as_slice(),
            json!({
                "params":{"clearance":22,"rpm":8000,"feed":750,"plunge":150,
                          "stepdown":2,"stepover":0.9,"leaveFloors":0,"leaveWalls":0.1},
                "toolId":"em6",
            }),
            22.0,
        ),
    ];
    for (filename, step, saved_edit, floor) in cases {
        let part = analyse_step(step).unwrap();
        let mut draft = crate::draft::Draft::new(filename, &part.sha256);
        let roughing_id = "top-roughing-94b94e787248beee";
        draft.engine.operations = serde_json::from_value(json!([{
            "id":roughing_id, "setup":"top", "kind":chipwise_cam::spec::targets::ROUGHING,
            "name":"Rough stock", "enabled":true, "order":1,
        }]))
        .unwrap();
        draft.ops.insert(
            roughing_id.into(),
            serde_json::from_value(saved_edit).unwrap(),
        );
        let job = crate::read_job_file(&part, &serde_json::to_vec(&draft).unwrap()).unwrap();
        let planned = crate::plan_for_part(&part, filename, job).unwrap();
        let mut top = planned
            .programs
            .iter()
            .find(|program| program.setup == "top")
            .unwrap()
            .clone();
        let roughing = top
            .toolpaths
            .iter()
            .position(|path| path.op.0 == roughing_id)
            .unwrap();
        assert_eq!(roughing, 1, "{filename} needs facing and then roughing");
        top.toolpaths.truncate(roughing + 1);
        let (case, posted) = posted_evidence(&part, &planned, &top);
        let heights = &posted.program.operation_heights[roughing];
        // Challenge setup 1 lines 55–57 and 45325–45327 used Z10.1
        // before this override reached the linker.
        assert_eq!(
            heights.safe_z_after_tool_change_mm,
            Some(floor),
            "{filename}"
        );
        assert!(
            heights.retract_z_mm.is_some_and(|z| z >= floor),
            "{filename}"
        );

        let decoded = chipwise_gcode::linuxcnc::interpret(
            &posted.program.text,
            &posted.program.machine_config,
        );
        let motions = decoded
            .segments
            .iter()
            .filter(|segment| !segment.is_dwell());
        assert_eq!(motions.clone().count(), posted.program.decoded_moves.len());
        let roughing_moves = posted.program.decoded_moves.iter().zip(motions).filter_map(
            |(attribution, segment)| {
                assert_eq!(attribution.line, segment.line);
                (posted.program.move_lines[attribution.move_index].operation == roughing)
                    .then_some(segment)
            },
        );
        for segment in roughing_moves
            .clone()
            .filter(|s| s.is_rapid() && s.start_work[..2] != s.end_work[..2])
        {
            assert!(
                segment.start_work[2].min(segment.end_work[2]) + 1e-8 >= floor,
                "{filename}: below-clearance roughing rapid on line {}",
                segment.line,
            );
        }
        if filename == "bracket.step" {
            // Bracket setup 1 line 16422 lifted about 20 mm between these
            // endpoints. The checked retrace now stays at cutting depth.
            let depth = -19.8;
            let at_depth = |z: f64| (z - depth).abs() < 1e-4;
            let at_endpoint = |[x, y, z]: [f64; 3], [end_x, end_y]: [f64; 2]| {
                at_depth(z) && (x - end_x).abs() < 1e-4 && (y - end_y).abs() < 1e-4
            };
            let mut retrace =
                roughing_moves.skip_while(|s| !at_endpoint(s.start_work, [-4.365, 9.7804]));
            assert!(
                retrace.any(|segment| {
                    assert!(
                        segment.is_feed()
                            && at_depth(segment.start_work[2])
                            && at_depth(segment.end_work[2]),
                        "bracket retrace left its cutting plane on line {}",
                        segment.line,
                    );
                    at_endpoint(segment.end_work, [-4.3688, 9.9998])
                }),
                "bracket retrace endpoints were not found"
            );
        }
        let replay = posted.replay(&case, 0.35).unwrap();
        assert!(
            replay.fidelity_gates.iter().all(|gate| gate.pass),
            "{filename}: {:?}",
            replay.fidelity_gates
        );
        assert!(
            replay.sweep.fixture_collisions.is_empty(),
            "{filename}: {:?}",
            replay.sweep.fixture_collisions
        );
        assert!(
            replay.sweep.part_collisions.is_empty(),
            "{filename}: {:?}",
            replay.sweep.part_collisions
        );
        assert!(
            replay.sweep.simulation.collisions.is_empty(),
            "{filename}: {:?}",
            replay.sweep.simulation.collisions
        );
    }
}

// Roughing plans only with Adaptive Wavefront.
#[cfg(feature = "prepared-native")]
#[test]
#[ignore = "whole-stock posted replay of both manifold setups"]
fn manifold_bottom_roughing_posted_replay() {
    const SPACING: f64 = 0.25;
    let part = analyse_step(include_bytes!("../../../../../cam/samples/manifold.step")).unwrap();
    let planned = Planner::default()
        .plan_preview(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
        )
        .unwrap();
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    let [top, bottom] = planned.programs.as_slice() else {
        panic!("expected both manifold setups")
    };
    assert_eq!((&*top.setup, &*bottom.setup), ("top", "bottom"));
    let roughing = bottom
        .toolpaths
        .iter()
        .position(|path| path.op.0.starts_with("bottom-roughing-"))
        .unwrap();
    let box_bounds = planned.job.stock.bounds(part.bbox).unwrap();
    let stock = StockShape::Box {
        min: box_bounds.min,
        max: box_bounds.max,
    };
    let mesh = part_mesh(&part).unwrap();
    let mut top_stock = None;
    let mut report = json!({"spacing_mm": SPACING});

    for program in [top, bottom] {
        let (case, replay) = posted_replay(&part, &planned, program, SPACING);
        assert!(replay.sweep.fixture_collisions.is_empty());
        assert!(replay.sweep.part_collisions.is_empty());

        if let Some(previous) = &top_stock {
            let part_mesh = PartMesh::new(
                mesh.vertices().iter().map(|p| p.to_array()).collect(),
                mesh.triangles().to_vec(),
            )
            .unwrap();
            let tools = case
                .tools
                .iter()
                .map(|tool| (tool.number(), tool.simulator().unwrap()))
                .collect();
            // Both decoders return part-frame poses. The work offset and physical
            // flip are already applied, so transfer stock with the identity map.
            let identity = [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ];
            let cut = simulate_poses_with_transfer(
                &replay.sweep.motion.moves,
                stock.clone(),
                &tools,
                Some(&part_mesh),
                Settings {
                    spacing: Some(SPACING),
                    finish_tolerance: case.tolerance_mm,
                },
                Some(StockTransfer::new(previous, identity).unwrap()),
            )
            .unwrap();
            let rapids = cut
                .collisions
                .iter()
                .filter(|item| item.component == Component::Cutter)
                .count();
            let gouges = cut
                .regions
                .iter()
                .filter(|region| region.kind == RegionKind::Gouge)
                .count();
            assert!(
                replay
                    .sweep
                    .motion
                    .moves
                    .iter()
                    .any(|motion| motion.op == Some(roughing) && !motion.rapid)
            );
            report["bottom"] = json!({
                "gouges": gouges, "gouge_max_mm": cut.summary.gouge_max_mm,
                "collisions": cut.collisions.len(), "rapids_through_stock": rapids,
                "posted_moves": replay.sweep.motion.moves.len(),
                "roughing_posted_moves": replay.sweep.motion.moves.iter().filter(|motion| motion.op == Some(roughing)).count(),
                "remaining_mm3": cut.summary.remaining_mm3,
            });
            assert_eq!(gouges, 0, "{:?}", cut.regions);
            assert_eq!(cut.summary.gouge_max_mm, 0.0);
            assert!(cut.collisions.is_empty(), "{:?}", cut.collisions);
        } else {
            let stock = replay.sweep.simulation;
            report["top"] =
                json!({"summary": stock.summary, "posted_moves": replay.sweep.motion.moves.len()});
            top_stock = Some(stock);
        }
    }
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/wp22-bottom");
    fs::create_dir_all(&target).unwrap();
    fs::write(
        target.join("posted-replay.json"),
        serde_json::to_vec_pretty::<Value>(&report).unwrap(),
    )
    .unwrap();
}

pub(super) fn posted_replay(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    spacing_mm: f64,
) -> (Case, PostedReplay) {
    let (case, evidence) = posted_evidence(part, planned, program);
    let replay = evidence.replay(&case, spacing_mm).unwrap();
    assert!(
        replay.fidelity_gates.iter().all(|gate| gate.pass),
        "{:?}",
        replay.fidelity_gates
    );
    (case, replay)
}

/// Replay a setup's planned toolpaths in the part frame, without posting
/// them. Preview-only toolpaths cannot be posted.
pub(super) fn canonical_replay(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    spacing_mm: f64,
) -> chipwise_camcheck::sweep::Sweep {
    let (case, _, _) = replay_case(part, planned, program);
    chipwise_camcheck::sweep::sweep(&case, chipwise_camcheck::sweep::Level::L3, spacing_mm).unwrap()
}

pub(super) fn posted_evidence(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
) -> (Case, PostedCase) {
    let (case, lowered, levers) = replay_case(part, planned, program);
    let setup = geometry::display_setup(planned, Some(&program.setup)).unwrap();
    let dialect = output::lookup(&planned.job.postprocessor).unwrap();
    let options = output::tcp_options(planned, None).unwrap();
    let index = output::setup_index(planned, program);
    let number =
        output::program_number(planned.effective_post_options.program_number, index).unwrap();
    let checked = output::post_setup(
        part,
        planned,
        program,
        dialect.as_ref(),
        &options,
        number,
        &DiagnosticLabels::new(None, Some(planned)),
        &[],
    )
    .unwrap();
    let evidence = PostedCase::from_program(
        lowered.lowering.machine,
        setup_mount(setup).unwrap(),
        lowered.lowering.lowered,
        checked,
        levers,
    )
    .unwrap();
    (case, evidence)
}

fn replay_case(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
) -> (Case, LoweredSetup, BTreeMap<String, f64>) {
    let setup = geometry::display_setup(planned, Some(&program.setup)).unwrap();
    let ids: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| path.op.0.as_str())
        .collect();
    let bounds = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        format!("picked-machining/{}", program.setup),
        "Picked machining",
        part_mesh(part).unwrap(),
        StockShape::Box {
            min: bounds.min,
            max: bounds.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.authorized_removal
        .clone_from(&program.authorized_removal);
    case.fixtures = fixture_meshes(setup, &ids)
        .unwrap()
        .into_iter()
        .map(|fixture| Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    case.operations = program
        .toolpaths
        .iter()
        .map(|path| Operation {
            path: path.clone(),
            allowance_mm: program
                .allowances
                .get(&path.op.0)
                .copied()
                .unwrap_or_default(),
            target_faces: Vec::new(),
        })
        .collect();
    let lowered = LoweredSetup::build(part, planned, program, None).unwrap();
    let mut levers = BTreeMap::new();
    for (id, definition) in &lowered.definitions {
        levers.insert(
            id.clone(),
            assembly_for_machine(&lowered.library, definition, &lowered.lowering.machine)
                .unwrap()
                .reach(),
        );
        case.tools.push(ToolDefinition {
            definition: definition.clone(),
            holder: lowered.library.holder_for(definition).cloned(),
            tool_number: lowered.assignments[id].number,
        });
    }
    (case, lowered, levers)
}
