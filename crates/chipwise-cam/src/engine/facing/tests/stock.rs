use crate::{Operation, spec::OpKind};
use chipwise_geom::Point3;

use super::*;
use crate::{Origin, OriginZ, Stock, Workholding, engine::stock::dexel};

#[test]
fn face_mill_rechecks_shank_clearance_after_earlier_levels() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut job = Job {
        setups: vec![JobSetup::default()],
        stock: Stock::grown([2.5, 2.5, 1.0], [2.5, 2.5, 5.0]),
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    job.tools.shortest_stickout = Some(true);
    let mut job = planner
        .outline(&part, job, NextRegistry::production())
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = op.kind == OpKind::Facing;
    }
    let planned = planner.plan_with_final_stock(&part, job).unwrap();
    let op = planned.job.operations.iter().find(|op| op.enabled).unwrap();
    assert_eq!(op.calculated.as_ref().unwrap()["tool"], "fm25");
    assert_eq!(
        op.calculated.as_ref().unwrap()["stickout_mm"],
        6.0,
        "{:?}",
        planned.operation_outcomes
    );
    let [path] = &planned.programs[0].toolpaths[..] else {
        panic!("Expected one facing path: {:?}", planned.operation_outcomes);
    };
    let levels = cut_levels(path);
    assert!(levels.len() >= 4, "{levels:?}");
    assert!(levels.iter().any(|z| (z - part.bbox.max[2]).abs() < 1e-8));
    let stock = dexel(planned.committed_stock().unwrap());
    assert!(stock.history().last().unwrap().collisions.is_empty());
}

#[test]
fn facing_one_way_returns_above_oversize_stock() {
    let part = analyse_step(SAMPLE).unwrap();
    let job = Job {
        setups: vec![JobSetup::default()],
        stock: Stock::grown([2.0, 2.0, 1.0], [2.0, 2.0, 1.6]),
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    let stock_top = job.stock.bounds(part.bbox).unwrap().max[2];
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = op.kind == OpKind::Facing;
        if op.enabled {
            op.overrides.insert("linking".into(), json!("one-way"));
            op.overrides.insert("stepover_mm".into(), json!(5.0));
            op.overrides.insert("stepdown_mm".into(), json!(1.0));
        }
    }

    let planned = planner.plan_preview(&part, job).unwrap();
    let [path] = &planned.programs[0].toolpaths[..] else {
        panic!("Expected one facing path: {:?}", planned.operation_outcomes);
    };
    let moves: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::Event(_) => [].iter(),
            Span::ConstantAxis { moves, .. } => moves.iter(),
            _ => panic!("Unexpected span in fixed-axis facing: {span:?}"),
        })
        .collect();
    let rows: Vec<_> = moves
        .iter()
        .enumerate()
        .filter_map(|(index, motion)| (motion.kind == MoveKind::Cut).then_some(index))
        .collect();
    assert!(rows.len() >= 3);
    let links = link_options(LineDirection::OneWay);
    let min_return_z = stock_top
        + links.clearance.safe_distance
        + links.clearance.retract_distance
        + CLEARANCE_MARGIN;
    for pair in rows.windows(2) {
        let mut traversed = false;
        for motion in &moves[pair[0] + 1..pair[1]] {
            let bounds = motion.curve.bounds();
            if bounds.extent().truncate().max_element() <= 1e-8 {
                continue;
            }
            assert!(
                bounds.min.z >= min_return_z,
                "Facing return below {min_return_z}: {motion:?}"
            );
            assert_eq!(motion.kind, MoveKind::Rapid, "{motion:?}");
            traversed = true;
        }
        assert!(traversed, "Missing return between facing rows {pair:?}");
    }
}

#[test]
fn facing_committed_stock_matches_posted_replay() {
    let part = analyse_step(SAMPLE).unwrap();
    let job = Job {
        setups: vec![JobSetup::default()],
        stock: Stock::grown([2.0, 2.0, 1.0], [2.0, 2.0, 1.6]),
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    let first = job
        .operations
        .iter()
        .position(|op| op.kind == OpKind::Facing)
        .unwrap();
    let floor = job.operations[first].params["floor_z_mm"]["value"]
        .as_f64()
        .unwrap();
    let first_id = job.operations[first].id.clone();
    let final_id = job.duplicate_operation(&first_id).unwrap();
    for op in &mut job.operations {
        op.enabled = op.id == first_id || op.id == final_id;
        if op.enabled {
            let floor = if op.id == first_id {
                floor + 0.45
            } else {
                floor
            };
            op.overrides.insert("floor_z_mm".into(), json!(floor));
            op.overrides.insert("stepdown_mm".into(), json!(0.7));
        }
    }

    let planned = planner.plan_with_final_stock(&part, job.clone()).unwrap();
    let program = &planned.programs[0];
    let [rough, finish] = &program.toolpaths[..] else {
        panic!(
            "Expected two facing paths, {:?}",
            planned.operation_outcomes
        );
    };
    assert_eq!(rough.op.0, first_id);
    assert_eq!(finish.op.0, final_id);

    job.operations[first].enabled = false;
    let on_blank = planner.plan_preview(&part, job).unwrap();
    let path_on_blank = NextRegistry::production()
        .plan_operation(&on_blank, &final_id)
        .unwrap();
    assert_eq!(cut_levels(path_on_blank).len(), 3);
    let final_z = part.bbox.max[2];
    let levels = cut_levels(finish);
    assert_eq!(levels.len(), 1, "{levels:?}");
    assert!((levels[0] - final_z).abs() < 1e-8);

    let planned_stock = dexel(planned.committed_stock().unwrap());
    let [start_commit, end_commit]: [_; 2] = planned_stock.history().try_into().unwrap();
    assert_eq!(start_commit.op, rough.op);
    assert_eq!(end_commit.op, finish.op);
    assert!(start_commit.removed_mm3 > 0.0 && end_commit.removed_mm3 > 0.0);

    let (posted, case, _) = post_facing(&part, &planned, program);
    let pitch = planned_stock.spacing().into_iter().fold(0.0, f64::max);
    let replay = posted.replay(&case, pitch).unwrap();
    for gate in standard_gates(&case, &replay.measure(&case, pitch).unwrap()) {
        assert!(gate.pass, "{gate:?}");
    }
    let simulator_stock = &replay.sweep.simulation;
    let blank = planned.job.stock.bounds(part.bbox).unwrap();
    let [width, length, height]: [f64; 3] = std::array::from_fn(|i| blank.max[i] - blank.min[i]);
    let area = width * length;
    let blank_mm3 = area * height;
    let planned_mm3 = blank_mm3 - planned_stock.remaining_mm3();
    let posted_mm3 = blank_mm3 - simulator_stock.summary.remaining_mm3;
    let volume_tolerance = area * 2.0 * pitch;
    assert!(
        (planned_mm3 - posted_mm3).abs() <= volume_tolerance,
        "planner removal {planned_mm3:.3} mm³, posted removal {posted_mm3:.3} mm³, limit {volume_tolerance:.3} mm³"
    );
    eprintln!(
        "Two facing floors: planner removed {planned_mm3:.3} mm³, posted replay removed {posted_mm3:.3} mm³ at {pitch:.5} mm pitch"
    );

    // Sample above and below the final surface at points throughout the
    // footprint, clear of the side walls. Two pitches cover the grid error.
    for fx in [0.1, 0.5, 0.9] {
        for fy in [0.1, 0.5, 0.9] {
            let xy = [blank.min[0] + fx * width, blank.min[1] + fy * length];
            let top = simulator_stock.top_z(xy).unwrap();
            assert!((top - final_z).abs() <= 2.0 * pitch, "top at {xy:?}: {top}");
            for (z, occupied) in [
                (final_z - 2.0 * pitch, true),
                (final_z + 2.0 * pitch, false),
            ] {
                let point = [xy[0], xy[1], z];
                assert_eq!(
                    planned_stock
                        .occupied_at(Point3::from_array(point), planned_stock.time_s())
                        .unwrap(),
                    occupied,
                    "planner occupancy at {point:?}"
                );
                assert_eq!(
                    simulator_stock.contains(point, f64::INFINITY),
                    occupied,
                    "posted occupancy at {point:?}"
                );
            }
        }
    }
}

#[test]
fn facing_carries_part_frame_stock_across_setup_without_cuts() {
    let part = analyse_step(SAMPLE).unwrap();
    let setups = ["top", "left", "bottom"]
        .map(|side| JobSetup {
            id: side.into(),
            axes: crate::SetupAxes::facing(side).unwrap(),
            origin: Origin {
                z: OriginZ::PartTop,
                ..Origin::default()
            },
            ..JobSetup::default()
        })
        .to_vec();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            Job {
                setups,
                workholding: Some(Workholding::None),
                ..Job::default()
            },
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = op.kind == OpKind::Facing && op.setup == "top";
    }
    let bottom_id = "6a53bb85-ae9b-411b-af56-1f56006ba9c4";
    job.operations.push(Operation {
        id: bottom_id.into(),
        setup: "bottom".into(),
        geometry: Some(json!({"floor_z": 0.0})),
        ..Operation::new(OpKind::Facing)
    });
    let planned = planner.plan_with_final_stock(&part, job).unwrap();
    let [top, empty, bottom] = planned.programs.as_slice() else {
        panic!("Expected three setups");
    };
    assert_eq!(top.toolpaths.len(), 1, "{:?}", planned.operation_outcomes);
    assert!(empty.toolpaths.is_empty());
    assert_eq!(
        bottom.toolpaths.len(),
        1,
        "{:?}",
        planned.operation_outcomes
    );
    assert_eq!(bottom.toolpaths[0].op.0, bottom_id);
    let stock = dexel(planned.committed_stock().unwrap());
    let [top_commit, bottom_commit]: [_; 2] = stock.history().try_into().unwrap();
    assert_eq!(top_commit.op, top.toolpaths[0].op);
    assert_eq!(bottom_commit.op, bottom.toolpaths[0].op);
    let [x, y, z] = std::array::from_fn(|i| part.bbox.min[i].midpoint(part.bbox.max[i]));
    for cut_z in [part.bbox.min[2] - 0.5, part.bbox.max[2] + 0.5] {
        assert!(
            !stock
                .occupied_at(Point3::new(x, y, cut_z), stock.time_s())
                .unwrap()
        );
    }
    assert!(
        stock
            .occupied_at(Point3::new(x, y, z), stock.time_s())
            .unwrap()
    );
}

fn cut_levels(path: &Toolpath) -> Vec<f64> {
    let mut levels: Vec<_> = cut_moves(path)
        .map(|(axis, movement)| {
            assert_eq!(axis, Unit3::Z);
            movement.curve.start().z
        })
        .collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup();
    levels
}
