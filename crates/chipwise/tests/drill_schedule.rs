//! Interpret the actual program on the holes coupon. Dimensions are from
//! cam/fixtures/coupons/make_coupons.py, not from the planned moves.
use chipwise::{Document, Engine, EngineOptions, Job, Part};
use chipwise_cam::{OperationTargets, Stock, authoring::CommandId};
use chipwise_sim::motion::Feed;
use serde_json::{Value, json};

const STEP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/holes.step");

fn request(method: &str, blind: bool, settings: Value) -> Document {
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"pm728vt",
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[0.,0.,0.]}}],
        "workholding":"none"
    }))
    .unwrap();
    job.step.filename = "holes.step".into();
    job.stock = Stock::grown([0.; 3], [0., 0., if blind { 0. } else { 1. }]);
    let part = Part::from_step_for_job(STEP, &job).unwrap();
    let mut targets = OperationTargets::default();
    let diameter = if blind { 4.2 } else { 5. };
    for feature in part.inner().analysis["features"].as_array().unwrap() {
        if feature["family"] == "holes"
            && feature["record"]["diameter"] == diameter
            && !feature["record"]["cbore"].is_object()
        {
            targets
                .features
                .push(feature["id"].as_str().unwrap().into());
        }
    }
    assert_eq!(targets.features.len(), if blind { 1 } else { 2 });
    let mut options = settings.as_object().unwrap().clone();
    options.insert(
        "tool".into(),
        json!(if blind { "drill4.2" } else { "drill5" }),
    );
    options.insert("feed_mm_min".into(), json!(180.));
    options.insert("spindle_rpm".into(), json!(2500.));
    job.add_operation("drill", "top", targets, None, options.clone())
        .unwrap();
    job.operations[0].command = Some(CommandId::MachineHoles);
    job.operations[0].method = Some(method.into());
    let saved = Document::new(part, job.clone()).save();
    let doc = Document::load(Part::from_step_for_job(STEP, &job).unwrap(), &saved).unwrap();
    for (key, value) in options {
        assert_eq!(doc.job().operations[0].overrides[&key], value);
    }
    doc
}
#[test]
fn scheduled_drilling() {
    for (method, blind) in [("drill", true), ("peck", false)] {
        let doc = request(
            method,
            blind,
            json!({"cycle":"G73","peck_mm":3.0,"peck_reduction_mm":0.75,"minimum_peck_mm":1.5,"full_retract_every":2,"breakthrough_band_mm":1.75,"breakthrough_feed_mm_min":75.}),
        );
        let engine = Engine::new(EngineOptions::default());
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        assert_eq!(
            plan.toolpaths("top").len(),
            1,
            "{:?}",
            plan.planned().operation_outcomes[0]
        );
        let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
        let post = engine
            .evaluate_post(&doc, &plan, &verified, &Default::default())
            .unwrap();
        assert!(post.decisions[0].eligible, "{:?}", post.decisions);
        let setup = &verified.setups()[0];
        assert!(setup.posted() && setup.stock_chain_complete());
        assert!(setup.stock().collisions.is_empty());
        let motion = setup.motion();
        assert!((motion.total - setup.stock().end_time()).abs() < 1e-9);
        let nc = &post.files[0].text;
        assert!(!nc.contains("G73") && !nc.contains("G83"));
        eprintln!("{method} took {:.6} s\n{nc}", motion.total);
        // End heights from cumulative increments 3, 5.25, 6.75, 8.25, ...
        // The blind tip stops at its flat floor. The 118° through drill
        // clears the full diameter one mm below the stock.
        let bottom = -1.0 - 2.5 / chipwise_trig::tan(59_f64.to_radians());
        let (r, legs): (f64, &[(f64, f64)]) = if blind {
            (
                10.5,
                &[
                    (7.5, 180.),
                    (7.754, 0.),
                    (5.25, 180.),
                    (10.5, 0.),
                    (5.504, 0.),
                    (3.75, 180.),
                    (4.004, 0.),
                    (3.75, 180.),
                    (2.25, 75.),
                    (10.5, 0.),
                    (2.504, 0.),
                    (2., 75.),
                    (12., 0.),
                ],
            )
        } else {
            (
                11.5,
                &[
                    (8.5, 180.),
                    (8.754, 0.),
                    (6.25, 180.),
                    (11.5, 0.),
                    (6.504, 0.),
                    (4.75, 180.),
                    (5.004, 0.),
                    (3.25, 180.),
                    (11.5, 0.),
                    (3.504, 0.),
                    (1.75, 180.),
                    (2.004, 0.),
                    (0.25, 180.),
                    (11.5, 0.),
                    (0.504, 0.),
                    (bottom + 1.75, 180.),
                    (-1.25, 75.),
                    (-0.996, 0.),
                    (bottom, 75.),
                    (11.5, 0.),
                ],
            )
        };
        let mut sites = Vec::new();
        for (i, m) in motion.moves.iter().enumerate() {
            assert!(m.t1 > m.t0 && (i == 0 || (motion.moves[i - 1].t1 - m.t0).abs() < 1e-8));
            if m.feed.is_none() || (m.from[2] - r).abs() > 1e-6 {
                continue;
            }
            let (x, y) = (m.from[0], m.from[1]);
            sites.push((x, y));
            let mut z = r;
            for (step, &(to, feed)) in legs.iter().enumerate() {
                let leg = &motion.moves[i + step];
                assert_eq!(&leg.to[..2], &[x, y]);
                assert!(
                    (leg.from[2] - z).abs() < 0.0001 && (leg.to[2] - to).abs() < 0.0001,
                    "{step} {leg:?} expected {z} -> {to}"
                );
                assert_eq!(leg.feed, (feed > 0.).then_some(Feed::PerMin(feed)));
                if feed > 0. {
                    let ideal = (leg.from[2] - leg.to[2]) * 60. / feed;
                    assert!((leg.t1 - leg.t0 - ideal).abs() < 0.01);
                }
                z = to;
            }
            let last = &motion.moves[i + legs.len() - 2];
            let probe = [x, y, if blind { 2.15 } else { 0.3 }];
            assert!(setup.stock().contains(probe, m.t0));
            assert!(!setup.stock().contains(probe, last.t1));
            if blind {
                assert!(setup.stock().contains([x, y, 1.7], motion.total));
            }
        }
        if blind {
            assert_eq!(sites, [(0., 0.)]);
        } else {
            assert_eq!(sites, [(-13., -8.), (-13., 8.)]);
        }
        assert_eq!(
            motion.moves.iter().filter(|m| m.feed.is_some()).count(),
            sites.len() * legs.iter().filter(|(_, feed)| *feed > 0.).count()
        );
    }
}

fn engine() -> Engine {
    Engine::new(EngineOptions::default())
}

fn posted(engine: &Engine, doc: &Document) -> (String, f64) {
    let plan = engine.plan(doc, &Default::default()).unwrap();
    assert_eq!(
        plan.toolpaths("top").len(),
        1,
        "{:?}",
        plan.planned().operation_outcomes[0]
    );
    let verified = engine.verify(doc, &plan, &Default::default()).unwrap();
    let setup = &verified.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete() && setup.stock().collisions.is_empty());
    let post = engine
        .post(doc, &plan, &verified, &Default::default())
        .unwrap();
    (post.files[0].text.clone(), setup.motion().total)
}

#[test]
fn zero_schedule_preserves_fixed_cycles_and_warm_undo() {
    for (method, blind, cycle) in [("drill", true, "G73"), ("peck", false, "G83")] {
        let mut doc = request(method, blind, json!({"cycle":cycle,"peck_mm":2.5}));
        let session = engine();
        let fixed = posted(&session, &doc);
        assert!(fixed.0.contains(cycle), "{}", fixed.0);
        doc.edit(|job| {
            let options = &mut job.operations[0].overrides;
            options.insert("peck_reduction_mm".into(), json!(0.));
            options.insert("full_retract_every".into(), json!(0));
        });
        assert_eq!(posted(&session, &doc), fixed);
        let unchanged = doc.job().clone();
        for every in [3, 1] {
            doc.edit(|job| {
                job.operations[0]
                    .overrides
                    .insert("full_retract_every".into(), json!(every));
            });
            let edited = posted(&session, &doc);
            assert!(!edited.0.contains(cycle));
            assert_eq!(edited, posted(&engine(), &doc));
        }
        doc.edit(|job| *job = unchanged);
        assert_eq!(posted(&session, &doc), fixed);
    }
}

#[test]
fn refuse_incompatible_or_incomplete_schedules() {
    let session = engine();
    let mut doc = request("drill", true, json!({"cycle":"G83","peck_mm":3.}));
    let base = doc.job().operations[0].overrides.clone();
    for (patch, want) in [
        (json!({"minimum_peck_mm":0.}), "minimum"),
        (json!({"minimum_peck_mm":1.,"minimumPeck":2.}), "conflict"),
        (json!({"peck_mm":0.00001,"full_retract_every":2}), "100000"),
        (json!({"fullRetractEvery":2,"dwell_s":2.}), "dwell"),
        (json!({"minimum_peck_mm":3.5}), "minimum"),
        (json!({"peck_reduction_mm":1.}), "minimum"),
        (json!({"full_retract_every":1.5}), "whole"),
        (json!({"cycle":"G81","full_retract_every":2}), "g73"),
        (json!({"breakthrough_feed_mm_min":30.}), "both"),
        (json!({"breakthrough_band_mm":1.}), "both"),
        // The feed plane is 8.5 mm above the bottom. Only 8 mm is below the mouth.
        (
            json!({"breakthrough_band_mm":8.25,"breakthrough_feed_mm_min":30.}),
            "mouth",
        ),
        (
            json!({"cycle":"G82","dwell_s":1.,"breakthrough_band_mm":2.,"breakthrough_feed_mm_min":30.}),
            "dwell",
        ),
    ] {
        doc.edit(|job| {
            let options = &mut job.operations[0].overrides;
            options.clone_from(&base);
            options.extend(patch.as_object().unwrap().clone());
        });
        let plan = session.plan(&doc, &Default::default()).unwrap();
        let result = &plan.planned().operation_outcomes[0];
        assert!(plan.toolpaths("top").is_empty(), "{patch} {result:?}");
        assert!(
            format!("{result:?}").to_lowercase().contains(want),
            "{patch} {result:?}"
        );
    }
}

#[test]
fn feed_only_g81_and_partial_exit_warning() {
    let mut doc = request(
        "drill",
        false,
        json!({"cycle":"G81","depth_z_mm":1.,"breakthrough_band_mm":1.25,"breakthrough_feed_mm_min":39.}),
    );
    let session = engine();
    let plan = session.plan(&doc, &Default::default()).unwrap();
    assert_eq!(
        plan.toolpaths("top").len(),
        1,
        "{:?}",
        plan.planned().operation_outcomes[0]
    );
    let warnings = plan.warnings();
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.message.contains("Restricted exit"))
            .count(),
        2,
        "{warnings:?}"
    );
    let verified = session.verify(&doc, &plan, &Default::default()).unwrap();
    let setup = &verified.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    let feeds: Vec<_> = setup
        .motion()
        .moves
        .iter()
        .filter_map(|m| m.feed.map(|f| (m.to[2], f)))
        .collect();
    assert_eq!(
        feeds,
        [(2.25, Feed::PerMin(180.)), (1., Feed::PerMin(39.))].repeat(2)
    );
    doc.edit(|job| {
        job.operations[0]
            .overrides
            .retain(|key, _| !key.starts_with("breakthrough_"))
    });
    let original = session.plan(&doc, &Default::default()).unwrap();
    assert_eq!(warnings, original.warnings());
}

#[test]
fn fixture_refuses_a_scheduled_stroke_before_expansion() {
    let mut doc = request(
        "peck",
        false,
        json!({"cycle":"G83","peck_mm":3.,"full_retract_every":3}),
    );
    let session = engine();
    for gap in [0., 5., 0.] {
        doc.edit(|job| {
            job.workholding = Some(chipwise_cam::Workholding::Plate);
            job.fixtures = serde_json::from_value(json!({"items":[{
                "id":"plate","kind":"box","seat":"stockBottom",
                "center":[0.,0.],"size":[150.,150.],"zMin":-25.,"zMax":-10.,
                "stockBottomGap":gap
            }]}))
            .unwrap();
        });
        let plan = session.plan(&doc, &Default::default()).unwrap();
        let result = &plan.planned().operation_outcomes[0];
        if gap == 0. {
            assert!(plan.toolpaths("top").is_empty(), "{result:?}");
            assert_eq!(
                result["diagnostic"]["code"], "breakthrough_fixture",
                "{result:?}"
            );
        } else {
            assert_eq!(plan.toolpaths("top").len(), 1, "{result:?}");
        }
    }
}
