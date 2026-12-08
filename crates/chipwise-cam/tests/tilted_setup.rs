//! A setup tilted to the model (#199): what its toolpaths do against the
//! real blank, which is a box in the model frame and not the box round it
//! in the setup's frame.

use chipwise_cam::{
    Job, Operation, Planned, Planner, Setup, SetupAxes, SetupAxis, Stock, Workholding, analyse_step,
};
use chipwise_geom::{Aabb3, Point3, Vec3};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::Span;

#[path = "support/wavefront.rs"]
mod wavefront;

const BLOCK: &[u8] = include_bytes!("../../../cam/fixtures/coupons/blind-hole.step");

/// Cutting length of an operation, and how much of it has no stock within
/// `radius` of the tool's axis over its lowest `flute` millimetres.
fn air(
    planned: &Planned,
    id: &str,
    blank: &AnalyticStock,
    radius: f64,
    flute: f64,
) -> (f64, f64, f64) {
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} has no toolpath"));
    let (mut cut, mut empty, mut highest) = (0.0, 0.0, f64::NEG_INFINITY);
    for span in &path.spans {
        let Span::ConstantAxis { axis, moves } = span else {
            continue;
        };
        let axis = axis.get();
        let side = axis.any_orthonormal_vector();
        let other = axis.cross(side);
        for motion in moves {
            let length = motion.curve.length();
            let steps = (length / 0.25).ceil().max(1.0) as usize;
            let step = length / steps as f64;
            for i in 0..steps {
                let tip = motion.curve.point_at((i as f64 + 0.5) * step);
                highest = f64::max(highest, tip.dot(axis));
                if !motion.kind.is_cutting() {
                    continue;
                }
                cut += step;
                let touches = (0..=8).any(|k| {
                    let centre = tip + axis * (0.02 + flute * k as f64 / 8.0);
                    [Vec3::ZERO, side, -side, other, -other]
                        .into_iter()
                        .any(|offset| blank.occupied(centre + offset * radius).unwrap().inside)
                });
                if !touches {
                    empty += step;
                }
            }
        }
    }
    (cut, empty, highest)
}

/// The 40 x 30 x 12 plate in a blank 1 mm larger on every side, in one
/// setup tilted 30 degrees about X. Returns the job and sin and cos of 30.
fn tilted_job() -> (Job, f64, f64) {
    let (s, c) = chipwise_trig::sin_cos(30f64.to_radians());
    let setup = Setup {
        id: "tilted".into(),
        axes: SetupAxes {
            z: SetupAxis::along([0., -s, c]),
            x: SetupAxis::along([1., 0., 0.]),
        },
        ..Setup::default()
    };
    let job = Job {
        stock: Stock::grown([1.; 3], [1.; 3]),
        setups: vec![setup],
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    (job, s, c)
}

/// The setup's box round the part contains the part. Its closed form: the
/// 30 x 12 section turned 30 degrees stands 30 sin + 12 cos high, and its
/// top is below the blank's by the 1 mm of stock seen along the setup's Y
/// and Z. Two opposite corners of the model box are not its extremes.
#[test]
fn a_tilted_setup_knows_where_its_part_is() {
    let part = analyse_step(BLOCK).unwrap();
    let (job, s, c) = tilted_job();
    let outline = Planner::default()
        .outline(&part, job, wavefront::registry())
        .unwrap();
    let setup = &outline.plan["setups"][0];
    let z = |bounds: &serde_json::Value, side: &str| bounds[side][2].as_f64().unwrap();
    let (stock, part) = (&setup["stock"], &setup["part_bounds"]);
    assert!((z(stock, "max") - z(stock, "min") - (32. * s + 14. * c)).abs() < 1e-3);
    let height = z(part, "max") - z(part, "min");
    assert!((height - (30. * s + 12. * c)).abs() < 1e-9, "{part}");
    let below = z(stock, "max") - z(part, "max");
    assert!((below - (s + c)).abs() < 1e-3, "{part} in {stock}");
}

#[test]
#[ignore = "exploration for #199: prints what a tilted setup plans today"]
fn explore_a_tilted_setup() {
    let part = analyse_step(BLOCK).unwrap();
    let (job, s, c) = tilted_job();
    let bounds = job.stock.bounds(part.bbox).unwrap();
    let blank = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::from_array(bounds.min),
            max: Point3::from_array(bounds.max),
        }),
        0.01,
    )
    .unwrap();
    let outline = Planner::default()
        .outline(&part, job.clone(), wavefront::registry())
        .unwrap();
    eprintln!("setup stock {}", outline.plan["setups"][0]["stock"]);
    eprintln!("part bounds {}", outline.plan["setups"][0]["part_bounds"]);
    for op in &outline.job.operations {
        eprintln!(
            "suggested {} {} {:?} enabled {}",
            op.id, op.kind, op.name, op.enabled
        );
    }
    let mut job = outline.job.clone();
    for kind in ["facing", "roughing"] {
        if !job.operations.iter().any(|op| op.kind == kind) {
            job.operations.push(Operation {
                id: format!("added-{kind}"),
                setup: "tilted".into(),
                kind: kind.into(),
                enabled: true,
                ..Operation::default()
            });
        }
    }
    for op in &mut job.operations {
        op.enabled = true;
        if op.kind == "facing" {
            // The default face mill's shoulder is refused by the stock
            // commit in a tilted setup; an endmill has none.
            op.overrides.insert("tool".into(), serde_json::json!("em8"));
        }
    }
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, wavefront::registry())
        .unwrap();
    for outcome in &planned.operation_outcomes {
        eprintln!(
            "outcome {} {} {} {}",
            outcome["id"], outcome["kind"], outcome["status"], outcome["reason"]
        );
    }
    let top = (0..8)
        .map(|i| {
            let corner = Vec3::new(
                if i & 1 == 0 {
                    bounds.min[0]
                } else {
                    bounds.max[0]
                },
                if i & 2 == 0 {
                    bounds.min[1]
                } else {
                    bounds.max[1]
                },
                if i & 4 == 0 {
                    bounds.min[2]
                } else {
                    bounds.max[2]
                },
            );
            corner.dot(Vec3::new(0., -s, c))
        })
        .fold(f64::NEG_INFINITY, f64::max);
    eprintln!("blank top along the setup's Z, in model coordinates: {top:.3}");
    for program in &planned.programs {
        for path in &program.toolpaths {
            let (cut, empty, highest) = air(&planned, &path.op.0, &blank, 3.0, 6.0);
            eprintln!(
                "path {}: cut {cut:.1} mm, in air {empty:.1} mm ({:.0}%), highest tip {highest:.3}",
                path.op.0,
                100.0 * empty / cut.max(1e-9)
            );
        }
    }
}
