use super::*;
use chipwise_cam::analyse_step;

const BLIND_HOLE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/blind-hole.step");
const RIM: [[f64; 3]; 4] = [
    [-20., -15., 12.],
    [20., -15., 12.],
    [20., 15., 12.],
    [-20., 15., 12.],
];

fn reordered_part() -> Part {
    let step = std::str::from_utf8(BLIND_HOLE).unwrap();
    let original = "#16 = CLOSED_SHELL('',(#17,#137,#213,#293,#342,#369,#376,#431));";
    let reversed = "#16 = CLOSED_SHELL('',(#431,#376,#369,#342,#293,#213,#137,#17));";
    assert!(step.contains(original));
    analyse_step(step.replacen(original, reversed, 1).as_bytes()).unwrap()
}

fn wall(part: &Part) -> String {
    let walls: Vec<_> = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| face["kind"] == "cylinder")
        .collect();
    assert_eq!(walls.len(), 1);
    format!("face-{}", walls[0]["id"].as_u64().unwrap())
}

fn rim_edges(part: &Part) -> [String; 4] {
    std::array::from_fn(|corner| {
        let ends = [RIM[corner], RIM[(corner + 1) % RIM.len()]];
        let edges = part.mesh["edges"].as_array().unwrap();
        let edge = edges.iter().position(|edge| {
            let Some(coords) = edge.as_array().filter(|coords| coords.len() >= 6) else {
                return false;
            };
            let at = |i: usize, p: [f64; 3]| {
                p.into_iter()
                    .enumerate()
                    .all(|(axis, value)| coords[i + axis].as_f64() == Some(value))
            };
            let end = coords.len() - 3;
            (at(0, ends[0]) && at(end, ends[1])) || (at(0, ends[1]) && at(end, ends[0]))
        });
        format!(
            "edge-{}",
            edge.expect("the rectangular top rim has this edge")
        )
    })
}

fn reopen(draft: &Draft) -> Draft {
    read_draft(serde_json::from_slice(&serde_json::to_vec(draft).unwrap()).unwrap()).unwrap()
}

fn add(draft: &mut Draft, part: &Part, kind: &str, params: Value) -> String {
    let edit = json!({"kind":kind, "setup":"top", "params":params});
    draft.edit("add", None, &edit, None, part).unwrap()["opId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn checked_edits_use_the_same_binding_as_the_saved_draft() {
    let part = analyse_step(BLIND_HOLE).unwrap();
    let mut draft = Draft::new("linked.step", &part.sha256);
    draft.edit("setup", None, &json!({}), None, &part).unwrap();
    for (kind, field, link, pick) in [
        (
            "facing",
            "stickout",
            "stickoutReach",
            json!({"face":wall(&part)}),
        ),
        (
            "trace",
            "traceDepth",
            "traceDepthTo",
            json!({"edge":"edge-0","at":0.25}),
        ),
    ] {
        let params = json!({(field):pick});
        let body = json!({"kind":kind, "setup":"top", "params":params});
        draft.check_options("add", None, &body).unwrap();
        let id = add(&mut draft, &part, kind, params);
        let edit = |draft: &mut Draft, body: Value| {
            draft.check_options("edit", Some(&id), &body).unwrap();
            draft.edit("edit", Some(&id), &body, None, &part).unwrap();
        };
        assert_eq!(draft.ops[&id].params[link], pick);
        let pin = json!({"params":{(field):{"source":"override","value":pick}}});
        edit(&mut draft, json!({"params":{(field):2.5}}));
        assert!(!draft.ops[&id].params.contains_key(link));
        edit(&mut draft, pin.clone());
        assert_eq!(draft.ops[&id].params[link], pick);
        assert!(!draft.ops[&id].params.contains_key(field));
        for bad in [
            json!({(field):{"edge":"edge-0","at":2.0}}),
            json!({(field):1., (link):pick}),
        ] {
            let errors = draft
                .check_options("edit", Some(&id), &json!({"params":bad}))
                .unwrap_err();
            assert!(errors[0].field == field || errors[0].field == link);
        }
        edit(&mut draft, json!({"reset":[field]}));
        assert!(!draft.ops[&id].params.contains_key(link));
        edit(&mut draft, pin);
        edit(&mut draft, json!({"params":{(field):{"source":"calc"}}}));
        assert!(!draft.ops[&id].params.contains_key(link));
    }
}

#[test]
fn authored_geometry_follows_reordered_step_through_save_and_prepare() {
    let old = analyse_step(BLIND_HOLE).unwrap();
    let new = reordered_part();
    let (old_wall, new_wall) = (wall(&old), wall(&new));
    let (old_edges, new_edges) = (rim_edges(&old), rim_edges(&new));
    assert_ne!(old_wall, new_wall);
    let picked = (0..RIM.len())
        .find(|&i| old_edges[i] != new_edges[i])
        .expect("the re-export must renumber at least one selected edge");
    let before_pick = json!({"edge":old_edges[picked], "at":0.25});
    let after_pick = json!({"edge":new_edges[picked], "at":0.25});

    let mut draft = Draft::new("blind-hole.step", &old.sha256);
    draft.edit("setup", None, &json!({}), None, &old).unwrap();
    let setup_edit = json!({"rotaryAxis":{"face":old_wall}, "note":old_wall});
    draft
        .edit("setupSettings", Some("top"), &setup_edit, None, &old)
        .unwrap();
    let trace = add(
        &mut draft,
        &old,
        "trace",
        json!({"traceDepth":before_pick, "stickout":before_pick}),
    );
    let profile = add(
        &mut draft,
        &old,
        "contour",
        json!({"profileStart":before_pick}),
    );
    let limits = |edges: &[String], face: &str| {
        json!({
            "boundary":{"mode":"inside","offset":-0.25,"source":{"kind":"edgeLoop","edges":edges}},
            "avoid":[{"name":old_wall,"faces":[face],"clearance":0.75}]
        })
    };
    let finish = add(
        &mut draft,
        &old,
        "parallel_finish",
        limits(&old_edges, &old_wall),
    );
    let pick = json!({"params":{"finishStart":before_pick, "finishEnd":{"point":RIM[0]}}});
    draft
        .edit("edit", Some(&finish), &pick, None, &old)
        .unwrap();
    let draft = reopen(&draft);

    let (proposed, report) = draft.reimport(&old, &new);
    let next = reopen(&proposed.unwrap_or_else(|| panic!("{report}")));
    assert_eq!(report["detached"], json!([]));
    assert_eq!(next.engine.step.sha256, new.sha256);
    assert!(next.reimport(&old, &new).0.is_none());
    let (back, report) = next.reimport(&new, &old);
    let back = reopen(&back.unwrap_or_else(|| panic!("{report}")));
    assert_eq!(back.engine.step.sha256, old.sha256);
    assert_eq!(back.ops[&trace].params, draft.ops[&trace].params);
    assert_eq!(back.ops[&finish].params, draft.ops[&finish].params);
    assert_eq!(back.setup_settings, draft.setup_settings);
    assert_eq!(
        next.setup_settings["top"]["rotaryAxis"],
        json!({"face":new_wall})
    );
    assert_eq!(next.setup_settings["top"]["note"], json!(old_wall));
    assert_eq!(next.ops[&trace].params["traceDepthTo"], after_pick);
    assert_eq!(next.ops[&trace].params["stickoutReach"], after_pick);

    let expected = spec::resolve_part_pick(&old, &before_pick, [0., 0., -1.]).unwrap();
    for (draft, part, pick, edges, face) in [
        (&draft, &old, &before_pick, &old_edges, &old_wall),
        (&next, &new, &after_pick, &new_edges, &new_wall),
    ] {
        let job = draft.prepare(part).unwrap();
        let rotary = job.setups[0].rotary_axis.unwrap();
        assert_eq!(rotary.nearest([1., 2., 6.]), [0., 0., 6.]);
        let operation = |id: &str| job.operations.iter().find(|op| op.id == id).unwrap();
        assert_eq!(
            operation(&trace).overrides["trace_depth_to"],
            json!(expected)
        );
        assert_eq!(operation(&trace).overrides["reach_point"], json!(expected));
        assert_eq!(&operation(&profile).overrides["start_point"], pick);
        assert_eq!(
            spec::resolve_part_pick(part, pick, [0., 0., -1.]),
            Some(expected)
        );
        let expected_limits = limits(edges, face);
        let overrides = &operation(&finish).overrides;
        assert_eq!(overrides["finish_start"], json!(expected));
        assert_eq!(overrides["finish_end"], json!(RIM[0]));
        assert_eq!(overrides["boundary"], expected_limits["boundary"]);
        assert_eq!(overrides["avoid"], expected_limits["avoid"]);
        let loop_edges: Vec<String> =
            serde_json::from_value(overrides["boundary"]["source"]["edges"].clone()).unwrap();
        let vertices = part.edge_loop(&loop_edges).unwrap();
        assert_eq!(vertices.first(), vertices.last());
        assert!(RIM.iter().all(|corner| vertices.contains(corner)));
        assert!(vertices.iter().all(|point| point[2] == 12.));
    }
}

#[test]
fn a_lost_avoid_face_refuses_reimport_without_changing_the_saved_draft() {
    let old = analyse_step(BLIND_HOLE).unwrap();
    let new = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/tall-block.step"
    ))
    .unwrap();
    let wall = wall(&old);
    let mut draft = Draft::new("blind-hole.step", &old.sha256);
    draft.edit("setup", None, &json!({}), None, &old).unwrap();
    let finish = add(
        &mut draft,
        &old,
        "parallel_finish",
        json!({"avoid":[{"name":"Hole wall","faces":[wall]}]}),
    );
    let draft = reopen(&draft);
    let saved = serde_json::to_value(&draft).unwrap();

    let (proposed, report) = draft.reimport(&old, &new);
    assert!(proposed.is_none(), "{report}");
    assert_eq!(
        report["detached"],
        json!([{"kind":"operation","id":finish,"picks":[format!("Avoid · {wall}")]}])
    );
    assert_eq!(serde_json::to_value(&draft).unwrap(), saved);
    assert!(draft.prepare(&old).is_ok());
}

#[test]
fn reimport_preserves_authored_stock_construction_when_model_dimensions_change() {
    let block = include_str!("../../../../../cam/fixtures/coupons/tall-block.step");
    let raised = block
        .replace(",30.));", ",37.));")
        .replace("(30.,0.)", "(37.,0.)");
    let old = analyse_step(block.as_bytes()).unwrap();
    let new = analyse_step(raised.as_bytes()).unwrap();
    let placement = json!([
        {"anchor":"center","offset":0.},
        {"anchor":"minus","offset":1.},
        {"anchor":"minus","offset":3.}
    ]);
    for stock in [json!({"size":[46.,36.,43.]}), json!({"extra":[6.,6.,6.]})] {
        let mut draft = Draft::new("block.step", &old.sha256);
        draft.edit("setup", None, &json!({}), None, &old).unwrap();
        let mut stock = stock;
        stock["mode"] = json!("box");
        stock["placement"] = placement.clone();
        draft
            .edit("settings", None, &json!({"stock":stock}), None, &old)
            .unwrap();
        let before = draft.prepare(&old).unwrap();
        let (next, report) = draft.reimport(&old, &new);
        let next = reopen(&next.unwrap_or_else(|| panic!("{report}")));
        assert_eq!(next.settings["stock"], draft.settings["stock"]);
        assert_eq!(json!(next.engine.stock), json!(draft.engine.stock));
        let after = next.prepare(&new).unwrap();
        assert_eq!(json!(before.stock), json!(after.stock));
        let old_bounds = before.stock.bounds(old.bbox).unwrap();
        let new_bounds = after.stock.bounds(new.bbox).unwrap();
        assert_eq!(old_bounds.min, new_bounds.min);
        assert_eq!(
            new_bounds.max[2] - old_bounds.max[2],
            if stock["size"].is_null() { 7. } else { 0. }
        );
    }
}
