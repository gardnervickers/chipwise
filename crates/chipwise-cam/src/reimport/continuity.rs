use super::*;
use crate::{
    GeometryChain, Operation, OperationTargets, Setup, analyse_step, authoring, spec::OpKind,
};
use serde_json::json;

const BLOCK: &str = include_str!("../../../../cam/fixtures/coupons/tall-block.step");

#[test]
fn wrapped_pocket_remaps_the_wrap_datum_independently_of_the_floor_pick() {
    let part = analyse_step(include_bytes!("../../../../cam/samples/shaft-groove.step")).unwrap();
    let cylinders = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| face["kind"] == "cylinder")
        .map(|face| face["id"].as_u64().unwrap());
    let [first, second, floor, ..] = cylinders.collect::<Vec<_>>()[..] else {
        panic!("fixture needs two datum candidates and a floor");
    };
    let mut job = Job {
        operations: vec![Operation {
            id: "wrapped".into(),
            targets: Some(OperationTargets {
                faces: vec![floor],
                ..Default::default()
            }),
            geometry: Some(json!({"wrap_face": first, "top_level_mm": 2.})),
            ..Operation::new(OpKind::WrappedPocket)
        }],
        ..Job::default()
    };
    let before = serde_json::to_value(&job).unwrap();
    let mut matched = matches(&part, &part);
    matched.faces.remove(&(first as usize));
    let detached = renumber(&mut job, &matched);
    assert_eq!(detached[0].picks, [format!("Wrap cylinder · face-{first}")]);
    assert_eq!(serde_json::to_value(&job).unwrap(), before);
    // Exercise face slot reassignment independently of the matcher's algorithm.
    matched.faces.insert(first as usize, second as usize);
    matched.faces.insert(second as usize, first as usize);
    assert!(renumber(&mut job, &matched).is_empty());
    let operation = &job.operations[0];
    assert_eq!(
        operation.geometry,
        Some(json!({"wrap_face": second, "top_level_mm": 2.}))
    );
    assert_eq!(operation.targets.as_ref().unwrap().faces, [floor]);
}

#[test]
fn face_contours_remap_sources_atomically_and_keep_the_loop_filter() {
    let old = analyse_step(BLOCK.as_bytes()).unwrap();
    let raised = BLOCK
        .replace(",30.));", ",37.));")
        .replace("(30.,0.)", "(37.,0.)");
    let new = analyse_step(raised.as_bytes()).unwrap();
    let top = |part: &Part| {
        faces(part)
            .into_iter()
            .find(|(_, f)| f.direction == Some([0., 0., 1.]))
            .unwrap()
            .0
    };
    let recipe = crate::FaceContours {
        faces: vec![top(&old)],
        loops: crate::FaceContourLoops::Outer,
    };
    let targets = OperationTargets {
        face_contours: Some(recipe.clone()),
        ..Default::default()
    };
    let mut suggested = Operation::new(OpKind::Trace);
    suggested.set_targets(targets.clone());
    let mut job = Job {
        operations: vec![
            Operation {
                targets: Some(targets),
                ..Operation::new(OpKind::Trace)
            },
            suggested,
        ],
        ..Job::default()
    };
    job.step.sha256.clone_from(&old.sha256);
    let before = serde_json::to_value(&job).unwrap();
    let mut matched = matches(&old, &new);
    let mapped = matched.faces.remove(&top(&old)).unwrap();
    let detached = renumber(&mut job, &matched);
    assert_eq!(detached.len(), 2, "{detached:?}");
    assert!(
        detached
            .iter()
            .all(|item| item.picks[0].contains("Face Contours"))
    );
    assert_eq!(serde_json::to_value(&job).unwrap(), before);
    matched.faces.insert(top(&old), mapped);
    assert!(renumber(&mut job, &matched).is_empty());
    let wanted = crate::FaceContours {
        faces: vec![top(&new)],
        ..recipe
    };
    let authored = job.operations[0].targets.as_ref().unwrap();
    for target in [authored, job.operations[1].targets.as_ref().unwrap()] {
        assert_eq!(target.face_contours.as_ref(), Some(&wanted));
        assert!(target.chains.is_empty());
    }
    let setup = json!({"origin_model":[0,0,0], "rotation":[[1,0,0],[0,1,0],[0,0,1]]});
    let surface = crate::operation_targets::SurfaceTargets::new(&new, &setup);
    let geometry = crate::operation_targets::geometry(&job.operations[0], &[], &surface).unwrap();
    let contour: GeometryChain =
        serde_json::from_value(geometry["resolved_chains"][0].clone()).unwrap();
    let points = new.resolve_chain(&contour).unwrap();
    assert!(points.iter().all(|point| (point[2] - 37.).abs() < 1e-9));
}

fn vertical(part: &Part) -> usize {
    part.mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e[0] == -20. && e[1] == -15. && e[3] == -20. && e[4] == -15.)
        .unwrap()
}

#[test]
fn changed_height_and_reversed_curve_keep_the_same_end_and_station() {
    let old = analyse_step(BLOCK.as_bytes()).unwrap();
    // Move only the top plane. Reverse one EDGE_CURVE and both uses,
    // equivalent to an exporter starting the same line at the other end.
    let changed = BLOCK
        .replace(",30.));", ",37.));")
        .replace("(30.,0.)", "(37.,0.)")
        .replace("#22,#24,#26,.T.", "#24,#22,#26,.F.")
        .replace(
            "#20 = ORIENTED_EDGE('',*,*,#21,.F.)",
            "#20 = ORIENTED_EDGE('',*,*,#21,.T.)",
        )
        .replace(
            "#261 = ORIENTED_EDGE('',*,*,#21,.T.)",
            "#261 = ORIENTED_EDGE('',*,*,#21,.F.)",
        );
    let new = analyse_step(changed.as_bytes()).unwrap();
    assert_eq!(new.bbox.max[2], 37.);
    let (i, j) = (vertical(&old), vertical(&new));
    let m = matches(&old, &new);
    assert_eq!(m.faces.len(), 6);
    assert_eq!(m.resized_faces.len(), 4);
    assert_eq!(m.resized_edges.len(), 4);
    assert_eq!(m.edges[&i], j);
    assert!(m.reversed_edges.contains(&i));
    let mut chain = old.geometry_chain(&[format!("edge-{i}")], true).unwrap();
    chain.start_extension = 1.;
    chain.end_extension = 3.;
    chain.offset = -0.5;
    chain.side = Some(crate::ChainSide::Inside);
    chain.flip_side = true;
    let mut raw = json!({"chains":[chain],"station":{"edge":i,"at":0.25}});
    assert!(renumber_value(&mut raw, &m).is_empty());
    let after: GeometryChain = serde_json::from_value(raw["chains"][0].clone()).unwrap();
    let mut points = old.resolve_chain(&chain).unwrap();
    for p in &mut points {
        if p[2] == 30. {
            p[2] = 37.;
        }
    }
    assert_eq!(new.resolve_chain(&after).unwrap(), points);
    assert_eq!(after.flip_side, chain.flip_side);
    assert_eq!(
        (
            after.start_extension,
            after.end_extension,
            after.side,
            after.offset
        ),
        (1., 3., chain.side, -0.5)
    );
    assert_eq!(raw["station"], json!({"edge":j,"at":0.75}));
    assert_eq!(
        crate::spec::resolve_part_pick(&new, &raw["station"], [0., 0., -1.]),
        Some([-20., -15., 9.25])
    );
    assert!(renumber_value(&mut raw, &matches(&new, &old)).is_empty());
    assert_eq!(raw["chains"][0], json!(chain));
    assert_eq!(raw["station"], json!({"edge":i,"at":0.25}));
}

#[test]
fn reordering_vertices_reverses_a_walk_but_disconnects_refuse_atomically() {
    let old = analyse_step(BLOCK.as_bytes()).unwrap();
    let mut new = analyse_step(BLOCK.as_bytes()).unwrap();
    let wire = old.face_chains(0).unwrap().remove(0);
    let ids = wire.edges[..2].to_vec();
    let chain = old.geometry_chain(&ids, false).unwrap();
    let before = old.resolve_chain(&chain).unwrap();
    for pair in new.mesh["edge_vertices"].as_array_mut().unwrap() {
        for id in pair.as_array_mut().unwrap() {
            *id = json!(100 - id.as_u64().unwrap());
        }
    }
    assert_ne!(new.resolve_chain(&chain).unwrap(), before);
    let mut value = json!({"chains":[chain],"stockChains":[wire]});
    let original = value.clone();
    assert!(renumber_value(&mut value, &matches(&old, &new)).is_empty());
    let remapped: GeometryChain = serde_json::from_value(value["chains"][0].clone()).unwrap();
    assert!(remapped.reversed);
    assert_eq!(new.resolve_chain(&remapped).unwrap(), before);
    let next: GeometryChain = serde_json::from_value(value["stockChains"][0].clone()).unwrap();
    let walk = new.resolve_chain(&next).unwrap();
    let old_walk = old.resolve_chain(&wire).unwrap();
    assert!(
        walk.windows(2)
            .all(|step| old_walk.windows(2).any(|pair| step == pair))
    );
    let id = ids[0]
        .strip_prefix("edge-")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    new.mesh["edge_vertices"][id] = json!([110, 111]);
    let mut refused = original.clone();
    let lost = renumber_value(&mut refused, &matches(&old, &new));
    assert_eq!(lost.len(), 2, "{lost:?}");
    assert_eq!(refused, original);
}

#[test]
fn same_importer_identity_survives_a_different_mesh() {
    let bytes = include_bytes!("../../../../cam/fixtures/coupons/blind-hole.step");
    let old = analyse_step(bytes).unwrap();
    let fine = crate::analyse_step_with_mesh_limit(bytes, 0.0005).unwrap();
    assert_ne!(old.mesh["positions"], fine.mesh["positions"]);
    let m = matches(&old, &fine);
    assert_eq!(m.faces.len(), old.mesh["faces"].as_array().unwrap().len());
    assert_eq!(m.edges.len(), old.mesh["edges"].as_array().unwrap().len());
    for (&i, &j) in &m.edges {
        assert_eq!(old.edge_reference(i), fine.edge_reference(j));
    }
}

#[test]
fn a_parked_stock_contour_blocks_the_donor_and_its_receiver_until_replaced() {
    let part = analyse_step(BLOCK.as_bytes()).unwrap();
    let rim = faces(&part)
        .into_iter()
        .find(|(_, f)| f.direction == Some([0., 0., 1.]))
        .unwrap()
        .0;
    let wire = part.face_chains(rim).unwrap().remove(0);
    let mut job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    let plan = crate::Planner::default()
        .plan_preview(&part, job.clone())
        .unwrap();
    let mut add = |targets| {
        job.add_operation(
            OpKind::Trace.as_str(),
            &job.setups[0].id.clone(),
            targets,
            None,
            Default::default(),
        )
        .unwrap()
    };
    let donor = add(OperationTargets {
        chains: vec![wire.clone()],
        stock_chains: vec![wire.clone()],
        ..Default::default()
    });
    let receiver = add(OperationTargets {
        chain_source: Some(donor.clone()),
        ..Default::default()
    });
    authoring::change_method(
        &mut job.operations[0],
        authoring::CommandId::Trace,
        "planar",
    );
    let parked = job.operations[0].unresolved_targets.as_ref().unwrap();
    assert_eq!(parked.stock_chains, [wire.clone()]);
    for id in [&donor, &receiver] {
        let refusal = plan
            .validate_target_edit(job.clone(), id, &part)
            .unwrap_err();
        assert!(refusal.contains("previous chain selection"), "{refusal}");
    }
    job.operations[0].unresolved_targets = None;
    for id in [&donor, &receiver] {
        plan.validate_target_edit(job.clone(), id, &part).unwrap();
    }
}

#[test]
fn even_a_disabled_parked_pick_must_match_before_reuse() {
    let old = analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/blind-hole.step"
    ))
    .unwrap();
    let new = analyse_step(BLOCK.as_bytes()).unwrap();
    let wall = faces(&old)
        .into_iter()
        .find(|(_, f)| f.kind == "cylinder")
        .unwrap()
        .0;
    let mut job = Job {
        operations: vec![Operation {
            enabled: false,
            unresolved_targets: Some(OperationTargets {
                faces: vec![wall as u64],
                ..Default::default()
            }),
            ..Operation::new(OpKind::Trace)
        }],
        ..Job::default()
    };
    let before = json!(job);
    let lost = renumber(&mut job, &matches(&old, &new));
    assert_eq!(lost[0].picks, [format!("Previous method · face-{wall}")]);
    assert_eq!(json!(job), before);
}

#[test]
fn a_split_edge_cannot_be_replaced_by_either_half() {
    // Split one edge in both incident wires, retaining its old STEP entity
    // on the lower half. A stale entity number is not an identity.
    let split = BLOCK
        .replace(
            "#21 = EDGE_CURVE('',#22,#24,#26,.T.);",
            "
#500 = VERTEX_POINT('',#501);
#501 = CARTESIAN_POINT('',(-20.,-15.,15.));
#21 = EDGE_CURVE('',#22,#500,#26,.T.);
#502 = EDGE_CURVE('',#500,#24,#26,.T.);
#503 = ORIENTED_EDGE('',*,*,#502,.F.);
#504 = ORIENTED_EDGE('',*,*,#502,.T.);",
        )
        .replace("(#20,#55", "(#503,#20,#55")
        .replace("#261,#262", "#261,#504,#262");
    let old = analyse_step(BLOCK.as_bytes()).unwrap();
    let new = analyse_step(split.as_bytes()).unwrap();
    let i = vertical(&old);
    let m = matches(&old, &new);
    assert_eq!(
        new.mesh["edges"].as_array().unwrap().len(),
        old.mesh["edges"].as_array().unwrap().len() + 1
    );
    assert!(!m.edges.contains_key(&i));
    let mut raw = json!({"chains":[old.geometry_chain(&[format!("edge-{i}")],true).unwrap()],"edge_references":[old.edge_reference(i).unwrap()]});
    let before = raw.clone();
    let detached = renumber_value(&mut raw, &m);
    assert_eq!(detached.len(), 2, "{detached:?}");
    assert_eq!(raw, before);
    let reverse = matches(&new, &old);
    assert!(!reverse.edges.values().any(|&j| j == i));
}

#[test]
fn two_equal_through_holes_that_both_move_need_new_picks() {
    let holes = include_str!("../../../../cam/fixtures/coupons/holes.step");
    let moved = holes
        .replace("(-13.,", "(-11.,")
        .replace("(-10.5,", "(-8.5,")
        .replace("(7.,7.)", "(9.,7.)")
        .replace("(7.,23.)", "(9.,23.)");
    let old = analyse_step(holes.as_bytes()).unwrap();
    let new = analyse_step(moved.as_bytes()).unwrap();
    for (before, after, x) in [(&old, &new, -13.), (&new, &old, -11.)] {
        let m = matches(before, after);
        let walls: Vec<_> = faces(before)
            .into_iter()
            .filter_map(|(id, f)| (f.kind == "cylinder" && f.origin.unwrap()[0] == x).then_some(id))
            .collect();
        assert_eq!(walls.len(), 2);
        for wall in walls {
            assert!(!m.faces.contains_key(&wall));
            for rim in before.face_chains(wall).unwrap() {
                let mut value = json!({"chains":[rim]});
                assert!(!renumber_value(&mut value, &m).is_empty());
            }
        }
        let blind = faces(before)
            .into_iter()
            .find(|(_, f)| f.radius == Some(2.1))
            .unwrap()
            .0;
        assert_eq!(faces(after)[&m.faces[&blind]].radius, Some(2.1));
    }
}

#[test]
fn swapping_hole_diameters_cannot_silently_swap_the_selected_wall() {
    // Two exports with one of the equal through holes enlarged. A wall can
    // follow either the diameter or its axis. Neither is a unique match.
    let enlarge = |y: &str, entities: &[usize]| {
        let mut step = include_str!("../../../../cam/fixtures/coupons/holes.step")
            .replace(&format!("(-10.5,{y},"), &format!("(-10.,{y},"));
        for entity in entities {
            step = step.replace(&format!("#{entity},2.5);"), &format!("#{entity},3.);"));
        }
        analyse_step(step.as_bytes()).unwrap()
    };
    let a = enlarge("-8.", &[270, 277, 283, 470, 477]);
    let b = enlarge("8.", &[332, 339, 345, 496, 503]);
    for (old, new) in [(&a, &b), (&b, &a)] {
        let wall = faces(old)
            .into_iter()
            .find(|(_, f)| f.radius == Some(3.))
            .unwrap()
            .0;
        let m = matches(old, new);
        assert!(!m.faces.contains_key(&wall));
        let mut pick = json!({"face":wall});
        assert!(!renumber_value(&mut pick, &m).is_empty());
    }
}

#[test]
fn raising_a_rounded_pocket_preserves_each_equal_radius_corner_trim() {
    let step = include_str!("../../../../cam/fixtures/coupons/pocket.step");
    // Raise the top and its pocket together, lengthening the surrounding
    // walls. Reverse face enumeration to force actual slot changes.
    let raised = step
        .replace(",10.));", ",14.));")
        .replace(",6.));", ",10.));")
        .replace("(10.,0.)", "(14.,0.)")
        .replace(
            "#17,#137,#213,#484,#533,#560,#567,#643,#692,#742,\n    #791,#841,#890,#939,#966",
            "#966,#939,#890,#841,#791,#742,#692,#643,#567,#560,#533,#484,#213,#137,#17",
        );
    let old = analyse_step(step.as_bytes()).unwrap();
    let new = analyse_step(raised.as_bytes()).unwrap();
    assert_eq!(new.bbox.max[2], 14.);
    let before = faces(&old);
    let after = faces(&new);
    let m = matches(&old, &new);
    let walls: Vec<_> = before
        .iter()
        .filter(|(_, f)| f.radius == Some(3.))
        .collect();
    assert_eq!(walls.len(), 4);
    assert!(walls.iter().any(|(i, _)| m.faces[*i] != **i));
    for (&i, old_wall) in walls {
        let j = m.faces[&i];
        let translate = |[x, y, z]: [f64; 3]| [x, y, z + 4.];
        assert!(distance(translate(old_wall.centroid), after[&j].centroid) <= SAME);
        assert!(distance(m.moved_faces[&i], [0., 0., 4.]) <= SAME);
        // Every incident edge follows the same translation, including the
        // curved rims at the top and floor.
        let incident = old.model.as_ref().unwrap().edge_faces();
        for (edge, _) in incident
            .iter()
            .enumerate()
            .filter(|(_, pair)| pair.contains(&i))
        {
            assert!(distance(m.moved_edges[&edge], [0., 0., 4.]) <= SAME);
        }
    }
}
