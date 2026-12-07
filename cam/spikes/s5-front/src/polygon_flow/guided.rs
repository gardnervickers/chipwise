//! Adapter for the guided-front kernel in `chipwise-adaptive`.

use super::*;
use crate::tolerance::POSTED_TOLERANCE_MM;

/// Held stock thinner than twice this (mm) is boundary noise.
const HELD_SKIN: f64 = 0.05;

pub(super) struct GuidedPlanner;

impl LevelPlanner for GuidedPlanner {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        let (plan, links) = plan(level, incoming)?;
        Ok(submit(plan, level, incoming, true)?.with_proposed_links(links))
    }
}

fn polylines(paths: &Paths64) -> Vec<Vec<Point>> {
    paths
        .iter()
        .map(|path| path.iter().copied().map(mm).collect())
        .collect()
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
    // The level's section is limited to the judge's stock, but the stock's
    // section does not yet show every cut made at this depth (#75), so the
    // sweeps recorded at this depth are still taken off as well.
    let carried_clearance: Paths64 = incoming
        .floor_sweeps(level.depth)
        .filter(|[a, b]| scaled(*a) != scaled(*b))
        .flat_map(|edge| sweep(&edge.map(scaled).to_vec(), radius - POSTED_TOLERANCE_MM))
        .collect();
    if !carried_clearance.is_empty() {
        live = difference_64(&live, &carried_clearance, FillRule::NonZero);
    }
    // Clipper output is properly nested, so its rings fill the same set
    // under the kernel's even-odd rule.
    let input = chipwise_adaptive::Input {
        radius,
        width_of_cut: step,
        domain: polylines(&union_subjects_64(&domain, FillRule::NonZero)),
        material: polylines(&union_subjects_64(&live, FillRule::NonZero)),
        cell: None,
        min_clearing_width: Some(min_clearing_width(radius)),
        // The certificate tests links on a grid of pitch radius / 24 with
        // the tool grown by a margin and half a cell diagonal, against stock
        // it stamped with the tool shrunk likewise.
        link_clearance: Some(LINK_MARGIN + 2.5 * radius / 24.0),
    };
    let out = planned(input);
    let mut passes = Vec::new();
    let mut links = Vec::new();
    let mut pending = None;
    let mut entries = Vec::new();
    let mut cleared = Paths64::new();
    for motion in &out.motions {
        match motion.kind {
            chipwise_adaptive::Kind::Cut => {
                let path: Path64 = motion.points.iter().copied().map(scaled).collect();
                cleared.extend(sweep(&path, radius));
                links.push(pending.take());
                passes.push(Pass {
                    points: motion.points.clone(),
                    wall: false,
                    cleanup: false,
                    approach_chords: 0,
                    departure_chords: 0,
                    pocket_shortcut: false,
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
            // Offered to the certificate, which checks it and falls back to
            // its own travel.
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
            &offset(&open_domain, radius, EndType::Polygon),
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
            out.passes,
            out.rejected_passes,
            out.left_area,
            started.elapsed().as_secs_f64() * 1_000.0,
        );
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

/// Free width of the centre domain below which the kernel does not enter,
/// in mm: half the tool radius, and never under 3 mm.
fn min_clearing_width(radius: f64) -> f64 {
    chipwise_cam::spec::adaptive::min_clearing_width(radius)
}

/// The kernel's plan for `input`, reused when a recent level asked for
/// exactly the same one. Levels through a pocket with upright walls differ
/// only in depth, and the kernel is deterministic, so the plan is the same.
fn planned(input: chipwise_adaptive::Input) -> std::sync::Arc<chipwise_adaptive::Output> {
    use std::sync::{Arc, Mutex};
    type Entry = (chipwise_adaptive::Input, Arc<chipwise_adaptive::Output>);
    static RECENT: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    const KEPT: usize = 4;
    let cached = RECENT.lock().ok().and_then(|recent| {
        recent
            .iter()
            .find(|(known, _)| *known == input)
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
