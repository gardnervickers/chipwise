//! Two prepared openings divided by a standing boss, in the decoded program.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use serde_json::json;

const BOSS: &[u8] = include_bytes!("../../../cam/fixtures/coupons/deep-boss-pocket.step");

fn coupon(milled: bool) -> Job {
    let setup = Setup {
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([0.; 3], [0.; 3]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    if milled {
        for x in [-10., 10.] {
            let prep = json!({"tool":"em4","stepdown_mm":4., "stepover_mm":1.0, "floor_z_mm":4.,
                "boundary":{"source":{"kind":"rectangle","minX":x-3.,"maxX":x+3.,"minY":-3.,"maxY":3.},"mode":"center"}});
            job.add_operation(
                "roughing",
                &id,
                Default::default(),
                None,
                serde_json::from_value(prep).unwrap(),
            )
            .unwrap();
        }
    } else {
        let points = json!({"axial":{"mode":"points","points":[
            {"id":"left","position":[-10.,0.,12.],"bottomZ":4.},
            {"id":"right","position":[10.,0.,12.],"bottomZ":4.}
        ]}});
        job.add_operation(
            "drilling",
            &id,
            serde_json::from_value(points).unwrap(),
            None,
            [("tool".into(), json!("drill9"))].into_iter().collect(),
        )
        .unwrap();
    }
    job.add_operation(
        "roughing",
        &id,
        Default::default(),
        None,
        serde_json::from_value(json!({
            "tool":"em4","stepdown_mm":5.,"stepover_mm":0.8,"floor_z_mm":2.0,
            "radial_allowance_mm":0.3,"bottom_allowance_mm":0.2
        }))
        .unwrap(),
    )
    .unwrap();
    job
}

fn choose(job: &mut Job, x: f64, required: bool) {
    let settings = &mut job.operations.last_mut().unwrap().overrides;
    settings.insert("prepared_start".into(), json!([x, 0., 2.]));
    settings.insert("require_prepared_start".into(), json!(required));
}

fn planned(engine: &Engine, job: &Job) -> (Document, chipwise::Plan) {
    let reopened = serde_json::from_slice(&serde_json::to_vec(job).unwrap()).unwrap();
    let doc = Document::new(Part::from_step(BOSS).unwrap(), reopened);
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    (doc, plan)
}

#[test]
fn drilled_and_milled_openings_lead_straight_to_the_first_bite() {
    let engine = Engine::new(EngineOptions::default());
    for mill in [false, true] {
        let mut job = coupon(mill);
        choose(&mut job, 10., !mill);
        let n = job.operations.len() - 1;
        let (doc, plan) = planned(&engine, &job);
        for op in &plan.planned().operation_outcomes {
            assert_eq!(op["status"], "planned", "{}", op["reason"]);
        }
        let result = &plan.job().operations[n].readouts["roughingStart"];
        assert!(result["fallbackReason"].is_null(), "{result}");
        let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
        let replay = &verification.setups()[0];
        let stock = replay.stock();
        let posted = engine
            .evaluate_post(&doc, &plan, &verification, &PostRequest::default())
            .unwrap();
        assert!(posted.held.is_empty() && posted.files.len() == 1);
        assert!(replay.posted() && replay.stock_chain_complete());
        assert_eq!(stock.summary.collisions, 0);
        assert_eq!(stock.summary.gouge_max_mm, 0.);
        // The two 4.9 mm layers go from Z12 to Z2.2. Every descent until
        // the flat lead-in is on the picked axis. No preceding ramp.
        let moves: Vec<_> = replay
            .motion()
            .moves
            .iter()
            .filter(|m| m.op == Some(n))
            .collect();
        let bite = moves.iter().position(|m| !m.is_non_cutting()).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 0.000051;
        let z = 7.1;
        assert!(close(result["site"][2].as_f64().unwrap(), z));
        let descent: Vec<_> = moves[..bite]
            .iter()
            .filter(|m| m.to[2] < m.from[2])
            .collect();
        assert!(!descent.is_empty());
        for m in &descent {
            for p in [m.from, m.to] {
                assert!(close(p[0], 10.) && close(p[1], 0.));
            }
        }
        let landed = descent.last().unwrap();
        assert!(close(landed.to[2], z));
        assert!(moves[..bite].iter().all(|m| m.to[2] >= z - 0.000051));
        let cut = moves[bite];
        assert!(close(cut.from[2], z) && close(cut.to[2], z));
        // No lift or transfer to the opposite chamber before cutting.
        assert!(
            moves[..bite]
                .iter()
                .skip_while(|m| m.line < landed.line)
                .all(|m| close(m.to[2], z))
        );
        assert!((cut.from[0] - 10.).hypot(cut.from[1]) < 3.);
        // Observe removal before leaving this pilot or lifting. A
        // continuous pass can reach the far pilot without ever lifting.
        // Both pilot cores are open on arrival. Neither end of the
        // approach may have consumed the rim, even on a feed move.
        let approach = moves[0].t0;
        let end = moves[bite..]
            .iter()
            .find(|m| m.to[2] > z + 0.000051 || (m.to[0] - 10.).hypot(m.to[1]) > 6.)
            .unwrap()
            .t0;
        let mut newly_cut = 0;
        for side in [-1., 1.] {
            assert!(!stock.contains([10. * side, 0., 8.], approach));
            for i in 0..72 {
                let (s, c) = (std::f64::consts::TAU * f64::from(i) / 72.).sin_cos();
                let rim = [side * 10. + 5.2 * c, 5.2 * s, 8.];
                let incoming = stock.contains(rim, approach);
                assert_eq!(stock.contains(rim, cut.t0), incoming);
                if incoming && !stock.contains(rim, end) {
                    assert!(side > 0., "first engagement on remote pilot");
                    newly_cut += 1;
                }
            }
        }
        assert!(newly_cut > 0);
        let lifts = moves
            .iter()
            .filter(|m| m.from[2] < 12. && m.to[2] > m.from[2])
            .count();
        let mut checked = 0;
        let mut missed = Vec::new();
        // Independent grid 1 mm inside the wall and boss, half a mm over
        // the floor. Test both sides of the divider, including the remote
        // bottom and both pilot rims. Stock under the floor must survive.
        for x in -15..=15 {
            for y in -10..=10 {
                let (x, y) = (f64::from(x), f64::from(y));
                if x.hypot(y) < 5. || (x.abs() - 13.).max(0.).hypot((y.abs() - 8.).max(0.)) > 3. {
                    continue;
                }
                let p = [x, y, 2.5];
                checked += 1;
                if stock.contains(p, f64::INFINITY) {
                    missed.push(p);
                }
                assert!(stock.contains([x, y, 1.9], f64::INFINITY));
            }
        }
        for p in [[0., 0., 11.], [3.9, 0., 8.], [17.1, 0., 8.]] {
            assert!(stock.contains(p, f64::INFINITY), "{p:?}");
        }
        eprintln!(
            "milled={mill} entry={result} first={:?} rim={newly_cut} lifts={lifts} checked={checked} missed={} collision={} gouge={} lines={} cycle={:.2}s",
            cut.from,
            missed.len(),
            stock.summary.collisions,
            stock.summary.gouge_max_mm,
            posted.files[0].text.lines().count(),
            replay.motion().total
        );
        assert!(missed.is_empty(), "{missed:?}");
    }
}

#[test]
fn moving_shortening_or_reordering_the_drill_invalidates_the_required_site() {
    let engine = Engine::new(EngineOptions::default());
    let mut job = coupon(false);
    choose(&mut job, 10., true);
    let id = job.operations[1].id.clone();
    let check = |job: &Job, accepted: bool| {
        let (_, plan) = planned(&engine, job);
        let op = plan
            .planned()
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        let path = plan
            .setups()
            .flat_map(|s| plan.toolpaths(s))
            .find(|p| p.op.0 == id);
        eprintln!("accepted={accepted} {} {}", op["status"], op["reason"]);
        if accepted {
            assert_eq!(op["status"], "planned", "{}", op["reason"]);
            let site = &plan
                .job()
                .operations
                .iter()
                .find(|op| op.id == id)
                .unwrap()
                .readouts["roughingStart"];
            assert!(site["fallbackReason"].is_null());
            eprintln!("resolved {site}");
            Some(serde_json::to_value(path.unwrap()).unwrap())
        } else {
            assert_eq!(op["status"], "refused");
            assert_eq!(
                op["diagnostic"]["code"], "entry_blocked",
                "{}",
                op["reason"]
            );
            assert!(op["reason"].as_str().unwrap().contains("Z7.100"));
            assert!(path.is_none());
            None
        }
    };
    let first = check(&job, true);
    let pilot = |job: &mut Job, x, z| {
        let p = &mut job.operations[0]
            .targets
            .as_mut()
            .unwrap()
            .axial
            .as_mut()
            .unwrap()
            .points[1];
        p.position[0] = x;
        p.bottom_z = z;
    };
    pilot(&mut job, 10., 8.);
    check(&job, false);
    // The point is deeper than Z7.1, but the cone is too narrow.
    pilot(&mut job, 10., 6.9);
    check(&job, false);
    // The same hole does reach the new first level at Z8.73.
    job.operations[1]
        .overrides
        .insert("stepdown_mm".into(), json!(3.5));
    let shallower = check(&job, true);
    assert!(shallower != first);
    job.operations[1]
        .overrides
        .insert("stepdown_mm".into(), json!(5.));
    pilot(&mut job, 10., 4.);
    let setup = job.setups[0].id.clone();
    let drill = job.operations[0].id.clone();
    job.reorder_operations(&setup, &[id.clone(), drill.clone()])
        .unwrap();
    check(&job, false);
    job.reorder_operations(&setup, &[drill, id.clone()])
        .unwrap();
    pilot(&mut job, 10., 4.);
    job.operations[0]
        .targets
        .as_mut()
        .unwrap()
        .axial
        .as_mut()
        .unwrap()
        .points[1]
        .position[1] = 5.;
    check(&job, false);
    job.operations[0]
        .targets
        .as_mut()
        .unwrap()
        .axial
        .as_mut()
        .unwrap()
        .points[1]
        .position[1] = 0.;
    assert!(check(&job, true) == first);
    let (_, fresh) = planned(&Engine::new(EngineOptions::default()), &job);
    let restored = fresh
        .setups()
        .flat_map(|s| fresh.toolpaths(s))
        .find(|p| p.op.0 == id)
        .unwrap();
    assert!(Some(serde_json::to_value(restored).unwrap()) == first);
}
