//! Use the dumped cutter offsets for the wall cuts.

use clipper2_rust::{EndType, JoinType, PointD, inflate_paths_d};

use crate::section::{Point, Polylines, segments};

use super::super::{
    Block, Finish, Join, Planner, Trial,
    contour::Contour,
    geometry::{add, distance, left, lerp, scale, segment_distance, sub, unit},
};
use super::{
    WallBridge, arrival, closed, contour_edges,
    frame::Frame,
    passes::{self, Candidate, Ending},
    remaining_after_pass,
    stepper::Search,
};

pub(super) const AIR_TRANSFER_REFUSAL: &str =
    "wall recovery air span has no transfer or axial arrival on scheduled stock";

pub(super) fn interior_boundary(planner: &Planner<'_>) -> Polylines {
    let domain = &planner.level.section.centre_domain_polylines;
    let clearance = planner.step * 0.01;
    inflate_paths_d(
        &domain
            .iter()
            .map(|ring| ring.iter().map(|&[x, y]| PointD::new(x, y)).collect())
            .collect(),
        -clearance,
        JoinType::Round,
        EndType::Polygon,
        2.0,
        8,
        clearance / 16.0,
    )
    .into_iter()
    .map(|ring| ring.into_iter().map(|p| [p.x, p.y]).collect())
    .collect()
}

pub(super) fn contours(planner: &Planner<'_>) -> Vec<Contour> {
    contours_at_spacing(planner, planner.spacing)
}

pub(super) fn contours_at_spacing(planner: &Planner<'_>, spacing: f64) -> Vec<Contour> {
    let section = &planner.level.section;
    let band = crate::tolerance::band(section, planner.radius);
    section
        .wall_offset_polylines
        .iter()
        .flat_map(|points| {
            passes::clip(
                planner,
                &Contour {
                    points: points.clone(),
                    closed: true,
                },
                &section.centre_domain_polylines,
                band,
                |a, b| planner.legal(a, b),
            )
        })
        .map(|mut contour| {
            // The protected side determines climb direction. Integrate along
            // the full curve so a seam or a tiny chord cannot choose the sense.
            let offset = planner.step.min(planner.radius) * 0.5;
            let score: f64 = contour_edges(&contour)
                .map(|(a, b)| {
                    let middle = lerp(a, b, 0.5);
                    let normal = left(unit(sub(b, a)));
                    let [l, r] = [1.0, -1.0].map(|side| {
                        let p = add(middle, scale(normal, offset * side));
                        u8::from(!planner.field.clears_protected(p, p, planner.radius)) as f64
                    });
                    (r - l) * distance(a, b)
                })
                .sum();
            if score < 0.0 {
                contour.points.reverse();
            }
            subdivide(&mut contour, spacing);
            contour
        })
        .collect()
}

pub(super) fn clean_dump(level: &mut crate::section::Level) -> bool {
    let section = &mut level.section;
    let band = crate::tolerance::band(section, level.tool_radius);
    if !segments(&section.wall_offset_polylines).any(|(a, b)| distance(a, b) < band) {
        return false;
    }
    let frame = Frame::canonical(
        section,
        [0.0; 2],
        [[1.0, 0.0], [0.0, 1.0]],
        level.tool_radius,
    );
    section.wall_offset_polylines = section
        .wall_offset_polylines
        .iter()
        .filter_map(|ring| clean_contour(ring, band, frame))
        .collect();
    true
}

fn clean_contour(dump: &[Point], band: f64, frame: Frame) -> Option<Vec<Point>> {
    // Keep original vertices. Prefer the deletion that disturbs the dump
    // least, and consider the closing edge like any other edge.
    let mut kept: Vec<_> = (0..dump.len()).collect();
    while kept.len() >= 3 {
        let n = kept.len();
        let remove = (0..n)
            .filter_map(|i| {
                let [a, b, c] = [kept[(i + n - 1) % n], kept[i], kept[(i + 1) % n]];
                if distance(dump[a], dump[b]).min(distance(dump[b], dump[c])) >= band {
                    return None;
                }
                // Include previously removed vertices in the error bound.
                let skipped = (c + dump.len() - a - 1) % dump.len();
                let error = dump
                    .iter()
                    .cycle()
                    .skip(a + 1)
                    .take(skipped)
                    .map(|&p| segment_distance(p, dump[a], dump[c]))
                    .fold(0.0, f64::max);
                (error < band).then(|| (error, frame.key(dump[b]), i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let Some((_, _, i)) = remove else {
            break;
        };
        kept.remove(i);
    }
    (kept.len() >= 3).then(|| kept.into_iter().map(|i| dump[i]).collect())
}

pub(super) fn field_clear(planner: &Planner<'_>, a: Point, b: Point) -> bool {
    // Resampling, smoothing and leads must preserve a positive separation
    // even when the clipped field contour bends back along a wall.
    let margin = planner.step * 0.005;
    !segments(&planner.level.section.wall_offset_polylines).any(|(c, d)| {
        (0..2).all(|i| {
            a[i].min(b[i]) - margin <= c[i].max(d[i]) && c[i].min(d[i]) - margin <= a[i].max(b[i])
        }) && (super::super::geometry::intersection(a, b, c, d).is_some()
            || segment_distance(a, c, d) < margin
            || segment_distance(b, c, d) < margin
            || segment_distance(c, a, b) < margin
            || segment_distance(d, a, b) < margin)
    })
}

pub(super) struct Run {
    pub(super) cut: Candidate,
    pub(super) exit: Vec<Point>,
    pub(super) scheduled: bool,
}

/// Recheck an exact wall run after an air-span refusal. The caller has
/// already certified its approach, and the actual bridge route is emitted
/// without stamping it as cutting stock.
pub(super) fn air_bridges(
    planner: &Planner<'_>,
    search: &mut Search,
    run: &Run,
) -> Result<Vec<WallBridge>, &'static str> {
    search.sync(planner);
    let mut replay = search.clone();
    let mut draft = planner.clone();
    let trial = &run.cut.trial;
    let mut spans = planner.contour_air(trial).into_iter().peekable();
    let mut bridges = Vec::new();
    let cut = |a, b, replay: &mut Search, draft: &mut Planner<'_>| -> Result<(), &'static str> {
        let finish = trial
            .finish
            .iter()
            .any(|span| span.from == a && span.to == b);
        replay
            .check(draft, a, b, finish)
            .map_err(|err| err.description())?;
        Search::emit_cut(draft, a, b, finish);
        Ok(())
    };
    for chord in trial.lead.windows(2) {
        // These points emit Lead moves. The scheduled replay does not
        // stamp them, so the proof must not use them to clear a later cut.
        if !replay.clear_floor_chord(&draft, chord[0], chord[1]) {
            return Err("wall lead clearance");
        }
    }
    let mut i = 0;
    while i + 1 < trial.chain.len() {
        let a = trial.chain[i];
        if let Some((first, last, _)) = spans.next_if(|&(first, _, _)| first == i) {
            let end = trial.chain[last];
            let direct = [end];
            let contour = &trial.chain[first + 1..=last];
            let (route, receipt) = replay
                .price_bridge(&draft, a, &direct, end)
                .map(|receipt| (&direct[..], receipt))
                .or_else(|_| {
                    replay
                        .price_bridge(&draft, a, contour, end)
                        .map(|receipt| (contour, receipt))
                })?;
            bridges.push(WallBridge {
                first,
                route: route.to_vec(),
                receipt,
            });
            i = last;
        } else {
            let b = trial.chain[i + 1];
            if trial.clear_chords[i] {
                if !replay.clear_floor_chord(&draft, a, b) {
                    return Err("wall clearance outside air span");
                }
            } else {
                cut(a, b, &mut replay, &mut draft)?;
            }
            i += 1;
        }
    }
    let mut at = trial.chain[i];
    for &point in &run.exit {
        if !replay.clear_floor_chord(&draft, at, point) {
            return Err("wall departure clearance");
        }
        at = point;
    }
    if !draft
        .material
        .residue_cells()
        .eq(trial.material.residue_cells())
    {
        return Err("wall bridge replay changed the trial stock");
    }
    Ok(bridges)
}

pub(super) fn open_lap(wall: &Contour, failure: Block, frame: Frame) -> Contour {
    let first = contour_edges(wall)
        .enumerate()
        .min_by(|(_, (a, b)), (_, (c, d))| {
            // The certificate reports the destination of a failed chord.
            // Prefer that chord to the one departing the same vertex.
            let key = |a, b| {
                (
                    (segment_distance(failure.at, a, b) / frame.tolerance()).round() as i64,
                    (distance(failure.at, b) / frame.tolerance()).round() as i64,
                    frame.key(b),
                )
            };
            key(*a, *b).cmp(&key(*c, *d))
        })
        .map_or(0, |(i, _)| i + 1);
    Contour {
        // Retry the failed chord only from its incoming stretch, as the
        // last chord. A seam or a lead can have caused the original refusal.
        points: wall
            .points
            .iter()
            .copied()
            .cycle()
            .skip(first)
            .take(wall.points.len() + 1)
            .collect(),
        closed: false,
    }
}

pub(super) fn recover_span(
    planner: &mut Planner<'_>,
    span: &Contour,
    remaining: usize,
    minimum_body: f64,
) -> Result<Run, Block> {
    let mut failure = Block {
        at: span.points.first().copied().unwrap_or(planner.field.origin),
        reason: "wall span has no certified approach from cleared stock",
    };
    let finishing = minimum_body == 0.0;
    let scheduled = !arrival::wall_retry(planner);
    let mut narrow = Vec::new();
    if !finishing {
        let mut end = span.points.len().saturating_sub(1);
        let mut length = 0.0;
        for (i, chord) in span.points.windows(2).enumerate().rev() {
            let [a, b] = [chord[0], chord[1]];
            if narrow_strip(planner, a, b) {
                length += distance(a, b);
            } else {
                end = i;
                length = 0.0;
            }
            narrow.push((end, length));
        }
        narrow.reverse();
    }
    for (i, chord) in span.points.windows(2).enumerate() {
        let end = if finishing {
            span.points.len() - 1
        } else {
            let (end, length) = narrow[i];
            if length < minimum_body {
                continue;
            }
            end
        };
        let at = chord[0];
        let backwards = unit(sub(at, chord[1]));
        let approaches: Vec<_> =
            closed::leads(planner, &planner.material, at, backwards, -1.0).collect();
        for (mut route, start) in approaches {
            route.reverse();
            route.dedup_by(|a, b| {
                distance(*a, *b) <= crate::tolerance::chart_roundoff(planner.radius)
            });
            let lead_chords = route.len().saturating_sub(1);
            route.extend_from_slice(&span.points[i + 1..=end]);
            let mut trial =
                match passes::certify_prefix(planner, route, finishing, Join::Lift(None)) {
                    Ok(trial) => trial,
                    Err(block) => {
                        failure = block;
                        continue;
                    }
                };
            if let Some(block) = trial.blocked.take() {
                failure = block;
            }
            if trial.chain.len() <= lead_chords + 1 {
                continue;
            }
            trial.wall_contour_start = Some(lead_chords);
            trial.wall_front_lead = (lead_chords > 0).then_some(lead_chords);
            record_finishing_runs(&mut trial, planner.spacing);
            let over_budget = !planner.finish_budget(&trial);
            let forbidden = trial.chain.windows(2).enumerate().position(|(i, chord)| {
                (i < lead_chords || over_budget)
                    && trial
                        .finish
                        .iter()
                        .any(|finish| chord == [finish.from, finish.to])
            });
            if let Some(i) = forbidden {
                failure = Block {
                    at: trial.chain[i + 1],
                    reason: "wall span exceeds the finishing allowance",
                };
                if i <= lead_chords {
                    continue;
                }
                let prefix = trial.chain[..=i].to_vec();
                let Ok(mut prefix) = passes::certify(planner, prefix, false) else {
                    continue;
                };
                prefix.wall_contour_start = trial.wall_contour_start;
                prefix.wall_front_lead = trial.wall_front_lead;
                trial = prefix;
            }
            if remaining_after_pass(remaining, &trial.material).is_none()
                || trial.clear_chords[lead_chords..].iter().all(|&clear| clear)
            {
                continue;
            }
            let before_wall = passes::certify_travel(planner, &mut trial).unwrap_or(remaining);
            let Some(after_wall) = remaining_after_pass(remaining, &trial.material) else {
                continue;
            };
            if after_wall >= before_wall {
                continue;
            }
            if !has_contiguous_body(&trial, minimum_body) {
                continue;
            }
            arrival::certify_wall_travel(planner, &mut trial);
            if scheduled && let Err(block) = arrival::check(planner, &mut trial) {
                failure = block;
                continue;
            }
            let (ending, exit) = span_exit(planner, &trial);
            return Ok(Run {
                cut: Candidate {
                    trial,
                    endings: Some([start, ending]),
                },
                exit,
                scheduled,
            });
        }
    }
    Err(failure)
}

pub(super) fn has_contiguous_body(trial: &Trial, minimum: f64) -> bool {
    if minimum == 0.0 {
        return true;
    }
    let start = trial.wall_contour_start.unwrap_or_default();
    let mut length = 0.0;
    for (chord, &clear) in trial.chain[start..]
        .windows(2)
        .zip(&trial.clear_chords[start..])
    {
        if clear {
            length = 0.0;
        } else {
            length += distance(chord[0], chord[1]);
            if length >= minimum {
                return true;
            }
        }
    }
    false
}

fn narrow_strip(planner: &Planner<'_>, a: Point, b: Point) -> bool {
    // With climb winding, the left normal points from the exact wall
    // towards the cleared boundary. Test the full chord one stepover in.
    let normal = scale(left(unit(sub(b, a))), planner.step);
    let from = add(a, normal);
    let to = add(b, normal);
    planner.field.legal(from, to) && planner.material.clear_capsule(from, to, planner.radius)
}

pub(super) fn finishing_block(trial: &Trial, at: Point) -> Block {
    Block {
        at: trial.finish.first().map_or(at, |stretch| stretch.to),
        reason: "wall lap exceeds the finishing allowance",
    }
}

fn span_exit(planner: &Planner<'_>, trial: &Trial) -> (Ending, Vec<Point>) {
    let [.., previous, at] = trial.chain.as_slice() else {
        return (Ending::Lift, Vec::new());
    };
    let tangent = unit(sub(*at, *previous));
    for (route, ending) in closed::leads(planner, &trial.material, *at, tangent, 1.0) {
        if route.windows(2).all(|chord| {
            trial
                .material
                .clear_capsule(chord[0], chord[1], passes::travel_radius(planner))
        }) {
            return (ending, route.into_iter().skip(1).collect());
        }
    }
    (Ending::Lift, Vec::new())
}

pub(super) fn from_cleared_wall(
    planner: &mut Planner<'_>,
    run: &Contour,
    finishing: bool,
) -> Result<Run, Block> {
    let Some(&start) = run.points.first() else {
        return Err(Block {
            at: planner.field.origin,
            reason: "empty wall run",
        });
    };
    if !planner.pocket_link_clear(start, start) {
        return Err(Block {
            at: start,
            reason: "no swept-clear station on the wall approach",
        });
    }
    let mut trial =
        passes::certify_prefix(planner, run.points.clone(), finishing, Join::Lift(None))?;
    let refusal = trial.blocked.take();
    let end = trial.chain[trial.chain.len() - 1];
    let cleared = |a, b| {
        planner.legal(a, b)
            && trial
                .material
                .clear_capsule(a, b, passes::travel_radius(planner))
    };
    let backwards = || trial.chain.iter().rev().skip(1).copied().collect();
    let (ending, exit) = if refusal.is_none() && cleared(end, end) {
        (Ending::Cleared, Vec::new())
    } else if let Some(departure) = passes::wall_roll_off(planner, &trial)
        && departure
            .windows(2)
            .all(|chord| cleared(chord[0], chord[1]))
    {
        (Ending::RollOff, departure.into_iter().skip(1).collect())
    } else if trial.chain.windows(2).all(|pair| cleared(pair[1], pair[0])) {
        (Ending::Retrace, backwards())
    } else {
        return Err(refusal.unwrap_or(Block {
            at: end,
            reason: "wall run has no certified return through its swept stock",
        }));
    };
    trial.wall_contour_start = Some(0);
    Ok(Run {
        cut: Candidate {
            trial,
            endings: Some([Ending::Cleared, ending]),
        },
        exit,
        scheduled: false,
    })
}

pub(super) fn coalesce_trial(
    planner: &mut Planner<'_>,
    trial: &mut Trial,
    finishing: bool,
    frame: Frame,
) {
    // The dump and clipping can leave nearly coincident vertices.
    // Coalesce only inside the selected wall run,
    // keeping the approach, departure and live-stock result of the trial.
    let Some(start) = trial.wall_contour_start else {
        return;
    };
    let tolerance = planner.spacing / 2048.0;
    let mut chain = trial.chain.clone();
    loop {
        let remove = (start + 1..chain.len().saturating_sub(1))
            .filter_map(|i| {
                let [a, b, c] = [chain[i - 1], chain[i], chain[i + 1]];
                (distance(a, b).min(distance(b, c)) < tolerance && planner.legal(a, c))
                    .then(|| (segment_distance(b, a, c), frame.key(b), i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let Some((_, _, index)) = remove else {
            break;
        };
        chain.remove(index);
    }
    if chain.len() == trial.chain.len() {
        return;
    }
    if let Ok(mut corrected) = passes::certify_with_join(planner, chain, finishing, trial.join)
        && corrected
            .material
            .residue_cells()
            .eq(trial.material.residue_cells())
    {
        corrected.wall_contour_start = Some(start);
        record_finishing_runs(&mut corrected, planner.spacing);
        if planner.finish_budget(&corrected) {
            *trial = corrected;
        }
    }
}

fn subdivide(wall: &mut Contour, spacing: f64) {
    // The dump can encode a whole face as one chord. Subdivide along
    // that exact chord so the stock replay can separate loaded and
    // cleared stretches without rounding the corners of the offset.
    let points = contour_edges(wall).flat_map(|(a, b)| {
        let count = (distance(a, b) / (2.0 * spacing)).ceil().max(1.0) as usize;
        (0..count).map(move |i| lerp(a, b, i as f64 / count as f64))
    });
    wall.points = points
        .chain(wall.points.last().copied().filter(|_| !wall.closed))
        .collect();
}

pub(super) fn loaded_spans(planner: &Planner<'_>, wall: &Contour) -> Vec<Contour> {
    let edges: Vec<_> = contour_edges(&wall).collect();
    let clear: Vec<_> = edges
        .iter()
        .map(|&(a, b)| {
            planner
                .material
                .clear_capsule(a, b, passes::travel_radius(planner))
        })
        .collect();
    let first_clear = clear.iter().position(|&gap| gap);
    if first_clear.is_none() {
        return vec![wall.clone()];
    }
    // Starting in a cleared chord linearizes the closed contour without
    // choosing a seam in any of its loaded spans.
    let start = if wall.closed {
        first_clear.unwrap_or(0)
    } else {
        0
    };
    let mut spans = Vec::new();
    let mut chain = Vec::new();
    let mut previous_clear = None;
    for (&(a, b), &gap) in edges
        .iter()
        .zip(&clear)
        .cycle()
        .skip(start)
        .take(edges.len() + usize::from(wall.closed))
    {
        if gap {
            previous_clear = planner.pocket_link_clear(a, a).then_some(a);
            if !chain.is_empty() {
                chain.push(b);
                spans.push(Contour {
                    points: std::mem::take(&mut chain),
                    closed: false,
                });
            }
        } else {
            if chain.is_empty() {
                chain.extend(previous_clear.filter(|&p| p != a));
                chain.push(a);
            }
            chain.push(b);
        }
    }
    if !chain.is_empty() {
        spans.push(Contour {
            points: chain,
            closed: false,
        });
    }
    spans
}

pub(super) fn record_finishing_runs(trial: &mut Trial, spacing: f64) {
    let Some(wall_start) = trial.wall_contour_start else {
        return;
    };
    if trial.finish.len() < 2 {
        return;
    }
    let stations: Vec<_> = trial
        .chain
        .windows(2)
        .enumerate()
        .skip(wall_start)
        .filter_map(|(i, chord)| {
            trial
                .finish
                .iter()
                .any(|stretch| chord == [stretch.from, stretch.to])
                .then_some(i)
        })
        .collect();
    for pair in stations.windows(2) {
        let gap = pair[0] + 1..pair[1];
        if gap.is_empty() || trial.clear_chords[gap.clone()].iter().any(|&clear| clear) {
            continue;
        }
        let chords = trial.chain[gap.start..=gap.end].windows(2);
        let length: f64 = chords
            .clone()
            .map(|chord| distance(chord[0], chord[1]))
            .sum();
        // A wall can have several short dump chords per contour station.
        // Keep a measured finishing run contiguous across one station so
        // the allowance covers sub-station variation in the stock samples.
        if length <= spacing {
            trial.finish.extend(chords.map(|chord| Finish {
                from: chord[0],
                to: chord[1],
                length_mm: distance(chord[0], chord[1]),
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_band_backstep_and_duplicate_are_removed_at_any_seam() {
        let fixture = crate::coupons::exact_width_fixture();
        let band = crate::tolerance::band(&fixture.section, fixture.tool_radius);
        let frame = Frame::canonical(
            &fixture.section,
            [0.0; 2],
            [[1.0, 0.0], [0.0, 1.0]],
            fixture.tool_radius,
        );
        let corners = [[-2.0, 0.0], [0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [-2.0, 2.0]];
        let mut dump = corners.to_vec();
        dump.insert(2, [-band / 8.0, band / 2.0]);
        dump.push(corners[0]);
        for _ in 0..dump.len() {
            let points = clean_contour(&dump, band, frame).expect("usable wall");
            assert_eq!(frame.point_key(&points), frame.point_key(&corners));
            dump.rotate_left(1);
        }
    }
}
