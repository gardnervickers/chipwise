//! Exercise the operation from saved picks to the controller's ball sweeps.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part,
    brep::{Curve, PartBuilder, Surface, Use},
};
use chipwise_geom::Vec3;
use chipwise_sim::motion::MoveSemantic;
use serde_json::{Value, json};
use std::f64::consts::{FRAC_PI_4, TAU};
#[path = "guided_finish/saddle.rs"]
mod saddle;
#[path = "guided_finish/straight.rs"]
mod straight;
#[path = "guided_finish/tangent.rs"]
mod tangent;
const X: [f64; 3] = [1., 0., 0.];
const Z: [f64; 3] = [0., 0., 1.];
const ID: &str = "e1f16484-bc83-40c3-8b54-287796de7e9f";

// A full annulus or a 90 degree sector, each with eccentric circular rims.
// The bore's angular origin differs from the outer wall's on the full ring.
fn sector(closed: bool) -> Part {
    let mut p = PartBuilder::new();
    let mut walls = vec![];
    for (i, (r, y)) in [(9., 0.), (4., 1.6)].into_iter().enumerate() {
        let mut ends = vec![];
        let mut arcs = vec![];
        for z in [0., 3.] {
            let mut at = |t: f64| p.vertex([r * t.cos(), y + r * t.sin(), z]);
            let a = at(if closed { 0.81 * i as f64 } else { -FRAC_PI_4 });
            let b = if closed { a } else { at(FRAC_PI_4) };
            let arc = p
                .edge(
                    Curve::Circle {
                        center: [0., y, z],
                        axis: Z,
                        x: X,
                        radius: r,
                    },
                    a,
                    b,
                )
                .unwrap();
            ends.push([a, b]);
            arcs.push(arc);
        }
        let start = p.edge(Curve::Line, ends[0][0], ends[1][0]).unwrap();
        let end = if closed {
            start
        } else {
            p.edge(Curve::Line, ends[0][1], ends[1][1]).unwrap()
        };
        walls.push((r, y, ends, arcs, [start, end]));
    }
    let (f, b) = (Use::forward, Use::reverse);
    let mut joins = vec![];
    for k in [1, 0] {
        let outer = walls[0].3[k];
        let inner = walls[1].3[k];
        let plane = Surface::Plane {
            origin: [0., 0., 3. * k as f64],
            normal: if k == 1 { Z } else { [0., 0., -1.] },
            x: X,
        };
        let name = if k == 1 { "top" } else { "bottom" };
        if closed {
            let [o, i] = if k == 1 {
                [f(outer), b(inner)]
            } else {
                [b(outer), f(inner)]
            };
            p.face(name, plane, false, &[&[o], &[i]]).unwrap();
        } else {
            let [a, d] = [0, 1].map(|j| {
                p.edge(Curve::Line, walls[0].2[k][j], walls[1].2[k][j])
                    .unwrap()
            });
            joins.push([a, d]);
            let wire = if k == 1 {
                [f(outer), f(d), b(inner), b(a)]
            } else {
                [f(a), f(inner), b(d), b(outer)]
            };
            p.face(name, plane, false, &[&wire]).unwrap();
        }
    }
    for (i, (r, y, _, arcs, [start, end])) in walls.iter().enumerate() {
        let wire = if i == 0 {
            [f(arcs[0]), f(*end), b(arcs[1]), b(*start)]
        } else {
            [f(*start), f(arcs[1]), b(*end), b(arcs[0])]
        };
        p.face(
            format!("rim-{i}"),
            Surface::Cylinder {
                origin: [0., *y, 0.],
                axis: Z,
                x: X,
                radius: *r,
            },
            i == 1,
            &[&wire],
        )
        .unwrap();
    }
    if !closed {
        for j in [0, 1] {
            let t = if j == 0 { -FRAC_PI_4 } else { FRAC_PI_4 };
            let q = Vec3::new(9. * t.cos(), 9. * t.sin(), 0.);
            let d = (Vec3::new(4. * t.cos(), 1.6 + 4. * t.sin(), 0.) - q).normalize();
            let normal = d.cross(Vec3::Z) * if j == 0 { -1. } else { 1. };
            let [a, c] = [walls[0].4[j], walls[1].4[j]];
            let wire = if j == 0 {
                [f(a), f(joins[0][j]), b(c), b(joins[1][j])]
            } else {
                [f(joins[1][j]), f(c), b(joins[0][j]), b(a)]
            };
            p.face(
                format!("end-{j}"),
                Surface::Plane {
                    origin: q.to_array(),
                    normal: normal.to_array(),
                    x: d.to_array(),
                },
                false,
                &[&wire],
            )
            .unwrap();
        }
    }
    p.build("eccentric").unwrap()
}

fn job(part: &Part, closed: bool) -> Job {
    let mut chains = part.inner().face_chains(0).unwrap();
    if !closed {
        let edges = chains.pop().unwrap().edges;
        chains = edges
            .into_iter()
            .map(|e| part.inner().geometry_chain(&[e], false).unwrap())
            .filter(|c| part.inner().resolve_chain(c).unwrap().len() > 2)
            .collect();
    }
    assert_eq!(chains.len(), 2);
    let mut selected = selected_job(json!({"faces":[0],"chains":chains}));
    // The sharp blank over these two curved rims has no tangential
    // approach from outside stock. Explicitly allow a checked ramp.
    selected.operations[0]
        .overrides
        .insert("allow_finish_ramps".into(), json!(true));
    selected
}

fn selected_job(targets: Value) -> Job {
    serde_json::from_value(json!({
        "schema_version":2,"machine":"generic-mill","material":"aluminum","workholding":"none",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.02},
        "setups":[{"id":"top","fixture":"none","work_offset":"G54",
            "axes":{"z":{"direction":Z},"x":{"direction":X}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":ID,"kind":"guided_finish","command":"finish_faces","method":"guided","setup":"top",
            "targets":targets,
            "overrides":{"tool":"bm6","stepover_mm":0.6,"scallop_height_mm":0.02,
                "stock_to_leave_mm":0.,"finish_leads":"none","feed_mm_min":900.,
                "spindle_rpm":5000.,"plunge_mm_min":300.}}]
    }))
    .unwrap()
}

fn run(engine: &Engine, doc: &Document, closed: bool) -> String {
    let started = std::time::Instant::now();
    let plan = engine.plan(doc, &Default::default()).unwrap();
    let ms = started.elapsed().as_secs_f64() * 1e3;
    assert!(
        !plan.toolpaths("top").is_empty(),
        "{:?}",
        plan.job().operations[0].reason
    );
    let checked = engine.verify(doc, &plan, &Default::default()).unwrap();
    let post = engine
        .evaluate_post(doc, &plan, &checked, &Default::default())
        .unwrap();
    assert_eq!(post.files.len(), 1, "{:?}", post.decisions);
    let setup = &checked.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    let replay = setup.replay();
    let mut cuts = vec![];
    let mut length = [0.; 3];
    let mut starts = 0;
    let mut entries = 0;
    let mut retracted = true;
    let mut lay = Vec::new();
    let mut max_turn = 0_f64;
    let mut previous: Option<Vec3> = None;
    let mut cutting = false;
    for m in &setup.motion().moves {
        let Some(tool) = m.tool else { continue };
        assert_eq!(replay.tools[tool].diameter, 6.);
        let cut = m.semantic == Some(MoveSemantic::Cut);
        starts += usize::from(cut && !cutting);
        entries += usize::from(cut && retracted);
        if cut {
            retracted = false;
        } else {
            previous = None;
            retracted |= matches!(
                m.semantic,
                Some(MoveSemantic::Rapid | MoveSemantic::Retract)
            );
        }
        cutting = cut;
        let samples = m
            .samples_with_chord_tolerance(&*replay.machine, 0.3, 1e-5)
            .unwrap();
        for w in samples.windows(2) {
            let [a, b] = [&w[0], &w[1]].map(|s| {
                assert_eq!(s.pose.axis, Z);
                Vec3::from_array(s.pose.tip)
            });
            assert!(
                a.z >= 2.999 && b.z >= 2.999,
                "below the face: {a:?} -> {b:?}"
            );
            let index = if cut {
                0
            } else if m.semantic == Some(MoveSemantic::Rapid) {
                1
            } else {
                2
            };
            length[index] += a.distance(b);
            if cut && a != b {
                cuts.push((a, b));
                assert!((a.z - 3.).abs() < 1e-6 && (b.z - 3.).abs() < 1e-6);
                let travel = (b - a).normalize();
                if let Some(last) = previous {
                    max_turn = max_turn.max(last.dot(travel).clamp(-1., 1.).acos().to_degrees());
                }
                previous = Some(travel);
                // Invert the analytic family x² + (y - k(9-r))² = r² at
                // each decoded stroke midpoint. Compare to its tangent.
                let q = (a + b) * 0.5;
                let k = 1.6 / 5.;
                let z = q.y - 9. * k;
                let h = k * z;
                let c = 1. - k * k;
                let r = (h + (h * h + c * (q.x * q.x + z * z)).sqrt()) / c;
                let normal = Vec3::new(q.x, z + k * r, 0.).normalize();
                lay.push(normal.dot(travel).abs().min(1.).asin().to_degrees());
            }
        }
    }
    // Independent check on a flat target. A point raised 20 microns along
    // the normal must lie in a decoded cutting capsule. Sample the exact
    // circle family, including both rails and both ends.
    let mut worst = f64::NEG_INFINITY;
    for i in 0..=120 {
        let u = i as f64 / 120.;
        let t = if closed {
            TAU * u
        } else {
            FRAC_PI_4 * (2. * u - 1.)
        };
        for j in 0..=48 {
            let v = j as f64 / 48.;
            let r = 4. + 5. * v;
            let q = Vec3::new(r * t.cos(), 1.6 * (1. - v) + r * t.sin(), 0.02);
            let d2 = cuts
                .iter()
                .map(|&(a, b)| {
                    let d = b - a;
                    let l = ((q - a).dot(d) / d.length_squared()).clamp(0., 1.);
                    q.distance_squared(a + l * d)
                })
                .fold(f64::INFINITY, f64::min);
            worst = worst.max(d2.sqrt() - 3.);
        }
    }
    lay.sort_by(f64::total_cmp);
    let p95 = lay[lay.len() * 95 / 100];
    let crest = 3. - (9. - (worst + 3.).powi(2) + 2.98_f64.powi(2)).sqrt();
    eprintln!(
        "closed={closed} plan_ms={ms:.1} runs={starts} entries={entries} cut/rapid/other={length:.2?} crest_mm={crest:.6} lay_p95={p95:.3} max_turn={max_turn:.3} modeled_s={:.2}",
        setup.motion().total
    );
    assert!(worst <= 1e-6);
    assert!(max_turn < 90., "a stroke flipped within a row");
    post.files[0].text.clone()
}

#[test]
fn ordered_open_rails_survive_save_and_produce_checked_contact() {
    check_rails(false);
}
#[test]
fn ordered_closed_rails_survive_save_and_produce_checked_contact() {
    check_rails(true);
}

fn check_rails(closed: bool) {
    let engine = Engine::new(EngineOptions::default());

    let part = sector(closed);
    let mut doc = Document::new(part.clone(), job(&part, closed));
    let saved = doc.save();
    let reopened = Document::load(part, &saved).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&reopened.save()).unwrap(),
        serde_json::from_slice::<Value>(&saved).unwrap()
    );
    let first = run(&engine, &reopened, closed);
    doc.edit(|job| {
        let targets = job.operations[0].targets.as_mut().unwrap();
        targets.chains.reverse();
        targets.chains[0].reversed = !targets.chains[0].reversed;
    });
    let swapped = run(&engine, &doc, closed);
    assert_ne!(first, swapped);
    assert_eq!(
        swapped,
        run(&Engine::new(EngineOptions::default()), &doc, closed)
    );
    doc.edit(|job| {
        job.operations[0]
            .overrides
            .insert("tool".into(), Value::String("em4".into()));
    });
    let refused = engine.plan(&doc, &Default::default()).unwrap();
    assert!(refused.toolpaths("top").is_empty());
}

#[test]
fn material_removing_entry_requires_permission() {
    let p = sector(true);
    let mut request = job(&p, true);
    request.operations[0].overrides.remove("allow_finish_ramps");
    let doc = Document::new(p, request);
    let plan = Engine::new(Default::default())
        .plan(&doc, &Default::default())
        .unwrap();
    assert!(plan.toolpaths("top").is_empty());
    assert!(
        plan.planned()
            .operation_outcomes
            .iter()
            .any(|o| o["reason"].as_str().is_some_and(|s| s.contains("approach")))
    );
}
