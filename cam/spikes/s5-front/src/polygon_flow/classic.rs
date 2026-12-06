//! Adapter for Classic Adaptive (`chipwise-adaptive-classic`, a translation of
//! FreeCAD's 2D adaptive clearing), selected with `CHIPWISE_CAM_FLOW_CORE=classic`.
//!
//! The level is posed as FreeCAD's outside clearing: the stock rings bound the
//! work; the protected region, the held stock and the stock out of the tool's
//! reach from the centre domain are the "part" to clear around; and the stock
//! already removed above or by earlier levels is passed as cleared.

use super::*;
use crate::tolerance::POSTED_TOLERANCE_MM;
use chipwise_adaptive_classic::{Adaptive2d, AdaptiveOutput, DPaths, MotionType, OperationType};

/// Held stock thinner than twice this (mm) is boundary noise (as guided.rs).
const HELD_SKIN: f64 = 0.05;
/// Classic's tolerance setting, as in the reference runs.
const TOLERANCE: f64 = 0.1;
/// Segments of the helix orbit drawn through Classic's start point.
const ORBIT_SEGMENTS: usize = 72;

pub(super) struct ClassicPlanner;

impl LevelPlanner for ClassicPlanner {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        let (plan, links) = plan(level, incoming)?;
        Ok(submit(plan, level, incoming, true)?.with_proposed_links(links))
    }
}

fn polylines(paths: &Paths64) -> DPaths {
    paths
        .iter()
        .map(|path| path.iter().map(|&p| mm(p)).map(|[x, y]| (x, y)).collect())
        .collect()
}

fn point((x, y): (f64, f64)) -> Point {
    [x, y]
}

/// Classic enters a region either along a lead-in from cleared space (or air),
/// in which case `ProcessPolyNode` sets the helix centre to the start point, or by
/// `FindEntryPoint`'s helix, which starts one helix radius below the centre.
fn helix_orbit(region: &AdaptiveOutput) -> Option<Vec<Point>> {
    let centre = point(region.helix_center_point);
    let start = point(region.start_point);
    if centre == start {
        return None;
    }
    let radius = distance(centre, start);
    let a0 = (start[1] - centre[1]).atan2(start[0] - centre[0]);
    let mut orbit = vec![start];
    orbit.extend((1..ORBIT_SEGMENTS).map(|k| {
        let a = a0 + k as f64 / ORBIT_SEGMENTS as f64 * TAU;
        [centre[0] + radius * a.cos(), centre[1] + radius * a.sin()]
    }));
    orbit.push(start);
    Some(orbit)
}

fn plan(
    level: &Level,
    incoming: &ClearedColumns,
) -> Result<(Plan, Vec<Option<Vec<Point>>>), String> {
    let started = std::time::Instant::now();
    let radius = level.tool_radius;
    let step = level
        .stepover
        .min(radius * (1.0 - level.max_engagement_rad.cos()));
    let section = &level.section;
    let domain = rings(&section.centre_domain_polylines);
    let protected = union_subjects_64(&rings(&section.protected_polylines), FillRule::NonZero);
    let mut live = initial_stock(section, &protected);
    let stock = rings(&section.stock_polylines);
    // Stock that is present but not this level's to cut (as guided.rs).
    let held = difference_64(
        &difference_64(&stock, &live, FillRule::NonZero),
        &protected,
        FillRule::NonZero,
    );
    let held = offset(
        &offset(&held, -HELD_SKIN, EndType::Polygon),
        HELD_SKIN,
        EndType::Polygon,
    );
    let open_domain = domain.clone();
    let domain = if held.is_empty() {
        domain
    } else {
        difference_64(
            &domain,
            &offset(&held, radius + WALL_MARGIN, EndType::Polygon),
            FillRule::NonZero,
        )
    };
    let carried_clearance: Paths64 = incoming
        .floor_sweeps(level.depth)
        .filter(|[a, b]| scaled(*a) != scaled(*b))
        .flat_map(|edge| sweep(&edge.map(scaled).to_vec(), radius - POSTED_TOLERANCE_MM))
        .collect();
    if !carried_clearance.is_empty() {
        live = difference_64(&live, &carried_clearance, FillRule::NonZero);
    }

    // Stock the tool cannot reach from the level's legal region (the same
    // restricted centre domain guided.rs plans in) is kept too, so Classic's
    // tool bounds become the closing of that domain. Skins are opened away as
    // for held stock.
    let unreachable = difference_64(
        &stock,
        &offset(&domain, radius, EndType::Polygon),
        FillRule::NonZero,
    );
    let unreachable = offset(
        &offset(&unreachable, -HELD_SKIN, EndType::Polygon),
        HELD_SKIN,
        EndType::Polygon,
    );
    let keep = union_64(
        &union_64(&protected, &held, FillRule::NonZero),
        &unreachable,
        FillRule::NonZero,
    );
    // Stock this level does not cut is not cleared: Classic enters from
    // cleared area, and kept stock, such as the stock around a picked
    // region, is no way in. The opening drops the slivers left between the
    // live and kept outlines, which Classic would otherwise try to engage
    // from instead of ramping in.
    let already_cleared = difference_64(
        &difference_64(&stock, &live, FillRule::NonZero),
        &keep,
        FillRule::NonZero,
    );
    let already_cleared = offset(
        &offset(&already_cleared, -HELD_SKIN, EndType::Polygon),
        HELD_SKIN,
        EndType::Polygon,
    );
    let mut classic = Adaptive2d::new();
    classic.op_type = OperationType::ClearingOutside;
    classic.tool_diameter = 2.0 * radius;
    classic.step_over_factor = step / (2.0 * radius);
    classic.tolerance = TOLERANCE;
    // The protected region already carries the allowance.
    classic.stock_to_leave = 0.0;
    classic.force_inside_out = false;
    classic.finishing_profile = false;
    let stock_in = polylines(&union_subjects_64(&stock, FillRule::NonZero));
    let keep_in = polylines(&keep);
    let cleared_in = polylines(&union_subjects_64(&already_cleared, FillRule::NonZero));
    if let Some(dir) = std::env::var_os("CHIPWISE_CAM_CLASSIC_DUMP") {
        dump_input(
            &classic,
            level,
            &stock_in,
            &keep_in,
            &cleared_in,
            dir.as_ref(),
        );
        // The level's centre domain, for comparison (not a Classic input).
        let centre = polylines(&union_subjects_64(&open_domain, FillRule::NonZero));
        let live_in = polylines(&union_subjects_64(&live, FillRule::NonZero));
        let mut text = String::new();
        for (tag, rings) in [("D", &centre), ("L", &live_in)] {
            for ring in rings.iter() {
                text += &format!("{tag} {}", ring.len());
                for (x, y) in ring {
                    text += &format!(" {x:?} {y:?}");
                }
                text.push('\n');
            }
        }
        let path = std::path::Path::new(&dir).join(format!("L{}.domain.txt", level.level));
        let _ = std::fs::write(path, text);
    }
    let regions = classic.execute(&stock_in, &keep_in, &cleared_in, &mut |_| false);

    let mut passes: Vec<Pass> = Vec::new();
    let mut links = Vec::new();
    let mut entries = Vec::new();
    let mut cleared = Paths64::new();
    let mut flagged = 0;
    let mut short = 0;
    let mut link_end_moved = 0;
    for region in &regions {
        if region.flags().iter().any(|&f| f) {
            flagged += 1;
            if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                eprintln!(
                    "classic-flags level={} flags={:?}",
                    level.level,
                    region.flags().map(u8::from)
                );
            }
        }
        let orbit = helix_orbit(region);
        let mut entry_pending = orbit.is_some();
        let mut pending: Option<Vec<Point>> = None;
        // The pass being built from touching cutting paths.
        let mut current: Option<Vec<Point>> = None;
        let mut current_link: Option<Vec<Point>> = None;
        let mut finish = |current: &mut Option<Vec<Point>>,
                          current_link: &mut Option<Vec<Point>>,
                          passes: &mut Vec<Pass>,
                          links: &mut Vec<Option<Vec<Point>>>,
                          cleared: &mut Paths64| {
            if let Some(mut points) = current.take() {
                points.dedup();
                let link = current_link.take();
                if points.len() < 2 {
                    short += 1;
                    return;
                }
                let path: Path64 = points.iter().copied().map(scaled).collect();
                cleared.extend(sweep(&path, radius));
                links.push(link);
                passes.push(Pass {
                    points,
                    wall: false,
                    cleanup: false,
                    approach_chords: 0,
                    departure_chords: 0,
                    air_exit: None,
                    pocket_shortcut: false,
                });
            }
        };
        for path in &region.adaptive_paths {
            let pts: Vec<Point> = path.1.iter().copied().map(point).collect();
            if pts.is_empty() {
                continue;
            }
            if path.0 == MotionType::Cutting as i32 {
                if let Some(points) = current.as_mut().filter(|c| c.last() == pts.first()) {
                    points.extend_from_slice(&pts[1..]);
                    continue;
                }
                finish(
                    &mut current,
                    &mut current_link,
                    &mut passes,
                    &mut links,
                    &mut cleared,
                );
                if entry_pending {
                    entry_pending = false;
                    let orbit = orbit.clone().expect("helix orbit");
                    let path: Path64 = orbit.iter().copied().map(scaled).collect();
                    cleared.extend(sweep(&path, radius));
                    cleared.push(path);
                    entries.push(HelixEntry {
                        before_pass: passes.len(),
                        orbit,
                    });
                }
                // A stay-down link proposal must end at the pass start; Classic's
                // smoothed link usually stops short of its lead-in, where the
                // FreeCAD post feeds straight on.
                current_link = pending.take().map(|mut route| {
                    if route.last() != pts.first() {
                        link_end_moved += 1;
                        route.push(pts[0]);
                    }
                    route
                });
                current = Some(pts);
            } else {
                finish(
                    &mut current,
                    &mut current_link,
                    &mut passes,
                    &mut links,
                    &mut cleared,
                );
                pending = (path.0 == MotionType::LinkClear as i32 && pts.len() >= 2)
                    .then(|| pts[1..].to_vec());
            }
        }
        finish(
            &mut current,
            &mut current_link,
            &mut passes,
            &mut links,
            &mut cleared,
        );
    }

    // Leftover accounting as guided.rs, so stock-left numbers compare.
    let mut gaps = pocket::unreachable(section, radius, &open_domain);
    let significant = radius * SAG * GRID.powi(2);
    let uncut = difference_64(&live, &cleared, FillRule::NonZero);
    let reach = offset(&domain, radius, EndType::Polygon);
    let declined = intersect_64(&uncut, &reach, FillRule::NonZero);
    let walled_in = difference_64(
        &intersect_64(
            &uncut,
            &offset(&open_domain, radius, EndType::Polygon),
            FillRule::NonZero,
        ),
        &reach,
        FillRule::NonZero,
    );
    for (reason, region) in [
        (AdaptiveGapReason::EngagementLimitedSlot, declined),
        (AdaptiveGapReason::BoundedPocketFront, walled_in),
    ] {
        gaps.extend(
            pocket::components(&region)
                .iter()
                .filter(|part| area_paths(part) > significant)
                .map(|part| Gap::new(reason, part)),
        );
    }
    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        eprintln!(
            "classic-core level={} depth={:.6} passes={} regions={} helices={} flagged={} short={} link_ends={} ms={:.3}",
            level.level,
            level.depth,
            passes.len(),
            regions.len(),
            entries.len(),
            flagged,
            short,
            link_end_moved,
            started.elapsed().as_secs_f64() * 1_000.0,
        );
    }
    if std::env::var_os("CHIPWISE_CAM_CLASSIC_DOMAIN").is_some() {
        domain_report(level, &passes, &open_domain, &domain);
    }
    Ok((
        Plan {
            passes,
            entries,
            gaps,
        },
        links,
    ))
}

/// How far Classic's cut points stray outside the centre domain (diagnostic).
fn domain_report(level: &Level, passes: &[Pass], open_domain: &Paths64, domain: &Paths64) {
    let inside = |p: Point64, region: &Paths64| {
        let mut count = 0;
        for ring in region {
            match point_in_polygon(p, ring) {
                PointInPolygonResult::IsOn => return true,
                PointInPolygonResult::IsInside => count += 1,
                PointInPolygonResult::IsOutside => {}
            }
        }
        count % 2 == 1
    };
    let gap = |p: Point, region: &Paths64| {
        region
            .iter()
            .flat_map(|ring| {
                (0..ring.len())
                    .map(move |i| near_segment(p, mm(ring[i]), mm(ring[(i + 1) % ring.len()])))
            })
            .fold(f64::INFINITY, f64::min)
    };
    // The section's rings fill by nonzero winding and may overlap.
    let open_domain = union_subjects_64(open_domain, FillRule::NonZero);
    let domain = union_subjects_64(domain, FillRule::NonZero);
    for (name, region) in [("centre", &open_domain), ("held_reduced", &domain)] {
        let mut total = 0;
        let mut outside = 0;
        let mut passes_out = 0;
        let mut worst: f64 = 0.0;
        for pass in passes {
            let mut any = false;
            for &p in &pass.points {
                total += 1;
                if !inside(scaled(p), region) {
                    outside += 1;
                    any = true;
                    worst = worst.max(gap(p, region));
                }
            }
            passes_out += usize::from(any);
        }
        eprintln!(
            "classic-domain level={} domain={} points={} outside={} passes_outside={}/{} max_out_mm={:.5}",
            level.level,
            name,
            total,
            outside,
            passes_out,
            passes.len(),
            worst
        );
    }
}

/// Writes the level's Classic input in adaptive-classic-drv's ring format;
/// replay it with `adaptive-classic-drv --force-inside-out 0`.
fn dump_input(
    classic: &Adaptive2d,
    level: &Level,
    stock: &DPaths,
    keep: &DPaths,
    cleared: &DPaths,
    dir: &std::path::Path,
) {
    use std::fmt::Write as _;
    let mut text = format!(
        "{:?} {:?} {:?} {:?} {} {}\n",
        classic.tool_diameter,
        classic.step_over_factor,
        classic.tolerance,
        classic.stock_to_leave,
        classic.op_type as i32,
        i32::from(classic.finishing_profile),
    );
    for (tag, rings) in [("S", stock), ("P", keep), ("C", cleared)] {
        for ring in rings {
            let _ = write!(text, "{tag} {}", ring.len());
            for (x, y) in ring {
                let _ = write!(text, " {x:?} {y:?}");
            }
            text.push('\n');
        }
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(format!("L{}.in.txt", level.level)), text);
}
