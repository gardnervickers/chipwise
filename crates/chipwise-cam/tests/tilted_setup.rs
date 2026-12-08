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

/// Cutting length of an operation, and how much of it is in air: no blank
/// anywhere in the tool's lowest `flute` millimetres, sampled over discs of
/// `radius`. Also the highest tip along the tool axis.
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
        // Rings of twelve points out to the rim, at five heights.
        let disc: Vec<Vec3> = (0..=4)
            .flat_map(|ring| {
                (0..12).map(move |spoke| {
                    let (sin, cos) = chipwise_trig::sin_cos(spoke as f64 * 30f64.to_radians());
                    (side * cos + other * sin) * (radius * ring as f64 / 4.0)
                })
            })
            .collect();
        for motion in moves {
            let length = motion.curve.length();
            let steps = (length / 0.5).ceil().max(1.0) as usize;
            let step = length / steps as f64;
            for i in 0..steps {
                let tip = motion.curve.point_at((i as f64 + 0.5) * step);
                highest = f64::max(highest, tip.dot(axis));
                if !motion.kind.is_cutting() {
                    continue;
                }
                cut += step;
                let touches = (0..5).any(|level| {
                    let centre = tip + axis * (0.02 + flute * level as f64 / 4.0);
                    disc.iter()
                        .any(|&offset| blank.occupied(centre + offset).unwrap().inside)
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

/// The highest a box reaches along a direction.
fn top_along(min: [f64; 3], max: [f64; 3], up: Vec3) -> f64 {
    (0..8)
        .map(|corner| {
            Vec3::from_array(std::array::from_fn(|axis| {
                if corner >> axis & 1 == 0 {
                    min[axis]
                } else {
                    max[axis]
                }
            }))
            .dot(up)
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

fn blank_of(job: &Job, part: &chipwise_cam::Part) -> (Aabb3, AnalyticStock) {
    let bounds = job.stock.bounds(part.bbox).unwrap();
    let bounds = Aabb3 {
        min: Point3::from_array(bounds.min),
        max: Point3::from_array(bounds.max),
    };
    let blank = AnalyticStock::new(StockBlank::Box(bounds), 0.01).unwrap();
    (bounds, blank)
}

/// The facing a tilted setup suggests plans with its default face mill, and
/// takes the stock that stands above the part along the setup's Z: here a
/// wedge along the blank's upper edge. Its passes are over that wedge, not
/// over the whole box round the blank.
///
/// Before the stock commit could prove a tilted shoulder clear of the
/// stock, this facing was refused for the face mill's shoulder.
#[test]
fn a_tilted_setup_faces_its_stock_with_the_default_tool() {
    let part = analyse_step(BLOCK).unwrap();
    let (job, s, c) = tilted_job();
    let (bounds, blank) = blank_of(&job, &part);
    let outline = Planner::default()
        .outline(&part, job, wavefront::registry())
        .unwrap();
    let mut job = outline.job.clone();
    let mut facing = None;
    for op in &mut job.operations {
        op.enabled = op.kind == "facing";
        if op.enabled {
            assert!(!op.overrides.contains_key("tool"), "the default tool");
            facing = Some(op.id.clone());
        }
    }
    let facing = facing.expect("a tilted setup suggests facing");
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, wavefront::registry())
        .unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == facing.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{}", outcome["reason"]);

    // Heights along the setup's Z, in model coordinates.
    let up = Vec3::new(0., -s, c);
    let part_top = top_along(part.bbox.min, part.bbox.max, up);
    let stock = planned.committed_stock().expect("the faced stock");
    let (mut above, mut below) = (0, 0);
    // Points inside the blank, off its faces.
    for i in 0..42 {
        for j in 0..32 {
            for k in 0..28 {
                let cell = Vec3::new(i as f64 + 0.5, j as f64 + 0.5, k as f64 * 0.5 + 0.25);
                let point = bounds.min + cell;
                if !blank.occupied(point).unwrap().inside {
                    continue;
                }
                let height = point.dot(up) - part_top;
                let inside = stock.occupied(point).unwrap().inside;
                if height > 0.3 {
                    above += 1;
                    assert!(
                        !inside,
                        "stock left {height:.2} mm above the part at {point:?}"
                    );
                } else if height < -0.3 {
                    below += 1;
                    assert!(
                        inside,
                        "stock missing {height:.2} mm below the part's top at {point:?}"
                    );
                }
            }
        }
    }
    assert!(
        above > 100 && below > 10_000,
        "{above} above, {below} below"
    );

    let (cut, empty, highest) = air(&planned, &facing, &blank, 12.5, 2.0);
    assert!(
        cut > 50.0 && empty < 0.25 * cut,
        "{empty:.1} of {cut:.1} mm in air"
    );
    // The tool never lifts more than a clearance height above the blank.
    let blank_top = top_along(bounds.min.to_array(), bounds.max.to_array(), up);
    assert!(highest - blank_top < 15.0, "{highest} over {blank_top}");
}

#[test]
#[ignore = "exploration for #199: prints what a tilted setup plans today"]
fn explore_a_tilted_setup() {
    let part = analyse_step(BLOCK).unwrap();
    let (job, s, c) = tilted_job();
    let (bounds, blank) = blank_of(&job, &part);
    let bounds = chipwise_cam::Bounds {
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
    };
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
    let top = top_along(bounds.min, bounds.max, Vec3::new(0., -s, c));
    eprintln!("blank top along the setup's Z, in model coordinates: {top:.3}");
    for program in &planned.programs {
        for path in &program.toolpaths {
            let (cut, empty, highest) = air(&planned, &path.op.0, &blank, 12.5, 2.0);
            eprintln!(
                "path {}: cut {cut:.1} mm, in air {empty:.1} mm ({:.0}%), highest tip {highest:.3}",
                path.op.0,
                100.0 * empty / cut.max(1e-9)
            );
        }
    }
}
