use chipwise::{
    Document, Engine, Job, Part, PlanControl,
    intent::Target,
    job::{OperationTargets, Setup, Stock, ToolSelection},
};
use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;
#[test]
fn source_controls_lower_floor_across_tessellations() {
    // Shallow circular recess. Update both end circles, cylinder, seam, plane and pcurves together.
    let step = include_str!("../../../cam/fixtures/coupons/blind-hole.step")
        .replace(",4.))", ",11.7))")
        .replace("(0.,8.)", "(0.,0.3)")
        .replace("2.5", "6.0");
    let split = step
        .replace("EDGE_LOOP('',(#264))", "EDGE_LOOP('',(#902,#264))")
        .replace("EDGE_LOOP('',(#379,#380", "EDGE_LOOP('',(#903,#379,#380")
        .replace(
            "#265 = EDGE_CURVE('',#266,#266,#268,.T.);",
            "#265 = EDGE_CURVE('',#266,#900,#268,.T.);
             #900 = VERTEX_POINT('',#901);
             #901 = CARTESIAN_POINT('',(-6.,0.,12.));
             #902 = ORIENTED_EDGE('',*,*,#904,.F.);
             #903 = ORIENTED_EDGE('',*,*,#904,.F.);
             #904 = EDGE_CURVE('',#900,#266,#268,.T.);",
        );
    for (step, arc_count) in [(&step, 1), (&split, 2)] {
        let coarse = Part::from_step(step.as_bytes()).unwrap();
        let fine = Part::from_step_with_mesh_limit(step.as_bytes(), 0.0005).unwrap();
        assert_eq!(coarse.bounds(), fine.bounds());
        assert_eq!(coarse.sha256(), fine.sha256());
        let mut observed = Vec::new();
        for (mode, width, tol) in [
            ("overAndInto", 11.97, 0.02),
            ("overAndInto", 12., 0.10),
            ("over", 12.1, 0.10),
            ("over", 12.1, 0.02),
            ("overAndInto", 11.90, 0.10),
            ("overAndInto", 12.1, 0.10),
        ] {
            // Repeat an initially generated seed as a separately authored
            // footprint. It retains the hole even when bridging is enabled.
            let restricted = mode == "over" && tol == 0.02;
            let limited = mode == "overAndInto" && width == 12.1;
            let setup = Setup::default();
            let sid = setup.id.clone();
            let tool = "em3";
            let mut job = Job {
                finish_tolerance_mm: tol,
                stock: Stock::Relative {
                    x_min: 0.,
                    x_max: 0.,
                    y_min: 0.,
                    y_max: 0.,
                    z_min: 0.,
                    z_max: 0.12,
                },
                setups: vec![setup],
                tools: ToolSelection {
                    restrict: true,
                    allowed: vec![tool.to_owned()],
                    ..Default::default()
                },
                ..Default::default()
            };
            job.step.filename = "shallow.step".into();
            let op = job
                .add_operation(
                    "flat_finish",
                    &sid,
                    OperationTargets {
                        face_references: vec![coarse.face_reference(2).unwrap()],
                        chains: if restricted {coarse.inner().face_chains(2).unwrap()} else {Vec::new()},
                        ..Default::default()
                    },
                    None,
                    [
                        ("tool".to_owned(), json!(tool)),
                        ("opening_mode".to_owned(), json!(mode)),
                        ("cut_over_holes_mm".to_owned(), json!(width)),
                    ]
                    .into_iter()
                    .chain(limited.then(|| ("boundary".into(),json!({
                        "source":{"kind":"rectangle","minX":0.,"maxX":20.,"minY":0.,"maxY":30.},
                        "mode":"center","offset":0.
                    }))))
                    .collect(),
                )
                .unwrap();
            let baseline = Document::new(coarse.clone(), job.clone()).save();
            for part in [&coarse, &fine] {
                let doc = Document::new(part.clone(), job.clone());
                assert_eq!(baseline, doc.save());
                let engine = Engine::new(Default::default());
                let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
                let Target::Floor(f) = &plan.intent(&sid, &op).unwrap().target else {
                    panic!()
                };
                let [aperture] = &f.opening_widths[..] else {
                    panic!("missing source mouth")
                };
                assert_eq!(aperture.diameter_bounds_mm, [12., 12.]);
                assert_eq!(aperture.rim.len(), arc_count);
                assert_eq!(aperture.qualifies(), width >= 12.);
                let program = &plan.planned().programs[0];
                let cuts: f64 = program
                    .toolpaths
                    .iter()
                    .flat_map(|p| p.spans.iter())
                    .filter_map(|s| match s {
                        Span::ConstantAxis { moves, .. } => Some(moves),
                        _ => None,
                    })
                    .flatten()
                    .filter(|m| {
                        m.kind == MoveKind::Cut
                            && (m.curve.start().z - 11.7).abs() < 1e-7
                            && (m.curve.end().z - 11.7).abs() < 1e-7
                    })
                    .map(|m| m.curve.length())
                    .sum();
                let verify = engine.verify(&doc, &plan, &Default::default()).unwrap();
                let post = engine
                    .evaluate_post(&doc, &plan, &verify, &Default::default())
                    .unwrap();
                let z = verify
                    .setups()
                    .iter()
                    .flat_map(|s| &s.replay().motion.moves)
                    .map(|m| m.to[2])
                    .reduce(f64::min)
                    .unwrap();
                assert_eq!(
                    f.selection.containment.len(),
                    usize::from(limited || restricted)
                );
                if mode == "over" {
                    let nearest = verify
                        .setups()
                        .iter()
                        .flat_map(|s| &s.replay().motion.moves)
                        .filter(|m| {
                            (m.to[2] + 0.12).abs() < 1e-6 && (m.from[2] + 0.12).abs() < 1e-6
                        })
                        .map(|m| {
                            let (x, y) = (m.from[0] - 20., m.from[1] - 15.);
                            let (dx, dy) = (m.to[0] - m.from[0], m.to[1] - m.from[1]);
                            let t = (-(x * dx + y * dy)
                                / (dx * dx + dy * dy).max(f64::MIN_POSITIVE))
                            .clamp(0., 1.);
                            let (x, y) = (x + t * dx, y + t * dy);
                            (x * x + y * y).sqrt()
                        })
                        .reduce(f64::min)
                        .unwrap();
                    if restricted {
                        assert!(nearest > 7.45, "explicit footprint at {nearest}");
                    } else {
                        assert!(nearest < 1.5, "bridged seed at {nearest}");
                    }
                }
                if limited {
                    let max_x = verify
                        .setups()
                        .iter()
                        .flat_map(|s| &s.replay().motion.moves)
                        .filter(|m| m.to[2] < -0.41)
                        .map(|m| m.to[0])
                        .reduce(f64::max)
                        .unwrap();
                    assert!((19.5..=20.001).contains(&max_x), "limit x={max_x}");
                }
                observed.push((
                    width,
                    limited,
                    f.opening_floor_faces.len(),
                    cuts,
                    z,
                    post.files.len(),
                ));
            }
        }
        for (width, limited, added, cuts, z, files) in observed {
            let into = width == 12. || limited;
            assert_eq!(added, usize::from(into));
            if limited {
                assert!(cuts > 10. && cuts < 120.);
            } else if into {
                assert!(cuts > 100.);
            } else {
                assert_eq!(cuts, 0.);
            }
            assert!((z - if into { -0.42 } else { -0.12 }).abs() < 1e-5);
            assert_eq!(files, 1);
        }
    }
}

#[test]
fn bounded_facing_enters_within_the_picked_footprint() {
    // This face includes an explicit circular exclusion. The cutter
    // cannot run in from outside stock across that exclusion or the rim.
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/blind-hole.step"
    ))
    .unwrap();
    let setup = Setup::default();
    let sid = setup.id.clone();
    let mut job = Job {
        stock: Stock::Relative {
            x_min: 0.,
            x_max: 0.,
            y_min: 0.,
            y_max: 0.,
            z_min: 0.,
            z_max: 0.12,
        },
        setups: vec![setup],
        tools: ToolSelection {
            restrict: true,
            allowed: vec!["em3".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    job.step.filename = "blind-hole.step".into();
    job.add_operation(
        "facing",
        &sid,
        OperationTargets {
            face_references: vec![part.face_reference(2).unwrap()],
            chains: part.inner().face_chains(2).unwrap(),
            ..Default::default()
        },
        None,
        [("tool".to_owned(), json!("em3"))].into_iter().collect(),
    )
    .unwrap();
    let doc = Document::new(part, job);
    let engine = Engine::new(Default::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let verify = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &verify, &Default::default())
        .unwrap();
    assert_eq!(post.files.len(), 1);
    let mut low = f64::INFINITY;
    for m in verify
        .setups()
        .iter()
        .flat_map(|s| &s.replay().motion.moves)
    {
        for i in 0..=64 {
            let q = m.joints_at(i as f64 / 64.);
            if q[2] >= -1e-5 {
                continue;
            }
            low = low.min(chipwise_trig::hypot(q[0] - 20., q[1] - 15.));
            assert!(
                (1.49..=38.51).contains(&q[0]) && (1.49..=28.51).contains(&q[1]),
                "line {}: {q:?}",
                m.line
            );
        }
    }
    assert!(
        (3.99..4.65).contains(&low),
        "Ø5 hole, Ø3 cutter, closest centre {low}"
    );
}
