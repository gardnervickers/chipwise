//! Independent import and normal control. Two adjacent bilinear patches
//! form z = xy / 25. Each rail is a straight edge on one of the patches.
use super::*;

const STEP: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/saddle.step");

fn surface(x: f64, y: f64) -> (Vec3, Vec3) {
    (
        Vec3::new(x, y, x * y / 25.),
        Vec3::new(-y, -x, 25.).normalize(),
    )
}

fn faces(part: &Part) -> Value {
    let inner = part.inner();
    let chains = [-5., 5.].map(|x| {
        let candidate: Vec<_> = inner
            .face_chains(usize::from(x > 0.))
            .unwrap()
            .into_iter()
            .flat_map(|c| c.edges)
            .map(|e| inner.geometry_chain(&[e], false).unwrap())
            .filter(|c| {
                inner
                    .resolve_chain(c)
                    .unwrap()
                    .iter()
                    .all(|p| (p[0] - x).abs() < 1e-6)
            })
            .collect();
        assert_eq!(candidate.len(), 1);
        candidate.into_iter().next().unwrap()
    });
    json!({"faces":[0,1],"chains":chains})
}

fn trial(limit: Option<f64>, tool: &str, radius: f64, leave: f64) {
    let ordinary = Part::from_step(STEP).unwrap();
    let mut job = selected_job(faces(&ordinary));
    job.operations[0]
        .overrides
        .insert("allow_finish_ramps".into(), json!(true));
    job.operations[0]
        .overrides
        .insert("tool".into(), json!(tool));
    job.operations[0]
        .overrides
        .insert("stock_to_leave_mm".into(), json!(leave));
    if let chipwise_cam::Stock::Relative { z_max, .. } = &mut job.stock {
        *z_max += leave;
    }
    job.step.mesh_limit_mm = limit;
    let part = Part::from_step_for_job(STEP, &job).unwrap();
    assert_eq!(ordinary.sha256(), part.sha256());
    let errors = tangent::mesh_error(&part, surface);
    let saved = Document::new(part.clone(), job).save();
    let doc = Document::load(part, &saved).unwrap();
    let engine = Engine::new(Default::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    if limit.is_none() {
        let reason = format!("{:?}", plan.job().operations[0].reason);
        assert!(plan.toolpaths("top").is_empty());
        assert!(reason.contains("Model → Mesh precision"), "{reason}");
        return;
    }
    assert!(
        !plan.toolpaths("top").is_empty(),
        "saddle {errors:?} {:?}",
        plan.job().operations[0].reason
    );
    let checked = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(&doc, &plan, &checked, &Default::default())
        .unwrap();
    assert_eq!(post.files.len(), 1, "{:?}", post.decisions);
    let setup = &checked.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    let mut spans = vec![];
    for m in &setup.motion().moves {
        if m.semantic != Some(MoveSemantic::Cut) {
            continue;
        }
        assert_eq!(setup.replay().tools[m.tool.unwrap()].diameter, 2. * radius);
        for w in m
            .samples_with_chord_tolerance(&*setup.replay().machine, 1., 1e-6)
            .unwrap()
            .windows(2)
        {
            let [a, b] = [0, 1].map(|i| Vec3::from_array(w[i].pose.tip) + Vec3::Z * radius);
            if a.distance_squared(b) > 1e-16 {
                spans.push((a, b));
            }
        }
    }
    let (mut high, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut holes = 0;
    for i in 0..=100 {
        for j in 0..=100 {
            let (q, n) = surface(i as f64 / 10. - 5., j as f64 / 10. - 5.);
            let contact = |h: f64| {
                let p = q + (leave + h) * n;
                spans.iter().any(|&(a, b)| {
                    let d = b - a;
                    let s = ((p - a).dot(d) / d.length_squared()).clamp(0., 1.);
                    p.distance_squared(a + s * d) <= radius * radius
                })
            };
            if !contact(0.15) {
                holes += 1;
                continue;
            }
            let (mut l, mut u) = (-0.15, 0.15);
            for _ in 0..18 {
                let h = (l + u) * 0.5;
                if contact(h) {
                    u = h;
                } else {
                    l = h;
                }
            }
            high = high.max(u);
            low = low.min(l);
        }
    }
    eprintln!("saddle: {tool} leave={leave} low={low:.6} high={high:.6} misses={holes}");
    assert_eq!(holes, 0);
    assert!(low >= -0.010 && high <= 0.020);
}

#[test]
fn automatic_mesh() {
    trial(None, "bm6", 3., 0.)
}
#[test]
fn explicit_mesh() {
    trial(Some(0.003), "bm6", 3., 0.)
}

#[test]
fn smaller_ball_honors_positive_normal_allowance() {
    trial(Some(0.003), "bm3", 1.5, 0.10)
}
