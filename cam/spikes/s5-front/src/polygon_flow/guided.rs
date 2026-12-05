//! Adapter for the guided-front kernel in `chipwise-adaptive`.

use super::*;
use crate::tolerance::POSTED_TOLERANCE_MM;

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
    let out = chipwise_adaptive::plan(&chipwise_adaptive::Input {
        radius,
        width_of_cut: step,
        domain: polylines(&union_subjects_64(&domain, FillRule::NonZero)),
        material: polylines(&union_subjects_64(&live, FillRule::NonZero)),
        cell: None,
        min_clearing_width: None,
    });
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
                    air_exit: None,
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
    let mut gaps = pocket::unreachable(section, radius, &domain);
    let reach = offset(&domain, radius, EndType::Polygon);
    let remaining = intersect_64(
        &difference_64(&live, &cleared, FillRule::NonZero),
        &reach,
        FillRule::NonZero,
    );
    let significant = radius * SAG * GRID.powi(2);
    gaps.extend(
        pocket::components(&remaining)
            .iter()
            .filter(|part| area_paths(part) > significant)
            .map(|part| Gap::new(AdaptiveGapReason::EngagementLimitedSlot, part)),
    );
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
