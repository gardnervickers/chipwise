//! Straight control with fixed pitch on a 40 by 30 mm planar top.
//! Use the native Parallel method with the same step, tool and stock.
use super::*;

fn evaluate(part: &Part, job: Job) -> Vec<f64> {
    let name = job.operations[0].kind;
    let doc = Document::new(part.clone(), job);
    let engine = Engine::new(Default::default());
    let start = std::time::Instant::now();
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.;
    assert!(
        !plan.toolpaths("top").is_empty(),
        "{name} {:?}",
        plan.job().operations[0].reason
    );
    let checked = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &checked, &Default::default())
        .unwrap();
    assert_eq!(post.files.len(), 1, "{name} {:?}", post.decisions);
    let setup = &checked.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    let mut centers = vec![];
    let mut travel = [0.; 3];
    let mut entries = 0;
    let mut retracted = true;
    let replay = setup.replay();
    for m in &setup.motion().moves {
        let Some(tool) = m.tool else {
            continue;
        };
        assert_eq!(replay.tools[tool].diameter, 6.);
        let cut = m.semantic == Some(MoveSemantic::Cut);
        let rapid = matches!(
            m.semantic,
            Some(MoveSemantic::Rapid | MoveSemantic::Retract)
        );
        if rapid {
            retracted = true;
        }
        if cut && retracted {
            entries += 1;
            retracted = false;
        }
        for point in m
            .samples_with_chord_tolerance(&*replay.machine, 2., 0.0001)
            .unwrap()
            .windows(2)
        {
            let [a, b] = [0, 1].map(|i| Vec3::from_array(point[i].pose.tip));
            travel[if cut {
                0
            } else if rapid {
                1
            } else {
                2
            }] += a.distance(b);
            if cut && (a.x >= 0.) != (b.x >= 0.) {
                assert!(a.y.abs() <= 15. && (a.y - b.y).abs() < 1e-6);
                assert!((a.z - 30.).abs() < 0.001 && (b.z - 30.).abs() < 0.001);
                centers.push(a.y);
            }
        }
    }
    centers.sort_by(f64::total_cmp);
    eprintln!(
        "straight {name}: cold_ms={ms:.1} cut/rapid/other={travel:.3?} entries={entries} rows={} modeled_s={:.3}",
        centers.len(),
        setup.motion().total
    );
    centers
}

#[test]
fn straight_control_uses_the_same_rows_as_parallel() {
    let part = Part::from_step(include_bytes!(
        "../../../../cam/fixtures/coupons/tall-block.step"
    ))
    .unwrap();
    let top = 5;
    let inner = part.inner();
    let rails = inner
        .face_chains(top)
        .unwrap()
        .pop()
        .unwrap()
        .edges
        .into_iter()
        .filter_map(|id| {
            let c = inner.geometry_chain(&[id], false).unwrap();
            let line = inner.resolve_chain(&c).unwrap();
            ((line[0][0] - line[1][0]).abs() > 39.).then_some(c)
        })
        .collect::<Vec<_>>();
    assert_eq!(rails.len(), 2);
    let mut guided = selected_job(json!({"faces":[top],"chains":rails}));
    guided.operations[0].overrides.remove("scallop_height_mm");
    let mut parallel = serde_json::to_value(&guided).unwrap();
    let op = &mut parallel["operations"][0];
    op["kind"] = json!("parallel_finish");
    op["method"] = json!("parallel");
    op["targets"] = json!({"faces":[top]});
    op["overrides"]["pass_angle_deg"] = json!(0.);
    let control = evaluate(&part, serde_json::from_value(parallel).unwrap());
    let rows = evaluate(&part, guided);
    assert_eq!(control.len(), 50);
    assert_eq!(rows.len(), control.len());
    assert!(rows.iter().zip(control).all(|(a, b)| (a - b).abs() < 1e-6));
}
