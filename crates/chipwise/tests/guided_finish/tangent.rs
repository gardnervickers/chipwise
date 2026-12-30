//! Unseen at algorithm selection. The top is a pair of circular arcs in YZ
//! with equal slope and opposite curvature, extruded in X. One picked rail
//! has a 7/17 split. The neighboring face has a single 24 mm edge.
use super::*;
#[path = "tangent/solid.rs"]
mod solid;
use solid::waves;
const L: f64 = 24.;
const W: f64 = 1.8;
const R: f64 = 18.;
const ANGLE: f64 = 0.09;
const Y: [f64; 3] = [0., 1., 0.];

fn center(x: f64, side: f64) -> [f64; 3] {
    [x, -side * R * ANGLE.sin(), 3. + side * R * ANGLE.cos()]
}
fn reference(x: f64, y: f64) -> (Vec3, Vec3) {
    let sign = if y <= 0. { -1. } else { 1. };
    let c = Vec3::from_array(center(x, sign));
    let z = c.z - sign * (R * R - (y - c.y).powi(2)).sqrt();
    let point = Vec3::new(x, y, z);
    (point, (c - point) * sign / R)
}

fn selection(p: &Part) -> Value {
    let chains = [-W, W].map(|y| {
        let inner = p.inner();
        let edges: Vec<_> = inner
            .face_chains(usize::from(y > 0.))
            .unwrap()
            .into_iter()
            .flat_map(|c| c.edges)
            .filter(|edge| {
                let single = inner
                    .geometry_chain(std::slice::from_ref(edge), false)
                    .unwrap();
                inner
                    .resolve_chain(&single)
                    .unwrap()
                    .iter()
                    .all(|q| (q[1] - y).abs() < 1e-6)
            })
            .collect();
        assert_eq!(edges.len(), if y < 0. { 2 } else { 1 });
        inner.geometry_chain(&edges, false).unwrap()
    });
    json!({"faces":[0,1],"chains":chains})
}

// Score each analytic section against actual posted cut capsules. In this
// near-normal interval the first ball intersection is monotone in height.
fn scan(cuts: &[(Vec3, Vec3)], transfers: &[(Vec3, Vec3)], half_steps: usize) {
    let mut high = [-1_f64; 2];
    let mut low = 1_f64;
    let mut n = 0;
    let mut misses = 0;
    for x in [
        0., 0.075, 1.4, 4.8, 6.997, 7.003, 11.62, 12., 12.37, 18.2, 22., 23.925, L,
    ] {
        let near: Vec<_> = cuts
            .iter()
            .copied()
            .filter(|(a, b)| x >= a.x.min(b.x) - 0.95 && x <= a.x.max(b.x) + 0.95)
            .collect();
        for j in 0..=2 * half_steps {
            let y = W * (j as f64 / half_steps as f64 - 1.);
            let (q, normal) = reference(x, y);
            // A transfer cannot fill a coverage gap. It can gouge.
            let threshold = q - normal * 0.010;
            for &(a, b) in transfers {
                let d = b - a;
                let t = ((threshold - a).dot(d) / d.length_squared()).clamp(0., 1.);
                assert!(
                    threshold.distance_squared(a + t * d) >= 9. - 1e-9,
                    "transfer below the lower limit near {q:?}"
                );
            }
            let inside = |h: f64| {
                let p = q + normal * h;
                near.iter().any(|&(a, b)| {
                    let d = b - a;
                    let t = ((p - a).dot(d) / d.length_squared()).clamp(0., 1.);
                    p.distance_squared(a + d * t) <= 9.
                })
            };
            let (mut lo, mut hi) = (-0.1, 0.1);
            if !inside(hi) {
                misses += 1;
                continue;
            }
            for _ in 0..21 {
                let mid = (lo + hi) * 0.5;
                if inside(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            high[usize::from(y > 0.)] = high[usize::from(y > 0.)].max(hi);
            low = low.min(lo);
            n += 1;
        }
    }
    eprintln!("wave sections: n={n} low={low:.6} convex/concave={high:.6?} misses={misses}");
    assert_eq!(misses, 0);
    assert!(low >= -0.010 && high.into_iter().all(|h| h <= 0.020));
}

// Compare the actual retained triangles with the analytic reference,
// independently of contact location and sweep scoring. Both coupons use
// the first two face slots for the drive surface.
pub(super) fn mesh_error(part: &Part, reference: impl Fn(f64, f64) -> (Vec3, Vec3)) -> (f64, f64) {
    let mesh = &part.inner().mesh;
    let vertices: Vec<f64> = serde_json::from_value(mesh["positions"].clone()).unwrap();
    let indices: Vec<usize> = serde_json::from_value(mesh["indices"].clone()).unwrap();
    let faces: Vec<[usize; 2]> = serde_json::from_value(mesh["faces"].clone()).unwrap();
    let (mut low, mut high) = (1e6_f64, -1e6_f64);
    let mut count = 0;
    for &[start, n] in &faces[0..2] {
        count += n;
        for triangle in indices[3 * start..3 * (start + n)].chunks_exact(3) {
            let at = |j: usize| Vec3::from_slice(&vertices[3 * triangle[j]..]);
            let (a, b, c) = (at(0), at(1), at(2));
            for p in [
                (a + b + c) / 3.,
                (a + b) * 0.5,
                (a + c) * 0.5,
                (b + c) * 0.5,
            ] {
                let (q, n) = reference(p.x, p.y);
                let d = (p - q).dot(n);
                low = low.min(d);
                high = high.max(d);
            }
        }
    }
    eprintln!(
        "mesh: nominal={} facets={count} signed_mm={low:.6}..{high:.6}",
        mesh["deflection_mm"]
    );
    (low, high)
}

#[test]
fn a_coarse_chord_cannot_certify_both_sides_of_the_wave() {
    run_pair(None, &[None]);
}

#[test]
fn continuous_tangent_faces_support_both_settings() {
    run_pair(Some(0.003), &[None, Some(10.)]);
}

fn run_pair(limit: Option<f64>, indexes: &[Option<f64>]) {
    let bytes = waves(false);
    let ordinary = Part::from_step(&bytes).unwrap();
    let saved = Document::new(ordinary.clone(), selected_job(selection(&ordinary))).save();
    for &index in indexes {
        let mut job = Document::load(ordinary.clone(), &saved)
            .unwrap()
            .job()
            .clone();
        job.step.mesh_limit_mm = limit;
        let part = Part::from_step_for_job(&bytes, &job).unwrap();
        assert_eq!(part.sha256(), ordinary.sha256());
        assert_eq!(selection(&part), selection(&ordinary));
        let (low, high) = mesh_error(&part, reference);
        if let Some(a) = index {
            job.machine = "xyza-table".into();
            job.operations[0].orientation =
                Some(serde_json::from_value(json!({"kind":"rotary","a":a})).unwrap());
        }
        let engine = Engine::new(Default::default());
        let saved = Document::new(part.clone(), job).save();
        let doc = Document::load(
            Part::from_step_for_job(&bytes, &serde_json::from_slice(&saved).unwrap()).unwrap(),
            &saved,
        )
        .unwrap();
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        if limit.is_none() {
            assert!(low < -0.01 && high > 0.02);
            assert!(plan.toolpaths("top").is_empty());
            let reason = format!("{:?}", plan.job().operations[0].reason);
            assert!(
                reason.contains("Model → Mesh precision")
                    && reason.contains("0.003000")
                    && reason.contains(&format!(
                        "{:.6}",
                        ordinary.inner().mesh["deflection_mm"].as_f64().unwrap()
                    )),
                "{reason}"
            );
            continue;
        }
        assert!(low >= -0.003 && high <= 0.003);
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
        let setup = &checked.setups()[0];
        assert!(setup.posted() && setup.stock_chain_complete());
        assert_eq!(setup.stock().summary.collisions, 0);
        let replay = setup.replay();
        let mut cuts = vec![];
        let mut crossings = vec![];
        let mut transfers = vec![];
        for m in &setup.motion().moves {
            let Some(tool) = m.tool else {
                continue;
            };
            let cutting = m.semantic == Some(MoveSemantic::Cut);
            assert_eq!(replay.tools[tool].diameter, 6.);
            for pair in m
                .samples_with_chord_tolerance(&*replay.machine, 1., 1e-6)
                .unwrap()
                .windows(2)
            {
                let [a, b] = [0, 1].map(|i| {
                    let pose = &pair[i].pose;
                    let axis = Vec3::from_array(pose.axis);
                    if cutting {
                        assert!(axis.x.abs() < 1e-6 && axis.z > 0.95);
                        assert_eq!(axis.y.abs() > 0.1, index.is_some());
                    }
                    Vec3::from_array(pose.tip) + axis * 3.
                });
                if a.distance_squared(b) <= 1e-16 {
                    continue;
                }
                if !cutting {
                    transfers.push((a, b));
                    continue;
                }
                cuts.push((a, b));
                if (a.x >= 12.) != (b.x >= 12.) {
                    crossings.push((a.y, b.x > a.x));
                }
            }
        }
        eprintln!("index={index:?} centers/directions at x=12 {crossings:.4?}");
        assert!(
            crossings.len() > 2
                && crossings
                    .windows(2)
                    .all(|w| w[1].0 > w[0].0 && w[1].1 != w[0].1)
        );
        let pitch = 2. * W / crossings.len() as f64;
        let flat = 3. - (9. - 0.25 * pitch * pitch).sqrt();
        eprintln!("flat estimate {flat:.6} mm");
        scan(&cuts, &transfers, 360);
        scan(&cuts, &transfers, 720);
    }
}

#[test]
fn opening_interrupting_only_some_rows_stops_the_whole_strip() {
    let part = Part::from_step(&waves(true)).unwrap();
    let job = selected_job(selection(&part));
    let doc = Document::new(part, job);
    let engine = Engine::new(Default::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert!(plan.toolpaths("top").is_empty());
    let outcomes = format!("{:?}", plan.job().operations[0].reason);
    assert!(outcomes.contains("opening"), "{outcomes}");
}
