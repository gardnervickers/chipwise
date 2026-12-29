//! Directed engravings in the actual rounded program against a known spherical
//! crown (R20 tangent at setup zero) trimmed by a land at Z -3.
use chipwise::{Document, Engine, EngineOptions, Job, Part};
use chipwise_dexel::tool::Component;
use chipwise_sim::motion::{MoveKind, MoveSemantic};
use serde_json::json;

const DOME: &[u8] = include_bytes!("../../../cam/fixtures/coupons/dome.step");
const LINE: &[[f64; 2]] = &[[-12.5, 0.], [12.5, 0.]];
const EMBLEM: &[[f64; 2]] = &[[-5., -3.], [5., -3.], [5., 3.], [-5., 3.], [-5., -3.]];
const DEPTH: f64 = 0.25;

fn job(guide: &[[f64; 2]], index: Option<f64>) -> Job {
    let mut job:Job=serde_json::from_value(json!({
        "schema_version":2,
        "machine":if index.is_some() {"xyza-table"} else {"generic-mill"},
        "material":"aluminum",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.},
        "setups":[{"id":"top","fixture":"none","work_offset":"G54",
        "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
        "origin":{"reference":"part","x":"center","y":"center","z":"partTop"}}],
        "operations":[{"id":"ea219c5b-a003-4a11-8000-f77bc2069801","kind":"trace","setup":"top",
            "targets":{"faces":[2,6],"traceGuide":guide},
            "overrides":{"tool":"em2","depth_from":"surface","trace_depth_mm":DEPTH,"ramp_angle_deg":35.0}}]
    })).unwrap();
    job.step.mesh_limit_mm = Some(0.01);
    job.operations[0].orientation =
        index.map(|a| serde_json::from_value(json!({"kind":"rotary","a":a})).unwrap());
    job
}

/// Surface height along the actual indexed tool axis in the operation
/// plane, using the STEP construction dimensions rather than its triangles.
fn top(x: f64, y: f64, axis: [f64; 3]) -> f64 {
    let [_, s, c] = axis;
    let land = (-3. + s * y) / c;
    let sphere = (400. - x * x - (y - 20. * s).powi(2)).sqrt() - 20. * c;
    land.max(sphere)
}

/// A section through the swept flat tool. Intersect the XY chord with
/// the unit disk about the section station, then take the lower axial
/// endpoint of that interval. This uses the decoded cutter poses directly.
fn width(poses: &[[f64; 3]], x: f64, y: f64, axis: [f64; 3]) -> f64 {
    let mut width = 0.;
    for i in -120..120 {
        let v = y + (i as f64 + 0.5) * 0.01;
        let surface = top(x, v, axis);
        if poses.windows(2).any(|pair| {
            let [ax, ay, az] = pair[0];
            let [bx, by, bz] = pair[1];
            let (dx, dy) = (bx - ax, by - ay);
            let d2 = dx * dx + dy * dy;
            if d2 == 0. {
                return (x - ax).hypot(v - ay) <= 1. && az.min(bz) < surface;
            }
            let u = ((x - ax) * dx + (v - ay) * dy) / d2;
            let gap = 1. - (x - ax - u * dx).powi(2) - (v - ay - u * dy).powi(2);
            if gap < 0. {
                return false;
            }
            let delta = (gap / d2).sqrt();
            let (lo, hi) = ((u - delta).max(0.), (u + delta).min(1.));
            lo <= hi && az + (bz - az) * if bz < az { hi } else { lo } < surface
        }) {
            width += 0.01;
        }
    }
    width
}

fn check_sections(poses: &[[f64; 3]], guide: &[[f64; 2]], axis: [f64; 3]) {
    // Independent analytic reference. At each transverse station the
    // sphere height decreases with |x|, so the lowest available tip is
    // at the farther chord end of the cutter disk, clipped to the guide.
    let y = guide[0][1];
    let sections: &[f64] = if guide.len() == 2 {
        &[-11.8, -10.5, -5., 0., 5., 10.5, 11.8]
    } else {
        &[-3., 0., 3.]
    };
    let mut widths = Vec::new();
    for &x in sections {
        let actual = width(poses, x, y, axis);
        let expected = (-100..100)
            .filter(|&i| {
                let dv = (i as f64 + 0.5) * 0.01;
                let far = (x.abs() + (1. - dv * dv).sqrt()).min(guide[1][0]);
                top(far, y, axis) - DEPTH < top(x, y + dv, axis)
            })
            .count() as f64
            * 0.01;
        assert!(
            (actual - expected).abs() <= 0.04,
            "x={x} y={y} width={actual} expected={expected}"
        );
        widths.push((actual * 100.).round() / 100.);
    }
    eprintln!("section x={sections:?} y={y} widths={widths:?}");
}

fn run(engine: &Engine, job: Job) -> String {
    let op = &job.operations[0];
    let guide = op.targets.as_ref().unwrap().trace_guide.clone();
    let indexed = op.orientation.is_some();
    let doc = Document::new(Part::from_step_for_job(DOME, &job).unwrap(), job);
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
    // With the complete assembly extent, sample subdivision bounds
    // travel of every tool point between samples by half the spacing.
    const SPACING: f64 = 0.01;
    let mut poses = Vec::new();
    let mut error = 0f64;
    let mut safe = f64::INFINITY;
    let mut axis = None;
    let replay = setup.replay();
    for m in &setup.motion().moves {
        let Some(t) = m.tool else { continue };
        let tool = &replay.tools[t];
        assert_eq!(tool.diameter, 2.);
        let profile = tool.revolved.profile();
        assert_eq!(profile.radius_at(0.), Some(1.));
        let shank = tool
            .revolved
            .slabs()
            .unwrap()
            .into_iter()
            .filter(|s| s.component == Component::Shank)
            .map(|s| s.z[0])
            .reduce(f64::min)
            .unwrap();
        let samples = m
            .samples_with_extent(
                &*replay.machine,
                SPACING,
                profile.z_range().1.hypot(profile.max_radius()),
            )
            .unwrap();
        for sample in samples {
            let [x, y, z] = sample.pose.tip;
            let [a, b, c] = sample.pose.axis;
            // Bound the entire noncutting profile by its largest radius
            // and its lowest axial station. The initial blank ends at Z0.
            assert!(c > 0.);
            safe = safe.min(z + shank * c - profile.max_radius() * a.hypot(b) - SPACING / 2.);
            if z <= 0. && x.abs() <= 15. && y.abs() <= 15. {
                assert!(a.abs() < 1e-7 && c > 0.9);
                let tip_z = y * b + z * c;
                let surface = top(x, y * c - z * b, sample.pose.axis);
                assert!(
                    surface - tip_z <= DEPTH + 0.02,
                    "entry or transfer below the mark at {:?}",
                    sample.pose.tip
                );
            }
            if m.semantic != Some(MoveSemantic::Cut) {
                continue;
            }
            assert!(a.abs() < 1e-7 && c > 0.9 && (indexed == (b.abs() > 0.01)));
            assert!(matches!(m.kind, MoveKind::Linear));
            let held = *axis.get_or_insert(sample.pose.axis);
            assert!(
                held.iter()
                    .zip(sample.pose.axis)
                    .all(|(u, v)| (u - v).abs() < 1e-8)
            );
            let (v, w) = (y * c - z * b, y * b + z * c);
            // Within radius 14 the sphere and the land are both
            // 1-Lipschitz. Their maximum is too, including the seam.
            assert!(x.hypot(v - 20. * b) + SPACING < 14.);
            let depth = top(x, v, held) - w;
            error = error.max((depth - DEPTH).abs());
            poses.push([x, v, w]);
        }
    }
    assert!(safe > 0.1, "shank margin {safe}");
    let axis = axis.unwrap();
    let start = poses.first().unwrap();
    let end = poses.last().unwrap();
    eprintln!(
        "guide={} axis={axis:?} max_depth_error={error:.5} shank_bound={safe:.4} start={start:?} end={end:?}",
        guide.len()
    );
    // Both surface and tip height can change by at most half the
    // spacing between samples. Bound the whole decoded centreline.
    assert!(error + SPACING < 0.02);
    check_sections(&poses, &guide, axis);
    for &[x, y, _] in &poses {
        assert!(
            guide.windows(2).any(|segment| {
                let [[a, b], [u, v]] = [segment[0], segment[1]];
                let dx = u - a;
                let dy = v - b;
                let t = (((x - a) * dx + (y - b) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                (x - a - t * dx).hypot(y - b - t * dy) < 0.001
            }),
            "off guide at {x},{y}"
        );
    }
    let distance = |p: &[f64; 3], q: &[f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
    assert!(distance(start, &guide[0]) < 0.001 && distance(end, guide.last().unwrap()) < 0.001);
    let mut cursor = 0;
    for target in &guide {
        let offset = poses[cursor..]
            .iter()
            .position(|p| distance(p, target) < 0.001)
            .unwrap();
        cursor += offset;
    }
    posted.files[0].text.clone()
}

#[test]
fn cuts_and_reloads_open_and_closed_guides_before_and_after_indexing() {
    let engine = Engine::new(EngineOptions::default());
    for guide in [LINE, EMBLEM] {
        for index in [None, Some(12.)] {
            let source = job(guide, index);
            let saved = serde_json::to_vec(&source).unwrap();
            let text = run(&engine, source);
            let restored = run(
                &Engine::new(EngineOptions::default()),
                serde_json::from_slice(&saved).unwrap(),
            );
            assert_eq!(text, restored);
        }
    }
}
