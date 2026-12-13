//! A registered ball finish replaces one parallel finish on one imported face.
//! Every other operation, part or target keeps the built-in planner or refuses.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, Plan, PlanControl,
    freeform::FaceId,
    strategy::{self, OpKind, boundary::BallFinish, geom::Unit3, toolpath::Toolpath},
};
use serde_json::{Value, json};
use std::sync::Arc;

/// z = 0.09 (x - y) over a 10 mm square, face 0, on a 3 mm base.
const BANK: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bank.step");
const KIND: OpKind = OpKind::ParallelFinish;
const OTHER: &str = "34a5c521-5b8e-42d0-bfaf-05c421dce610";
const FINISH: &str = "47c64c77-c46b-4f1d-94c1-b5fe700bb133";

fn operation(id: &str, stepover: f64, leave: f64) -> Value {
    json!({"id":id,"setup":"top","kind":KIND.as_str(),"enabled":true,"targets":{"faces":[0]},
      "overrides":{"tool":"bm6","stepover_mm":stepover,"pass_angle_deg":0.,"feed_mm_min":235.,
        "plunge_mm_min":20.,"ramp_mm_min":20.,"spindle_rpm":4000.,"stock_to_leave_mm":leave,
        "spline_stay_down":true}})
}

fn document(part: &Part, orientation: Option<Value>) -> Document {
    let mut finish = operation(FINISH, 0.22, 0.002);
    let machine = if orientation.is_some() {
        "xyzbc-head-head"
    } else {
        "pm728vt"
    };
    if let Some(o) = orientation {
        finish["orientation"] = o;
    }
    let mut job: Job = serde_json::from_value(json!({
        "machine":machine,"material":"aluminum","workholding":"none",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.02},
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[operation(OTHER, 0.45, 0.1), finish]
    }))
    .unwrap();
    job.finish_tolerance_mm = 0.025;
    Document::new(part.clone(), job)
}

type Field = Option<Arc<dyn Fn([f64; 2]) -> Unit3 + Send + Sync>>;

fn plan(doc: &Document, part: Part, face: FaceId, operation: &str, tip_axis: Field) -> Plan {
    let mut registry = strategy::defaults();
    registry.register(
        KIND,
        BallFinish {
            part,
            face,
            operation: operation.to_owned(),
            paths: vec![vec![[-2., 0.], [2., 0.]]],
            z_range: [-2., 2.],
            step: 0.25,
            max_samples: 100,
            tip_axis,
        },
    );
    let mut options = EngineOptions::default();
    options.strategies = Some(Arc::new(registry));
    Engine::new(options)
        .plan(doc, &PlanControl::default())
        .unwrap()
}

fn of<'a>(plan: &'a Plan, op: &str) -> Vec<&'a Toolpath> {
    plan.toolpaths("top")
        .iter()
        .filter(|t| t.op.0 == op)
        .collect()
}

fn refused(plan: &Plan, reason: &str) {
    assert!(of(plan, FINISH).is_empty());
    assert!(
        plan.planned()
            .operation_outcomes
            .iter()
            .any(|o| o["id"] == FINISH
                && o["status"] == "refused"
                && o["reason"].as_str().is_some_and(|s| s.contains(reason))),
        "{:?}",
        plan.planned().operation_outcomes
    );
}

#[test]
fn registered_finish_is_scoped_to_the_import_face_and_operation() {
    let part = Part::from_step(BANK).unwrap();
    let doc = document(&part, None);
    let ordinary = Engine::new(EngineOptions::default())
        .plan(&doc, &PlanControl::default())
        .unwrap();
    for op in [OTHER, FINISH] {
        assert!(!of(&ordinary, op).is_empty(), "{op}");
    }

    // A registration naming an unrelated operation leaves both built in.
    let unrelated = plan(&doc, part.clone(), FaceId(0), "absent", None);
    assert_eq!(ordinary.toolpaths("top"), unrelated.toolpaths("top"));

    // The named operation changes. The other keeps the built-in planner.
    let applied = plan(&doc, part.clone(), FaceId(0), FINISH, None);
    assert_eq!(of(&ordinary, OTHER), of(&applied, OTHER));
    assert!(
        !of(&applied, FINISH).is_empty(),
        "{:?}",
        applied.planned().operation_outcomes
    );
    assert_ne!(of(&ordinary, FINISH), of(&applied, FINISH));

    // Identical bytes are a different import. Another face is another target.
    let reimport = Part::from_step(BANK).unwrap();
    assert_eq!(part.sha256(), reimport.sha256());
    for rejected in [
        plan(&doc, part.clone(), FaceId(1), FINISH, None),
        plan(&doc, reimport, FaceId(0), FINISH, None),
    ] {
        refused(&rejected, "original part and one matching spline face");
        assert_eq!(of(&ordinary, OTHER), of(&rejected, OTHER));
    }

    // A tip field requests simultaneous motion, which an explicit index excludes.
    let indexed = document(&part, Some(json!({"kind":"rotary","b":4., "c":0.})));
    let fixed = plan(&indexed, part.clone(), FaceId(0), FINISH, None);
    assert!(
        !of(&fixed, FINISH).is_empty(),
        "{:?}",
        fixed.planned().operation_outcomes
    );
    assert_eq!(fixed.rotary_index("top", OTHER).unwrap()[4], 0.);
    assert_eq!(fixed.rotary_index("top", FINISH).unwrap()[4], 4.);
    let field: Field = Some(Arc::new(|_| Unit3::Z));
    refused(
        &plan(&indexed, part, FaceId(0), FINISH, field),
        "fixed rotary orientation",
    );
}

mod selection {
    use super::*;
    use chipwise::{
        Verification,
        finishing::{Assessment, PreparedFinish},
        strategy::{
            boundary::{self, Permissions},
            geom::{Point2, Region2, Vec3},
        },
    };

    type Paths = Vec<Vec<[f64; 2]>>;
    const ALLOW: Permissions = Permissions {
        reverse_passes: true,
        recut_rims: true,
    };

    struct Replay {
        engine: Engine,
        plan: Plan,
        verification: Verification,
        evidence: PreparedFinish,
    }

    // A test of sampled normal residual on the known bank. Check the complete
    // tool sweep at the design and only finishing motion at the upper limit.
    // This is not a bound between sites, or between replay samples on arcs.
    fn bank_passes(verified: &Verification) -> bool {
        let setup = &verified.setups()[0];
        let replay = setup.replay();
        let mut chords = Vec::new();
        for m in &setup.motion().moves {
            let Some(tool) = m.tool else { continue };
            let finish = m.op.is_some_and(|i| replay.ops[i] == FINISH);
            assert!((replay.tools[tool].diameter - 6.).abs() < 1e-9);
            let samples = m
                .samples_with_chord_tolerance(&*replay.machine, 0.25, 1e-5)
                .unwrap();
            for w in samples.windows(2) {
                let [a, b] = [&w[0], &w[1]].map(|q| {
                    assert_eq!(q.pose.axis, [0., 0., 1.]);
                    let center = Vec3::from_array(q.pose.tip) + 3. * Vec3::Z;
                    // All witnesses are below the ball equator.
                    assert!(center.z > 0.09 * (2.2 + 1.1) + 0.005);
                    center
                });
                chords.push((a, b, finish));
            }
        }
        let normal = Vec3::new(-0.09, 0.09, 1.).normalize();
        for i in -20..=20 {
            for j in -10..=10 {
                let (x, y) = (i as f64 * 0.11, j as f64 * 0.11);
                let point = Vec3::new(x, y, 0.09 * (x - y));
                let mut reached = false;
                for &(a, b, finish) in &chords {
                    let d = b - a;
                    let distance = |q: Vec3| {
                        let t = if d.length_squared() == 0. {
                            0.
                        } else {
                            ((q - a).dot(d) / d.length_squared()).clamp(0., 1.)
                        };
                        q.distance(a + t * d)
                    };
                    if distance(point) < 3. {
                        return false;
                    }
                    if finish && distance(point + 0.005 * normal) <= 3. {
                        reached = true
                    }
                }
                if !reached {
                    return false;
                }
            }
        }
        true
    }

    fn build(doc: &Document, paths: Paths, measure: bool) -> Replay {
        let mut registry = strategy::defaults();
        registry.register(
            KIND,
            BallFinish {
                part: doc.part().clone(),
                face: FaceId(0),
                operation: FINISH.to_owned(),
                paths,
                z_range: [-2., 2.],
                step: 0.25,
                max_samples: 10_000,
                tip_axis: None,
            },
        );
        let mut options = EngineOptions::default();
        options.strategies = Some(Arc::new(registry));
        let engine = Engine::new(options);
        let mut control = PlanControl::default();
        control.record_stock = true;
        let plan = engine.plan(doc, &control).unwrap();
        let verification = engine.verify(doc, &plan, &Default::default()).unwrap();
        let assessment = if !measure {
            Assessment::Unmeasured
        } else if bank_passes(&verification) {
            Assessment::Passed
        } else {
            Assessment::Failed
        };
        let evidence =
            PreparedFinish::capture(doc, &plan, &verification, FINISH, assessment).unwrap();
        Replay {
            engine,
            plan,
            verification,
            evidence,
        }
    }

    #[test]
    fn compact_turns_reach_the_bank_on_posted_replay() {
        let part = Part::from_step(BANK).unwrap();
        let mut doc = document(&part, None);
        doc.edit(|j| j.post_options.path_mode = chipwise_post::PathMode::Exact);
        let area = Region2::rectangle(Point2::new(-2.2, -1.1), Point2::new(2.2, 1.1)).unwrap();
        let paths = boundary::zigzag_compact(&area, 0.22, 0., 0.01, 100).unwrap();
        let rims = [vec![
            [-2.2, -1.1],
            [2.2, -1.1],
            [2.2, 1.1],
            [-2.2, 1.1],
            [-2.2, -1.1],
        ]];
        let compact = build(&doc, boundary::join_rims(paths, &rims).unwrap(), false);
        assert!(bank_passes(&compact.verification));
    }

    #[test]
    fn compare_and_release_a_fresh_measured_walk() {
        let part = Part::from_step(BANK).unwrap();
        let mut doc = document(&part, None);
        doc.edit(|j| j.post_options.path_mode = chipwise_post::PathMode::Exact);
        let area = Region2::rectangle(Point2::new(-2.2, -1.1), Point2::new(2.2, 1.1)).unwrap();
        let rows = boundary::zigzag(&area, 0.22, 0., false, 100).unwrap();
        let rims = [vec![
            [-2.2, -1.1],
            [2.2, -1.1],
            [2.2, 1.1],
            [-2.2, 1.1],
            [-2.2, -1.1],
        ]];
        let original = build(
            &doc,
            boundary::join_rims(rows.clone(), &rims).unwrap(),
            true,
        );
        let paths = boundary::connect(&rows, &rims, ALLOW).unwrap();
        let price = build(&doc, paths.clone(), false).evidence;
        let other =
            boundary::connect_from(&rows, &rims, ALLOW, |[x, y]| Some(0.09 * (x - y))).unwrap();
        let other_price = build(&doc, other.clone(), false).evidence;
        let ranked = original
            .evidence
            .rank([(paths, price), (other, other_price)], ALLOW);
        let (paths, proposal) = ranked
            .into_iter()
            .next()
            .expect("qualified baseline and faster proposal");
        let fresh = build(&doc, paths, true);
        assert!(proposal.confirms(&fresh.evidence));
        assert!(fresh.evidence.seconds() < original.evidence.seconds());
        let output = fresh
            .engine
            .post(&doc, &fresh.plan, &fresh.verification, &Default::default())
            .unwrap();
        assert!(output.held.is_empty());
        assert_eq!(output.files.len(), 1);
        assert!(fresh.evidence.matches_output(&output.files[0].text));
        assert!(!original.evidence.matches_output(&output.files[0].text));
    }
}
