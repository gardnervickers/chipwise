//! The plain ring has a 28 mm OD, 6 mm bore and ends at model Z0 and Z12.
use chipwise::{Document, Engine, Job, Part};
use chipwise_cam::OperationTargets;
use chipwise_geom::Point3;
use chipwise_sim::motion::MoveSemantic;
use serde_json::{Value, json};
use std::f64::consts::TAU;

const STEP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/plain-ring.step");
fn request(settings: Value, flip: bool, outer: bool) -> Document {
    let sign = if flip { -1. } else { 1. };
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"generic-mill",
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,sign]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[3.,-4.,2.]}}],
        "stock":{"kind":"round","axis":"z","diameter":{"fixed":28.},"length":{"grow":0.}},
        "workholding":"none"
    }))
    .unwrap();
    job.step.filename = "plain-ring.step".into();
    let part = Part::from_step_for_job(STEP, &job).unwrap();
    let face = part.inner().analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "cylinder" && f["radius"] == if outer { 14. } else { 3. })
        .unwrap();
    let mut targets = OperationTargets::default();
    let id = face["id"].as_u64().unwrap();
    targets.faces.push(id);

    let mut options = json!({"tool":"tm3","feed_mm_min":125.,"spindle_rpm":2500.,"thread_minor_mm":27.4,"pitch_mm":1.,"thread_hand":"left","radial_passes":2,"spring_passes":1,"heights":{"bottom":{"from":"holeTop","offset":-3.5}}});
    options
        .as_object_mut()
        .unwrap()
        .extend(settings.as_object().unwrap().clone());
    job.add_operation(
        "thread",
        "top",
        targets,
        None,
        options.as_object().unwrap().clone(),
    )
    .unwrap();
    let saved = Document::new(part, job.clone()).save();
    Document::load(Part::from_step_for_job(STEP, &job).unwrap(), &saved).unwrap()
}
#[test]
fn left_hand_boss() {
    check_post(false, json!({}), 1.5, 13.7, -1.);
}

#[test]
fn other_end_larger_head_right_hand() {
    check_post(
        true,
        json!({"tool":"tm6","thread_minor_mm":26.8,"thread_hand":"right","pitch_mm":1.25}),
        3.,
        13.4,
        1.25,
    );
}

fn check_post(flip: bool, settings: Value, head: f64, root: f64, signed_pitch: f64) {
    let doc = request(settings, flip, true);
    let engine = Engine::new(Default::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert_eq!(
        plan.toolpaths("top").len(),
        1,
        "{:?}",
        plan.planned().operation_outcomes[0]
    );
    let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &verified, &Default::default())
        .unwrap();
    assert!(post.decisions[0].eligible, "{:?}", post.decisions);
    eprintln!("{}", post.files[0].text);
    let setup = &verified.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert!(setup.stock().collisions.is_empty());
    assert!(post.decisions[0].operations[0].authorized_removal);
    // At the deepest tip position, either a body layer starts above
    // the top rim, or its widest radius clears the full uncut major OD.
    use chipwise_dexel::{stock::planning::SlabRadius, tool::Component};
    let replay = setup.replay();
    let tool = &replay.tools[setup.motion().moves.iter().find_map(|m| m.tool).unwrap()];
    assert_eq!(tool.diameter, 2. * head);
    let layers = tool.revolved.slabs().unwrap();
    for component in [Component::Shank, Component::Holder] {
        let mut count = 0;
        for slab in layers.iter().filter(|s| s.component == component) {
            let SlabRadius::Linear { low, high } = slab.radius else {
                panic!("unexpected non-linear body")
            };
            assert!(
                slab.z[0] > 3.5 || root + head - low.max(high) > 14.,
                "{slab:?}"
            );
            count += 1;
        }
        assert!(count > 0);
    }
    let id = &doc.job().operations[0].id;
    let permission = &plan.planned().programs[0].authorized_removal[id];
    let world = |r, d| Point3::new(r, 0., if flip { d } else { 12. - d });
    assert!(permission.contains(world(root + 0.05, 1.)));
    for point in [
        world(root - 0.05, 1.),
        world(14.05, 1.),
        world(13.9, 3.6),
        world(13.9, -0.1),
    ] {
        assert!(!permission.contains(point), "{point:?}");
    }

    // Independently unwrap the tool tip in work coordinates. Every radial
    // pass starts at the same seam. Positive pitch means right handed.
    let center = [-3., if flip { -4. } else { 4. }];
    let top = if flip { 2. } else { 10. };
    let floor = top - 3.5;
    let start = if flip { top } else { floor };
    let end = if flip { floor } else { top };
    let mut passes = Vec::<(f64, f64, f64)>::new();
    let mut cutting = false;
    let mut leads = 0;
    let mut leading = false;
    for m in &setup.motion().moves {
        let cut = m.semantic == Some(MoveSemantic::Cut);
        let lead = m.semantic == Some(MoveSemantic::Lead);
        if lead && !leading {
            leads += 1;
        }
        leading = lead;
        if cut && !cutting {
            passes.push((0., 0., 0.));
        }
        cutting = cut;
        let pass = passes.len();
        for i in 0..=40 {
            let [x, y, z] = m.pose(&*setup.replay().machine, i as f64 / 40.).tip;
            let (x, y) = (x - center[0], y - center[1]);
            let r = x.hypot(y) - head;
            if z <= top + 0.001 && m.tool.is_some() {
                assert!(
                    r >= root - 0.002 && z >= floor - 0.002,
                    "non-cutting motion enters core {m:?}"
                );
            }
            if lead {
                let target = if leads <= 2 { (14. + root) / 2. } else { root };
                // Each semicircle is tangent at the cut and fully
                // disengaged at its free end. Its axial level is fixed.
                let entry = leads % 2 == 1;
                assert!((z - if entry { start } else { end }).abs() < 0.002);
                assert!(r >= target - 0.002 && r <= 14. + head + 0.002, "{r} {m:?}");
                if i == 0 || i == 40 {
                    let expected = if (i == 0) == entry {
                        14. + head
                    } else {
                        target
                    };
                    assert!((r - expected).abs() < 0.002, "{expected} {r} {m:?}");
                }
            }
            if !cut {
                continue;
            }
            let target = if pass == 1 { (14. + root) / 2. } else { root };
            assert!((r - target).abs() < 0.002, "{r} {target} {m:?}");
            let (last, turns, level) = passes.last_mut().unwrap();
            let angle = y.atan2(x);
            *turns += (angle - *last).sin().atan2((angle - *last).cos()) / TAU;
            *last = angle;
            *level = z;
            assert!(
                (z - start - *turns * signed_pitch).abs() < 0.002,
                "{z} {turns} {m:?}"
            );
        }
    }
    assert_eq!(leads, 6);
    assert_eq!(passes.len(), 3);
    for (_, turns, z) in passes {
        assert!((z - end).abs() < 0.001);
        assert!((turns - (end - start) / signed_pitch).abs() < 0.001);
    }
    let stock = setup.stock();
    let point = |radius: f64, depth: f64| [center[0] + radius, center[1], top - depth];
    assert!(stock.contains(point(root - 0.2, 2.), f64::INFINITY));
    assert!(stock.contains(point(13.85, 4.), f64::INFINITY));
    let at_seam = point((root + 14.) / 2., if flip { 2.5 } else { 1.5 } - 0.35);
    assert!(stock.contains(at_seam, -1.));
    assert!(!stock.contains(at_seam, f64::INFINITY));
}

#[test]
fn refused_dimensions_and_blank() {
    let engine = Engine::new(Default::default());
    for (settings, outer, reason) in [
        (json!({"thread_minor_mm":28.}), true, "root diameter"),
        (json!({"thread_minor_mm":null}), true, "root diameter"),
        (json!({"pitch_mm":null}), true, "positive pitch"),
        (json!({"depth_z_mm":-1.}), true, "Bottom height"),
        (json!({"thread_major_mm":28.2}), true, "Major diameter"),
        (json!({"pitch_mm":1.5}), true, "pitch range"),
        (json!({"thread_minor_mm":26.}), true, "neck"),
        (
            json!({"heights":{"bottom":{"from":"holeTop","offset":-0.7}}}),
            true,
            "full turn",
        ),
        (
            json!({"heights":{"bottom":{"from":"holeTop","offset":-12.1}}}),
            true,
            "depth",
        ),
        (json!({"thread_starts":2}), true, "single-start"),
        (json!({"thread_taper_deg":0.5}), true, "single-start"),
        (json!({}), false, "outward"),
        (json!({}), true, "stock"),
    ] {
        let mut doc = request(settings, false, outer);
        if reason == "stock" {
            doc.edit(|job| job.stock = chipwise_cam::Stock::grown([0.; 3], [0.; 3]));
        }
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        assert!(plan.toolpaths("top").is_empty(), "{reason}");
        let message = plan.job().operations[0]
            .reason
            .as_deref()
            .unwrap_or_default();
        eprintln!("{reason} {message}");
        assert!(message.contains(reason), "{reason}: {message}");
    }
}

#[test]
fn full_depth_journal_needs_runout_above_the_shoulder() {
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"generic-mill",
        "setups":[{"id":"top","axes":{"z":{"direction":[1.,0.,0.]},"x":{"direction":[0.,1.,0.]}},
         "work_offset":"G54","origin":{"custom":[24.,0.,0.]}}],
        "stock":{"kind":"round","axis":"x","diameter":{"fixed":12.},"length":{"grow":0.}},
        "workholding":"none"
    }))
    .unwrap();
    job.step.filename = "rot-journal-step.step".into();
    let part = Part::from_step_for_job(
        include_bytes!("../../../cam/fixtures/coupons/rot-journal-step.step"),
        &job,
    )
    .unwrap();
    let face = part.inner().analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "cylinder" && f["radius"] == 4.)
        .unwrap();
    let mut targets = OperationTargets::default();
    targets.faces.push(face["id"].as_u64().unwrap());
    let options = json!({"tool":"tm3","feed_mm_min":125.,"spindle_rpm":2500.,"thread_minor_mm":7.4,"pitch_mm":1.});
    job.add_operation(
        "thread",
        "top",
        targets,
        None,
        options.as_object().unwrap().clone(),
    )
    .unwrap();
    let doc = Document::new(part, job);
    let plan = Engine::new(Default::default())
        .plan(&doc, &Default::default())
        .unwrap();
    assert!(plan.toolpaths("top").is_empty());
    let reason = plan.job().operations[0]
        .reason
        .as_deref()
        .unwrap_or_default();
    assert!(reason.contains("shoulder"), "{reason}");
}

// The outside lead starts 17 mm from the axis of a 14 mm radius
// cylinder. With a short neck, the shank overlaps its height.
fn short_neck(shank: f64) -> chipwise::Plan {
    let mut doc = request(json!({"tool":"short-thread-mill"}), false, true);
    doc.edit(|job| {
        let library = chipwise_cam::effective_tool_library(job).unwrap();
        let tools = library["tools"].as_array().unwrap();
        let mut tool = tools.iter().find(|x| x["id"] == "tm3").unwrap().clone();
        tool["id"] = json!("short-thread-mill");
        tool["number"] = json!(
            tools
                .iter()
                .filter_map(|x| x["number"].as_u64())
                .max()
                .unwrap()
                + 1
        );
        tool["neck_length"] = json!(1.);
        tool["shank_diameter"] = json!(shank);
        job.tool_library.tools.push(tool);
    });
    let plan = Engine::new(Default::default())
        .plan(&doc, &Default::default())
        .unwrap();
    assert!(plan.toolpaths("top").is_empty());
    let outcome = &plan.planned().operation_outcomes[0];
    assert_eq!(outcome["diagnostic"]["stage"], "Clearance", "{outcome:?}");
    plan
}

#[test]
fn short_neck_tangent_shank_is_not_clear() {
    let plan = short_neck(6.);
    let outcome = &plan.planned().operation_outcomes[0];
    let hit = outcome.planning_finding.as_ref().unwrap();
    eprintln!("tangent: {hit:?}");
    assert_eq!(hit.at.unwrap().frame, chipwise_finding::Frame::Part);
    assert_eq!(hit.at.unwrap().xyz, [17., 0., 8.5]);
    assert!(
        plan.job().operations[0]
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("tool assembly cannot clear target")
    );
}

#[test]
fn short_neck_penetration_hits_the_part() {
    use chipwise_finding::{Body, Class, ToolPart};
    let plan = short_neck(7.);
    let outcome = &plan.planned().operation_outcomes[0];
    let hit = outcome
        .planning_finding
        .as_ref()
        .expect("clearance refusal");
    eprintln!("short neck: {hit:?}");
    assert_eq!(hit.class, Class::Collision, "{hit:?}");
    assert_eq!(hit.code.as_str(), "plan.assembly_contact");
    assert_eq!(hit.body, Some(Body::Part));
    assert_eq!(hit.tool_part, Some(ToolPart::Shank));
}
