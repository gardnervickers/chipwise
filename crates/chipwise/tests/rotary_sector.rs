//! One unsplit eccentric STEP cylinder. The measurement knows its equation,
//! not the chart, source normal, selected face or planner's contact records.
use chipwise::{Document, Engine, Part, Plan, Simulation, frame, intent::Target, machines};
use chipwise_geom::Point3;
use chipwise_kinematics::{MachineModel, profiles};
use serde_json::{Value, json};

const OP: &str = "40000000-0000-4000-8000-000000000620";
const LOBE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/rot-eccentric.step");

fn sector() -> Document {
    let part = Part::from_step(LOBE).unwrap();
    let job = serde_json::from_value(json!({
        "schema_version":2, "machine":"xyza-table", "material":"aluminum","workholding":"none",
        "stock":{"kind":"round","axis":"x","diameter":{"fixed":12.4},"length":{"grow":0.5}},
        "setups":[{"id":"top","work_offset":"G54", "fixture":"none",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":OP,"setup":"top","kind":"rotary_finish","enabled":true,
            "targets":{"faces":[3]}, "overrides":{"tool":"bm3","stepover_mm":0.4,
                "rotary_extent":"sector","sector_start_deg":350.,"sector_end_deg":10.,
                "sector_sense":"increasing","linking":"zigzag",
                "band_start_mm":5., "band_end_mm":-5.}}]
    }))
    .unwrap();
    Document::new(part, job)
}

fn change(doc: &mut Document, params: Value) {
    doc.edit(|job| {
        job.operations[0]
            .overrides
            .extend(params.as_object().unwrap().clone())
    });
}

fn generate(engine: &Engine, doc: &Document) -> Plan {
    let plan = engine.plan(doc, &Default::default()).unwrap();
    assert!(
        plan.outcome("top", OP).and_then(|o| o.path).is_some(),
        "{:?}",
        plan.planned().operation_outcomes
    );
    plan
}

fn replay(engine: &Engine, doc: &Document, plan: &Plan) -> Simulation {
    let report = engine.verify(doc, plan, &Default::default()).unwrap();
    let sim = &report.setups()[0];
    assert!(
        sim.posted() && sim.stock_chain_complete(),
        "{:?}",
        sim.replay().program_findings
    );
    let post = engine
        .evaluate_post(doc, plan, &report, &Default::default())
        .unwrap();
    eprintln!(
        "machine seconds {:?}, release {} holds {:?}",
        sim.replay().machine_total,
        post.files.len(),
        post.held
    );
    assert_eq!(post.files.len(), 1, "{:?}", post.held);
    sim.clone()
}

// Nearest point on the known R3.8 surface to each decoded ball centre.
// A table angle at a sector edge is neither necessary nor sufficient.
fn measure(
    name: &str,
    plan: &Plan,
    sim: &Simulation,
    ball: f64,
    sign: f64,
    lines: bool,
    offset: f64,
) {
    let frame = frame::setup_frame(plan.planned(), Some("top")).unwrap();
    let mut strokes = Vec::new();
    let mut centres = Vec::new();
    let mut hits = Vec::new();
    let mut distance = 0.;
    let mut surface_travel = 0.;
    let mut worst = 0.0_f64;
    let mut axes = [f64::INFINITY, f64::NEG_INFINITY];
    for m in &sim.motion().moves {
        let travel = (m.to[3] - m.from[3]).abs();
        distance += travel;
        let pieces = ((travel / 0.25).ceil() as usize).max(1);
        let mut previous: Option<f64> = None;
        let mut start_x = None;
        for i in 0..=pieces {
            let pose = m.pose(&*sim.replay().machine, i as f64 / pieces as f64);
            let axis = Point3::from_array(frame.model_direction(pose.axis));
            let tip = Point3::from_array(frame.model(pose.tip));
            let c = tip + axis * ball;
            centres.push(c);
            if !(6.0..=12.0).contains(&c.x) {
                continue;
            }
            let delta = c - Point3::new(c.x, 0., 2.);
            let gap = delta.length() - (3.8 + ball);
            worst = worst.min(gap);
            if gap.abs() > 0.005 {
                previous = None;
                continue;
            }
            let p = Point3::Z * 2. + delta.normalize() * 3.8;
            let angle = (-p.y).atan2(p.z).to_degrees();
            if let Some(t) = previous.replace(angle) {
                surface_travel += (angle - t).abs();
            }
            let axis_angle = (-axis.y).atan2(axis.z).to_degrees();
            axes[0] = axes[0].min(axis_angle);
            axes[1] = axes[1].max(axis_angle);
            let actual = tip.dot(Point3::X.cross(axis));
            assert!(
                (actual - offset).abs() < 0.015,
                "{name} offset {actual} vs {offset}"
            );
            if i == 0 {
                start_x = Some(c.x);
            } else if let Some(x) = start_x
                && i == pieces
                && (x - c.x).abs() > 1.95
            {
                strokes.push(c.x > x);
            }
            hits.push((c.x, angle));
        }
    }
    let xs = hits
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], &(x, _)| {
            [a.min(x), b.max(x)]
        });
    let angles = hits
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], &(_, theta)| {
            [a.min(theta), b.max(theta)]
        });
    eprintln!(
        "{name} {} near contacts x {xs:?}, angles {angles:?}, axes {axes:?}, polar travel while touching {surface_travel:.4}°, total A {distance:.4}°, most penetration {:.6}",
        hits.len(),
        -worst
    );
    assert!(worst >= -0.01, "{name} {worst}");
    assert!(
        (angles[0] + 10.).abs() < 0.08 && (angles[1] - 10.).abs() < 0.08,
        "{name} {angles:?}"
    );
    assert!(
        (xs[0] - 8.).abs() < 0.02 && (xs[1] - 10.).abs() < 0.02,
        "{name} {xs:?}"
    );
    assert!((hits[0].1 + sign * 10.).abs() < 0.08);
    if lines {
        assert!(strokes.len() >= 6, "{strokes:?}");
        for (i, positive) in strokes.iter().enumerate() {
            assert_eq!(
                *positive,
                name == "oneWay" || i % 2 == 0,
                "{name} {strokes:?}"
            );
        }
        assert!(surface_travel < 0.1);
        assert!(hits.windows(2).all(|p| sign * (p[1].1 - p[0].1) > -0.08));
    } else {
        let rows = (surface_travel / 20.).round();
        assert!(
            rows >= 6. && (surface_travel - 20. * rows).abs() < 0.1,
            "{name} travel {surface_travel}"
        );
        // Every arc reaches both ends.
        let at_edge = |a: f64| hits.iter().filter(|(_, t)| (*t - a).abs() < 0.08).count();
        assert!(at_edge(-10.) >= 5 && at_edge(10.) >= 5);
    }
    // Probe posted stock at the crown, then through untouched material
    // on the opposite side. These points are away from the grid transition.
    for x in [8., 9., 10.] {
        for (z, occupied) in [(5.6, true), (6.04, false), (-4., true), (-6., true)] {
            let point = frame.work([x, 0., z]);
            assert!(sim.stock().contains(point, -1.), "initial {point:?}");
            assert_eq!(
                sim.stock().contains(point, f64::INFINITY),
                occupied,
                "{name} stock {point:?}"
            );
        }
    }
    // The ball overhangs the edge even though it only touches the requested
    // face inside the limits. Measure that footprint in the outer blank.
    for side in [-1., 1.] {
        let mut last = 0.;
        for i in 0..=180 {
            let t = (side * f64::from(i)).to_radians();
            let point = frame.work([9., -6. * t.sin(), 6. * t.cos()]);
            assert!(sim.stock().contains(point, 0.));
            if !sim.stock().contains(point, f64::INFINITY) {
                last = f64::from(i);
            }
        }
        eprintln!("{name} side {side} at R6 last removed {last}°");
        assert!(last > 10. && last < 25., "{name} {side} {last}");
    }
    // A geometric cross-check finer than the replay grid. Measure the
    // normal intercept of the swept ball along 21 rails at 41 axial stations.
    let mut crest = 0.0_f64;
    for i in -10..=10 {
        let theta = (i as f64).to_radians();
        let polar = Point3::new(0., -theta.sin(), theta.cos());
        let p = polar * (2. * theta.cos() + (3.8_f64.powi(2) - 4. * theta.sin().powi(2)).sqrt());
        let n = (p - 2. * Point3::Z).normalize();
        for x in 0..=40 {
            let p = p + Point3::X * (8. + x as f64 / 20.);
            let mut height = f64::INFINITY;
            for pair in centres.windows(2) {
                let d = pair[1] - pair[0];
                let nearest = |q: Point3| {
                    pair[0]
                        + d * ((q - pair[0]).dot(d) / d.length_squared().max(1e-20)).clamp(0., 1.)
                };
                if nearest(p).distance(p) > ball + 0.1 {
                    continue;
                }
                let (mut lo, mut hi) = (-0.02, 0.1);
                for _ in 0..14 {
                    let mid = 0.5 * (lo + hi);
                    let q = p + mid * n;
                    if nearest(q).distance(q) > ball {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                height = height.min(hi);
            }
            crest = crest.max(height);
        }
    }
    eprintln!("{name} max normal residual {crest:.6} mm");
    assert!(crest < 0.03, "{name} {crest}");
}

#[test]
fn seam_crossing() {
    let doc = sector();
    let engine = Engine::new(Default::default());
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    measure("rings", &plan, &sim, 1.5, 1., false, 0.);
}

#[test]
fn offset_lines_reverse_in_contact_space() {
    for linking in ["oneWay", "zigzag"] {
        let mut doc = sector();
        change(
            &mut doc,
            json!({"rotary_layout":"along","linking":linking,"sector_start_deg":10.,"sector_end_deg":-10.,"sector_sense":"decreasing","contact_offset_mm":0.4}),
        );
        let engine = Engine::new(Default::default());
        let plan = generate(&engine, &doc);
        let sim = replay(&engine, &doc, &plan);
        measure(linking, &plan, &sim, 1.5, -1., true, 0.4);
    }
}

#[test]
fn seam_rotation_and_axial_zero_do_not_move_the_cut() {
    let mut doc = sector();
    doc.edit(|job| {
        job.setups[0].axes.z.direction = [0., -1., 0.];
        job.setups[0].origin.custom = Some([6., 0., 0.]);
    });
    change(
        &mut doc,
        json!({"sector_start_deg":260.,"sector_end_deg":280.,"linking":"oneWay"}),
    );
    let engine = Engine::new(Default::default());
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    measure("rotated", &plan, &sim, 1.5, 1., false, 0.);
}

#[test]
fn complement_does_not_collapse_to_short_arc_or_full_turn() {
    let mut doc = sector();
    change(&mut doc, json!({"band_start_mm":5.8,"band_end_mm":-5.8}));
    let engine = Engine::new(Default::default());
    let short = generate(&engine, &doc);
    change(&mut doc, json!({"sector_sense":"decreasing"}));
    let plan = generate(&engine, &doc);
    assert_ne!(short.toolpaths("top"), plan.toolpaths("top"));
    let fresh = generate(&Engine::new(Default::default()), &doc);
    assert_eq!(plan.toolpaths("top"), fresh.toolpaths("top"));
    let Target::RotaryFinish(intent) = &plan.intent("top", OP).unwrap().target else {
        panic!()
    };
    assert!((intent.contact_sector.unwrap().sweep_rad.to_degrees() + 340.).abs() < 1e-8);
    let sim = replay(&engine, &doc, &plan);
    let distance = sim
        .motion()
        .moves
        .iter()
        .map(|m| (m.to[3] - m.from[3]).abs())
        .sum::<f64>();
    let frame = frame::setup_frame(plan.planned(), Some("top")).unwrap();
    let mut polar = 0.;
    let mut edge = [false; 2];
    for m in &sim.motion().moves {
        let mut last: Option<f64> = None;
        let count = (((m.to[3] - m.from[3]).abs() / 0.25).ceil() as usize).max(1);
        for i in 0..=count {
            let pose = m.pose(&*sim.replay().machine, i as f64 / count as f64);
            let c = Point3::from_array(frame.model(pose.tip))
                + 1.5 * Point3::from_array(frame.model_direction(pose.axis));
            let delta = c - Point3::new(c.x, 0., 2.);
            if (delta.length() - 5.3).abs() > 0.005 {
                last = None;
                continue;
            }
            let p = delta.normalize() * 3.8 + Point3::Z * 2.;
            let a = (-p.y).atan2(p.z).to_degrees().rem_euclid(360.);
            assert!((9.92..=350.08).contains(&a), "{a}");
            edge[0] |= (a - 10.).abs() < 0.08;
            edge[1] |= (a - 350.).abs() < 0.08;
            if let Some(t) = last.replace(a) {
                polar += (a - t).abs();
            }
        }
    }
    eprintln!("complement total {distance}°, polar travel {polar}°");
    assert_eq!(edge, [true; 2]);
    let arcs = (polar / 340.).round();
    assert!(arcs >= 2. && (arcs * 340. - polar).abs() < 0.25);
    assert!(distance > 600.);
    assert!(
        !sim.stock()
            .contains(frame.work([9., 0., -4.]), f64::INFINITY)
    );
    change(&mut doc, json!({"sector_sense":"increasing"}));
    assert_eq!(
        short.toolpaths("top"),
        generate(&engine, &doc).toolpaths("top")
    );
    change(&mut doc, json!({"rotary_extent":"full_turn"}));
    let full = generate(&engine, &doc);
    let Target::RotaryFinish(intent) = &full.intent("top", OP).unwrap().target else {
        panic!()
    };
    assert!(
        intent.full_turn_requested && intent.contact_sector.is_none() && intent.sector_mm.is_none()
    );
}

#[test]
fn coincident_missing_and_bad_angles_are_not_whole_turns() {
    for settings in [
        json!({"sector_end_deg":-10.}),
        json!({"sector_start_deg":null}),
        json!({"sector_end_deg":"ten"}),
        json!({"sector_sense":"shortest"}),
        json!({"sector_start_deg":720.}),
        json!({"band_end_mm":1.}),
    ] {
        let mut doc = sector();
        change(&mut doc, settings.clone());
        let engine = Engine::new(Default::default());
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        let refused = plan.outcome("top", OP).unwrap();
        assert!(
            refused.path.is_none() && refused.planning_finding.is_some(),
            "{settings} {:?}",
            plan.planned().operation_outcomes
        );
    }
}

#[test]
fn forbidden_winding_never_posts() {
    let mut options = chipwise::EngineOptions::default();
    let mut model = profiles::named("xyza-table").unwrap().machine().clone();
    model.name = "limited-sector".into();
    model.rotaries[0].winding_limit_deg = Some(90.);
    options.machines =
        machines::catalog(vec![MachineModel::from_machine(&model).unwrap()]).unwrap();
    let engine = Engine::new(options);
    let mut doc = sector();
    doc.edit(|job| job.machine = "limited-sector".into());
    generate(&engine, &doc);
    change(&mut doc, json!({"sector_sense":"decreasing"}));
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &verification, &Default::default())
        .unwrap();
    eprintln!(
        "limited {} {:?}",
        plan.planned().operation_outcomes[0]["reason"],
        post.held
    );
    assert!(post.files.is_empty());
    assert!(plan.toolpaths("top").is_empty());
    assert!(
        plan.planned().operation_outcomes[0]["reason"]
            .as_str()
            .is_some_and(|s| s.contains("reachable"))
    );
}

#[test]
fn larger_ball_reaches_both_edges_at_the_lobe_low_point() {
    let mut doc = sector();
    change(
        &mut doc,
        json!({"tool":"bm6","sector_start_deg":168.,"sector_end_deg":192.,"contact_offset_mm":-0.6}),
    );
    let engine = Engine::new(Default::default());
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    let frame = frame::setup_frame(plan.planned(), Some("top")).unwrap();
    let mut endpoints = [[false; 2]; 2];
    for m in &sim.motion().moves {
        for f in [0., 1.] {
            let pose = m.pose(&*sim.replay().machine, f);
            let axis = Point3::from_array(frame.model_direction(pose.axis));
            let tip = Point3::from_array(frame.model(pose.tip));
            let c = tip + 3. * axis;
            let delta = c - Point3::new(c.x, 0., 2.);
            if (delta.length() - 6.8).abs() > 0.005 {
                continue;
            }
            let p = Point3::Z * 2. + delta.normalize() * 3.8;
            let angle = (-p.y).atan2(p.z).to_degrees().rem_euclid(360.);
            assert!((167.94..=192.06).contains(&angle), "{angle}");
            for (i, x) in [8., 10.].into_iter().enumerate() {
                for (j, edge) in [168., 192.].into_iter().enumerate() {
                    endpoints[i][j] |= (c.x - x).abs() < 0.01 && (angle - edge).abs() < 0.06;
                }
            }
        }
    }
    assert_eq!(endpoints, [[true; 2]; 2]);
    assert!(
        !sim.stock()
            .contains(frame.work([9., 0., -3.]), f64::INFINITY)
    );
    assert!(
        sim.stock()
            .contains(frame.work([9., 0., 6.]), f64::INFINITY)
    );
}

#[test]
fn offset_flat_on_concentric_journal_uses_the_land() {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/rot-journal-step.step"
    ))
    .unwrap();
    let mut doc = Document::new(part, sector().job().clone());
    change(
        &mut doc,
        json!({"tool":"em4","sector_start_deg":35.,"sector_end_deg":97.,"contact_offset_mm":0.8}),
    );
    let engine = Engine::new(Default::default());
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    let frame = frame::setup_frame(plan.planned(), Some("top")).unwrap();
    let mut edges = [false; 2];
    for m in &sim.motion().moves {
        let pose = m.pose(&*sim.replay().machine, 1.);
        let axis = Point3::from_array(frame.model_direction(pose.axis));
        let tip = Point3::from_array(frame.model(pose.tip));
        if (tip.dot(axis) - 4.).abs() > 0.005 {
            continue;
        }
        let angle = (-axis.y).atan2(axis.z).to_degrees();
        assert!((34.99..=97.01).contains(&angle), "{angle}");
        assert!((tip.dot(Point3::X.cross(axis)) - 0.8).abs() < 0.005);
        edges[0] |= (angle - 35.).abs() < 0.01;
        edges[1] |= (angle - 97.).abs() < 0.01;
    }
    assert_eq!(edges, [true; 2]);
}

#[test]
fn reversing_the_rotary_line_reverses_positive_angle() {
    let mut doc = sector();
    doc.edit(|job| {
        job.setups[0].axes.x.direction = [-1., 0., 0.];
        job.setups[0].rotary_reversed = true;
    });
    change(
        &mut doc,
        json!({"sector_start_deg":10.,"sector_end_deg":350.,"sector_sense":"decreasing"}),
    );
    let engine = Engine::new(Default::default());
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    measure("reversed axis", &plan, &sim, 1.5, 1., false, 0.);
}

#[test]
fn interrupted_or_multi_face_sectors_cannot_change_the_selected_extent() {
    let interrupted = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/bar-cross-bore.step"
    ))
    .unwrap();
    let mut doc = Document::new(interrupted, sector().job().clone());
    let engine = Engine::new(Default::default());
    doc.edit(|job| job.operations[0].targets.as_mut().unwrap().faces = vec![0]);
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(plan.toolpaths("top").is_empty());
    assert!(
        plan.planned().operation_outcomes[0]["reason"]
            .as_str()
            .is_some_and(|s| s.contains("uninterrupted")),
        "{:?}",
        plan.planned().operation_outcomes
    );
    let mut doc = sector();
    doc.edit(|job| job.operations[0].targets.as_mut().unwrap().faces = vec![0, 3]);
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(plan.toolpaths("top").is_empty());
    assert!(
        plan.planned().operation_outcomes[0]["reason"]
            .as_str()
            .is_some_and(|s| s.contains("one complete")),
        "{:?}",
        plan.planned().operation_outcomes
    );
}

#[test]
fn travel_limit_applies_to_the_tool_axis_instead_of_the_polar_angle() {
    let mut options = chipwise::EngineOptions::default();
    let mut model = profiles::named("xyza-table").unwrap().machine().clone();
    model.name = "near-limit".into();
    model.rotaries[0].winding_limit_deg = Some(11.);
    options.machines =
        machines::catalog(vec![MachineModel::from_machine(&model).unwrap()]).unwrap();
    let engine = Engine::new(options);
    let mut doc = sector();
    doc.edit(|job| job.machine = "near-limit".into());
    change(
        &mut doc,
        json!({"sector_start_deg":2.,"sector_end_deg":12.,"contact_offset_mm":0.4}),
    );
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    let mut high = 0_f64;
    for m in &sim.motion().moves {
        high = high.max(m.to[3].abs());
    }
    assert!((10.0..11.).contains(&high), "{high}");
    change(&mut doc, json!({"contact_offset_mm":-0.4}));
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let verify = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &verify, &Default::default())
        .unwrap();
    assert!(post.files.is_empty());
}

#[test]
fn bullnose_crosses_from_flat_land_to_corner_without_losing_the_sector() {
    let mut doc = sector();
    change(
        &mut doc,
        json!({"tool":"bull6r1","contact_offset_mm":1.8,"sector_start_deg":-20.,"sector_end_deg":20.}),
    );
    let engine = Engine::new(Default::default());
    let plan = generate(&engine, &doc);
    let sim = replay(&engine, &doc, &plan);
    let frame = frame::setup_frame(plan.planned(), Some("top")).unwrap();
    let mut ends = [false; 2];
    let mut flat = false;
    let mut corner = false;
    for m in &sim.motion().moves {
        let pose = m.pose(&*sim.replay().machine, 1.);
        let a = Point3::from_array(frame.model_direction(pose.axis));
        let tip = Point3::from_array(frame.model(pose.tip));
        let centre = Point3::new(tip.x, 0., 2.);
        let tangent = Point3::X.cross(a);
        // Independent 2D distance from the cylinder axis to the rounded
        // segment forming the nose of the cutter (2 mm land, 1 mm radius).
        let side = (centre - tip).dot(tangent).clamp(-2., 2.);
        let delta = tip + a + tangent * side - centre;
        if (delta.length() - 4.8).abs() > 0.005 {
            continue;
        }
        flat |= side.abs() < 1.95;
        corner |= side.abs() == 2.;
        let p = centre + 3.8 * delta.normalize();
        let angle = (-p.y).atan2(p.z).to_degrees();
        assert!(angle.abs() < 20.01, "{angle}");
        ends[0] |= (angle + 20.).abs() < 0.01;
        ends[1] |= (angle - 20.).abs() < 0.01;
    }
    assert!(
        corner && flat && ends == [true, true],
        "{corner} {flat} {ends:?}"
    );
}
