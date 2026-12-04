//! Finish a refused front from cuts that already border its remaining stock.

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use crate::section::{MoveKind, PassFamily, PassTag, PathPoint, Point};

use super::super::{
    EPS, Finish, Planner,
    bite_api::{
        Family, HEADING_PROBES_PER_CELL, HEADING_PROBES_PER_COMMIT, HEADING_PROBES_PER_PATCH,
        MIN_PATCH_AREA_IN_SQUARE_RADII, MIN_STROKE_AREA_IN_SQUARE_RADII, STROKE_AIM_FRACTION,
        Sweep, SweepRequest, incoming_cut, preserves_shape, solve,
    },
    bite_mask::Mask,
    bite_shape::Shape,
    bite_step::{Refusal, Search},
    geometry::{distance, dot, sub, unit},
};
use super::Stats;

pub(super) use super::super::bite_step::Stock;

const COMPLETE_START_SWEEP: usize = 2 * (360 / 5);

#[derive(Clone)]
struct Target {
    mask: Mask,
    probes_left: usize,
    scout_borders_left: usize,
    seed: Point,
    family: Option<Family>,
}

impl Target {
    fn visit(&mut self) -> usize {
        if self.probes_left < COMPLETE_START_SWEEP {
            self.probes_left = 0;
            return 0;
        }
        // Reserve the other shares for later bordering commits, even when
        // this one could consume an entire patch budget without finding a cut.
        let share = self.probes_left.div_ceil(self.scout_borders_left.max(1));
        self.scout_borders_left = self.scout_borders_left.saturating_sub(1);
        share
            .clamp(COMPLETE_START_SWEEP, HEADING_PROBES_PER_COMMIT)
            .min(self.probes_left)
    }
}

#[derive(Clone, Default)]
pub(in crate::plan) struct Context {
    targets: Vec<Target>,
    sweeps: Vec<Vec<Point>>,
}

impl Context {
    pub(super) fn take_sweeps(&mut self) -> Vec<Vec<Point>> {
        std::mem::take(&mut self.sweeps)
    }
}

#[derive(Clone, serde::Serialize)]
pub(in crate::plan) struct Receipt {
    pub(in crate::plan) source_chord: usize,
    pub(in crate::plan) landing_chord: usize,
    stroke_count: usize,
    chained_starts: usize,
    removed_cells: usize,
    cut_length: f64,
    fed_travel_length: f64,
    allowance_length: f64,
    slide_chords: usize,
    patch_seed_mm: Point,
    remainder_mm2: f64,
    strokes: Vec<StrokeReceipt>,
    station_attempts: usize,
    station_cache_hits: usize,
    chord_checks: usize,
    heading_probes: usize,
    chord_cache_hits: usize,
    plan_ms: f64,
    refusals: Vec<(&'static str, usize)>,
}

#[derive(Clone, serde::Serialize)]
struct StrokeReceipt {
    source_chord: usize,
    length_mm: f64,
    removed_mm2: f64,
    limit: &'static str,
    peak_deg: f64,
}

pub(in crate::plan) fn enabled() -> bool {
    crate::spike_flag("S5_BITES").is_some_and(|flag| flag == "1")
}

pub(super) fn plan(planner: &mut Planner<'_>) -> Stats {
    // The stock at a commit cannot identify a failed front that will be
    // reached after it. Discover those gaps with the ordinary planning pass,
    // then start again from the same stock and certify every inserted cut at
    // its bordering commit. The scout never contributes emitted motion.
    let mut scout = planner.clone();
    let fallback = scout.clear_wavefront_once();
    let (targets, small_patches) = targets(&scout);
    scout.stops.extend(small_patches.iter().cloned());
    if targets.is_empty()
        || planner
            .closed_arrivals
            .as_mut()
            .and_then(|replay| replay.begin_bite_trial())
            .is_none()
    {
        *planner = scout;
        return fallback;
    }
    planner.stops.extend(small_patches);
    planner.bites.targets = targets;
    let stats = planner.clear_wavefront_once();
    if planner.bite_receipts.is_empty() {
        retain_bite_stops(&mut scout, planner);
        *planner = scout;
        return fallback;
    }
    let verify = |p: &Planner<'_>| {
        p.closed_arrivals
            .as_ref()
            .and_then(|r| r.bite_verification(p))
    };
    let continuous = planner.closed_arrivals.as_ref().is_some_and(|replay| {
        match replay.certify_continuous_path(planner) {
            Ok(()) => true,
            Err(failure) => {
                if crate::spike_flag("S5_TRACE_BITES").is_some() {
                    eprintln!("s5 bite continuous veto: {failure:?}");
                }
                false
            }
        }
    });
    let after = continuous.then(|| verify(planner)).flatten();
    let improved = verify(&scout).zip(after).is_some_and(|(before, after)| {
        let geometry = after.illegal_centre_chords <= before.illegal_centre_chords
            && after.protected_overlap_chords <= before.protected_overlap_chords;
        let acceptable = geometry
            && after.non_climb_mm <= before.non_climb_mm
            && after.over_normal_unrecorded_mm <= before.over_normal_unrecorded_mm
            && after.over_finishing_limit_mm <= before.over_finishing_limit_mm
            && after.unmatched_finish_stretches <= before.unmatched_finish_stretches
            && (after.finish_budget_ok || !before.finish_budget_ok);
        if !acceptable && crate::spike_flag("S5_TRACE_BITES").is_some() {
            eprintln!(
                "s5 bite independent veto: wrong {:.12} → {:.12}, over {:.12} → {:.12}, above allowance {:.12} → {:.12}",
                before.non_climb_mm, after.non_climb_mm,
                before.over_normal_unrecorded_mm, after.over_normal_unrecorded_mm,
                before.over_finishing_limit_mm, after.over_finishing_limit_mm
            );
        }
        acceptable
    });
    if !improved {
        retain_bite_stops(&mut scout, planner);
        scout.fallbacks.push(super::super::Notice {
            kind: "bite_independent_veto",
            location: scout.wavefront_pose().unwrap_or(scout.field.origin),
            reason: "independent replay rejected a bite schedule",
        });
        *planner = scout;
        return fallback;
    }
    stats
}

fn retain_bite_stops(scout: &mut Planner<'_>, trial: &Planner<'_>) {
    scout.stops.extend(
        trial
            .stops
            .iter()
            .filter(|stop| stop.reason.starts_with("bite "))
            .cloned(),
    );
}

fn targets(scout: &Planner<'_>) -> (Vec<Target>, Vec<super::Block>) {
    let radius = scout.radius;
    let reach = radius + scout.field.pitch;
    let bucket = |[x, y]: Point| [(x / reach).floor() as i64, (y / reach).floor() as i64];
    let mut failed = HashMap::<[i64; 2], Vec<Point>>::new();
    for stop in &scout.stops {
        if stop.reason.contains("approach")
            || stop.reason.contains("engagement")
            || stop.reason.contains("climb")
            || stop.reason.contains("full lap")
            || stop.reason.contains("certified pocket front")
        {
            failed.entry(bucket(stop.at)).or_default().push(stop.at);
        }
    }
    if failed.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let near_failure = |p: Point| {
        let [x, y] = bucket(p);
        (-1..=1).any(|j| {
            (-1..=1).any(|i| {
                failed.get(&[x + i, y + j]).is_some_and(|points| {
                    points.iter().any(|&q| {
                        let d = sub(p, q);
                        dot(d, d) <= reach * reach
                    })
                })
            })
        })
    };
    let material = &scout.material;
    let live: Vec<_> = material.residue_cells().collect();
    let mut unvisited: HashSet<_> = live.iter().copied().collect();
    let mut targets = Vec::new();
    let mut small = Vec::new();
    for cell in live {
        if !unvisited.remove(&cell) {
            continue;
        }
        let mut stack = vec![cell];
        let mut group = Vec::new();
        let mut eligible = false;
        while let Some(cell) = stack.pop() {
            let p = material.cell_point(cell);
            eligible |= near_failure(p);
            group.push(p);
            stack.extend(
                material
                    .cell_neighbors(cell)
                    .into_iter()
                    .flatten()
                    .filter(|i| unvisited.remove(i)),
            );
        }
        if eligible {
            if group.len() as f64 * material.pitch.powi(2)
                < MIN_PATCH_AREA_IN_SQUARE_RADII * radius.powi(2)
            {
                let count = group.len() as f64;
                let at = group
                    .into_iter()
                    .fold([0.0; 2], |[x, y], p| [x + p[0] / count, y + p[1] / count]);
                small.push(super::Block {
                    at,
                    reason: "bite patch below the R²/4 area floor",
                });
                continue;
            }
            let probes_left = group
                .len()
                .saturating_mul(HEADING_PROBES_PER_CELL)
                .min(HEADING_PROBES_PER_PATCH);
            let mask = Mask::new(group, radius, material.pitch);
            let border_reach = radius + scout.step;
            let scout_borders_left = scout
                .pass_tags
                .iter()
                .filter(|tag| {
                    scout
                        .path
                        .get(tag.first_chord.saturating_sub(1)..=tag.last_chord)
                        .is_some_and(|path| {
                            path.iter().any(|&pose| {
                                same_floor(pose, scout) && mask.border(pose.xy(), border_reach)
                            })
                        })
                })
                .count();
            targets.push(Target {
                seed: mask.centroid(),
                mask,
                probes_left,
                scout_borders_left,
                family: None,
            });
        }
    }
    targets.sort_by(|a, b| {
        let [x, y] = a.mask.centroid();
        let [u, v] = b.mask.centroid();
        b.mask
            .len()
            .cmp(&a.mask.len())
            .then(x.total_cmp(&u))
            .then(y.total_cmp(&v))
    });
    (targets, small)
}

fn same_floor(point: PathPoint, planner: &Planner<'_>) -> bool {
    (point.z_chart_depth - planner.level.depth).abs() <= EPS
}

pub(in crate::plan) fn at_commit(planner: &mut Planner<'_>, first: usize) {
    if planner.bites.targets.is_empty() {
        return;
    }
    let Some(tag) = planner
        .pass_tags
        .last()
        .filter(|tag| {
            tag.first_chord >= first
                && tag.first_chord > 0
                && tag.last_chord + 1 == planner.path.len()
        })
        .cloned()
    else {
        return;
    };
    let path = &planner.path[tag.first_chord - 1..=tag.last_chord];
    if path.len() < 2 || !path.iter().all(|&p| same_floor(p, planner)) {
        return;
    }
    let border: Vec<_> = path.iter().map(|p| p.xy()).collect();
    let incoming_cut = incoming_cut(path);
    let reach = planner.radius + planner.step;
    let mut targets = std::mem::take(&mut planner.bites.targets);
    for target in &mut targets {
        let minimum = MIN_STROKE_AREA_IN_SQUARE_RADII * planner.radius.powi(2);
        if target.mask.area() < minimum || !border.iter().any(|&p| target.mask.border(p, reach)) {
            continue;
        }
        let limit = target.visit();
        if limit == 0 {
            record_work_limit(planner, &target.mask);
            continue;
        }
        let mask = &mut target.mask;
        mask.retain(|point| planner.material.occupied(point));
        if mask.area() < minimum {
            record_minimum(planner, mask);
            continue;
        }
        let Some(stock) = planner
            .closed_arrivals
            .as_mut()
            .and_then(|replay| replay.bite_state(&planner.path))
        else {
            continue;
        };
        let started = Instant::now();
        let aim = planner.aim * STROKE_AIM_FRACTION;
        let mut search = Search::new(planner.level, limit);
        let shape = Shape::new(mask, planner.radius, aim.to_radians());
        let end = border[border.len() - 1];
        let stroke = solve(
            &mut search,
            stock,
            mask.clone(),
            SweepRequest {
                shape: &shape,
                border: &border,
                tangent: unit(sub(end, border[border.len() - 2])),
                incoming_cut,
                family: target.family,
                aim,
                radius: planner.radius,
                step: planner.step,
                trace_level: planner.level.level,
            },
        );
        target.probes_left -= search.probes;
        if target.probes_left < COMPLETE_START_SWEEP && stroke.mask.area() >= minimum {
            record_work_limit(planner, &stroke.mask);
        }
        if stroke.strokes.is_empty() {
            if let Some((reason, _)) = Refusal::ALL
                .into_iter()
                .zip(stroke.refusals)
                .filter(|(_, count)| *count > 0)
                .max_by_key(|(_, count)| *count)
            {
                let reason = match reason {
                    Refusal::ShortStroke | Refusal::Minimum => {
                        "bite leftover below the R/2 stroke length or R²/20 removal limit"
                    }
                    Refusal::Family => "bite leftover outside the nested stroke family",
                    Refusal::Sliver => "bite stroke would leave a thin stock strip",
                    Refusal::WorkLimit => "bite patch exhausted its heading search allotment",
                    Refusal::Access => "bite has no certified posted border sweep",
                    _ => "bite leftover without a certified removing stroke",
                };
                planner.stops.push(super::Block {
                    at: mask.centroid(),
                    reason,
                });
            }
            if crate::spike_flag("S5_TRACE_BITES").is_some() {
                eprintln!(
                    "s5 bite refused at {:?}: {} stations, {} ms, {:?}",
                    border.last(),
                    stroke.attempts,
                    started.elapsed().as_secs_f64() * 1000.0,
                    stroke.refusals
                );
            }
            continue;
        }
        if !preserves_stock_shape(planner, mask, &stroke) {
            planner.stops.push(super::Block {
                at: mask.centroid(),
                reason: "bite stroke would leave a thin stock strip",
            });
            continue;
        }
        let removed = mask.len() - stroke.mask.len();
        *mask = stroke.mask.clone();
        if mask.area() < minimum {
            record_minimum(planner, mask);
        }
        target.family = stroke.family;
        let plan_ms = started.elapsed().as_secs_f64() * 1000.0;
        emit(
            planner,
            tag.family,
            target.seed,
            stroke,
            removed,
            plan_ms,
            &search,
        );
    }
    let minimum = MIN_STROKE_AREA_IN_SQUARE_RADII * planner.radius.powi(2);
    targets.retain(|target| {
        target.mask.area() >= minimum && target.probes_left >= COMPLETE_START_SWEEP
    });
    planner.bites.targets = targets;
}

fn preserves_stock_shape(planner: &Planner<'_>, target: &Mask, sweep: &Sweep) -> bool {
    let center = target.centroid();
    let extent = sweep
        .strokes
        .iter()
        .flat_map(|stroke| &stroke.cuts)
        .flat_map(|cut| [cut.from, cut.offer.point])
        .map(|p| (p[0] - center[0]).abs().max((p[1] - center[1]).abs()))
        .fold(0.0, f64::max)
        + 2.0 * planner.radius;
    let stock = Mask::new(
        planner.material.residue_near(center, extent).collect(),
        planner.radius,
        target.pitch(),
    );
    preserves_shape(
        stock,
        sweep,
        planner.radius,
        planner.level.max_engagement_rad,
    )
}

fn record_work_limit(planner: &mut Planner<'_>, mask: &Mask) {
    planner.stops.push(super::Block {
        at: mask.centroid(),
        reason: "bite patch exhausted its heading search allotment",
    });
}

fn record_minimum(planner: &mut Planner<'_>, mask: &Mask) {
    if mask.len() > 0 {
        planner.stops.push(super::Block {
            at: mask.centroid(),
            reason: "bite leftover below the R/2 stroke length or R²/20 removal limit",
        });
    }
}

fn emit(
    planner: &mut Planner<'_>,
    family: PassFamily,
    seed: Point,
    sweep: Sweep,
    removed_cells: usize,
    plan_ms: f64,
    search: &Search<'_>,
) {
    let source_chord = planner.path.len() - 1;
    let mut cut_length = 0.0;
    let mut fed_travel_length = 0.0;
    let mut allowance_length = 0.0;
    let mut slide_chords = 0;
    let mut strokes = Vec::new();
    let physical_scale = distance(sweep.stock.world([0.0, 0.0]), sweep.stock.world([1.0, 0.0]));
    let travel = |planner: &mut Planner<'_>, point, length: &mut f64| {
        if let Some(from) = planner.current() {
            *length += distance(from, point);
        }
        planner.emit(point, planner.level.depth, MoveKind::Link);
    };
    for stroke in &sweep.strokes {
        for &point in &stroke.access {
            travel(planner, point, &mut fed_travel_length);
        }
        let first_chord = planner.path.len();
        strokes.push(StrokeReceipt {
            source_chord: first_chord,
            length_mm: stroke.length() * physical_scale,
            removed_mm2: stroke.removed_mm2 * physical_scale.powi(2),
            limit: stroke.stop.label(),
            peak_deg: stroke
                .cuts
                .iter()
                .map(|cut| cut.offer.certified_peak)
                .fold(0.0, f64::max),
        });
        let mut points = vec![stroke.start()];
        for cut in &stroke.cuts {
            let [a, b] = [cut.from, cut.offer.point];
            let length = distance(a, b);
            cut_length += length;
            slide_chords += usize::from(cut.offer.slide);
            planner.field.stamp(a, b, planner.radius);
            let count = (length / planner.material.pitch).ceil().max(1.0) as usize;
            for i in 0..=count {
                planner
                    .material
                    .stamp(super::super::geometry::lerp(a, b, i as f64 / count as f64));
            }
            if cut.offer.allowance {
                allowance_length += length;
                planner.finish_stretches.push(Finish {
                    from: a,
                    to: b,
                    length_mm: length,
                });
            }
            planner.emit(b, planner.level.depth, MoveKind::Cut);
            points.push(b);
        }
        planner.pass_tags.push(PassTag {
            first_chord,
            last_chord: planner.path.len() - 1,
            family,
        });
        for &point in points.iter().rev().skip(1) {
            travel(planner, point, &mut fed_travel_length);
        }
        planner.bites.sweeps.push(points);
    }
    for &point in &sweep.return_path {
        travel(planner, point, &mut fed_travel_length);
    }
    planner.field.update();
    if let Some(replay) = &mut planner.closed_arrivals {
        replay.sync(&planner.path);
    }
    planner.cut_mm += cut_length;
    planner.finish_mm += allowance_length;
    planner.bite_receipts.push(Receipt {
        source_chord,
        landing_chord: planner.path.len() - 1,
        stroke_count: sweep.strokes.len(),
        chained_starts: sweep.strokes.iter().filter(|s| s.chained).count(),
        removed_cells,
        cut_length,
        fed_travel_length,
        allowance_length,
        slide_chords,
        patch_seed_mm: sweep.stock.world(seed),
        remainder_mm2: sweep.mask.area() * physical_scale.powi(2),
        strokes,
        station_attempts: sweep.attempts,
        station_cache_hits: sweep.station_hits,
        chord_checks: search.checks,
        heading_probes: search.probes,
        chord_cache_hits: search.hits,
        plan_ms,
        refusals: Refusal::ALL
            .into_iter()
            .zip(sweep.refusals)
            .filter_map(|(reason, count)| (count > 0).then_some((reason.label(), count)))
            .collect(),
    });
}
