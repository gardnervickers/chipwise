//! A setup tilted to the model (#199): what its toolpaths do against the
//! real blank, which is a box in the model frame and not the box round it
//! in the setup's frame.

use chipwise_cam::spec::OpKind;
use chipwise_cam::{
    Job, Operation, Planned, Planner, Setup, SetupAxes, SetupAxis, Stock, Workholding, analyse_step,
};
use chipwise_geom::{Aabb3, Point3, Vec3};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{MoveKind, Span};

#[path = "support/roughing.rs"]
mod roughing;

const BLOCK: &[u8] = include_bytes!("../../../cam/fixtures/coupons/blind-hole.step");
const ANGLED: &[u8] = include_bytes!("../../../cam/fixtures/coupons/angled-hole.step");
const TILTED_PLATE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/tilted-plate.step");

/// Cutting length of an operation, and how much of it is in air: no stock
/// anywhere in the tool's lowest `flute` millimetres, sampled over discs of
/// `radius`. Also the highest tip along the tool axis.
fn air(
    planned: &Planned,
    id: &str,
    blank: &dyn StockView,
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
        fixture_program: true,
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
        .outline(&part, job, roughing::registry())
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

/// Plan only the facing a tilted setup suggests, with this tool or its
/// default, and check what it leaves: nothing of the blank more than 0.3 mm
/// above `part_top` along the setup's Z, and everything more than 0.3 mm
/// below it. Returns the plan, the facing's ID and the blank.
fn face(step: &[u8], tool: Option<&str>, part_top: f64) -> (Planned, String, Aabb3, AnalyticStock) {
    let part = analyse_step(step).unwrap();
    let (job, s, c) = tilted_job();
    let (bounds, blank) = blank_of(&job, &part);
    let outline = Planner::default()
        .outline(&part, job, roughing::registry())
        .unwrap();
    let mut job = outline.job.clone();
    let mut facing = None;
    for op in &mut job.operations {
        op.enabled = op.kind == OpKind::Facing;
        if op.enabled {
            assert!(!op.overrides.contains_key("tool"), "the default tool");
            if let Some(tool) = tool {
                op.overrides.insert("tool".into(), serde_json::json!(tool));
            }
            facing = Some(op.id.clone());
        }
    }
    let facing = facing.expect("a tilted setup suggests facing");
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, roughing::registry())
        .unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == facing.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{}", outcome["reason"]);

    // Heights along the setup's Z, in model coordinates.
    let up = Vec3::new(0., -s, c);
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
    (planned, facing, bounds, blank)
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
    let (_, s, c) = tilted_job();
    let up = Vec3::new(0., -s, c);
    let part_top = top_along(part.bbox.min, part.bbox.max, up);
    let (planned, facing, bounds, blank) = face(BLOCK, None, part_top);
    let (cut, empty, highest) = air(&planned, &facing, &blank, 12.5, 2.0);
    assert!(
        cut > 50.0 && empty < 0.25 * cut,
        "{empty:.1} of {cut:.1} mm in air"
    );
    // The tool never lifts more than a clearance height above the blank.
    let blank_top = top_along(bounds.min.to_array(), bounds.max.to_array(), up);
    assert!(highest - blank_top < 15.0, "{highest} over {blank_top}");
}

/// The plate of `angled-hole.step` has its upper edge cut off by a face
/// square to this setup, 4 mm below the corner of the plate's own box
/// along the setup's Z. The part's top in the setup is that face, not the
/// corner of the box that the part no longer fills: the setup says so, the
/// facing is aimed there, and with a tool that reaches it leaves the face
/// bare.
///
/// Taking the part's extent from the box round its model box left 4 mm of
/// stock on the face, and reported the facing as done.
#[test]
fn a_tilted_setup_takes_its_part_top_from_the_part_itself() {
    let part = analyse_step(ANGLED).unwrap();
    let (job, s, c) = tilted_job();
    let outline = Planner::default()
        .outline(&part, job, roughing::registry())
        .unwrap();
    let setup = &outline.plan["setups"][0];
    let z = |bounds: &serde_json::Value, side: &str| bounds[side][2].as_f64().unwrap();
    // The blank's top is 1 mm of stock, seen along Y and Z, above the
    // plate's corner, and the face is 4 mm below that corner.
    let below = z(&setup["stock"], "max") - z(&setup["part_bounds"], "max");
    assert!(
        (below - (s + c + 4.)).abs() < 1e-3,
        "{}",
        setup["part_bounds"]
    );
    let facing = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["kind"] == "facing")
        .expect("a facing target");
    let aimed = facing["floor_z"].as_f64().unwrap();
    assert!(
        (aimed - z(&setup["part_bounds"], "max")).abs() < 1e-3,
        "{facing}"
    );

    // The face's height along the setup's Z, in model coordinates. More
    // stock stands over it than the face mill cuts in one level, so an
    // endmill faces it: roughing would take it first, and does not plan on
    // a tilted axis yet (#202).
    let face_level = 15. * s + 12. * c - 4.;
    face(ANGLED, Some("em8"), face_level);
}

/// The outside profile of a plate modelled off the model axes, after its
/// top is faced, starts its cutting levels at the faced top: the stock that
/// is there. It used to start them at the top of the box round the blank,
/// 15 mm higher, with a full loop in the air on the way down (#203). Its
/// ramps still come down from above the blank's box.
#[test]
fn a_profile_starts_at_the_stock_that_is_there() {
    let part = analyse_step(TILTED_PLATE).unwrap();
    let (job, s, c) = tilted_job();
    let up = Vec3::new(0., -s, c);
    let outline = Planner::default()
        .outline(&part, job, roughing::registry())
        .unwrap();
    let mut job = outline.job.clone();
    let mut profile = None;
    for op in &mut job.operations {
        let is_outline = op.kind == OpKind::OutsideProfile && op.name == "Mill outside profile";
        op.enabled = op.kind == OpKind::Facing || is_outline;
        if op.kind == OpKind::Facing {
            // 14 mm stands over the plate, which roughing would take first
            // and cannot on a tilted axis yet (#202).
            op.overrides.insert("tool".into(), serde_json::json!("em8"));
        }
        if is_outline {
            op.overrides
                .insert("roughing_passes".into(), serde_json::json!(true));
            op.overrides
                .insert("multiple_depths".into(), serde_json::json!(true));
            profile = Some(op.id.clone());
        }
    }
    let profile = profile.expect("the plate's outside profile is suggested");
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, roughing::registry())
        .unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == profile.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{}", outcome["reason"]);

    // The plate lies between 0 and 10 mm along the setup's Z, in model
    // coordinates: it was turned about the middle of its underside.
    let plate_top = 10.0;
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == profile)
        .unwrap();
    let (mut above, mut below) = (0.0, 0.0);
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        let level_cuts = moves.iter().filter(|motion| motion.kind == MoveKind::Cut);
        for motion in level_cuts {
            let length = motion.curve.length();
            let steps = (length / 0.5).ceil().max(1.0) as usize;
            for i in 0..steps {
                let tip = motion
                    .curve
                    .point_at((i as f64 + 0.5) * length / steps as f64);
                if tip.dot(up) > plate_top + 0.5 {
                    above += length / steps as f64;
                } else {
                    below += length / steps as f64;
                }
            }
        }
    }
    // No level is cut above the plate.
    assert!(above < 1.0, "{above:.1} mm of cutting above the plate");
    assert!(
        below > 500.0,
        "{below:.1} mm of cutting at the plate's levels"
    );
    // No stock stands above the plate after facing, so the tool comes down
    // to it at rapid: no long slow plunge is fed from above the plate. One
    // used to be fed from the top of the box round the turned blank, 24 mm
    // at 208 mm/min. A ramp still starts above that box, and the short feed
    // onto its start, under a millimetre, is all that is left up there.
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for plunge in moves.iter().filter(|m| m.kind == MoveKind::Plunge) {
            let from = plunge.curve.start().dot(up);
            let length = plunge.curve.length();
            assert!(
                from < plate_top + 2.0 || length < 2.0,
                "a plunge of {length:.1} mm is fed from {from:.1} mm, above the plate"
            );
        }
    }
    // The plate's walls are cut: no stock is left beside it.
    let stock = planned.committed_stock().unwrap();
    let beside = |along: Vec3| {
        // 1 mm outside the wall, halfway up the plate. The plate is 40 by
        // 30 about the turned axes X and Y' = (0, cos, sin).
        along + up * 5.0
    };
    let across = Vec3::new(0., c, s);
    for wall in [
        Vec3::X * 20.6,
        Vec3::X * -20.6,
        across * 15.6,
        across * -15.6,
    ] {
        assert!(
            !stock.occupied(beside(wall).into()).unwrap().inside,
            "{wall:?}"
        );
    }
    assert!(
        stock
            .occupied((up * 5.0 + Vec3::X * 15.0).into())
            .unwrap()
            .inside
    );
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
        .outline(&part, job.clone(), roughing::registry())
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
        if !job.operations.iter().any(|op| op.kind.as_str() == kind) {
            job.operations.push(Operation {
                id: format!("added-{kind}"),
                setup: "tilted".into(),
                enabled: true,
                ..Operation::new(kind.parse().unwrap())
            });
        }
    }
    for op in &mut job.operations {
        op.enabled = true;
    }
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, roughing::registry())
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

/// The lowest and highest tip of an operation's toolpath along a direction.
fn tip_range(planned: &Planned, id: &str, up: Vec3) -> (f64, f64) {
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} has no toolpath"));
    let mut range = (f64::INFINITY, f64::NEG_INFINITY);
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for motion in moves {
            let length = motion.curve.length();
            for end in [0.0, length] {
                let height = motion.curve.point_at(end).dot(up);
                range = (range.0.min(height), range.1.max(height));
            }
        }
    }
    range
}

#[test]
#[ignore = "exploration for #199: prints what the angled-hole coupon plans in its tilted setup"]
fn explore_the_angled_hole_coupon() {
    explore(ANGLED);
}

#[test]
#[ignore = "exploration for #199: prints what the tilted plate plans in its tilted setup"]
fn explore_the_tilted_plate_coupon() {
    explore(TILTED_PLATE);
}

fn explore(step: &[u8]) {
    let part = analyse_step(step).unwrap();
    let (job, s, c) = tilted_job();
    let up = Vec3::new(0., -s, c);
    let (bounds, blank) = blank_of(&job, &part);
    let outline = Planner::default()
        .outline(&part, job, roughing::registry())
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
    for op in &mut job.operations {
        op.enabled = true;
        if op.kind == OpKind::Facing {
            // 5.4 mm of stock stands over the angled face, more than the
            // face mill's cutting height. Roughing would take it first, and
            // does not plan on a tilted axis yet (#202).
            op.overrides.insert("tool".into(), serde_json::json!("em8"));
        }
    }
    let mut planner = Planner::default();
    planner.set_stock_record(true);
    let planned = planner
        .plan_with_final_stock_with_registry(&part, job, roughing::registry())
        .unwrap();
    for outcome in &planned.operation_outcomes {
        eprintln!(
            "outcome {} {} {} {} tool {}",
            outcome["id"], outcome["kind"], outcome["status"], outcome["reason"], outcome["tool"]
        );
    }
    for target in planned.plan["setups"][0]["operations"].as_array().unwrap() {
        if target["centers"].is_array() {
            eprintln!(
                "target {} {}: centers {} top {} bottom_z {} bottom {}",
                target["id"],
                target["kind"],
                target["centers"],
                target["top_z"],
                target["bottom_z"],
                target["bottom"],
            );
        }
    }
    for program in &planned.programs {
        for path in &program.toolpaths {
            for span in &path.spans {
                if let Span::Cycle { holes, cycle, .. } = span {
                    for hole in holes {
                        eprintln!(
                            "cycle {} {:?}: top {:?} depth {:.3}, top along Z {:.3}",
                            path.op.0,
                            cycle.kind,
                            hole.top,
                            hole.depth,
                            hole.top.dot(up)
                        );
                    }
                }
            }
        }
    }
    let low = -top_along(bounds.min.to_array(), bounds.max.to_array(), -up);
    let top = top_along(bounds.min.to_array(), bounds.max.to_array(), up);
    eprintln!("blank along the setup's Z, in model coordinates: {low:.3} to {top:.3}");
    for program in &planned.programs {
        for path in &program.toolpaths {
            // A generous tool: 11.2 mm across, so that a 10 mm cutter
            // touching a wall counts as touching, and 12 mm of flute. Air
            // is judged against the stock the operation was planned on.
            let before = &program.stock_before[&path.op.0];
            let (cut, empty, _) = air(&planned, &path.op.0, before.as_ref(), 5.6, 12.0);
            let (_, in_blank, _) = air(&planned, &path.op.0, &blank, 5.6, 12.0);
            let (lowest, highest) = tip_range(&planned, &path.op.0, up);
            eprintln!(
                "path {}: cut {cut:.1} mm, {empty:.1} mm clear of the stock before it ({in_blank:.1} mm clear of the blank), tip from {lowest:.3} to {highest:.3}",
                path.op.0
            );
            // Fed length by pass and kind of move, with how much of it is
            // clear of the stock, and the tip heights it runs between.
            let mut passes = std::collections::BTreeMap::<
                (Option<u32>, String),
                (f64, f64, f64, f64, f64),
            >::new();
            for span in &path.spans {
                let Span::ConstantAxis { axis, moves } = span else {
                    continue;
                };
                let side = axis.get().any_orthonormal_vector();
                let other = axis.get().cross(side);
                for motion in moves.iter().filter(|motion| motion.kind.is_cutting()) {
                    let length = motion.curve.length();
                    let steps = (length / 0.5).ceil().max(1.0) as usize;
                    let feed = match motion.feed {
                        chipwise_toolpath::Feed::PerMinute(rate) => rate,
                        _ => 0.0,
                    };
                    let entry = passes
                        .entry((motion.tag.pass, format!("{:?}", motion.kind)))
                        .or_insert((0.0, 0.0, f64::INFINITY, f64::NEG_INFINITY, feed));
                    for i in 0..steps {
                        let tip = motion
                            .curve
                            .point_at((i as f64 + 0.5) * length / steps as f64);
                        entry.0 += length / steps as f64;
                        entry.2 = entry.2.min(tip.dot(up));
                        entry.3 = entry.3.max(tip.dot(up));
                        let touches = (0..5).any(|level| {
                            let centre = tip + axis.get() * (0.02 + 3.0 * level as f64);
                            before.occupied(centre).unwrap().inside
                                || (0..12).any(|spoke| {
                                    let (sin, cos) =
                                        chipwise_trig::sin_cos(spoke as f64 * 30f64.to_radians());
                                    let offset = (side * cos + other * sin) * 5.6;
                                    before.occupied(centre + offset).unwrap().inside
                                })
                        });
                        if !touches {
                            entry.1 += length / steps as f64;
                        }
                    }
                }
            }
            for ((pass, kind), (fed, clear, low, high, feed)) in passes {
                eprintln!(
                    "  pass {pass:?} {kind}: {fed:.1} mm, {clear:.1} mm clear, tip {low:.2} to {high:.2}, feed {feed:.0}"
                );
            }
        }
    }
}

/// The 30° face of `angled-hole.step`, 8 mm across with a hole in it, is a
/// face to machine, not a modeled chamfer. The Bracket's 1 mm chamfers
/// stay chamfers.
#[test]
fn a_wide_bevel_is_a_face_and_small_ones_stay_chamfers() {
    let chamfers = |step: &[u8]| {
        analyse_step(step).unwrap().analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|feature| feature["family"] == "chamfers")
            .count()
    };
    assert_eq!(chamfers(ANGLED), 0);
    assert_eq!(
        chamfers(include_bytes!("../../../cam/samples/bracket.step")),
        6
    );
}
