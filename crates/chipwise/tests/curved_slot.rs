//! Mill a channel in a two mm skin over a flat part. The stock is solid,
//! so the centre opening is a full-diameter bite at each layer.
use chipwise::{Document, Engine, EngineOptions, Job, Part};
use serde_json::json;

const BLOCK: &[u8] = include_bytes!("../../../cam/fixtures/coupons/tall-block.step");

fn channel(guides: Vec<Vec<[f64; 3]>>, tool: &str) -> Job {
    let pair = guides.len() == 2;
    let mut settings = json!({"tool":tool, "slot_guide_mode":if pair {"rims"} else {"centerline"},
        "stepdown_mm":0.5,"floor_z_mm":1.,"radial_allowance_mm":0.,"bottom_allowance_mm":0.});
    if !pair {
        settings["slot_width_mm"] = json!(4.);
    }
    if guides[0][0][..2] != guides[0].last().unwrap()[..2] {
        settings["slot_start_end"] = json!("round");
        settings["slot_finish_end"] = json!("round");
    }
    serde_json::from_value(json!({
        "schema_version":2,"machine":"generic-mill","material":"aluminum",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":2.},
        "setups":[{"id":"top","fixture":"none","work_offset":"G54",
        "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
        "origin":{"reference":"part","x":"center","y":"center","z":"partTop"}}],
        "operations":[{"id":"ea219c5b-a003-4a11-8000-f77bc2069801","kind":"slot","setup":"top",
            "targets":{"slotGuides":guides},"overrides":settings}]
    }))
    .unwrap()
}

fn bend(d: f64) -> Vec<[f64; 3]> {
    let b = 2f64.sqrt() - 1.;
    vec![[-8., -8. + d, b], [-d, 0., -b], [8., 8. + d, 0.]]
}

// Reference geometry is independent of slot offsets. Analytic distance to
// two quarter-circles clamps to their ends (the two round caps and joint).
fn distance(x: f64, y: f64, closed: bool) -> f64 {
    if closed {
        return (x.hypot(y) - 8.).abs();
    }
    let arc = |x: f64, y: f64| {
        if x >= -8. && y <= 0. {
            ((x + 8.).hypot(y) - 8.).abs()
        } else {
            (x + 8.).hypot(y + 8.).min(x.hypot(y))
        }
    };
    arc(x, y).min(arc(-x, -y))
}

fn ring(r: f64) -> Vec<[f64; 3]> {
    vec![[r, 0., 1.], [-r, 0., 1.], [r, 0., 0.]]
}

fn run(engine: &Engine, job: Job, closed: bool, radius: f64, leave: f64, floor: f64) -> String {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let doc = Document::new(Part::from_step_for_job(BLOCK, &job).unwrap(), job);
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(
        !plan.toolpaths("top").is_empty(),
        "{:?}",
        plan.job().operations[0].reason
    );
    let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .evaluate_post(&doc, &plan, &verified, &Default::default())
        .unwrap();
    assert_eq!(posted.files.len(), 1, "{:?}", posted.decisions);
    let setup = &verified.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    let replay = setup.replay();
    let mut bottom = Vec::new();
    let mut opening = Vec::new();
    let half = 2. - leave;
    let mut outer = 0f64;
    for m in &setup.motion().moves {
        let Some(tool) = m.tool else {
            continue;
        };
        assert_eq!(replay.tools[tool].diameter, radius * 2.);
        for sample in m.samples_with_extent(&*replay.machine, 0.05, 25.).unwrap() {
            let [x, y, z] = sample.pose.tip;
            if z >= 2. {
                continue;
            }
            let d = distance(x, y, closed);
            outer = outer.max(d + radius);
            assert!(z >= floor - 0.001);
            if z <= floor + 0.001 {
                bottom.push((x, y));
            }
            if m.semantic == Some(chipwise_sim::motion::MoveSemantic::Ramp) && z >= 1.499 {
                assert!(d < 0.002);
                opening.push((x, y));
            }
        }
    }
    // A normal section inside the first ramp, through untouched stock.
    // No wall expansion has happened yet.
    let gap = |points: &[(f64, f64)], x: f64, y: f64| {
        points
            .iter()
            .map(|&(a, b)| (x - a).powi(2) + (y - b).powi(2))
            .fold(f64::INFINITY, f64::min)
            .sqrt()
            - radius
    };
    let (x, y) = if closed { (-8., 0.) } else { (0., 0.) };
    for sign in [-1., 1.] {
        assert!(gap(&opening, x + sign * (radius - 0.005), y) < 0.);
        assert!(gap(&opening, x + sign * (radius + 0.005), y) > 0.);
    }
    let mut errors = [0f64; 3];
    for i in 0..=73 {
        let a = i as f64 / 73.;
        for (j, r) in [8. - half, 8. + half].into_iter().enumerate() {
            let t = a * if closed { TAU } else { FRAC_PI_2 };
            let at = if closed {
                (r * t.cos(), r * t.sin())
            } else {
                (-8. + r * t.cos(), -r * t.sin())
            };
            for side in [-1., 1.] {
                errors[j] = errors[j].max(gap(&bottom, side * at.0, side * at.1).abs());
                if !closed {
                    let t = (2. * a - 1.) * FRAC_PI_2;
                    errors[2] = errors[2].max(
                        gap(
                            &bottom,
                            side * (8. + half * t.cos()),
                            side * (8. + half * t.sin()),
                        )
                        .abs(),
                    );
                }
            }
        }
    }
    eprintln!(
        "loop={closed} tool={} first bite={}±0.01 width={} floor={floor} outer={outer:.5} inner/outer/end max error={errors:.5?} moves={}",
        radius * 2.,
        radius * 2.,
        2. * half,
        setup.motion().moves.len()
    );
    assert!(outer <= half + 0.002 && errors.iter().all(|e| *e < 0.002));
    posted.files[0].text.clone()
}

#[test]
fn slot_s_and_annulus_from_both_sources() {
    let engine = Engine::new(EngineOptions::default());
    let b = 1. - 2f64.sqrt();
    // Shift the seam and reverse a four-edge inner rim against two half circles.
    let reversed = vec![
        [0., -6., b],
        [-6., 0., b],
        [0., 6., b],
        [6., 0., b],
        [0., -6., 0.],
    ];
    for (tool, r) in [("em4", 2.), ("em2", 1.)] {
        for (closed, axis, rims) in [
            (false, bend(0.), vec![bend(2.), bend(-2.)]),
            (true, ring(8.), vec![ring(10.), reversed.clone()]),
        ] {
            let a = run(&engine, channel(vec![axis], tool), closed, r, 0., 1.);
            let b = run(&engine, channel(rims, tool), closed, r, 0., 1.);
            assert_eq!(a, b);
        }
    }
}

#[test]
fn edited_pair_cannot_reuse_an_old_slot() {
    let engine = Engine::new(EngineOptions::default());
    let mut job = channel(vec![bend(2.), bend(-2.)], "em2");
    run(&engine, job.clone(), false, 1., 0., 1.);
    let settings = &mut job.operations[0].overrides;
    settings.insert("radial_allowance_mm".into(), json!(0.25));
    settings.insert("bottom_allowance_mm".into(), json!(0.2));
    let saved = serde_json::to_vec(&job).unwrap();
    let posted = run(&engine, job.clone(), false, 1., 0.25, 1.2);
    let refusal = |job: Job| {
        let doc = Document::new(Part::from_step(BLOCK).unwrap(), job);
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        assert!(plan.toolpaths("top").is_empty());
        let reason = plan.job().operations[0].reason.clone().unwrap();
        eprintln!("refusal: {reason}");
        reason
    };
    let mut broken = job.clone();
    broken.operations[0].targets.as_mut().unwrap().slot_guides[1][2][1] += 0.25;
    assert!(refusal(broken).contains("spacing"));
    job.operations[0]
        .overrides
        .insert("slot_width_mm".into(), json!(4.));
    assert!(refusal(job).contains("Clear"));
    let mut small = channel(vec![ring(8.)], "em4");
    small.operations[0]
        .overrides
        .insert("slot_width_mm".into(), json!(3.99));
    assert!(refusal(small).contains("fit"));
    assert!(refusal(channel(vec![ring(2.)], "em2")).contains("fold"));
    for planner in [&engine, &Engine::new(EngineOptions::default())] {
        assert_eq!(
            posted,
            run(
                planner,
                serde_json::from_slice(&saved).unwrap(),
                false,
                1.,
                0.25,
                1.2
            )
        );
    }
}

#[test]
fn slot_on_two_step_edges_keeps_the_bore_core() {
    // A different radius, recovered from two analytic circles at the seat
    // floor. Deliberately keep the full blank inside the pilot on this pass.
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/seated-ring.step"
    ))
    .unwrap();
    let mut job = channel(vec![ring(7.), ring(3.)], "em4");
    let targets = job.operations[0].targets.as_mut().unwrap();
    targets.slot_guides.clear();
    for (index, edge) in part.inner().mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let xyz: Vec<f64> = serde_json::from_value(edge.clone()).unwrap();
        if xyz.len() > 6 && xyz.chunks_exact(3).all(|p| (p[2] - 9.).abs() < 1e-6) {
            targets.chains.push(
                part.inner()
                    .geometry_chain(&[format!("edge-{index}")], true)
                    .unwrap(),
            );
        }
    }
    assert_eq!(targets.chains.len(), 2);
    let engine = Engine::new(EngineOptions::default());
    let doc = Document::new(part, job);
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(
        !plan.toolpaths("top").is_empty(),
        "{:?}",
        plan.job().operations[0].reason
    );
    let result = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let setup = &result.setups()[0];
    let replay = setup.replay();
    let mut cuts = 0;
    for m in &setup.motion().moves {
        if m.tool.is_none() {
            continue;
        }
        for sample in m.samples_with_extent(&*replay.machine, 0.1, 15.).unwrap() {
            let [x, y, z] = sample.pose.tip;
            if z < 2. {
                assert!((x.hypot(y) - 5.).abs() < 0.001);
                cuts += 1;
            }
        }
    }
    assert!(cuts > 0);
}
