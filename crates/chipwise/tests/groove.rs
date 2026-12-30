//! Each imported coupon contains the target and the blank after the mouth
//! was prepared. All remaining stock in the two shoulder bands is real.
use chipwise::{Document, Engine, EngineOptions, Job, Part, job::OperationTargets};
use serde_json::json;

const RAIL: &[u8] = include_bytes!("../../../cam/fixtures/coupons/groove-rail.step");
const RING: &[u8] = include_bytes!("../../../cam/fixtures/coupons/groove-ring.step");

fn example(source: &[u8]) -> (Part, Job) {
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"generic-mill",
        "bodies":{"stock":"0.1"},
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[0.,0.,0.]}}],
        "workholding":"none"
    }))
    .unwrap();
    job.tool_library.tools.push(json!({
        "type":"slot_mill","name":"9 mm keyseat","id":"ts9","number":54,"diameter":9.,
        "flute_length":2.,"flutes":4,"neck_length":8.,"neck_diameter":3.,
        "shank_diameter":9.,"stickout":18.,"overall_length":42.,
        "holder_diameter":20.,"holder_length":28.,"tool_material":"carbide"
    }));
    let part = Part::from_step_for_job(source, &job).unwrap();
    let faces = part.inner().analysis["faces"].as_array().unwrap();
    let floor = faces
        .iter()
        .find(|f| {
            f["kind"] == "plane"
                && f["direction"][2] == 1.
                && (f["centroid"][2].as_f64().unwrap() - 3.).abs() < 1e-6
        })
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    job.add_operation("groove","top",OperationTargets {faces:vec![floor],..Default::default()},None,
        json!({"tool":"ts9","radial_allowance_mm":0.2,"roof_allowance_mm":0.15,"bottom_allowance_mm":0.3,"stepover_mm":1.,"stepdown_mm":1.}).as_object().unwrap().clone()).unwrap();
    (part, job)
}

fn run(source: &[u8]) {
    let (part, job) = example(source);
    let doc = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let mut control = chipwise::PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let plan = engine.plan(&doc, &control).unwrap();
    assert!(
        !plan.toolpaths("top").is_empty(),
        "{:?}",
        plan.job().operations[0].reason
    );
    let checked = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .evaluate_post(&doc, &plan, &checked, &Default::default())
        .unwrap();
    assert_eq!(posted.files.len(), 1, "{:?}", posted.decisions);
    let program = &posted.files[0].text;
    eprintln!("{program}");
    assert!(program.contains("F75") && program.contains("F200"));
    let setup = &checked.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    let ring = source == RING;
    let before = plan.stock_before(&plan.job().operations[0].id).unwrap();
    let after = plan.final_stock().unwrap();
    let motion = setup.motion();
    let replay = setup.replay();
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    let mut min_r = f64::INFINITY;
    let mut max_r = f64::NEG_INFINITY;
    let mut descend = false;
    let mut withdraw = false;
    // Check the decoded assembly, not just the generated chart path.
    for m in &motion.moves {
        let Some(tool) = m.tool else {
            continue;
        };
        assert_eq!(replay.tools[tool].diameter, 9.);
        for sample in m.samples_with_extent(&*replay.machine, 0.01, 25.).unwrap() {
            let [x, y, z] = sample.pose.tip;
            if z >= 10. {
                continue;
            }
            let radial = (x - 2.).hypot(y);
            let outside = if ring {
                radial + 4.5 < 6.
            } else {
                x.abs() > 13. + 4.5
            };
            if (m.from[2] - m.to[2]).abs() > 1e-5 {
                assert!(outside, "axial travel behind a lip at {x} {y} {z}");
                descend |= m.from[2] > m.to[2];
                withdraw |= m.from[2] < m.to[2];
            }
            if outside {
                continue;
            }
            min_z = min_z.min(z);
            max_z = max_z.max(z + 2.);
            let r = if ring { radial } else { y.abs() };
            max_r = max_r.max(r + 4.5);
            if ring {
                min_r = min_r.min(6. - r - 1.5);
            } else {
                min_r = min_r.min(4. - r - 1.5);
            }
        }
    }
    assert!(descend && withdraw && min_r > 1.);
    let target = if ring { 7.3 } else { 5.8 };
    for (measured, expected) in [(min_z, 3.3), (max_z, 5.85), (max_r, target)] {
        assert!(
            (measured - expected).abs() < 0.002,
            "{measured} vs {expected}"
        );
    }
    let removed = setup.stock().removed_volume_by_line().values().sum::<f64>();
    eprintln!(
        "ring={ring}, envelope {min_z}..{max_z}, radial reach {max_r}, neck gap {min_r}, removed {removed}, pitch {:?}",
        setup.stock().grid().pitch
    );
    assert!(removed > 100.);
    for station in [-1., 0., 1.] {
        for side in [-1., 1.] {
            let at = |r: f64, z| {
                if ring {
                    let a: f64 = std::f64::consts::PI * (1. + station * 0.965) * side;
                    [2. + r * a.cos(), r * a.sin(), z]
                } else {
                    [station * 12.5, r * side, z]
                }
            };
            // At entry, mid-cut and departure the same lip and floor must
            // survive while stock initially filling both head bands goes.
            for (p, keep) in [
                (at(target - 0.65, 2.8), true),
                (at(target - 0.65, 3.8), false),
                (at(target - 0.65, 5.5), false),
                (at(target - 0.65, 6.2), true),
                (at(target + 0.4, 4.4), true),
            ] {
                assert!(
                    before.occupied(p.into()).unwrap().inside && setup.stock().contains(p, 0.),
                    "incoming {p:?}"
                );
                assert_eq!(after.occupied(p.into()).unwrap().inside, keep, "plan {p:?}");
                assert_eq!(
                    setup.stock().contains(p, motion.total),
                    keep,
                    "replay {p:?}"
                );
            }
        }
    }
}
#[test]
fn rail() {
    run(RAIL);
}
#[test]
fn ring() {
    run(RING);
}

#[test]
fn insertion_and_retreat_are_part_of_the_proof() {
    let engine = Engine::new(EngineOptions::default());
    let refuse = |part: Part, job: Job| {
        let doc = Document::new(part, job);
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        assert!(plan.toolpaths("top").is_empty(), "published a blocked path");
        let why = plan.job().operations[0].reason.as_deref().unwrap();
        eprintln!("refused {why}");
        why.to_string()
    };
    let (part, job) = example(RING);
    // Ø13 fits in the Ø14.6 cut but cannot pass the Ø12 opening.
    let mut large = job.clone();
    large.tool_library.tools[0]["diameter"] = json!(13.);
    assert!(refuse(part.clone(), large).contains("bore"));
    let mut short = job.clone();
    short.tool_library.tools[0]["neck_length"] = json!(1.);
    refuse(part.clone(), short);
    let mut thick = job.clone();
    thick.tool_library.tools[0]["flute_length"] = json!(2.7);
    assert!(refuse(part.clone(), thick).contains("thicker"));
    // At 6 mm stickout the same slim shank fits the bore but the
    // holder cannot clear the top of the job.
    let mut holder = job.clone();
    holder.tool_library.tools[0]["shank_diameter"] = json!(3.);
    holder.tool_library.tools[0]["neck_length"] = json!(3.);
    holder.tool_library.tools[0]["stickout"] = json!(6.);
    refuse(part.clone(), holder);
    let mut wrong = job.clone();
    wrong.operations[0]
        .overrides
        .insert("tool".into(), json!("em4"));
    refuse(part.clone(), wrong);
    let mut invalid = job.clone();
    invalid.operations[0]
        .overrides
        .insert("roof_allowance_mm".into(), json!(-0.1));
    refuse(part.clone(), invalid);
    let mut solid = job;
    solid.bodies.stock = None;
    solid.bodies.part = Some("0.0".into());
    solid.stock = chipwise::job::Stock::Bounds {
        min: [-13., -11., 0.],
        max: [13., 11., 10.],
    };
    refuse(part, solid);
    let (part, mut rail) = example(RAIL);
    rail.tool_library.tools[0]["neck_diameter"] = json!(6.);
    assert!(refuse(part, rail).contains("neck"));
}

#[test]
fn opposite_bore_entry_keeps_the_allowances_in_the_operation_frame() {
    // Turn the setup over. The original floor pick is now the underside
    // of the lip. A smaller head changes the radius of both orbits.
    let (part, mut job) = example(RING);
    job.machine = "xyza-table".into();
    job.tool_library.tools[0]["diameter"] = json!(8.);
    job.operations[0].orientation = Some(
        serde_json::from_value(json!({
            "kind":"rotary","a":180.
        }))
        .unwrap(),
    );
    let saved = Document::new(part.clone(), job).save();
    let doc = Document::load(part, &saved).unwrap();
    // Loading an engine-only operation adds the workbench command.
    let mut authored: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    authored["operations"][0]["command"] = json!("mill_slot");
    authored["operations"][0]["method"] = json!("groove");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&doc.save()).unwrap(),
        authored
    );
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(
        !plan.toolpaths("top").is_empty(),
        "{:?}",
        plan.job().operations[0].reason
    );
    let checked = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &checked, &Default::default())
        .unwrap();
    assert_eq!(post.files.len(), 1, "{:?}", post.decisions);
    eprintln!("{}", post.files[0].text);
    assert!(post.files[0].text.contains("A180"));
    let setup = &checked.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    // During indexing the tip rotates in part coordinates outside the
    // workpiece. Only the motion after the turn approaches the bore.
    let moves = &setup.motion().moves;
    let turn = moves.iter().position(|m| m.from[3] != m.to[3]).unwrap();
    assert_eq!([moves[turn].from[3], moves[turn].to[3]], [0., 180.]);
    assert_eq!(moves[turn].from[..3], moves[turn].to[..3]);
    assert!(moves[turn].from[2] > 11f64.hypot(10.));
    assert!(
        moves[..=turn]
            .iter()
            .all(|m| m.semantic != Some(chipwise_sim::motion::MoveSemantic::Cut))
    );
    for m in &moves[turn + 1..] {
        assert_eq!([m.from[3], m.to[3]], [180., 180.]);
        if m.tool.is_none() {
            continue;
        }
        for p in m
            .samples_with_extent(&*setup.replay().machine, 0.01, 25.)
            .unwrap()
        {
            let [x, y, z] = p.pose.tip;
            if (x - 2.).hypot(y) + 4. <= 6. || z < 0. {
                continue;
            }
            assert!(p.pose.axis[2] < -0.99999, "{:?} {:?}", p.pose, m);
            lo = lo.min(z - 2.);
            hi = hi.max(z);
        }
    }
    assert!(
        (lo - 3.15).abs() < 0.002 && (hi - 5.7).abs() < 0.002,
        "{lo}..{hi}"
    );
    assert!(!setup.stock().contains([8.7, 0., 4.5], f64::INFINITY));
}

#[test]
fn tool_and_feature_are_sufficient() {
    for source in [RAIL, RING] {
        let (part, mut job) = example(source);
        job.operations[0].overrides.retain(|k, _| k == "tool");
        let doc = Document::new(part, job);
        let engine = Engine::new(EngineOptions::default());
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        assert!(
            !plan.toolpaths("top").is_empty(),
            "ring={} {:?}",
            source == RING,
            plan.job().operations[0].reason
        );
        let checked = engine.verify(&doc, &plan, &Default::default()).unwrap();
        let post = engine
            .evaluate_post(&doc, &plan, &checked, &Default::default())
            .unwrap();
        assert_eq!(post.files.len(), 1, "{:?}", post.decisions);
    }
}
