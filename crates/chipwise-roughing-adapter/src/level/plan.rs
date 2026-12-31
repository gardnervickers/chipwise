//! Adapter for the adaptive roughing kernel in `chipwise-adaptive`.

use super::*;

/// Held stock thinner than twice this (mm) is boundary noise.
const HELD_SKIN: f64 = 0.05;

pub(crate) fn plan(
    level: &Level,
    wall: bool,
    entry_error: f64,
    cancelled: &dyn Fn() -> bool,
    seconds: &chipwise_adaptive::TransitCost<'_>,
) -> Result<LevelPlan, String> {
    plan_from(level, wall, entry_error, None, cancelled, seconds)
}

pub(crate) fn plan_from(
    level: &Level,
    wall: bool,
    entry_error: f64,
    opening: Option<Point>,
    cancelled: &dyn Fn() -> bool,
    seconds: &chipwise_adaptive::TransitCost<'_>,
) -> Result<LevelPlan, String> {
    level.validate()?;
    let cell = wall.then_some(level.tool_radius / 256.0);
    let started = std::time::Instant::now();
    let radius = level.tool_radius;
    let step = level
        .stepover
        .min(radius * (1.0 - chipwise_trig::cos(level.max_engagement_rad)));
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
    let clearance = chipwise_cam::spec::adaptive::link_clearance(radius);
    let input = chipwise_adaptive::Input {
        radius,
        width_of_cut: step,
        domain: polylines(&union_subjects_64(&domain, FillRule::NonZero)),
        material: polylines(&union_subjects_64(&live, FillRule::NonZero)),
        cell,
        min_clearing_width: None,
        // Room the kernel keeps between a proposed link and the stock.
        link_clearance: Some(clearance),
    };
    // Dump the kernel's input geometry for inspection.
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
    let out =
        chipwise_adaptive::plan_from_opening(&input, entry_error, opening, cancelled, seconds)?;
    let mut passes = Vec::new();
    let mut lead_ins = Vec::new();
    let mut links = Vec::new();
    let mut pending = None;
    let mut entries = Vec::new();
    let mut cleared = Paths64::new();
    for motion in out.motions {
        if cancelled() {
            return Err("Roughing level cancelled".into());
        }
        match motion.kind {
            chipwise_adaptive::Kind::Cut => {
                let path: Path64 = motion.points.iter().copied().map(scaled).collect();
                cleared.extend(continuous_sweep(path, radius, cancelled)?);
                links.push(pending.take());
                passes.push(motion.points);
                lead_ins.push(motion.lead_ins);
            }
            chipwise_adaptive::Kind::Helix => {
                let orbit: Path64 = motion.points.iter().copied().map(scaled).collect();
                let inset = motion.circle.map_or(0., |_| entry_error);
                cleared.extend(sweep(&orbit, radius - inset));
                cleared.push(orbit);
                pending = None;
                entries.push(HelixEntry {
                    before_pass: passes.len(),
                    orbit: motion.points,
                    circle: motion.circle,
                });
            }
            // Offered to the judge, which checks it; the driver falls back
            // to its own travel.
            chipwise_adaptive::Kind::Link => pending = Some(motion.points[1..].to_vec()),
            chipwise_adaptive::Kind::Lift => pending = None,
        }
    }
    let mut gaps = pocket::unreachable(level, &open_domain);
    let significant = radius * SAG * GRID.powi(2);
    let uncut = difference_64(&live, &cleared, FillRule::NonZero);
    let reach = offset(&domain, radius, EndType::Polygon);
    // Check each connected patch before subtracting the sweep. A cut
    // elsewhere on this level cannot establish entry to a separate pocket.
    // Work with the remaining stock instead of clipping the entire set of
    // cutter sweeps again for each patch.
    let reachable = intersect_64(&live, &reach, FillRule::NonZero);
    let removed = difference_64(&live, &uncut, FillRule::NonZero);
    for patch in pocket::components(&reachable) {
        if intersect_64(&patch, &removed, FillRule::NonZero).is_empty() {
            if area_paths(&patch) > significant {
                gaps.push(LevelGap::new(
                    pocket::entry_reason(&patch, &domain, radius, clearance),
                    &patch,
                    level.depth,
                ));
            }
            continue;
        }
        let remainder = intersect_64(&patch, &uncut, FillRule::NonZero);
        gaps.extend(
            pocket::components(&remainder)
                .iter()
                .filter(|part| area_paths(part) > significant)
                .map(|part| {
                    LevelGap::new(AdaptiveGapReason::EngagementLimitedSlot, part, level.depth)
                }),
        );
    }
    // Where held stock stands in the way a later level must open it.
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
    gaps.extend(
        pocket::components(&walled_in)
            .iter()
            .filter(|part| area_paths(part) > significant)
            .map(|part| LevelGap::new(AdaptiveGapReason::BoundedPocketFront, part, level.depth)),
    );
    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        eprintln!(
            "adaptive level={} depth={:.6} passes={} rejected={} left_mm2={:.3} ms={:.3}",
            level.level,
            level.depth,
            passes.len(),
            out.rejected_passes,
            out.left_area,
            started.elapsed().as_secs_f64() * 1_000.0,
        );
    }
    Ok(LevelPlan {
        passes,
        lead_ins,
        entries,
        proposed: links,
        gaps,
    })
}

#[test]
fn keeps_kernel_order_on_a_straight_strip_and_rechecks_cancellation() {
    let material = vec![vec![[0., 0.], [8., 0.], [8., 14.], [0., 14.]]];
    let domain = vec![vec![[2., -6.], [14., -6.], [14., 20.], [2., 20.]]];
    let level = Level {
        level: 0,
        top: 0.,
        depth: -1.,
        tool_radius: 2.,
        stepover: 0.72,
        max_engagement_rad: 1.,
        section: Section {
            stock_polylines: material.clone(),
            removable_polylines: material.clone(),
            centre_domain_polylines: domain.clone(),
            wall_offset_polylines: vec![],
            protected_polylines: vec![],
        },
    };
    let input = chipwise_adaptive::Input {
        radius: 2.,
        width_of_cut: 0.72,
        domain,
        material,
        cell: None,
        min_clearing_width: None,
        link_clearance: Some(chipwise_cam::spec::adaptive::link_clearance(2.)),
    };
    let seconds = |p: &[Point], link: std::ops::Range<usize>| {
        p.windows(2)
            .enumerate()
            .map(|(i, ab)| {
                chipwise_trig::hypot(ab[0][0] - ab[1][0], ab[0][1] - ab[1][1])
                    / if link.contains(&i) { 50. } else { 10. }
            })
            .sum::<f64>()
    };
    let expected = chipwise_adaptive::plan_continuous(&input, &|| false, &seconds).unwrap();
    let result = plan(&level, false, 0., &|| false, &seconds).unwrap();
    assert!(!result.passes.is_empty());
    assert!(
        result.passes.iter().eq(expected
            .motions
            .iter()
            .filter(|m| m.kind == chipwise_adaptive::Kind::Cut)
            .map(|m| &m.points))
    );
    assert!(plan(&level, false, 0., &|| true, &seconds).is_err());
}

#[test]
fn uses_existing_air_in_a_narrow_open_channel() {
    // A 4 mm cutter has 1.2 mm of centre travel across this open channel.
    let material = vec![vec![[0., 0.], [18., 0.], [18., 5.2], [0., 5.2]]];
    let level = Level {
        level: 0,
        top: 0.,
        depth: -1.,
        tool_radius: 2.,
        stepover: 0.6,
        max_engagement_rad: 1.,
        section: Section {
            stock_polylines: material.clone(),
            removable_polylines: material,
            centre_domain_polylines: vec![vec![[-6., 2.], [16., 2.], [16., 3.2], [-6., 3.2]]],
            wall_offset_polylines: vec![],
            protected_polylines: vec![],
        },
    };
    let output = plan(&level, false, 0., &|| false, &|points, _| {
        points
            .windows(2)
            .map(|w| chipwise_trig::hypot(w[0][0] - w[1][0], w[0][1] - w[1][1]))
            .sum()
    })
    .unwrap();
    assert!(output.entries.is_empty());
    assert!(output.passes.iter().flatten().any(|p| p[0] > 15.5));
}
