use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl,
    frame::setup_frame,
    job::{OperationTargets, Setup, Stock, Workholding},
};
use chipwise_cam::GeometryChain;
use chipwise_geom::Point3;
use chipwise_stockview::StockView;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::{Value, json};

fn loops(part: &Part) -> (GeometryChain, GeometryChain) {
    let model = part.inner();
    let top = model.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| face["kind"] == "plane" && face["direction"][2] == 1.0)
        .max_by(|a, b| {
            a["area"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["area"].as_f64().unwrap())
        })
        .unwrap()["id"]
        .as_u64()
        .unwrap() as usize;
    let chains = model.face_chains(top).unwrap();
    let pocket = chains
        .iter()
        .skip(1)
        .find(|chain| {
            let points = model.resolve_chain(chain).unwrap();
            points.iter().all(|p| p[0] > 0. && p[1] < 0.)
        })
        .expect("drafted pocket rim");
    eprintln!(
        "top face {top}; outer {:?}; draft rim {:?}",
        chains[0].edges, pocket.edges
    );
    (chains[0].clone(), pocket.clone())
}

fn print_stock(name: &str, stock: &dyn StockView, points: [[f64; 3]; 4]) -> [bool; 4] {
    let present = points.map(|p| stock.occupied(Point3::from(p)).unwrap().inside);
    eprintln!("{name}: {present:?}");
    present
}

#[test]
fn scoped_mold_uses_incoming_stock() {
    const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");
    let part = Part::from_step(MOLD).unwrap();
    let (outer, rim) = loops(&part);
    let scope = std::env::var("CW_SCOPE").unwrap_or_else(|_| "contours".into());
    let avoid = scope == "avoid" || scope == "avoid-outside-entry";
    assert!(avoid || scope == "contours");
    let drafted_faces = [0, 1, 2, 4, 5, 6, 7, 8, 13, 14, 15, 16, 18, 19, 20, 21, 22];
    let mut surrounding_settings = json!({"tool": "em6"});
    let mut pocket_settings = json!({"tool": "em6"});
    let surrounding_targets = if avoid {
        surrounding_settings["avoid"] = json!([{
            "name": "Drafted pocket",
            "faces": drafted_faces.map(|id| format!("face-{id}")),
            "clearance": 0.,
        }]);
        if scope == "avoid-outside-entry" {
            surrounding_settings["outside_only"] = json!(true);
        }
        OperationTargets::default()
    } else {
        OperationTargets {
            chains: vec![rim.clone()],
            stock_chains: vec![outer],
            ..Default::default()
        }
    };
    if let Ok(traversal) = std::env::var("CW_POCKET_TRAVERSAL") {
        surrounding_settings["traversal"] = json!("levelFirst");
        pocket_settings["traversal"] = json!(traversal);
    }
    let setup = Setup {
        suggest: false,
        ..Default::default()
    };
    let setup_id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let surrounding = job
        .add_operation(
            "roughing",
            &setup_id,
            surrounding_targets,
            None,
            surrounding_settings.as_object().unwrap().clone(),
        )
        .unwrap();
    let pocket = job
        .add_operation(
            "roughing",
            &setup_id,
            OperationTargets {
                chains: vec![rim],
                ..Default::default()
            },
            Some(&surrounding),
            pocket_settings.as_object().unwrap().clone(),
        )
        .unwrap();
    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let plan = engine.plan(&document, &control).unwrap();
    for finding in plan.planning_findings().chain(plan.retained_contacts()) {
        eprintln!("finding: {finding:?}");
    }
    for path in plan.toolpaths(&setup_id) {
        let mut bounds: Option<[[f64; 3]; 2]> = None;
        let mut cuts = 0;
        for span in &path.spans {
            let Span::ConstantAxis { moves, .. } = span else {
                continue;
            };
            for m in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
                cuts += 1;
                for p in [m.curve.start().to_array(), m.curve.end().to_array()] {
                    let bounds = bounds.get_or_insert([p, p]);
                    for i in 0..3 {
                        bounds[0][i] = bounds[0][i].min(p[i]);
                        bounds[1][i] = bounds[1][i].max(p[i]);
                    }
                }
            }
        }
        eprintln!(
            "{:?}: {cuts} cut segments at tip bounds {bounds:?}",
            path.op
        );
    }
    assert_eq!(plan.toolpaths(&setup_id).len(), 2);
    let points = [
        [30., -22., 30.],
        [25., 10., 33.],
        [56., 0., 30.],
        [-43., 0., 33.],
    ];
    eprintln!("drafted pocket, spherical recess, outer stock band, domed recess: {points:?}");
    let start = plan.stock_before(&surrounding).unwrap();
    let before_pocket = plan.stock_before(&pocket).unwrap();
    let final_stock = plan.final_stock().unwrap();
    assert_eq!(print_stock("blank", &*start, points), [true; 4]);
    let before = print_stock("before pocket", &*before_pocket, points);
    let after = print_stock("after pocket", &*final_stock, points);
    assert!(before[0]);
    assert!(!after[0]);
    assert_eq!(before[1..], after[1..]);
    if !avoid {
        assert_eq!(before[1..3], [false, true]);
    }

    let verified = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let [sim] = verified.setups() else {
        panic!("expected one setup")
    };
    assert!(sim.posted() && sim.stock_chain_complete());
    let frame = setup_frame(plan.planned(), Some(sim.setup())).unwrap();
    let swept = sim.stock();
    let stages = sim.motion();
    let start_pocket = stages
        .moves
        .iter()
        .find(|movement| movement.op == Some(1))
        .expect("start of the second posted operation")
        .t0;
    let replay_points = |time| points.map(|point| swept.contains(frame.work(point), time));
    let posted_points = replay_points(f64::INFINITY);
    assert_eq!(replay_points(start_pocket), before);
    eprintln!(
        "posted stage 1 ends at {start_pocket:.1} s, whole program {:.1} s",
        stages.total
    );
    eprintln!(
        "after posted replay: {posted_points:?}; stock summary: {:?}",
        swept.summary
    );
    // Midpoint integration on the box stock outside the part's XY bounds.
    // Half-millimetre cells tile this particular 2 mm margin and 37 mm height.
    let mut retained = 0;
    for x in -114..114 {
        for y in -84..84 {
            if (-110..110).contains(&x) && (-80..80).contains(&y) {
                continue;
            }
            for z in -2..72 {
                let point = [x, y, z].map(|i| (f64::from(i) + 0.5) * 0.5);
                retained += usize::from(swept.contains(frame.work(point), f64::INFINITY));
            }
        }
    }
    eprintln!(
        "outer band remaining on a 0.5 mm grid: {:.3} mm³",
        retained as f64 * 0.125
    );
    assert_eq!(posted_points, after);
    assert_eq!(swept.summary.collisions, 0);
    assert_eq!(swept.summary.gouge_max_mm, 0.);
    let posted = engine
        .evaluate_post(&document, &plan, &verified, &PostRequest::default())
        .unwrap();
    let release: Value = json!(posted.decisions);
    eprintln!("release: {release}");
    assert_eq!(posted.files.len(), 1);
}
