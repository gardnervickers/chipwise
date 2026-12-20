//! A 4 mm flat mill on two shelves open to -Y, with a 1 mm stock cap.
//! The exact cross section is independent of the planner's stock grid.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{OperationTargets, Origin, OriginZ, Setup, Stock, StockAccuracy, Workholding},
};
use serde_json::json;

/// Y extent at X=0 of a round cutter moving along one chord.
/// The extrema lie on an end disk or one of the two tangent edges.
fn crossing(x: f64, y: f64, u: f64, v: f64, radius: f64) -> (f64, f64) {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for (a, b) in [(x, y), (u, v)] {
        if a.abs() <= radius {
            let half = (radius * radius - a * a).sqrt();
            low = low.min(b - half);
            high = high.max(b + half);
        }
    }
    let (dx, dy) = (u - x, v - y);
    if dx != 0. {
        for side in [-radius, radius] {
            let scale = side / dx.hypot(dy);
            let t = (dy * scale - x) / dx;
            if (0. ..=1.).contains(&t) {
                let at = y + t * dy + dx * scale;
                low = low.min(at);
                high = high.max(at);
            }
        }
    }
    assert!(low <= high);
    (low, high)
}

const WALL_BAND: f64 = 0.1;

struct ResultPath {
    walls: Vec<f64>,
    remaining: f64,
    rows: Vec<(f64, f64)>,
    seconds: f64,
    orders: serde_json::Value,
}

impl ResultPath {
    fn check_against(&self, reference: &Self) {
        // With curved passes the scallops can move along the wall.
        // Bound the change on every Y ray. Also compare the total
        // volume with the same band over both 60 mm wide risers.
        assert_eq!(self.walls.len(), reference.walls.len());
        for (new, old) in self.walls.iter().zip(&reference.walls) {
            assert!((new - old).abs() <= WALL_BAND, "wall {old} to {new}");
        }
        let area = 60. * (15. - 6.45);
        assert!((self.remaining - reference.remaining).abs() <= WALL_BAND * area);
    }
}

fn rough(order: &str, stepdown: f64, engagement: Option<f64>) -> ResultPath {
    rough_width(order, stepdown, engagement, 1.)
}

fn rough_width(order: &str, stepdown: f64, engagement: Option<f64>, width: f64) -> ResultPath {
    rough_tool(order, stepdown, engagement, width, "em4", 2.)
}

fn rough_tool(
    order: &str,
    stepdown: f64,
    engagement: Option<f64>,
    width: f64,
    tool: &str,
    radius: f64,
) -> ResultPath {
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
        "tool":tool, "stepover_mm":width, "stepdown_mm":stepdown, "traversal":order,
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
    // Each Y dexel above a floor must run from the uncut wall
    // to the far edge. Look for islands or lost allowance anywhere
    // across the plate, including at the ends of a curved pass.
    let grid = stock.sampling_grid();
    let mut walls = Vec::new();
    for iz in 0..grid.dims[2] {
        let z = grid.min[2] + (iz as f64 + 0.5) * grid.pitch[2];
        if !(6.45..15.).contains(&z) {
            continue;
        }
        let expected = if z < 9.9 { -8.2 } else { 3.8 };
        for ix in 0..grid.dims[0] {
            let x = grid.min[0] + (ix as f64 + 0.5) * grid.pitch[0];
            if x.abs() >= 30. {
                continue;
            }
            let mut intervals = stock.dexel_intervals(1, [iz, ix]).unwrap();
            let [wall, far] = intervals.next().unwrap();
            assert!(intervals.next().is_none(), "extra stock at {x}, {z}");
            walls.push(wall);
            assert!(
                wall <= expected + 0.0001,
                "wall {wall} expected {expected} at {x}, {z}"
            );
            assert!((far - 18.).abs() < 0.0001, "far edge {far} at {x}, {z}");
        }
    }
    assert!(!walls.is_empty());
    // Slice the posted cutter sweeps at X=0. The path can turn on and
    // off a shelf, and a single pass can cross the section in many chords.
    let mut slices = Vec::<(f64, f64, f64)>::new();
    let mut continuing = false;
    for m in &sim.motion().moves {
        let [x, y, z, ..] = m.from;
        let [u, v, w, ..] = m.to;
        if m.is_non_cutting() || x.min(u) > radius || x.max(u) < -radius {
            continuing = false;
            continue;
        }
        assert_eq!(z, w);
        if (x > 0.) != (u > 0.) {
            assert!(u < x, "wrong direction across the shoulder");
        }
        let (low, high) = crossing(x, y, u, v, radius);
        if continuing {
            let prev = slices.last_mut().unwrap();
            assert_eq!(prev.2, z);
            assert!(low <= prev.1 && high >= prev.0);
            prev.0 = prev.0.min(low);
            prev.1 = prev.1.max(high);
        } else {
            slices.push((low, high, z));
        }
        continuing = u.abs() <= radius;
    }
    assert!(!slices.is_empty());
    // Between consecutive cutter edges the surface is constant. Check
    // every depth change, including the descent and the first return.
    let mut edges = vec![-18., -8.2, 3.8];
    for &(low, high, _) in &slices {
        edges.extend([low, high]);
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    for pair in edges.windows(2) {
        let at = pair[0].midpoint(pair[1]);
        if at < -18. {
            continue;
        }
        let mut surface = 15.;
        for &(low, high, z) in &slices {
            if low < at && at < high {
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
        if (at + 8.2).abs() > WALL_BAND && (at - 3.8).abs() > WALL_BAND {
            assert!((surface - floor).abs() < 0.0001, "stock left at {at}");
        }
    }
    let rows: Vec<_> = slices.iter().map(|&(_, high, z)| (high, z)).collect();
    // The difference between two swept edges includes the sampling
    // error of both contacts. The kernel samples with 128 cells per radius.
    let width_error = 2. * (radius / 128.);
    let limit = engagement.map_or(width, |pct| (2. * radius * pct / 100.).min(width));
    for p in rows.windows(2) {
        if p[0].1 == p[1].1 {
            assert!(
                (p[1].0 - p[0].0).abs() <= limit + width_error,
                "{p:?} {limit}"
            );
        }
    }
    ResultPath {
        walls,
        remaining: stock.summary.remaining_mm3,
        rows,
        seconds: sim.motion().total,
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
        fast.check_against(&standard);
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
    deep.check_against(&normal);
    assert!(deep.rows.len() < normal.rows.len());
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
    capped.check_against(&ordered);
}

#[test]
fn a_wider_cutter_keeps_the_axial_limit_on_the_return() {
    // The 6 mm tool and its 0.95 mm stepover leave a different upper
    // swept rim. The resumed floor must obey the same 3 mm axial limit
    // at every interval, including the near-wall cut.
    let ordinary = rough_tool("levelFirst", 3., None, 0.95, "em6", 3.);
    let deep = rough_tool("depthFirst", 3., None, 0.95, "em6", 3.);
    deep.check_against(&ordinary);
    if deep.orders["levelFirst"] == 1 {
        assert_eq!(deep.rows, ordinary.rows);
    }
}
