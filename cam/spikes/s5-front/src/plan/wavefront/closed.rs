//! Continue a pocket front through wall contact and recover its usable spans.

use super::inventory::mark;
#[path = "closed_distance.rs"]
mod distance_test;
use crate::section::{MoveKind, PassFamily, PathPoint, Point, segments};
pub(super) use distance_test::{Capsule, distance_order, within};

use super::super::{
    Join, MAX_VERTICES, Shape, Trial,
    geometry::{CutChords, add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    material::Material,
};
use super::{
    Block, Contour, Planner, Stats,
    frame::Frame,
    passes::{self, Candidate, Ending},
    poisson::Component,
    remaining_after_pass, split, split_roll, wall,
};

pub(super) const START_LIMIT: usize = 16;

pub(super) fn owns(planner: &Planner<'_>, component: &Component) -> bool {
    planner.reused_entry_chords > 0
        && component
            .points
            .iter()
            .all(|&p| planner.field.enclosed_at(p))
        && has_pocket_wall(planner)
}

fn has_pocket_wall(planner: &Planner<'_>) -> bool {
    let rings = &planner.level.section.centre_domain_polylines;
    let [ring] = rings.as_slice() else {
        return true;
    };
    let perimeter: f64 = segments(rings).map(|(a, b)| distance(a, b)).sum();
    let area = super::super::fronts_pde::area(ring).abs();
    // Preserve the continuous circular lap and the established rail for
    // a standalone channel narrower than one bank advance.
    perimeter - 2.0 * (std::f64::consts::PI * area).sqrt() > planner.material.pitch
        && 2.0 * area > planner.step * perimeter
}

pub(super) fn certify_travel(planner: &mut Planner<'_>, trial: &mut Trial, enclosed: bool) {
    passes::certify_travel(planner, trial);
    if trial.wall_contour_start.is_some() {
        super::arrival::certify_wall_travel(planner, trial);
    }
    if !enclosed {
        return;
    }

    // Check possible stock as well as sampled stock. In a pinched pocket
    // the planning chart and the independent replay can sample opposite
    // sides of a narrow remnant between previously swept chords.
    let radius = planner.radius + super::super::LINK_MARGIN;
    let start = trial.chain[0];
    if matches!(trial.join, Join::ClearRapid | Join::Down)
        && planner.current().is_some_and(|from| {
            std::iter::once(from)
                .chain(trial.return_link.iter().copied())
                .zip(trial.return_link.iter().copied().chain([start]))
                .any(|(a, b)| !planner.field.clear_link(a, b, radius))
        })
    {
        trial.join = Join::Lift(Some(start));
        trial.return_link.clear();
    }
    let Some(last_clear) = trial.clear_chords.iter().rposition(|&clear| clear) else {
        return;
    };
    let mut field = planner.field.clone();
    for (chord, clear) in trial
        .chain
        .windows(2)
        .zip(&mut trial.clear_chords)
        .take(last_clear + 1)
    {
        *clear = *clear && field.clear_link(chord[0], chord[1], radius);
        if !*clear {
            field.stamp(chord[0], chord[1], planner.radius);
        }
    }
}

pub(super) enum Next {
    Runs(Vec<Vec<Point>>),
    Candidate(Candidate, PassFamily),
}

pub(super) fn next(
    planner: &mut Planner<'_>,
    component: &Component,
    frame: Frame,
    remaining: usize,
    stats: &mut Stats,
) -> Option<Result<Next, Block>> {
    mark("closed.next");
    if !owns(planner, component) {
        return None;
    }
    mark("closed.owned");
    let mut failure = Block {
        at: component.seed,
        reason: "no certified pocket front from the live bank",
    };
    let mut bank = component.points.clone();
    bank.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
    let reach = 2.0 * planner.field.pitch;
    let reach_squared = reach * reach;
    for (i, (advance, site)) in [
        (0.45, "closed.level_45"),
        (0.25, "closed.level_25"),
        (0.10, "closed.level_10"),
    ]
    .into_iter()
    .enumerate()
    {
        mark(site);
        // Interior level sets of (R - distance_to_live_stock) / stepover.
        // Cleared centres are the zero boundary. Extrapolate the signed
        // values to reconstruct subcell contours, then clip at the unit
        // boundary on the exact wall. Interpolating across a wall would
        // bend the front back into a lap when the bank touches that wall.
        let iso = planner.radius - advance * planner.step;
        let mut contours: Vec<_> = super::super::contour::trace(&planner.field, iso)
            .iter()
            .flat_map(|c| {
                passes::clip(
                    planner,
                    c,
                    &planner.level.section.centre_domain_polylines,
                    0.0,
                    |a, b| planner.field.legal(a, b),
                )
            })
            .filter(|contour| {
                super::contour_edges(contour).any(|(a, b)| {
                    let capsule = Capsule::new(a, b, reach);
                    let [lo, hi] = capsule.bounds;
                    let first = bank.partition_point(|p| p[0] < lo[0]);
                    let last = bank[first..].partition_point(|p| p[0] <= hi[0]);
                    bank[first..first + last]
                        .iter()
                        .any(|&p| capsule.contains(p, reach, reach_squared))
                })
            })
            .collect();
        let current = planner.current();
        contours.sort_by(|a, b| super::compare_contours(a, b, current, planner.radius, frame));
        if SPLIT_ENABLED && i == 0 {
            match split_contours(planner, &contours, advance, frame, remaining, stats) {
                Ok(sweeps) => return Some(Ok(Next::Runs(sweeps))),
                Err(Some(block)) => failure = block,
                Err(None) => {}
            }
        }
        let mut best = None;
        for contour in contours {
            mark("closed.contour");
            let family = if contour.closed {
                PassFamily::OffsetRing
            } else {
                PassFamily::OneWayOffset
            };
            match prepare(planner, &contour, frame, component, remaining).and_then(
                |(mut candidate, after)| {
                    super::arrival::check(planner, &mut candidate.trial)?;
                    Ok((candidate, after))
                },
            ) {
                Ok((candidate, after)) => {
                    mark("closed.contour_accepted");
                    if best.as_ref().is_none_or(|(prior, _, _)| after < *prior) {
                        best = Some((after, candidate, family));
                    }
                }
                Err(block) => failure = block,
            }
        }
        if let Some((_, candidate, family)) = best {
            mark("closed.advance_selected");
            return Some(Ok(Next::Candidate(candidate, family)));
        }
    }
    if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
        eprintln!(
            "pocket normal advance at {:?}: {}",
            failure.at, failure.reason
        );
    }
    Some(Err(failure))
}

/// `split.rs` stays held at this call site until it shows a gain (run 28:
/// zero strokes on the scored windows with increased residue). Off by default so
/// the default schedule is the verified B+A schedule.
const SPLIT_ENABLED: bool = false;

fn split_contours(
    planner: &mut Planner<'_>,
    contours: &[Contour],
    advance: f64,
    frame: Frame,
    remaining: usize,
    stats: &mut Stats,
) -> Result<Vec<Vec<Point>>, Option<Block>> {
    if contours.is_empty() {
        return Err(None);
    }
    let retract = provisional_retract(planner);
    let limits = split::Limits {
        minimum_length: 2.0 * planner.material.pitch,
        minimum_advance: 0.5 * planner.material.pitch,
        minimum_removal: super::MIN_REMOVED_CELLS,
    };
    let mut failure = None;
    for contour in contours {
        let Some(mut body) = contour.resample(planner.spacing, MAX_VERTICES) else {
            continue;
        };
        body.smooth(3);
        rotate_to_current(&mut body, planner.current(), frame);
        let family = if body.closed {
            PassFamily::OffsetRing
        } else {
            PassFamily::OneWayOffset
        };
        let prior = prior_bodies(planner, family);
        let mut certificate = SplitCertificate {
            planner,
            stats,
            frame,
            family,
            prior,
            remaining,
            sweeps: Vec::new(),
            gaps: Vec::new(),
            trace: crate::spike_flag("S5_TRACE_SPLIT").is_some(),
        };
        split::split(
            &body,
            0..split::chord_count(&body),
            advance * certificate.planner.step,
            &limits,
            &mut certificate,
        );
        if !certificate.sweeps.is_empty() {
            if retract.is_some() {
                mark("split.retract_replaced");
            }
            certificate.planner.stops.extend(certificate.gaps);
            return Ok(certificate.sweeps);
        }
        failure = certificate.gaps.last().copied().or(failure);
    }
    planner.path.extend(retract);
    Err(failure)
}

fn provisional_retract(planner: &mut Planner<'_>) -> Option<PathPoint> {
    let [.., floor, retract] = planner.path.as_slice() else {
        return None;
    };
    if retract.kind != MoveKind::Retract
        || retract.xy() != floor.xy()
        || (floor.z_chart_depth - planner.level.depth).abs() > super::super::EPS
    {
        return None;
    }
    let removed = planner.path.pop();
    super::arrival::rewind_trailing_travel(planner);
    removed
}

fn rotate_to_current(contour: &mut Contour, current: Option<Point>, frame: Frame) {
    if let Some(current) = current.filter(|_| contour.closed)
        && let Some((start, _)) = contour.points.iter().enumerate().min_by(|(_, a), (_, b)| {
            distance_order(current, **a, **b).then_with(|| frame.key(**a).cmp(&frame.key(**b)))
        })
    {
        contour.points.rotate_left(start);
    }
}

struct SplitCertificate<'a, 'level> {
    planner: &'a mut Planner<'level>,
    stats: &'a mut Stats,
    frame: Frame,
    family: PassFamily,
    prior: CutChords,
    remaining: usize,
    sweeps: Vec<Vec<Point>>,
    gaps: Vec<Block>,
    trace: bool,
}

struct SplitRun {
    trial: Trial,
    start: Ending,
    lead_engaged: f64,
    load: Option<super::arrival::SplitLoad>,
}

impl SplitCertificate<'_, '_> {
    fn check_in_family<T>(&mut self, check: impl FnOnce(&mut Planner<'_>) -> T) -> T {
        // Use the same pass-family crossing scope as the existing closed
        // front. Other families still enter the live stock and load checks.
        std::mem::swap(&mut self.planner.cut_chords, &mut self.prior);
        let result = check(self.planner);
        std::mem::swap(&mut self.planner.cut_chords, &mut self.prior);
        result
    }

    fn departure_prefix(
        &mut self,
        body: &[Point],
        allowance: bool,
    ) -> Option<(Trial, Ending, usize)> {
        use split::Certifier;
        let minimum = self.planner.material.pitch;
        let mut probe = self.start(body[0], body[1]).ok()?;
        let mut checkpoint = None;
        let mut length = 0.0;
        for (i, chord) in body[..body.len() - 1].windows(2).enumerate() {
            self.chord(&mut probe, chord[0], chord[1], allowance).ok()?;
            length += distance(chord[0], chord[1]);
            if length >= 2.0 * minimum
                && probe.trial.engaged - probe.lead_engaged >= minimum
                && split_roll::has_clear_departure(self.planner, &probe.trial)
            {
                let mut trial = probe.trial.clone();
                if self
                    .check_in_family(|planner| split_roll::departure(planner, &mut trial))
                    .is_ok()
                {
                    checkpoint = Some((trial, probe.start, i + 1));
                }
            }
        }
        checkpoint
    }
}

impl split::Certifier for SplitCertificate<'_, '_> {
    type Run = SplitRun;

    fn start(&mut self, from: Point, to: Point) -> Result<Self::Run, Block> {
        let (trial, start) =
            self.check_in_family(|planner| split_roll::begin(planner, from, to))?;
        let mut load = super::arrival::split_load(self.planner);
        if let Some(load) = &mut load {
            for chord in trial.chain.windows(2) {
                load.chord(chord[0], chord[1], false)?;
            }
        }
        Ok(SplitRun {
            lead_engaged: trial.engaged,
            trial,
            start,
            load,
        })
    }

    fn chord(
        &mut self,
        run: &mut Self::Run,
        from: Point,
        to: Point,
        allowance: bool,
    ) -> Result<(), Block> {
        if !interior_legal(self.planner, from, to) {
            return Err(Block {
                at: to,
                reason: "centre-domain or protected-stock chord limit",
            });
        }
        // The section certificate precedes the editable trial. If the local
        // guard fails, the section copy is discarded with this run's search.
        if let Some(load) = &mut run.load {
            load.chord(from, to, allowance)?;
        }
        self.check_in_family(|planner| planner.advance(&mut run.trial, to, None, allowance))
            .map_err(|reason| Block { at: to, reason })
    }

    fn emit(
        &mut self,
        mut run: Self::Run,
        body: &[Point],
        guide: &[Point],
        allowance: bool,
    ) -> Result<usize, Block> {
        let at = body[0];
        if run.trial.engaged - run.lead_engaged < self.planner.material.pitch {
            return Err(Block {
                at,
                reason: "certified front run has no sustained cutting",
            });
        }
        let (trial, start, consumed) =
            match self.check_in_family(|planner| split_roll::departure(planner, &mut run.trial)) {
                Ok(()) => (run.trial, run.start, body.len() - 1),
                Err(block) => {
                    let shorter = self.departure_prefix(body, allowance).ok_or(block)?;
                    mark("split.shortened_departure");
                    shorter
                }
            };
        let Candidate { trial, endings } = split_roll::finish(self.planner, trial, start)?;
        if let Some(chord) =
            trial
                .chain
                .windows(2)
                .zip(&trial.clear_chords)
                .find_map(|(chord, &clear)| {
                    (!clear && super::crossings::crosses_prior(self.planner, &self.prior, chord))
                        .then_some(chord)
                })
        {
            mark("split.emitted_crossing_refused");
            return Err(Block {
                at: chord[1],
                reason: "split run crosses a prior pass in the independent section chart",
            });
        }
        let Some(after) = remaining_after_pass(self.remaining, &trial.material) else {
            return Err(Block {
                at,
                reason: "certified front run removes less than the minimum live stock area",
            });
        };
        if let Some([start, end]) = endings {
            self.stats.open_starts.record(start);
            self.stats.open_ends.record(end);
        }
        self.sweeps.push(trial.chain.clone());
        let first = self.planner.pass_tags.len();
        self.planner.commit_as(trial, self.family);
        add_prior_bodies(self.planner, self.family, first, &mut self.prior);
        if self.trace {
            let [a, b] = [guide[0], guide[guide.len() - 1]];
            eprintln!(
                "s5 split level={} window={:.8},{:.8},{:.8},{:.8},{} pass={}..{}",
                self.planner.level.level,
                a[0],
                a[1],
                b[0],
                b[1],
                guide.len(),
                first,
                self.planner.pass_tags.len(),
            );
        }
        self.remaining = after;
        Ok(consumed)
    }

    fn possible_removal(&self, guide: &[Point]) -> usize {
        let [lo, hi] = guide_bounds(guide);
        let centre = lerp(lo, hi, 0.5);
        let radius = self.planner.radius;
        let extent = distance(lo, hi) * 0.5 + radius;
        self.planner
            .material
            .residue_near(centre, extent)
            .filter(|&point| {
                guide
                    .windows(2)
                    .any(|w| segment_distance(point, w[0], w[1]) <= radius)
            })
            .take(super::MIN_REMOVED_CELLS)
            .count()
    }

    fn lower(&mut self, guide: &[Point], advance: f64) -> Vec<Contour> {
        let [lo, hi] = guide_bounds(guide);
        let reach = 2.0 * self.planner.field.pitch + advance;
        let bounds = [lo.map(|axis| axis - reach), hi.map(|axis| axis + reach)];
        let field = &self.planner.field;
        let near_window = |a: Point, b: Point| {
            let middle = lerp(a, b, 0.5);
            let Some((_, heading, parameter)) = guide
                .windows(2)
                .filter_map(|w| {
                    let delta = sub(w[1], w[0]);
                    let length = distance(w[0], w[1]);
                    (length > super::super::EPS).then(|| {
                        let direction = scale(delta, length.recip());
                        let along = dot(sub(middle, w[0]), direction);
                        (
                            segment_distance(middle, w[0], w[1]),
                            direction,
                            along - along.clamp(0.0, length),
                        )
                    })
                })
                .filter(|(separation, _, _)| *separation <= reach)
                .min_by(|a, b| a.0.total_cmp(&b.0))
            else {
                return false;
            };
            parameter.abs() <= self.planner.spacing && dot(sub(b, a), heading) > 0.0
        };
        let mut contours: Vec<_> = super::super::contour::trace_window(
            field,
            bounds,
            self.planner.radius - advance,
            |cell| field.distance[cell],
        )
        .iter()
        .flat_map(|contour| {
            passes::clip(
                self.planner,
                contour,
                &self.planner.level.section.centre_domain_polylines,
                0.0,
                |a, b| field.legal(a, b) && near_window(a, b),
            )
        })
        .filter_map(|contour| contour.resample(self.planner.spacing, MAX_VERTICES))
        .collect();
        let current = self.planner.current();
        contours.sort_by(|a, b| {
            super::compare_contours(a, b, current, self.planner.radius, self.frame)
        });
        for contour in &mut contours {
            contour.smooth(3);
            rotate_to_current(contour, current, self.frame);
        }
        contours
    }

    fn gap(&mut self, block: Block) {
        mark("split.gap");
        self.gaps.push(block);
    }
}

fn guide_bounds(guide: &[Point]) -> [Point; 2] {
    guide.iter().fold([guide[0]; 2], |[lo, hi], p| {
        [
            [lo[0].min(p[0]), lo[1].min(p[1])],
            [hi[0].max(p[0]), hi[1].max(p[1])],
        ]
    })
}

pub(super) fn entry_resolved(
    planner: &Planner<'_>,
    centre: Point,
    radius: f64,
    wall: f64,
    resolved: f64,
) -> bool {
    let needs_wall_contact = has_pocket_wall(planner)
        && planner.field.enclosed_at(centre)
        && planner
            .level
            .section
            .centre_domain_polylines
            .iter()
            .flatten()
            .any(|&p| distance(p, centre) - wall > planner.step);
    if needs_wall_contact {
        wall - radius <= planner.material.pitch
    } else {
        wall - radius <= planner.step
            || planner
                .material
                .clear_capsule(centre, centre, planner.radius + resolved)
    }
}

fn prepare(
    planner: &mut Planner<'_>,
    contour: &Contour,
    frame: Frame,
    component: &Component,
    remaining: usize,
) -> Result<(Candidate, usize), Block> {
    let failure = if contour.closed {
        mark("closed.lap");
        match passes::prepare(planner, contour, false, false, frame) {
            Ok(candidate) => {
                if let Some(after) = remaining_after_pass(remaining, &candidate.trial.material)
                    && {
                        let prior = prior_bodies(planner, PassFamily::OffsetRing);
                        candidate.trial.chain.windows(2).all(|w| {
                            interior_legal(planner, w[0], w[1])
                                && !prior.crosses(w[0], w[1], planner.step)
                        })
                    }
                {
                    mark("closed.lap_accepted");
                    return Ok((candidate, after));
                }
                "closed lap crosses a prior ring or removes too little stock"
            }
            Err(block) => block.reason,
        }
    } else {
        "open pocket front has no certified approach from cleared stock"
    };

    let Some(mut body) = contour.resample(planner.spacing, MAX_VERTICES) else {
        mark("closed.resample_refused");
        return Err(Block {
            at: component.seed,
            reason: failure,
        });
    };
    body.smooth(3);
    prepare_spans(planner, &body, false, false, remaining).map_err(|block| {
        if block.reason == NO_SPAN {
            Block {
                at: component.seed,
                reason: failure,
            }
        } else {
            block
        }
    })
}

const NO_SPAN: &str = "pocket front has no certified loaded span with a cleared arrival";

pub(super) fn prior_bodies(planner: &Planner<'_>, family: PassFamily) -> CutChords {
    let mut chords = CutChords::default();
    add_prior_bodies(planner, family, 0, &mut chords);
    chords
}

fn add_prior_bodies(
    planner: &Planner<'_>,
    family: PassFamily,
    first: usize,
    chords: &mut CutChords,
) {
    for pass in planner
        .pass_tags
        .iter()
        .skip(first)
        .filter(|pass| pass.family == family)
    {
        for index in pass.first_chord..=pass.last_chord {
            if !planner
                .lead_tags
                .iter()
                .any(|tag| (tag.first_chord..=tag.last_chord).contains(&index))
            {
                chords.insert(
                    planner.path[index - 1].xy(),
                    planner.path[index].xy(),
                    planner.step,
                );
            }
        }
    }
}

fn prepare_spans(
    planner: &mut Planner<'_>,
    body: &Contour,
    finishing: bool,
    wall: bool,
    remaining: usize,
) -> Result<(Candidate, usize), Block> {
    mark("closed.spans");
    let family = if wall {
        PassFamily::WallOffset
    } else if body.closed {
        PassFamily::OffsetRing
    } else {
        PassFamily::OneWayOffset
    };
    let prior = prior_bodies(planner, family);
    let n = body.points.len();
    let starts = if body.closed { n } else { n.saturating_sub(1) };
    let stride = starts.div_ceil(START_LIMIT).max(1);
    let mut stations: Vec<_> = (0..starts).step_by(stride).collect();
    if let Some(current) = planner.current().filter(|_| body.closed) {
        stations.sort_by(|&a, &b| distance_order(current, body.points[a], body.points[b]));
    }

    let mut best = None;
    let mut failure = Block {
        at: body.points.first().copied().unwrap_or(planner.field.origin),
        reason: NO_SPAN,
    };
    for i in stations {
        let at = body.points[i];
        let tangent = unit(sub(body.points[(i + 1) % n], at));
        let count = if body.closed { n } else { n - i - 1 };
        let approaches: Vec<_> =
            leads(planner, &planner.material, at, scale(tangent, -1.0), -1.0).collect();
        let mut prefix = None;
        for (mut route, start) in approaches {
            mark("closed.span_approach");
            route.reverse();
            let lead_chords = route.len() - 1;
            // The exporter's lead tag needs two chords. A shorter approach
            // is counted as part of the cutting family.
            if lead_chords == 1 && prior.crosses(route[0], route[1], planner.step) {
                continue;
            }
            // Only the lead varies between these approaches. Prior-body
            // clipping of the shared contour suffix uses the committed path.
            let kept = *prefix.get_or_insert_with(|| {
                body.points
                    .iter()
                    .copied()
                    .cycle()
                    .skip(i)
                    .zip(body.points.iter().copied().cycle().skip(i + 1))
                    .take(count)
                    .take_while(|&(a, b)| !prior.crosses(a, b, planner.step))
                    .count()
            });
            if kept < count {
                mark("closed.span_clipped_at_crossing");
            }
            route.extend(body.points.iter().copied().cycle().skip(i + 1).take(kept));
            let mut trial = match certify_span(planner, route, finishing, wall) {
                Ok(trial) => trial,
                Err(block) => {
                    failure = block;
                    continue;
                }
            };
            if let Some(block) = trial.blocked.take() {
                failure = block;
            }
            if trial.chain.len() <= lead_chords + 1 || (finishing && !planner.finish_budget(&trial))
            {
                continue;
            }
            let Some(after) = remaining_after_pass(remaining, &trial.material) else {
                continue;
            };
            let full = trial.chain.last() == Some(&body.points[(i + count) % n]);
            let (trial, end) = if wall {
                mark("closed.departure_lift");
                (trial, Ending::Lift)
            } else {
                depart(planner, trial, finishing, &prior)
            };
            let mut trial = trial;
            trial.front = true;
            trial.wall_front_lead = (lead_chords > 0).then_some(lead_chords);
            trial.wall_contour_start = wall.then_some(lead_chords);
            if let Err(block) = super::arrival::check(planner, &mut trial) {
                failure = block;
                continue;
            }
            let candidate = Candidate {
                trial,
                endings: Some([start, end]),
            };
            mark("closed.span_accepted");
            if full && end != Ending::Lift && (!body.closed && i == 0) {
                mark("closed.span_full_selection");
                return Ok(span_result(candidate, after));
            }
            if best.as_ref().is_none_or(|(prior, _)| after < *prior) {
                best = Some((after, candidate));
            }
        }
    }
    if best.is_some() {
        mark("closed.span_ranked_selection");
    }
    best.map(|(after, candidate)| span_result(candidate, after))
        .ok_or(failure)
}

fn span_result(candidate: Candidate, body_residue: usize) -> (Candidate, usize) {
    // A lifted ending retains the certified body. A successful roll-off
    // can add cutting chords, so count its stock only on the selected span.
    let after = if candidate
        .endings
        .is_some_and(|ends| ends[1] == Ending::Lift)
    {
        body_residue
    } else {
        candidate.trial.material.residue_cells().count()
    };
    (candidate, after)
}

pub(super) fn interior_legal(planner: &Planner<'_>, a: Point, b: Point) -> bool {
    // Closed banks keep the strict chord check after smoothing and lead-in.
    // The dumped wall runs use the wall certificate's tolerance.
    planner.field.legal(a, b) && planner.field.clears_protected(a, b, planner.radius)
}

pub(super) fn certify_span(
    planner: &mut Planner<'_>,
    mut chain: Vec<Point>,
    finishing: bool,
    wall: bool,
) -> Result<Trial, Block> {
    mark("closed.span_certificate");
    let limit = if wall {
        None
    } else {
        chain
            .windows(2)
            .position(|w| !interior_legal(planner, w[0], w[1]))
            .map(|i| (i + 1, chain[i + 1]))
    };
    if let Some((end, _)) = limit {
        mark("closed.span_clipped_at_wall");
        chain.truncate(end);
    }
    // The caller rejects intersections between distinct cutting passes in
    // this family. Approaches can join the bank across other families, with
    // the complete chain still subject to the live-stock chord certificate.
    let history = std::mem::take(&mut planner.cut_chords);
    let checked = planner.try_chain(chain, Join::Lift(None), finishing, Shape::Front);
    planner.cut_chords = history;
    let mut trial = checked?;
    mark("closed.span_certificate_accepted");
    if let Some((_, at)) = limit {
        trial.blocked.get_or_insert(Block {
            at,
            reason: "centre-domain or protected-stock chord limit",
        });
    }
    Ok(trial)
}

fn depart(
    planner: &Planner<'_>,
    trial: Trial,
    finishing: bool,
    prior: &CutChords,
) -> (Trial, Ending) {
    let end = trial.chain[trial.chain.len() - 1];
    let incoming = unit(sub(end, trial.chain[trial.chain.len() - 2]));
    for (route, kind) in leads(planner, &trial.material, end, incoming, 1.0) {
        mark("closed.departure");
        let mut outgoing = trial.clone();
        if route.windows(2).all(|chord| {
            interior_legal(planner, chord[0], chord[1])
                && !prior.crosses(chord[0], chord[1], planner.step)
        }) && route
            .iter()
            .skip(1)
            .all(|&p| planner.advance(&mut outgoing, p, None, finishing).is_ok())
            && (!finishing || planner.finish_budget(&outgoing))
        {
            mark("closed.departure_accepted");
            return (outgoing, kind);
        }
    }
    (trial, Ending::Lift)
}

pub(super) fn leads<'a>(
    planner: &'a Planner<'_>,
    material: &'a Material,
    start: Point,
    tangent: Point,
    side: f64,
) -> impl Iterator<Item = (Vec<Point>, Ending)> + 'a {
    let clearance = passes::travel_radius(planner);
    let cleared = move |p| material.clear_capsule(p, p, clearance);
    let starts_clear = cleared(start);
    let methods = [
        (0.0, Ending::Tangent),
        (2.0, Ending::RollOff),
        (1.0, Ending::RollOff),
        (0.5, Ending::RollOff),
        (0.25, Ending::RollOff),
    ];
    methods.into_iter().filter_map(move |(radius, kind)| {
        if starts_clear {
            return (kind == Ending::Tangent).then_some((vec![start], Ending::Cleared));
        }
        let radius = radius * planner.radius;
        let normal = scale(left(tangent), side);
        let length = if radius == 0.0 {
            2.0 * planner.radius
        } else {
            std::f64::consts::FRAC_PI_2 * radius
        };
        let samples = (length / (0.5 * planner.spacing)).ceil() as usize;
        let mut route = vec![start];
        let mut previous = start;
        for i in 1..=samples {
            let s = length * i as f64 / samples as f64;
            let next = if radius == 0.0 {
                add(start, scale(tangent, s))
            } else {
                let (sin, cos) = (s / radius).sin_cos();
                add(
                    start,
                    add(
                        scale(tangent, radius * sin),
                        scale(normal, radius * (1.0 - cos)),
                    ),
                )
            };
            if !planner.legal(previous, next) {
                return None;
            }
            route.push(next);
            if cleared(next) {
                return Some((route, kind));
            }
            previous = next;
        }
        None
    })
}

/// A live wall strip can fall between the final field stations. Test exact
/// wall chords after the sampled bank stops, including each side of a corner.
pub(super) fn finish_walls(planner: &mut Planner<'_>, frame: Frame) -> bool {
    if planner.reused_entry_chords == 0 {
        return super::wedge::finish_exterior_rim(planner, frame);
    }
    if !has_pocket_wall(planner) {
        return false;
    }
    mark("closed.pocket_wall_finish");
    let mut budget = super::COMPONENT_ITERATION_LIMIT;
    while budget > 0 && finish_pocket_walls(planner, frame, &mut budget) {}
    false
}

fn finish_pocket_walls(planner: &mut Planner<'_>, frame: Frame, budget: &mut usize) -> bool {
    mark("closed.pocket_wall_round");
    let mut spans = Vec::new();
    let mut tips = Vec::new();
    for mut wall in wall::contours_at_spacing(planner, 0.5 * planner.spacing) {
        let side = super::contour_edges(&wall).find_map(|(a, b)| {
            let p = lerp(a, b, 0.5);
            let offset = scale(left(unit(sub(b, a))), planner.material.pitch);
            let [left, right] = [add(p, offset), sub(p, offset)];
            let [left_legal, right_legal] = [left, right].map(|q| planner.field.legal(q, q));
            (left_legal != right_legal)
                .then_some((left_legal, if left_legal { left } else { right }))
        });
        let Some((forward, inside)) = side else {
            continue;
        };
        if !planner.field.enclosed_at(inside) {
            continue;
        }
        if !forward {
            wall.points.reverse();
        }
        let n = wall.points.len();
        let mut corners: Vec<_> = (0..n)
            .filter(|&i| {
                if !wall.closed && (i == 0 || i + 1 == n) {
                    return true;
                }
                let incoming = unit(sub(wall.points[i], wall.points[(i + n - 1) % n]));
                let outgoing = unit(sub(wall.points[(i + 1) % n], wall.points[i]));
                dot(incoming, outgoing) < std::f64::consts::FRAC_1_SQRT_2
            })
            .collect();
        for &i in &corners {
            if !wall.closed && (i == 0 || i + 1 == n) {
                continue;
            }
            let at = wall.points[i];
            let incoming = unit(sub(at, wall.points[(i + n - 1) % n]));
            let outgoing = unit(sub(wall.points[(i + 1) % n], at));
            if dot(left(incoming), outgoing) > 0.0 {
                tips.push(super::closed_corner::Corner {
                    at,
                    incoming,
                    outgoing,
                });
            }
        }
        if wall.closed {
            if let Some(&first) = corners.first() {
                corners.push(first + n);
            } else {
                corners.extend([0, n]);
            }
        }
        spans.extend(corners.windows(2).map(|pair| {
            Contour {
                points: wall
                    .points
                    .iter()
                    .copied()
                    .cycle()
                    .skip(pair[0])
                    .take(pair[1] - pair[0] + 1)
                    .collect(),
                closed: false,
            }
        }));
    }

    let mut remaining = planner.material.residue_cells().count();
    while *budget > 0 {
        let current = planner.current();
        spans.sort_by(|a, b| super::compare_contours(a, b, current, planner.radius, frame));
        let mut next = None;
        for span in &spans {
            for strip in loaded_strips(planner, span) {
                mark("closed.wall_strip");
                let candidate = prepare_spans(planner, &strip, false, true, remaining)
                    .or_else(|_| {
                        mark("closed.wall_strip_allowance");
                        prepare_spans(planner, &strip, true, true, remaining)
                    })
                    .or_else(|block| {
                        let Some(inset) = inset_straight_strip(planner, &strip) else {
                            return Err(block);
                        };
                        mark("closed.wall_strip_inset");
                        prepare_spans(planner, &inset, false, true, remaining).or_else(|_| {
                            mark("closed.wall_strip_inset_allowance");
                            prepare_spans(planner, &inset, true, true, remaining)
                        })
                    });
                match candidate {
                    Ok((candidate, _)) => {
                        next = Some(candidate);
                        break;
                    }
                    Err(block) if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() => {
                        eprintln!(
                            "pocket terminal wall at {:?}: {} (span {:?} to {:?})",
                            block.at,
                            block.reason,
                            strip.points.first(),
                            strip.points.last()
                        );
                    }
                    Err(_) => {}
                }
            }
            if next.is_some() {
                break;
            }
        }
        let Some(Candidate { mut trial, endings }) = next else {
            break;
        };
        certify_travel(planner, &mut trial, true);
        let Some(after) = remaining_after_pass(remaining, &trial.material) else {
            break;
        };
        mark("closed.wall_strip_committed");
        planner.commit_as(trial, PassFamily::WallOffset);
        *budget -= 1;
        remaining = after;
        if endings.is_some_and(|[_, end]| end == Ending::Lift)
            && let Some(at) = planner.current()
        {
            planner.emit(at, planner.safe_z, crate::section::MoveKind::Retract);
        }
    }
    for span in &spans {
        let Some(&end) = span.points.last() else {
            continue;
        };
        if *budget == 0
            || planner.material.clear_capsule(end, end, planner.radius)
            || !tips
                .iter()
                .any(|tip| distance(tip.at, end) <= planner.material.pitch)
        {
            continue;
        }
        let prior = prior_bodies(planner, PassFamily::WallOffset);
        mark("closed.wall_wedge");
        let run = super::wedge::PreparedRun::new(planner, &span.points);
        let mut outcome = run.certify(planner, false, super::wedge::GapReport::WithTrial);
        if outcome.trial.is_none() {
            mark("closed.wall_wedge_allowance");
            outcome = run.certify(planner, true, super::wedge::GapReport::All);
        }
        if let Some(gap) = outcome.leftover.filter(|gap| gap.area_mm2 > 0.0) {
            planner.stops.push(Block {
                at: gap.location,
                reason: gap.reason,
            });
        }
        if let Some(trial) = outcome.trial
            && trial.chain.windows(2).all(|chord| {
                planner
                    .field
                    .clears_protected(chord[0], chord[1], planner.radius)
                    && !super::crossings::crosses_prior(planner, &prior, chord)
            })
            && let Some(after) = remaining_after_pass(remaining, &trial.material)
        {
            mark("closed.wall_wedge_committed");
            let route = trial.chain.clone();
            planner.commit_as(trial, PassFamily::WallOffset);
            super::wedge::withdraw(planner, &route);
            remaining = after;
            *budget -= 1;
        }
    }
    let before = *budget;
    super::closed_corner::finish(planner, &tips, budget);
    *budget < before
}

fn inset_straight_strip(planner: &Planner<'_>, strip: &Contour) -> Option<Contour> {
    let [first, .., last] = strip.points.as_slice() else {
        return None;
    };
    let band = crate::tolerance::band(&planner.level.section, planner.radius);
    if distance(*first, *last) <= planner.step
        || strip.points.iter().any(|&p| {
            segment_distance(p, *first, *last) > crate::tolerance::chart_roundoff(planner.radius)
        })
    {
        return None;
    }
    let offset = scale(left(unit(sub(*last, *first))), 2.0 * band);
    Some(Contour {
        points: strip
            .points
            .iter()
            .map(|&point| add(point, offset))
            .collect(),
        closed: false,
    })
}

fn loaded_strips(planner: &Planner<'_>, span: &Contour) -> Vec<Contour> {
    let radius = planner.radius;
    let clearance = passes::travel_radius(planner);
    let mut strips = Vec::new();
    let mut points = Vec::new();
    for chord in span.points.windows(2) {
        let [a, b] = [chord[0], chord[1]];
        let normal = scale(left(unit(sub(b, a))), planner.step);
        let p = add(lerp(a, b, 0.5), normal);
        if planner.field.legal(p, p)
            && planner.material.clear_capsule(p, p, radius)
            && !planner.material.clear_capsule(a, b, radius)
            && !planner.material.clear_capsule(a, b, clearance)
        {
            if points.is_empty() {
                points.push(a);
            }
            points.push(b);
        } else if !points.is_empty() {
            strips.push(Contour {
                points: std::mem::take(&mut points),
                closed: false,
            });
        }
    }
    if !points.is_empty() {
        strips.push(Contour {
            points,
            closed: false,
        });
    }
    strips
}
