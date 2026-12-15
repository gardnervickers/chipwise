//! Adapter for the guided-front kernel in `chipwise-adaptive`.

use super::*;

/// Held stock thinner than twice this (mm) is boundary noise.
const HELD_SKIN: f64 = 0.05;

/// Plans one level. Its section already holds only the stock that still
/// stands.
pub(super) fn plan(
    level: &Level,
    cell: Option<f64>,
    in_air: Option<&dyn Fn(Point, Point) -> bool>,
) -> Result<LevelPlan, String> {
    let started = std::time::Instant::now();
    let radius = level.tool_radius;
    let step = level
        .stepover
        .min(radius * (1.0 - level.max_engagement_rad.cos()));
    let section = &level.section;
    let domain = rings(&section.centre_domain_polylines);
    let protected = union_subjects_64(&rings(&section.protected_polylines), FillRule::NonZero);
    let live = initial_stock(section, &protected);
    // Stock that is present but not this level's to cut, as on a floor
    // level limited to one shelf. Tool centres keep clear of it. The small
    // opening drops the skins that boundary arithmetic leaves.
    let held = difference_64(
        &difference_64(&rings(&section.stock_polylines), &live, FillRule::NonZero),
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
    // Clipper output is properly nested, so its rings fill the same set
    // under the kernel's even-odd rule.
    let mut input = chipwise_adaptive::Input {
        radius,
        width_of_cut: step,
        domain: polylines(&union_subjects_64(&domain, FillRule::NonZero)),
        material: polylines(&union_subjects_64(&live, FillRule::NonZero)),
        cell,
        min_clearing_width: Some(min_clearing_width(radius)),
        // Room the kernel keeps between a proposed link and the stock.
        link_clearance: Some(chipwise_cam::spec::adaptive::link_clearance(radius)),
        trochoid_width: level
            .trochoid
            .then(|| chipwise_cam::spec::adaptive::trochoid_width(radius)),
    };
    // A refined taper-wall cleanup works from its own resolution.
    let straight = if cell.is_none() {
        strip::peel(&mut input, &live, &domain, in_air)
    } else {
        Vec::new()
    };
    // Diagnostic: the kernel's input, in the form `adaptive-drv` reads.
    if let Some(dir) = std::env::var_os("CHIPWISE_CAM_LEVEL_DUMP") {
        let mut text = format!("{} {}\n", input.radius, input.width_of_cut);
        for (tag, rings) in [("D", &input.domain), ("M", &input.material)] {
            for ring in rings {
                text += &format!("{tag} {}", ring.len());
                for point in ring {
                    text += &format!(" {} {}", point[0], point[1]);
                }
                text += "\n";
            }
        }
        let name = format!("kernel.{}.{:.3}.txt", level.level, level.depth);
        let _ = std::fs::write(std::path::Path::new(&dir).join(name), text);
    }
    let wall_domain = cell.map(|_| input.domain.clone());
    let out = planned(input);
    let mut passes = Vec::new();
    let mut links = Vec::new();
    let mut pending = None;
    let mut entries = Vec::new();
    let mut cleared = Paths64::new();
    for motion in strip::schedule(&straight, &out.motions) {
        match motion.kind {
            chipwise_adaptive::Kind::Cut => {
                let path: Path64 = motion.points.iter().copied().map(scaled).collect();
                cleared.extend(sweep(&path, radius));
                links.push(pending.take());
                passes.push(crate::section::LevelPass {
                    points: motion.points.clone(),
                    plain: motion.plain.clone(),
                });
            }
            chipwise_adaptive::Kind::Helix => {
                let orbit: Path64 = motion.points.iter().copied().map(scaled).collect();
                cleared.extend(sweep(&orbit, radius));
                cleared.push(orbit);
                pending = None;
                entries.push(HelixEntry {
                    before_pass: passes.len(),
                    orbit: motion.points.clone(),
                });
            }
            // Offered to the judge, which checks it; the driver falls back
            // to its own travel.
            chipwise_adaptive::Kind::Link => pending = Some(motion.points[1..].to_vec()),
            chipwise_adaptive::Kind::Lift => pending = None,
        }
    }
    let mut gaps = pocket::unreachable(section, radius, &open_domain);
    let significant = radius * SAG * GRID.powi(2);
    let uncut = difference_64(&live, &cleared, FillRule::NonZero);
    let reach = offset(&domain, radius, EndType::Polygon);
    // Within reach but left: the kernel declined it. Out of reach only
    // because held stock stands in the way: a later level must open it.
    let declined = intersect_64(&uncut, &reach, FillRule::NonZero);
    // The kernel does not enter centre regions or necks narrower than its
    // minimum clearing width. What only they reach is left by design.
    let half_width = 0.5 * min_clearing_width(radius);
    let opened = intersect_64(
        &offset(
            &offset(&domain, -half_width, EndType::Polygon),
            half_width,
            EndType::Polygon,
        ),
        &domain,
        FillRule::NonZero,
    );
    let narrow = difference_64(
        &declined,
        &offset(&opened, radius, EndType::Polygon),
        FillRule::NonZero,
    );
    let declined = difference_64(&declined, &narrow, FillRule::NonZero);
    let walled_in = difference_64(
        &intersect_64(
            &uncut,
            // Without held stock the open domain is the domain.
            &if held.is_empty() {
                reach.clone()
            } else {
                offset(&open_domain, radius, EndType::Polygon)
            },
            FillRule::NonZero,
        ),
        &reach,
        FillRule::NonZero,
    );
    for (reason, region) in [
        (AdaptiveGapReason::EngagementLimitedSlot, declined),
        (AdaptiveGapReason::NarrowerThanMinimumClearingWidth, narrow),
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
            "guided-core level={} depth={:.6} passes={} rejected={} left_mm2={:.3} ms={:.3}",
            level.level,
            level.depth,
            passes.len(),
            out.rejected_passes,
            out.left_area,
            started.elapsed().as_secs_f64() * 1_000.0,
        );
    }
    let gaps = gaps
        .into_iter()
        .map(|gap| LevelGap {
            reason: gap.reason,
            area_mm2: gap.area_mm2,
            rings: gap.polylines,
            depth: level.depth,
        })
        .collect();
    Ok(LevelPlan {
        passes,
        entries,
        proposed: links,
        wall_domain,
        gaps,
    })
}

/// Free width of the centre domain below which the kernel does not enter,
/// in mm (see the shared rule).
fn min_clearing_width(radius: f64) -> f64 {
    chipwise_cam::spec::adaptive::min_clearing_width(radius)
}

/// Area, in mm², by which a level's domain or material may differ from a
/// recent level's and still take its plan: what resampling the stock at the
/// region's edge changes between levels through upright walls.
const REUSE_SLACK_MM2: f64 = 0.05;

/// The kernel's plan for `input`, reused when a recent level asked for the
/// same one. Levels through a pocket with upright walls differ only in
/// depth and in the stock's sampling at their edges, and the kernel is
/// deterministic, so the plan is the same. The judge still decides every
/// move of it.
fn planned(input: chipwise_adaptive::Input) -> std::sync::Arc<chipwise_adaptive::Output> {
    use std::sync::{Arc, Mutex};
    type Entry = (chipwise_adaptive::Input, Arc<chipwise_adaptive::Output>);
    static RECENT: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    const KEPT: usize = 4;
    let apart = |a: &[Vec<Point>], b: &[Vec<Point>]| {
        let (a, b) = (rings(a), rings(b));
        let one_way =
            |p: &Paths64, q: &Paths64| area_paths(&difference_64(p, q, FillRule::NonZero)).abs();
        (one_way(&a, &b) + one_way(&b, &a)) / (GRID * GRID)
    };
    let same = |known: &chipwise_adaptive::Input| {
        let settings = chipwise_adaptive::Input {
            domain: input.domain.clone(),
            material: input.material.clone(),
            ..known.clone()
        };
        settings == input
            && apart(&known.domain, &input.domain) + apart(&known.material, &input.material)
                < REUSE_SLACK_MM2
    };
    let cached = RECENT.lock().ok().and_then(|recent| {
        recent
            .iter()
            .find(|(known, _)| *known == input || same(known))
            .map(|(_, out)| out.clone())
    });
    if let Some(out) = cached {
        if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
            eprintln!("guided-core reused an identical level");
        }
        return out;
    }
    let out = Arc::new(chipwise_adaptive::plan(&input));
    if let Ok(mut recent) = RECENT.lock() {
        if recent.len() == KEPT {
            recent.remove(0);
        }
        recent.push((input, out.clone()));
    }
    out
}
