//! A 4 mm flat mill on two shelves open to -Y, with a 1 mm stock cap.
//! The exact cross section is independent of the planner's stock grid.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{OperationTargets, Origin, OriginZ, Setup, Stock, StockAccuracy, Workholding},
};
use serde_json::json;

struct ResultPath {
    rows: Vec<(f64, f64)>,
    seconds: f64,
    remaining: f64,
    orders: serde_json::Value,
}

fn rough(order: &str, stepdown: f64, engagement: Option<f64>) -> ResultPath {
    rough_width(order, stepdown, engagement, 1.)
}

fn rough_width(order: &str, stepdown: f64, engagement: Option<f64>, width: f64) -> ResultPath {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/open-steps.step"
    ))
    .unwrap();
    let setup = Setup {
        id: "top".into(),
        three_axis: true,
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut job = Job {
        machine: "xyz".into(),
        setups: vec![setup],
        stock: Stock::grown([0.; 3], [0., 0., 1.]),
        stock_accuracy: StockAccuracy::Custom(0.25),
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    let target = OperationTargets {
        face_references: [2, 4]
            .into_iter()
            .map(|id| part.face_reference(id).unwrap())
            .collect(),
        ..Default::default()
    };
    let mut settings = json!({
        "tool":"em4", "stepover_mm":width, "stepdown_mm":stepdown, "traversal":order,
        "bottom_allowance_mm":0.2, "radial_allowance_mm":0.2
    });
    if let Some(pct) = engagement {
        settings["max_engagement_pct"] = json!(pct);
    }
    job.add_operation(
        "roughing",
        "top",
        target,
        None,
        settings.as_object().unwrap().clone(),
    )
    .unwrap();
    let engine = Engine::new(EngineOptions::default());
    let doc = Document::new(part, job);
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let [sim] = verification.setups() else {
        panic!("one setup")
    };
    assert!(sim.posted() && sim.stock_chain_complete());
    let stock = sim.stock();
    assert_eq!(stock.summary.collisions, 0);
    assert_eq!(stock.summary.gouge_max_mm, 0.);
    for x in [-29., 0., 29.] {
        for (y, floor) in [(-17., 6.45), (-8.75, 6.45), (-7., 9.9), (3.25, 9.9)] {
            assert!(stock.contains([x, y, floor - 0.15], f64::INFINITY));
            assert!(!stock.contains([x, y, floor + 0.15], f64::INFINITY));
        }
    }
    let rows: Vec<_> = sim
        .motion()
        .moves
        .iter()
        .filter(|m| !m.is_non_cutting() && (m.to[0] - m.from[0]).abs() >= 60.)
        .map(|m| {
            assert_eq!(m.from[1], m.to[1]);
            assert_eq!(m.from[2], m.to[2]);
            assert!(m.from[0] >= 30. && m.to[0] <= -30.);
            (m.to[1], m.to[2])
        })
        .collect();
    assert!(!rows.is_empty());
    // Every row sweeps [y-2, y+2] across the whole blank. Each resulting
    // interval is constant in Z. Check the depth change *as cut*, including
    // the descent across a shelf and the first retained return stroke.
    let mut edges = vec![-18., -8.2, 3.8];
    for &(y, _) in &rows {
        edges.extend([y - 2., y + 2.]);
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    for pair in edges.windows(2) {
        let at = pair[0].midpoint(pair[1]);
        if at < -18. {
            continue;
        }
        let mut surface = 15.;
        for &(y, z) in &rows {
            if (y - at).abs() < 2. {
                assert!(
                    surface - z <= stepdown + 0.0001,
                    "at {at}, {surface} to {z}"
                );
                surface = surface.min(z);
            }
        }
        let floor = if at < -8.2 {
            6.45
        } else if at < 3.8 {
            9.9
        } else {
            15.
        };
        assert!(surface >= floor - 0.0001, "wall or floor cut at {at}");
        if (at + 8.2).abs() > 0.1 && (at - 3.8).abs() > 0.1 {
            assert!((surface - floor).abs() < 0.0001, "stock left at {at}");
        }
    }
    let limit = engagement.map_or(width, |pct| (0.04 * pct).min(width));
    for p in rows.windows(2) {
        if p[0].1 == p[1].1 {
            assert!((p[1].0 - p[0].0).abs() <= limit + 0.0001);
        }
    }
    ResultPath {
        rows,
        seconds: sim.motion().total,
        remaining: stock.summary.remaining_mm3,
        orders: plan.job().operations[0].readouts["roughingOrder"].clone(),
    }
}

#[test]
fn adjoining_shelves_share_depth_and_retain_the_last_partial_bite() {
    // 5.1 + 3.45 mm takes four steps independently or three through the
    // outer band. At the shelf there is still a small fresh bite between
    // the last deep stroke and the remaining wide strokes.
    let standard = rough("levelFirst", 3., None);
    assert!(standard.orders.is_null());
    assert!(standard.rows.windows(2).all(|p| p[1].1 <= p[0].1));
    for order in ["depthFirst", "compare"] {
        let fast = rough(order, 3., None);
        assert_eq!(fast.orders, json!({"depthFirst":1,"levelFirst":0}));
        assert!(fast.rows.len() < standard.rows.len());
        assert!(fast.seconds < standard.seconds);
        assert!((fast.remaining - standard.remaining).abs() < 1e-6);
        let rise = fast
            .rows
            .windows(2)
            .find(|p| p[1].1 > p[0].1)
            .expect("shelf return");
        assert!((rise[1].1 - 9.9).abs() < 0.0001);
        assert!(rise[1].0 > rise[0].0 && rise[1].0 - rise[0].0 <= 1.0001);
    }
}

#[test]
fn the_return_fits_the_remaining_band_when_a_clear_row_can_be_proved() {
    // 12 mm of stock remains between the two walls. At 1.125 mm, eleven
    // passes suffice. Dividing the original stock uniformly then deleting
    // air rows would leave a skim at the start of a twelfth pass.
    let width = 1.125;
    let normal = rough_width("levelFirst", 3., None, width);
    let deep = rough_width("depthFirst", 3., None, width);
    let first = deep.rows.windows(2).position(|w| w[1].1 > w[0].1).unwrap() + 1;
    let previous_wall = deep.rows[first - 1].0;
    let rows: Vec<_> = deep.rows[first..]
        .iter()
        .take_while(|p| p.1 == deep.rows[first].1)
        .map(|p| p.0)
        .collect();
    let span = rows.last().unwrap() - previous_wall;
    assert_eq!(rows.len(), (span / width).ceil() as usize);
    let bite = rows[0] - previous_wall;
    assert!(bite > 0. && bite <= width);
    assert!((deep.remaining - normal.remaining).abs() < 1e-6);
}

#[test]
fn an_independent_cap_still_limits_rows_and_a_fitted_schedule_stays_in_order() {
    // ceil(5.1/4) + ceil(3.45/4) == ceil(8.55/4). No extra layer to save.
    let normal = rough("levelFirst", 4., None);
    let ordered = rough("depthFirst", 4., None);
    assert_eq!(ordered.orders, json!({"depthFirst":0,"levelFirst":0}));
    assert_eq!(ordered.rows, normal.rows);
    let capped = rough("depthFirst", 4., Some(15.));
    assert!(capped.rows.len() > ordered.rows.len());
    assert!((capped.remaining - ordered.remaining).abs() < 1e-6);
}
