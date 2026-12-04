//! Fit a bounded path through a selected wavefront or wall run.

use std::f64::consts::FRAC_PI_2;

use crate::{
    eval::SectionTravelStock,
    section::{MoveKind, PassFamily, PathPoint, Point},
};

use super::super::{
    Block, EPS, Planner, Shape, Trial,
    geometry::{add, distance, dot, left, scale, segment_distance, sub, unit},
};
use super::{arrival, chart::Chart, closed, crossings, passes, wall};

const DEFAULT_TOOLPATH_TOLERANCE_MM: f64 = 0.010;

struct Replacement {
    trial: Trial,
    curves: Vec<Vec<Point>>,
}

pub(super) fn toolpath_tolerance(planner: &Planner<'_>) -> f64 {
    if super::tracks_levels(planner.front_mode) && planner.level.toolpath_tolerance_mm.is_none() {
        // The tracker runs in the intrinsic chart. Its fallback tolerance is
        // specified at the chart radius, so doubling the whole operation
        // preserves every projection and tessellation decision.
        return DEFAULT_TOOLPATH_TOLERANCE_MM;
    }
    let mm = planner
        .level
        .toolpath_tolerance_mm
        .unwrap_or(DEFAULT_TOOLPATH_TOLERANCE_MM);
    crossings::in_world(|_, chart| chart.local_length(mm)).unwrap_or(mm)
}

fn trace(planner: &Planner<'_>, family: PassFamily, old: &Trial, count: usize, outcome: &str) {
    if std::env::var_os("S5_TRACE_TESSELLATION").is_some() {
        eprintln!(
            "tessellation level={} family={family:?} old={} new={count} {outcome}",
            planner.level.level,
            old.chain.len() - 1
        );
    }
}

fn trace_curves(family: PassFamily, curves: Vec<Vec<Point>>) {
    if std::env::var_os("S5_ARC_ESTIMATE").is_none() {
        return;
    }
    crossings::in_world(|level, chart| {
        for curve in curves {
            let world: Vec<_> = curve.into_iter().map(|p| chart.world(p)).collect();
            if let Ok(points) = serde_json::to_string(&world) {
                eprintln!("s5_smooth_front {} {family:?} {points}", level.level);
            }
        }
    });
}

#[derive(Default)]
pub(super) struct Stock {
    replay: Option<(SectionTravelStock, Chart)>,
    consumed: usize,
}

impl Stock {
    fn preserves_stock(&mut self, planner: &Planner<'_>, old: &Trial, fitted: &Trial) -> bool {
        if self.replay.is_none() {
            self.replay = crossings::in_world(|level, chart| {
                SectionTravelStock::new(level, &level.before_path)
                    .ok()
                    .map(|stock| (stock, chart))
            })
            .flatten();
        }
        let Some((replay, chart)) = self.replay.as_mut() else {
            return true;
        };
        for chord in planner.path.windows(2).skip(self.consumed) {
            replay.stamp(chart.world_pose(chord[0]), chart.world_pose(chord[1]));
        }
        self.consumed = planner.path.len().saturating_sub(1);

        // Equal planning masks can differ after independent chart
        // quantization and resampling.
        let remaining = |trial: &Trial| {
            let mut stock = replay.clone();
            let pose = |[x, y]: Point| {
                chart.world_pose(PathPoint {
                    x,
                    y,
                    z_chart_depth: planner.level.depth,
                    kind: MoveKind::Cut,
                })
            };
            for (chord, clear) in trial.chain.windows(2).zip(&trial.clear_chords) {
                if !clear {
                    stock.stamp(pose(chord[0]), pose(chord[1]));
                }
            }
            stock
        };
        remaining(fitted).remaining_cells() <= remaining(old).remaining_cells()
    }
}

pub(super) fn front(
    planner: &mut Planner<'_>,
    stock: &mut Stock,
    original: &mut Trial,
    family: PassFamily,
    enclosed: bool,
    wall_lead: bool,
) -> Result<(), Block> {
    let travel = |planner: &mut Planner<'_>, trial: &mut Trial| {
        if family == PassFamily::OneWayOffset && !enclosed {
            passes::certify_open_travel(planner, trial);
        } else {
            closed::certify_travel(planner, trial, enclosed);
        }
    };
    let check_arrival = |planner: &mut Planner<'_>, trial: &mut Trial| {
        if enclosed {
            arrival::check(planner, trial)
        } else {
            arrival::check_continuous_trial(planner, trial)
        }
    };
    travel(planner, original);
    if !wall_lead
        && let Some(Replacement { mut trial, curves }) = replacement(planner, original, family)
    {
        travel(planner, &mut trial);
        let outcome = if !acceptable(planner, original, &trial, family) {
            "pass constraints"
        } else if !stock.preserves_stock(planner, original, &trial) {
            "section stock"
        } else if let Err(block) = check_arrival(planner, &mut trial) {
            block.reason
        } else {
            trace(planner, family, original, trial.chain.len() - 1, "accepted");
            trace_curves(family, curves);
            *original = trial;
            return Ok(());
        };
        trace(planner, family, original, trial.chain.len() - 1, outcome);
    }
    check_arrival(planner, original)
}

pub(super) fn wall(
    planner: &mut Planner<'_>,
    stock: &mut Stock,
    run: &mut wall::Run,
    minimum_body: f64,
) {
    // A future scheduled arrival can reuse any exact station from the
    // committed wall run. Its proof consumes the original stations.
    if arrival::has_schedule(planner) {
        return;
    }
    let original = &run.cut.trial;
    let family = PassFamily::WallOffset;
    let Some(Replacement { mut trial, curves }) = replacement(planner, original, family) else {
        return;
    };
    wall::record_finishing_runs(&mut trial, planner.spacing);
    let lead = trial.wall_front_lead.unwrap_or(0);
    if trial.chain[..=lead].windows(2).any(|chord| {
        trial
            .finish
            .iter()
            .any(|finish| chord == [finish.from, finish.to])
    }) {
        return;
    }
    passes::certify_travel(planner, &mut trial);
    arrival::certify_wall_travel(planner, &mut trial);
    let Some(&end) = trial.chain.last() else {
        return;
    };
    let exit_clear = std::iter::once(end)
        .chain(run.exit.iter().copied())
        .zip(run.exit.iter().copied())
        .all(|(a, b)| {
            planner.legal(a, b)
                && trial
                    .material
                    .clear_capsule(a, b, passes::travel_radius(planner))
        });
    let outcome = if !exit_clear || !wall::has_contiguous_body(&trial, minimum_body) {
        "wall exit or body"
    } else if !acceptable(planner, original, &trial, family) {
        "pass constraints"
    } else if !stock.preserves_stock(planner, original, &trial) {
        "section stock"
    } else if let Err(block) = arrival::check_wall(planner, &mut trial) {
        block.reason
    } else {
        trace_curves(family, curves);
        trace(planner, family, original, trial.chain.len() - 1, "accepted");
        run.cut.trial = trial;
        return;
    };
    trace(planner, family, original, trial.chain.len() - 1, outcome);
}

fn acceptable(planner: &Planner<'_>, old: &Trial, fitted: &Trial, family: PassFamily) -> bool {
    if !planner.finish_budget(fitted) && !fitted.finish.is_empty() {
        return false;
    }
    let short = 2.0 * planner.radius * super::SHORT_FRONT_DIAMETERS;
    let remaining = planner.material.residue_cells().count();
    // Subsequent fronts and wall wedges depend on the locations of live
    // planning cells even when their total area stays constant.
    if (old.length < short) != (fitted.length < short)
        || super::remaining_after_pass(remaining, &fitted.material).is_none()
        || !old
            .material
            .residue_cells()
            .eq(fitted.material.residue_cells())
    {
        return false;
    }
    let prior = closed::prior_bodies(planner, family);
    let crosses = |trial: &Trial| {
        trial
            .chain
            .windows(2)
            .zip(&trial.clear_chords)
            .filter(|(chord, clear)| !**clear && crossings::crosses_prior(planner, &prior, chord))
            .count()
    };
    let fitted_crossings = crosses(fitted);
    fitted_crossings == 0 || fitted_crossings <= crosses(old)
}

fn replacement(
    planner: &mut Planner<'_>,
    original: &Trial,
    family: PassFamily,
) -> Option<Replacement> {
    if original.shape != Shape::Front || original.blocked.is_some() {
        return None;
    }
    let tolerance = toolpath_tolerance(planner);
    let roundoff = crate::tolerance::chart_roundoff(planner.radius);
    if tolerance <= roundoff {
        return None;
    }
    let wall = family == PassFamily::WallOffset;
    let source = &original.chain;
    let first = original
        .wall_contour_start
        .into_iter()
        .chain(original.wall_front_lead)
        .fold(1, usize::max);
    let last = source.len().checked_sub(2)?;
    if last.saturating_sub(first) < 2 || source.len() != original.clear_chords.len() + 1 {
        return None;
    }

    // Keep the entry and departure tangents and cut/travel transitions.
    let mut chain = source[..=first].to_vec();
    let mut curves = Vec::new();
    let mut start = first;
    while start < last {
        let clear = original.clear_chords[start];
        let end = (start + 1..last)
            .find(|&i| original.clear_chords[i] != clear)
            .unwrap_or(last);
        let span = &source[start..=end];
        if clear || span.len() < 3 {
            chain.extend_from_slice(&span[1..]);
        } else {
            let (curve, tessellated) = if wall {
                let chords = tessellate(span, tolerance, |stations| {
                    let a = stations[0];
                    let b = stations[stations.len() - 1];
                    planner.legal(a, b) && stays_on_stock_side(stations, roundoff)
                });
                (span.to_vec(), chords)
            } else {
                let curve = fit(span, tolerance, planner.radius);
                let chords = tessellate(&curve, tolerance * (15.0 / 16.0), |stations| {
                    let a = stations[0];
                    let b = stations[stations.len() - 1];
                    planner.field.legal(a, b)
                        && planner.field.clears_protected(a, b, planner.radius)
                });
                (curve, chords)
            };
            if tessellated.len() < span.len() {
                curves.push(curve);
                chain.extend_from_slice(&tessellated[1..]);
            } else {
                chain.extend_from_slice(&span[1..]);
            }
        }
        start = end;
    }
    chain.extend_from_slice(&source[last + 1..]);
    if chain.len() >= source.len() {
        trace(
            planner,
            family,
            original,
            chain.len() - 1,
            "fit or chord geometry",
        );
        return None;
    }

    let finishing = !original.finish.is_empty();
    let chord_count = chain.len() - 1;
    let mut fitted = match passes::certify_with_join(planner, chain, finishing, original.join) {
        Ok(trial) => trial,
        Err(block) => {
            trace(planner, family, original, chord_count, block.reason);
            return None;
        }
    };
    fitted.lead.clone_from(&original.lead);
    fitted.return_link.clone_from(&original.return_link);
    fitted.spiral = original.spiral;
    fitted.front = original.front;
    fitted.wall_contour_start = original.wall_contour_start;
    fitted.wall_front_lead = original.wall_front_lead;
    Some(Replacement {
        trial: fitted,
        curves,
    })
}

fn stays_on_stock_side(stations: &[Point], roundoff: f64) -> bool {
    let a = stations[0];
    let b = stations[stations.len() - 1];
    let normal = left(unit(sub(b, a)));
    // A climb wall run has protected stock on its right. All intervening
    // wall stations must therefore be on or right of the replacement chord.
    stations.iter().all(|&p| dot(sub(p, a), normal) <= roundoff)
}

fn fit(span: &[Point], tolerance: f64, radius: f64) -> Vec<Point> {
    // Remove short tracing oscillations first. At angles that fit, tangent
    // circular fillets join the remaining straight spans with curvature 1/R.
    let guide = tessellate(span, tolerance * 0.25, |_| true);
    let fillet_error = tolerance * 0.75;
    let sample_error = tolerance / 16.0;
    let mut fitted = vec![guide[0]];
    for w in guide.windows(3) {
        let [a, corner, b] = [w[0], w[1], w[2]];
        let incoming = unit(sub(corner, a));
        let outgoing = unit(sub(b, corner));
        let turn = dot(outgoing, left(incoming)).atan2(dot(incoming, outgoing));
        let half = turn.abs() * 0.5;
        let trim = radius * half.tan();
        // The corner bisector measures the maximum distance to the fillet.
        let deviation = radius * (half.cos().recip() - 1.0);
        if trim <= EPS
            || trim > 0.5 * distance(a, corner).min(distance(corner, b))
            || deviation > fillet_error
        {
            // A genuine corner breaks the smooth span.
            fitted.push(corner);
            continue;
        }
        let p = add(corner, scale(incoming, -trim));
        let q = add(corner, scale(outgoing, trim));
        let radial = scale(left(incoming), -radius * turn.signum());
        let centre = sub(p, radial);
        let step = 4.0 * (sample_error / (2.0 * radius)).sqrt().min(1.0).asin();
        let intervals = (turn.abs() / step).ceil().max(1.0) as usize;
        if intervals > super::super::MAX_VERTICES {
            fitted.push(corner);
            continue;
        }
        fitted.push(p);
        for i in 1..intervals {
            let angle = turn * (i as f64 / intervals as f64);
            let (sin, cos) = angle.sin_cos();
            fitted.push(add(
                centre,
                add(scale(radial, cos), scale(left(radial), sin)),
            ));
        }
        fitted.push(q);
    }
    fitted.push(guide[guide.len() - 1]);
    fitted.dedup_by(|a, b| distance(*a, *b) <= EPS);
    fitted
}

fn tessellate(fitted: &[Point], tolerance: f64, legal: impl Fn(&[Point]) -> bool) -> Vec<Point> {
    let Some(&first) = fitted.first() else {
        return Vec::new();
    };
    let mut result = vec![first];
    let mut start = 0;
    while start + 1 < fitted.len() {
        let span = &fitted[start..];
        let heading = unit(sub(span[1], span[0]));
        let normal = left(heading);
        let angle = |delta| dot(delta, normal).atan2(dot(delta, heading));
        let mut lower = -FRAC_PI_2;
        let mut upper = FRAC_PI_2;
        let mut endpoints = Vec::new();
        for (i, pair) in span.windows(2).enumerate() {
            let radial = sub(pair[1], span[0]);
            let direction = angle(radial);
            let length = distance(pair[1], span[0]);

            // Each sampled step must project forward and each station
            // must be within tolerance. The heading interval only narrows.
            let tangent = angle(sub(pair[1], pair[0]));
            lower = lower.max(tangent - FRAC_PI_2);
            upper = upper.min(tangent + FRAC_PI_2);
            if length > tolerance {
                let half = (tolerance / length).asin();
                lower = lower.max(direction - half);
                upper = upper.min(direction + half);
            }
            if lower > upper {
                break;
            }
            if i > 0 && length > EPS && (lower..=upper).contains(&direction) {
                endpoints.push(start + i + 1);
            }
        }
        let mut end = start + 1;
        for candidate in endpoints.into_iter().rev() {
            let from = fitted[start];
            let to = fitted[candidate];
            if legal(&fitted[start..=candidate])
                && fitted[start + 1..candidate]
                    .iter()
                    .all(|&point| segment_distance(point, from, to) <= tolerance)
            {
                end = candidate;
                break;
            }
        }
        result.push(fitted[end]);
        start = end;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_station_can_fit_after_an_earlier_station_fails() {
        let stations = [[0.0, 0.0], [1.0, 0.8], [2.0, -0.8], [3.0, 0.0]];
        assert_eq!(
            tessellate(&stations, 0.9, |_| true),
            [stations[0], stations[3]]
        );
        let stops_at_wall = |span: &[Point]| span.len() < stations.len();
        assert_eq!(tessellate(&stations, 0.9, stops_at_wall), stations);
    }

    #[test]
    fn a_wall_chord_can_only_cut_across_the_stock_side() {
        assert!(stays_on_stock_side(
            &[[0.0, 0.0], [1.0, -0.005], [2.0, 0.0]],
            EPS
        ));
        assert!(!stays_on_stock_side(
            &[[0.0, 0.0], [1.0, 0.005], [2.0, 0.0]],
            EPS
        ));
    }

    #[test]
    fn a_shallow_turn_is_tangent_to_a_tool_radius_fillet() {
        let a = [-1.0, 0.0];
        let corner = [0.0, 0.0];
        let turn: f64 = 0.08;
        let b = [turn.cos(), turn.sin()];
        let radius = 3.0;
        let tolerance = DEFAULT_TOOLPATH_TOLERANCE_MM;
        let curve = fit(&[a, corner, b], tolerance, radius);
        assert!(curve.len() >= 4);
        assert_eq!(curve.first(), Some(&a));
        assert_eq!(curve.last(), Some(&b));
        let centre = add(curve[1], [0.0, radius]);
        for &point in &curve[1..curve.len() - 1] {
            assert!((distance(point, centre) - radius).abs() <= EPS);
            assert!(
                segment_distance(point, a, corner).min(segment_distance(point, corner, b))
                    <= tolerance
            );
        }
    }
}
