//! Cross-hole rim measured from the decoded cone sweep. No strategy points or
//! design mesh participate in the independent section measurement.
use chipwise::{Document, Engine, EngineOptions, Job, Part};
use chipwise_cam::{OperationTargets, Orientation};
use serde_json::json;
const SHAFT: &[u8] = include_bytes!("../../../cam/samples/shaft.step");

const CROSS: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-cross-bore.step");
#[derive(Clone, Copy)]
struct Saddle {
    source: &'static [u8],
    bar: f64,
    bore: f64,
    center: f64,
}
const LARGE: Saddle = Saddle {
    source: SHAFT,
    bar: 12.,
    bore: 2.5,
    center: 46.,
};
const SMALL: Saddle = Saddle {
    source: CROSS,
    bar: 6.,
    bore: 2.,
    center: 12.,
};

fn saddle_edge(part: &Part, case: Saddle, side: f64) -> String {
    part.inner().mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|edge| {
            (chipwise_trig::hypot(
                edge[0].as_f64().unwrap() - case.center,
                edge[2].as_f64().unwrap(),
            ) - case.bore)
                .abs()
                < 0.001
                && edge[1].as_f64().unwrap() * side > case.bar - case.bore
        })
        .unwrap()
        .to_string()
}

fn shaft(case: Saddle, width: f64, side: f64, drill: bool, mesh: Option<f64>) -> Document {
    let Saddle {
        source, bar, bore, ..
    } = case;
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"pm728vt",
        "stock":{"kind":"round","axis":"x","diameter":{"fixed":bar*2.0},"length":{"grow":1.0}},
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[0.,0.,0.]}}],
        "workholding":"none"
    }))
    .unwrap();
    job.step.filename = if bore == 2. {
        "bar-cross-bore.step"
    } else {
        "shaft.step"
    }
    .into();
    job.step.mesh_limit_mm = mesh;
    let part = Part::from_step_for_job(source, &job).unwrap();
    let drill_tool = if bore == 2. {
        let library = chipwise_cam::effective_tool_library(&job).unwrap();
        let mut tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "drill5")
            .unwrap()
            .clone();
        tool["id"] = json!("drill4");
        tool["name"] = json!("4 mm drill");
        tool["number"] = json!(169);
        tool["diameter"] = json!(4.);
        job.tool_library.tools.push(tool);
        "drill4"
    } else {
        "drill5"
    };
    let hole = part.inner().analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["family"] == "holes"
                && f["id"]
                    .as_str()
                    .is_some_and(|id| id == "holes:10" || bore == 2.)
        })
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let rim = saddle_edge(&part, case, side);
    for (kind, tool) in [
        ("spot", "spot1"),
        ("drilling", drill_tool),
        ("chamfer", "cm6"),
    ] {
        let mut picks = OperationTargets::default();
        let mut settings = serde_json::Map::new();
        settings.insert("tool".into(), json!(tool));
        if kind == "chamfer" {
            if side < 0. {
                picks.chains.push(
                    part.inner()
                        .geometry_chain(&[format!("edge-{rim}")], true)
                        .unwrap(),
                );
            } else {
                picks.edges.push(rim.clone());
            }
            settings.insert("width_mm".into(), json!(width));
        } else if drill {
            picks.features.push(hole.to_string());
        } else {
            continue;
        }
        job.add_operation(kind, "top", picks, None, settings)
            .unwrap();
        job.operations.last_mut().unwrap().orientation = Some(Orientation::ToolAxis {
            axis: [0., side, 0.],
            from: None,
        });
    }
    let fresh = Part::from_step_for_job(source, &job).unwrap();
    let saved = Document::new(part, job).save();
    if std::env::var_os("CHIPWISE_RIM_DOCUMENT").is_some() {
        eprintln!("SAVED {}", String::from_utf8_lossy(&saved));
    }
    Document::load(fresh, &saved).unwrap()
}

#[test]
fn indexed_saddle() {
    let coarse = check_saddle(LARGE, 1., 0.25, None);
    let fine = check_saddle(LARGE, 1., 0.25, Some(0.005));
    assert!(fine.2 < coarse.2);
    assert!((coarse.0 - fine.0).abs() < 0.003 && (coarse.1 - fine.1).abs() < 0.003);
    check_saddle(LARGE, -1., 0.35, None);
}
#[test]
fn shorter_bar_and_smaller_drill() {
    check_saddle(SMALL, 1., 0.28, None);
}

#[test]
fn edited_rising_pick_refuses_the_other_side_and_recovers() {
    let mut doc = shaft(SMALL, 0.28, 1., true, None);
    let front = saddle_edge(doc.part(), SMALL, 1.);
    let back = saddle_edge(doc.part(), SMALL, -1.);
    assert_ne!(front, back);
    let id = doc.job().operations.last().unwrap().id.clone();
    let engine = Engine::new(EngineOptions::default());
    let original = engine.plan(&doc, &Default::default()).unwrap();
    assert_eq!(original.toolpaths("top").last().unwrap().op.0, id);

    doc.edit(|job| {
        job.operations
            .last_mut()
            .unwrap()
            .set_targets(OperationTargets {
                edges: vec![front.clone(), back],
                ..Default::default()
            });
    });
    let refused = engine.plan(&doc, &Default::default()).unwrap();
    assert!(refused.toolpaths("top").iter().all(|path| path.op.0 != id));
    let outcome = refused.planned().operation_outcomes.last().unwrap();
    assert!(
        outcome["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("can't reach the picked edge")),
        "{outcome:?}"
    );

    doc.edit(|job| {
        let op = job.operations.last_mut().unwrap();
        op.set_targets(OperationTargets {
            edges: vec![front.clone()],
            ..Default::default()
        });
        op.overrides.insert("width_mm".into(), json!(0.35));
    });
    let repaired = engine.plan(&doc, &Default::default()).unwrap();
    let fresh = Engine::new(EngineOptions::default())
        .plan(&doc, &Default::default())
        .unwrap();
    assert_eq!(repaired.toolpaths("top"), fresh.toolpaths("top"));
    let path = repaired.toolpaths("top").last().unwrap();
    assert_eq!(path.op.0, id);
    assert_ne!(path, original.toolpaths("top").last().unwrap());
    let geometry = repaired.planned().plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|operation| operation["id"] == id)
        .unwrap();
    assert_eq!(geometry["edge_ids"], json!([front]));
    assert_eq!(geometry["chamfer_paths"][0]["rising"], true);
}

#[test]
fn unprepared_stock_is_left_alone() {
    let doc = shaft(LARGE, 0.25, 1., false, None);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(plan.toolpaths("top").is_empty());
    let outcome = &plan.planned().operation_outcomes[0];
    assert_eq!(outcome["chamfer_notes"][0]["reason"], "unprepared_stock");
    assert!(outcome["reason"].as_str().unwrap().contains("15.708 mm"));
}
fn check_saddle(case: Saddle, side: f64, width: f64, mesh: Option<f64>) -> (f64, f64, f64) {
    let Saddle {
        center, bar, bore, ..
    } = case;
    let doc = shaft(case, width, side, true, mesh);
    eprintln!(
        "IMPORTED deflection={} mm",
        doc.part().inner().mesh["deflection_mm"]
    );
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    for outcome in &plan.planned().operation_outcomes {
        eprintln!(
            "STATUS {} {} {} {} {}",
            outcome["id"],
            outcome["status"],
            outcome["diagnostic"],
            outcome["reason"],
            outcome["chamfer_notes"]
        );
    }
    assert_eq!(plan.toolpaths("top").len(), 3);
    let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let setup = &verified.setups()[0];
    let posted = engine
        .evaluate_post(&doc, &plan, &verified, &Default::default())
        .unwrap();
    assert!(posted.decisions[0].eligible, "{:?}", posted.decisions);
    assert!(posted.decisions[0].operations[2].authorized_removal);
    let replay = setup.replay();
    let mut points = Vec::new();
    let mut shank = f64::INFINITY;
    let mut holder = f64::INFINITY;
    let mut direction = 0_f64;
    let mut previous = None::<[f64; 2]>;
    let mut travel = [(f64::INFINITY, f64::NEG_INFINITY); 4];
    let spacing = 0.005;
    for m in &setup.motion().moves {
        let Some(t) = m.tool else { continue };
        let tool = &replay.tools[t];
        if tool.number != 11 {
            continue;
        }
        let layers = tool.revolved.slabs().unwrap();
        let low = |component| {
            layers
                .iter()
                .filter(|s| s.component == component)
                .map(|s| s.z[0])
                .reduce(f64::min)
                .unwrap()
        };
        use chipwise_dexel::tool::Component;
        let shank_z = low(Component::Shank);
        let holder_z = low(Component::Holder);
        for (range, (a, b)) in travel.iter_mut().zip(m.from.iter().zip(m.to.iter())) {
            range.0 = range.0.min(a.min(*b));
            range.1 = range.1.max(a.max(*b));
        }
        for sample in m
            .samples_with_extent(&*replay.machine, spacing, tool.gauge_length)
            .unwrap()
        {
            let [x, y, z] = sample.pose.tip;
            if y * side > bar || sample.pose.axis[1] * side < 0.99999 {
                continue;
            }
            // All of the uncut cylinder lies below its crown in
            // this fixed-axis frame, regardless of circumferential angle.
            shank = shank.min(y * side + shank_z - bar - spacing);
            holder = holder.min(y * side + holder_z - bar - spacing);
            if m.semantic == Some(chipwise_sim::motion::MoveSemantic::Cut) {
                if let Some([a, b]) = previous {
                    direction += a * z - b * (x - center);
                }
                previous = Some([x - center, z]);
            }
            points.push([x - center, z, side * y]);
        }
    }
    eprintln!(
        "bar={bar} side={side} width={width} mesh={mesh:?} shank={shank} holder={holder} travel={travel:?} travel sign={direction}"
    );
    assert!(shank > 0. && holder > 0. && holder.is_finite());
    let expected = side * 90.;
    assert!((travel[3].0 - expected).abs() < 1e-8 && (travel[3].1 - expected).abs() < 1e-8);
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.gouge_max_mm, 0.);
    let mut min = f64::INFINITY;
    let mut max = 0_f64;
    for angle in (0..360).step_by(5) {
        let (s, c) = chipwise_trig::sin_cos((angle as f64).to_radians());
        let surface = |r: f64| (bar * bar - (r * s).powi(2)).sqrt();
        let floor = |r: f64| {
            points
                .iter()
                .filter_map(|&[x, y, z]| {
                    let rho = chipwise_trig::hypot(r * c - x, r * s - y);
                    (rho <= 3.).then(|| z + (rho - 0.25).max(0.))
                })
                .fold(f64::INFINITY, f64::min)
        };
        let axial = surface(bore) - floor(bore);
        let (mut lo, mut hi) = (0., 0.75);
        for _ in 0..14 {
            let w = 0.5 * (lo + hi);
            if floor(bore + w) < surface(bore + w) {
                lo = w;
            } else {
                hi = w;
            }
        }
        if angle % 45 == 0 {
            eprintln!("SECTION angle={angle} width={lo:.5} depth={axial:.5}");
        }
        if angle % 90 == 0 {
            // At these symmetry planes the cone generator points
            // along the section, so its two setbacks are known exactly.
            let expected = width + surface(bore) - surface(bore + width);
            assert!((axial - expected).abs() < 0.008, "{axial} vs {expected}");
        }
        min = min.min(lo);
        max = max.max(lo);
    }
    eprintln!("WIDTH {min}..{max}");
    assert!(min > width - 0.008 && max < width + 0.008);
    assert_eq!(setup.stock().summary.collisions, 0);
    assert_eq!(posted.files.len(), 1);
    (
        min,
        max,
        doc.part().inner().mesh["deflection_mm"].as_f64().unwrap(),
    )
}

#[test]
fn planar_side_at_translated_index() {
    let step = include_bytes!("../../../cam/fixtures/coupons/tall-block.step");
    let part = Part::from_step(step).unwrap();
    let [x, y, z] = part.bounds().max;
    let rim = part.inner().mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| {
            e.as_array().unwrap().len() == 6
                && [1, 4].iter().all(|&i| {
                    (e[i].as_f64().unwrap() - y).abs() < 1e-5
                        && (e[i + 1].as_f64().unwrap() - z).abs() < 1e-5
                })
        })
        .unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"pm728vt",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.},
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[2.,0.,15.]}}],
        "workholding":"none"
    }))
    .unwrap();
    let picks = OperationTargets {
        edges: vec![rim.to_string()],
        ..Default::default()
    };
    job.add_operation(
        "chamfer",
        "top",
        picks,
        None,
        [
            ("tool".into(), json!("cm6")),
            ("width_mm".into(), json!(0.4)),
        ]
        .into_iter()
        .collect(),
    )
    .unwrap();
    job.operations[0].orientation = Some(Orientation::ToolAxis {
        axis: [0., 1., 0.],
        from: None,
    });
    let doc = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert_eq!(
        plan.toolpaths("top").len(),
        1,
        "{:?}",
        plan.job().operations[0].reason
    );
    let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let setup = &verified.setups()[0];
    let posted = engine
        .evaluate_post(&doc, &plan, &verified, &Default::default())
        .unwrap();
    let mut seen = false;
    for m in &setup.motion().moves {
        if m.semantic != Some(chipwise_sim::motion::MoveSemantic::Cut) {
            continue;
        }
        let p = m.pose(&*setup.replay().machine, 0.5);
        eprintln!(
            "INDEX bounds {x} {y} {z} pose {:?} axis {:?}",
            p.tip, p.axis
        );
        assert!(p.axis[1] > 0.999);
        let width = y - p.tip[1] + 0.25 - (p.tip[2] + 15. - z);
        assert!((width - 0.4).abs() < 0.002, "width={width}");
        seen = true;
    }
    assert!(seen);
    assert_eq!(setup.stock().summary.collisions, 0);
    assert_eq!(posted.files.len(), 1, "{:?}", posted.decisions);
}

#[test]
fn an_unreachable_pinned_offset_cannot_fall_back_to_the_tip() {
    let mut doc = shaft(LARGE, 0.25, 1., true, None);
    doc.edit(|job| {
        job.operations
            .last_mut()
            .unwrap()
            .overrides
            .insert("tip_offset_mm".into(), json!(2.4));
    });
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert_eq!(plan.toolpaths("top").len(), 2);
    let outcome = plan.planned().operation_outcomes.last().unwrap();
    eprintln!("REFUSAL {} {}", outcome["reason"], outcome["chamfer_notes"]);
    assert_eq!(outcome["chamfer_notes"][0]["reason"], "cutter_mismatch");
}

#[test]
fn protected_wall_beats_the_bevel_authorization() {
    let mut doc = shaft(LARGE, 0.25, 1., true, None);
    doc.edit(|job| {
        job.operations.last_mut().unwrap().overrides.insert(
            "selection".into(),
            json!({"avoid":[{"name":"Keep the bore wall", "geometry":{"protected_faces":[10]}}]}),
        );
    });
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let outcome = plan.planned().operation_outcomes.last().unwrap();
    eprintln!(
        "PROTECTED {} {} {} {}",
        outcome["status"], outcome["reason"], outcome["chamfer_notes"], outcome["errors"]
    );
    let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .evaluate_post(&doc, &plan, &verified, &Default::default())
        .unwrap();
    let decision = &posted.decisions[0];
    // The spot and drill remain independently exportable. The excluded
    // chamfer must be absent from both toolpaths and the posted operations.
    assert_eq!(outcome["status"], "skipped");
    assert_eq!(outcome["chamfer_notes"][0]["reason"], "clearance");
    assert_eq!(plan.toolpaths("top").len(), 2);
    assert!(!decision.operations[2].emitted);
    assert!(!decision.operations[2].planned);
}

#[test]
fn three_axis_machine_cannot_substitute_a_flat_setup() {
    let mut doc = shaft(LARGE, 0.25, 1., true, None);
    doc.edit(|job| job.machine = "generic-mill".into());
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let outcome = plan.planned().operation_outcomes.last().unwrap();
    eprintln!("THREE AXIS {} {}", outcome["status"], outcome["reason"]);
    assert!(plan.toolpaths("top").is_empty());
    assert!(outcome["reason"].is_string());
}
