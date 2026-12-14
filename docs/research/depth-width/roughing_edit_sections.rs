//! Copy into crates/chipwise/examples as width_scan.rs and run from the workspace root.
//! See edit-sections.md for the edit sequence, modes and paired comparison.
//! The preview timer waits for the changed roughing path even with FACE set.
//! Fingerprinting, comparisons and optional independent reimports run outside the timers.
use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, PlanControl, PostRequest, SimControl,
    job::{Setup, Stock, Workholding},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert!(
        matches!(args.len(), 3 | 4),
        "expected STEP stem, edit labels and optional saved or fresh"
    );
    if args.len() == 4 {
        assert!(matches!(args[3].as_str(), "saved" | "fresh"));
    }
    let name = &args[1];
    let raw = std::fs::read(format!("cam/{name}.step")).unwrap();
    let part = Part::from_step(&raw).unwrap();
    let setup = Setup {
        id: "top".into(),
        ..Default::default()
    };
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let after_face = std::env::var_os("FACE").is_some();
    let face = after_face.then(|| {
        job.add_operation(
            "facing",
            "top",
            Default::default(),
            None,
            json!({"tool":"em8"}).as_object().unwrap().clone(),
        )
        .unwrap();
        job.operations[0].id = "0c6f8a52-5d0e-4b2a-9a51-3f1b7d2e5802".into();
        job.operations[0].id.clone()
    });
    job.add_operation(
        "roughing",
        "top",
        Default::default(),
        face.as_deref(),
        Default::default(),
    )
    .unwrap();
    const TARGET: &str = "0c6f8a52-5d0e-4b2a-9a51-3f1b7d2e5803";
    job.operations.last_mut().unwrap().id = TARGET.into();
    let mut doc = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let mut old = None;
    println!("name,edit,preview,plan,verify,post,rss,digest");
    for label in args[2].split(',') {
        let (width, depth, mode) = match label {
            "step" => (0.65, 6., "levelFirst"),
            "depth" => (0.65, 4., "levelFirst"),
            "traverse" => (0.65, 4., "depthFirst"),
            "compare" => (0.65, 4., "compare"),
            "initial" | "undo" => (1.2, 6., "levelFirst"),
            _ => panic!(),
        };
        doc.edit(|job| {
            job.operations.last_mut().unwrap().overrides =
                json!({"tool":"em6","stepover_mm":width,"stepdown_mm":depth,"traversal":mode})
                    .as_object()
                    .unwrap()
                    .clone()
        });
        let mut control = PlanControl::default();
        control.record_stock = true;
        control.keep_final_stock = true;
        let seen = Arc::new(OnceLock::new());
        let first = seen.clone();
        let start = Instant::now();
        control.preview = Some(Arc::new(move |e| {
            if e.operation == TARGET && e.path.is_some() {
                first.get_or_init(|| start.elapsed());
            }
        }));
        let plan = engine.plan(&doc, &control).unwrap();
        let planned = start.elapsed();
        let preview = seen.get().expect("missing preview").as_secs_f64() * 1000.;
        let mut verify = 0.;
        let mut post = 0.;
        let mut digest = String::new();
        if args.len() > 3 {
            let checked = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
            let verified = start.elapsed();
            let posted = engine
                .evaluate_post(&doc, &plan, &checked, &PostRequest::default())
                .unwrap();
            verify = (verified - planned).as_secs_f64() * 1000.;
            post = (start.elapsed() - verified).as_secs_f64() * 1000.;
            let record =
                |p: &chipwise::Plan, v: &chipwise::Verification, output: &chipwise::Posted| {
                    let snapshot = p.planned().committed_stock().unwrap();
                    let sim = &v.setups()[0];
                    let motion = sim.motion();
                    let clock = motion
                        .moves
                        .iter()
                        .map(|m| (m.from, m.to, m.op, m.source, m.t0.to_bits(), m.t1.to_bits()))
                        .collect::<Vec<_>>();
                    let incoming = &p.planned().programs[0].stock_before[TARGET];
                    let data = json!([
                        incoming.material_fingerprint().unwrap(),
                        incoming.cutting_fingerprint().unwrap(),
                        incoming.last_commit(),
                        p.toolpaths("top"),
                        snapshot.material_fingerprint().unwrap(),
                        snapshot.cutting_fingerprint().unwrap(),
                        snapshot.last_commit(),
                        clock,
                        motion.total.to_bits(),
                        sim.stock().summary,
                        v.findings().map(|f| f.id()).collect::<Vec<_>>(),
                        output.decisions,
                        output
                            .files
                            .iter()
                            .map(|f| (&f.setup, &f.name, &f.text))
                            .collect::<Vec<_>>()
                    ]);
                    format!("{:x}", Sha256::digest(serde_json::to_vec(&data).unwrap()))
                };
            digest = record(&plan, &checked, &posted);
            if args[3] == "fresh" {
                let fresh = Engine::new(EngineOptions::default());
                let reimport = Document::new(Part::from_step(&raw).unwrap(), doc.job().clone());
                let p = fresh.plan(&reimport, &control).unwrap();
                let v = fresh.verify(&reimport, &p, &SimControl::default()).unwrap();
                let o = fresh
                    .evaluate_post(&reimport, &p, &v, &PostRequest::default())
                    .unwrap();
                assert_eq!(record(&p, &v, &o), digest);
                assert!(posted == o);
            }
            if let Some((p, v)) = old {
                assert!(matches!(
                    engine.verify(&doc, &p, &SimControl::default()),
                    Err(Error::Stale)
                ));
                assert!(matches!(
                    engine.evaluate_post(&doc, &plan, &v, &PostRequest::default()),
                    Err(Error::Stale)
                ));
            }
            assert_eq!(posted.files.len(), 1);
            old = Some((plan, checked));
        }
        let rss = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let peak = rss
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("");
        println!(
            "{name},{label},{preview:.2},{:.2},{verify:.2},{post:.2},{peak},{digest}",
            planned.as_secs_f64() * 1000.
        );
    }
}
