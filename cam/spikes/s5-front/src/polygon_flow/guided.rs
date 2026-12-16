//! Adapter for the guided-front kernel in `chipwise-adaptive`.

use super::*;

/// Held stock thinner than twice this (mm) is boundary noise.
const HELD_SKIN: f64 = 0.05;

pub(super) fn plan(
    level: &Level,
    cell: Option<f64>,
    in_air: Option<&dyn Fn(Point, Point) -> bool>,
) -> Result<LevelPlan, String> {
    generate(level, cell, Method::Wavefront { in_air })
}

pub(crate) fn continuous(
    level: &Level,
    wall: bool,
    cancelled: &dyn Fn() -> bool,
    seconds: &chipwise_adaptive::TransitCost<'_>,
) -> Result<LevelPlan, String> {
    level.validate(&[])?;
    let cell = wall.then_some(level.tool_radius / 256.0);
    generate(level, cell, Method::Continuous { cancelled, seconds })
}

#[derive(Clone, Copy)]
enum Method<'a> {
    Wavefront {
        in_air: Option<&'a dyn Fn(Point, Point) -> bool>,
    },
    Continuous {
        cancelled: &'a dyn Fn() -> bool,
        seconds: &'a chipwise_adaptive::TransitCost<'a>,
    },
}

/// Both generators see the same legal centres and incoming stock. Only
/// Wavefront can substitute straight strips or reuse a nearby level.
fn generate(level: &Level, cell: Option<f64>, method: Method<'_>) -> Result<LevelPlan, String> {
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
    // Wavefront limits the length of cross passes. Continuous may keep
    // cutting through a neck even when a fresh entry would not fit there.
    let min_width = match method {
        Method::Wavefront { .. } => Some(min_clearing_width(radius)),
        Method::Continuous { .. } => None,
    };
    let mut input = chipwise_adaptive::Input {
        radius,
        width_of_cut: step,
        domain: polylines(&union_subjects_64(&domain, FillRule::NonZero)),
        material: polylines(&union_subjects_64(&live, FillRule::NonZero)),
        cell,
        min_clearing_width: min_width,
        // Room the kernel keeps between a proposed link and the stock.
        link_clearance: Some(chipwise_cam::spec::adaptive::link_clearance(radius)),
        trochoid_width: level
            .trochoid
            .then(|| chipwise_cam::spec::adaptive::trochoid_width(radius)),
    };
    // A refined taper-wall cleanup works from its own resolution.
    let straight = match method {
        Method::Wavefront { in_air } if cell.is_none() => {
            strip::peel(&mut input, &live, &domain, in_air)
        }
        _ => Vec::new(),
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
    let (out, wall_domain) = match method {
        Method::Wavefront { .. } => {
            let wall_domain = cell.map(|_| input.domain.clone());
            (planned(input), wall_domain)
        }
        Method::Continuous { cancelled, seconds } => {
            let out = chipwise_adaptive::plan_continuous(&input, cancelled, seconds)?;
            // Never add a cutting arrival across a wall in this mode.
            (std::sync::Arc::new(out), None)
        }
    };
    let mut passes = Vec::new();
    let mut links = Vec::new();
    let mut pending = None;
    let mut entries = Vec::new();
    let mut cleared = Paths64::new();
    let motions = match method {
        Method::Wavefront { .. } => strip::schedule(&straight, &out.motions),
        Method::Continuous { .. } => out.motions.iter().collect(),
    };
    for motion in motions {
        if let Method::Continuous { cancelled, .. } = method
            && cancelled()
        {
            return Err("Roughing level cancelled".into());
        }
        match motion.kind {
            chipwise_adaptive::Kind::Cut => {
                let path: Path64 = motion.points.iter().copied().map(scaled).collect();
                cleared.extend(match method {
                    Method::Wavefront { .. } => sweep(&path, radius),
                    Method::Continuous { cancelled, .. } => {
                        continuous_sweep(path, radius, cancelled)?
                    }
                });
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
    // Attribute a gap to a minimum width only if the planner applied it.
    let narrow = if let Some(width) = min_width {
        let half_width = 0.5 * width;
        let opened = intersect_64(
            &offset(
                &offset(&domain, -half_width, EndType::Polygon),
                half_width,
                EndType::Polygon,
            ),
            &domain,
            FillRule::NonZero,
        );
        difference_64(
            &declined,
            &offset(&opened, radius, EndType::Polygon),
            FillRule::NonZero,
        )
    } else {
        Vec::new()
    };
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
            "{} level={} depth={:.6} passes={} rejected={} left_mm2={:.3} ms={:.3}",
            match method {
                Method::Wavefront { .. } => "guided-core",
                Method::Continuous { .. } => "continuous",
            },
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

#[test]
fn continuous_keeps_the_kernels_order_on_a_peelable_strip_and_rechecks_cancellation() {
    let material = vec![vec![[0., 0.], [8., 0.], [8., 14.], [0., 14.]]];
    let domain = vec![vec![[2., -6.], [14., -6.], [14., 20.], [2., 20.]]];
    let level = Level {
        level: 0,
        top: 0.,
        depth: -1.,
        tool_radius: 2.,
        stepover: 0.72,
        max_engagement_rad: 1.,
        trochoid: true,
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
        trochoid_width: Some(chipwise_cam::spec::adaptive::trochoid_width(2.)),
    };
    let seconds = |p: &[Point], link: std::ops::Range<usize>| {
        p.windows(2)
            .enumerate()
            .map(|(i, ab)| {
                (ab[0][0] - ab[1][0]).hypot(ab[0][1] - ab[1][1])
                    / if link.contains(&i) { 50. } else { 10. }
            })
            .sum::<f64>()
    };
    // Prime the default cache and verify the alternative generator has
    // straight strokes it could substitute on this input.
    let ordinary = PolygonFlow.plan(&level).unwrap();
    assert!(!ordinary.passes.is_empty());
    assert!(ordinary.passes.iter().all(|p| p.points.len() == 2));
    let expected = chipwise_adaptive::plan_continuous(&input, &|| false, &seconds).unwrap();
    let plan = continuous(&level, false, &|| false, &seconds).unwrap();
    assert!(!plan.passes.is_empty());
    assert!(
        plan.passes.iter().map(|p| &p.points).eq(expected
            .motions
            .iter()
            .filter(|m| m.kind == chipwise_adaptive::Kind::Cut)
            .map(|m| &m.points))
    );
    assert!(continuous(&level, false, &|| true, &seconds).is_err());
}

#[test]
fn continuous_uses_existing_air_in_a_strip_below_wavefront_minimum() {
    // A 4 mm cutter has 1.2 mm of centre travel across this open channel.
    let material = vec![vec![[0., 0.], [18., 0.], [18., 5.2], [0., 5.2]]];
    let level = Level {
        level: 0,
        top: 0.,
        depth: -1.,
        tool_radius: 2.,
        stepover: 0.6,
        max_engagement_rad: 1.,
        trochoid: false,
        section: Section {
            stock_polylines: material.clone(),
            removable_polylines: material,
            centre_domain_polylines: vec![vec![[-6., 2.], [16., 2.], [16., 3.2], [-6., 3.2]]],
            wall_offset_polylines: vec![],
            protected_polylines: vec![],
        },
    };
    let output = continuous(&level, false, &|| false, &|points, _| {
        points
            .windows(2)
            .map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]))
            .sum()
    })
    .unwrap();
    assert!(output.entries.is_empty());
    assert!(
        output
            .passes
            .iter()
            .flat_map(|pass| &pass.points)
            .any(|p| p[0] > 15.5)
    );
    assert!(
        output
            .gaps
            .iter()
            .all(|gap| gap.reason != AdaptiveGapReason::NarrowerThanMinimumClearingWidth)
    );
}
