use std::f64::consts::TAU;

use chipwise_contact::ToolPose;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_toolpath::{MAX_WEAR_RADIUS_MM, MoveKind, PoseSample};

use crate::pipeline::{PlanError, ResolvedPass, resolved_curve};

use super::{
    EntrySelection, EntryStyle, LeadSelection, LeadSide, LeadStyle,
    check::{ANGULAR_EPS, CURVE_EPS, Checks, Motion, at, raised},
};

const LEAD_SCALES: [f64; 3] = [1.0, 0.5, 0.25];
const MAX_ENTRY_TURNS: u32 = 256;

#[derive(Clone, Copy)]
pub(super) struct Lead {
    pub(super) outer: ToolPose,
    pub(super) motion: Option<Motion>,
    pub(super) extension: Option<Motion>,
    pub(super) selection: LeadSelection,
}

impl Lead {
    pub(super) fn motions(self, incoming: bool) -> impl Iterator<Item = Motion> {
        if incoming {
            [self.extension, self.motion]
        } else {
            [self.motion, self.extension]
        }
        .into_iter()
        .flatten()
    }
}

#[derive(Clone, Copy)]
struct EndFrame {
    pose: ToolPose,
    tangent: Unit3,
    side: Unit3,
}

impl EndFrame {
    fn new(pass: &ResolvedPass, incoming: bool) -> Option<Self> {
        let samples = &pass.samples;
        let sample = if incoming {
            samples.first()?
        } else {
            samples.last()?
        };
        let axis = sample.axis.get();
        let travel = |p: &PoseSample| {
            let d = if incoming {
                p.tip - sample.tip
            } else {
                sample.tip - p.tip
            };
            Unit3::new(d - axis * axis.dot(d))
        };
        let curve = if incoming {
            pass.curves.first()
        } else {
            pass.curves.last()
        };
        let tangent = match curve {
            Some(curve) if !matches!(curve, Curve3::Line { .. }) => {
                let t = curve
                    .tangent_at(if incoming { 0.0 } else { curve.length() })
                    .get();
                Unit3::new(t - axis * axis.dot(t))
            }
            _ if incoming => samples.iter().skip(1).find_map(travel),
            _ => samples.iter().rev().skip(1).find_map(travel),
        }?;
        let side = Unit3::new(axis.cross(tangent.get()))?;
        Some(Self {
            pose: at(sample),
            tangent,
            side,
        })
    }

    fn sides(self, sample: &PoseSample, preference: LeadSide) -> [Option<Vec3>; 2] {
        let left = self.side.get();
        match preference {
            LeadSide::Left => [Some(left), None],
            LeadSide::Right => [Some(-left), None],
            LeadSide::Auto => {
                if sample
                    .contact
                    .is_some_and(|c| c.normal.get().dot(left) < 0.0)
                {
                    [Some(-left), Some(left)]
                } else {
                    [Some(left), Some(-left)]
                }
            }
        }
    }

    fn lead(self, style: LeadStyle, size: f64, side: Vec3, incoming: bool) -> Option<Lead> {
        let p = self.pose.tip;
        let u = self.pose.axis.get();
        let t = self.tangent.get();
        let direction = if incoming { -1.0 } else { 1.0 };
        let endpoints = |outer| if incoming { (outer, p) } else { (p, outer) };
        let line = |outer| {
            let (a, b) = endpoints(outer);
            Curve3::line(a, b).ok()
        };
        let curve = match style {
            LeadStyle::TangentArc { radius, .. } | LeadStyle::TangentArcWithLine { radius, .. } => {
                let r = radius * size;
                let side = if matches!(style, LeadStyle::TangentArc { vertical: true, .. }) {
                    u
                } else {
                    side
                };
                let (a, b) = endpoints(p + (t * direction + side) * r);
                Curve3::arc_from_center(a, b, p + side * r, Unit3::new(t.cross(side))?, CURVE_EPS)
                    .ok()
            }
            LeadStyle::TangentLine { length } => line(p + t * (length * size * direction)),
            LeadStyle::PerpendicularLine { length } => line(p + side * (length * size)),
            LeadStyle::Ramp { length, angle } => {
                line(p + (t * direction + u * angle.tan()) * (length * size))
            }
            LeadStyle::Helix { radius, pitch } => {
                let outer = p + u * (size * pitch);
                let (from, to) = endpoints(outer);
                exact_helix(
                    from,
                    to,
                    from + side * (size * radius),
                    Unit3::new(t.cross(side))?,
                    1,
                )
            }
            LeadStyle::None => None,
        }?;
        let motion = Motion {
            axis: self.pose.axis,
            curve,
            kind: MoveKind::Lead,
        };
        let outer_end = |motion: Motion| {
            if incoming {
                motion.start()
            } else {
                motion.end()
            }
        };
        let end = outer_end(motion);
        let extension = if let LeadStyle::TangentArcWithLine { length, .. } = style {
            let outside = end.tip + side * (length * size);
            let (from, to) = if incoming {
                (outside, end.tip)
            } else {
                (end.tip, outside)
            };
            Some(Motion::line(from, to, self.pose.axis, MoveKind::Lead)?)
        } else {
            None
        };
        Some(Lead {
            outer: extension.map_or(end, outer_end),
            motion: Some(motion),
            extension,
            selection: LeadSelection::None,
        })
    }
}

pub(super) fn leads(checks: &Checks<'_, '_, '_>, pass: &ResolvedPass, incoming: bool) -> Vec<Lead> {
    let samples = &pass.samples;
    let sample = if incoming {
        &samples[0]
    } else {
        &samples[samples.len() - 1]
    };
    let wear = pass.info.wear.is_some();
    if pass.info.prepared_entry && !wear {
        return vec![Lead {
            outer: at(sample),
            motion: None,
            extension: None,
            selection: LeadSelection::None,
        }];
    }
    let styles = if incoming {
        &checks.options.lead_in
    } else {
        &checks.options.lead_out
    };
    let mut candidates = Vec::new();
    let mut terminal = LeadSelection::Axial;
    for (index, &style) in styles.iter().enumerate() {
        if style == LeadStyle::None {
            terminal = LeadSelection::None;
            break;
        }
        let Some(frame) = EndFrame::new(pass, incoming) else {
            break;
        };
        for scale in LEAD_SCALES {
            let sides = frame.sides(sample, checks.options.lead_side);
            for side in sides.into_iter().flatten().take(
                if matches!(
                    style,
                    LeadStyle::TangentLine { .. }
                        | LeadStyle::Ramp { .. }
                        | LeadStyle::TangentArc { vertical: true, .. }
                ) {
                    1
                } else {
                    2
                },
            ) {
                if let Some(mut lead) = frame.lead(style, scale, side, incoming)
                    && (!wear || valid_wear_lead(lead, incoming, checks))
                {
                    lead.selection = LeadSelection::Style { index, scale };
                    candidates.push(lead);
                }
            }
        }
    }
    if !wear {
        candidates.push(Lead {
            outer: at(sample),
            motion: None,
            extension: None,
            selection: terminal,
        });
    }
    candidates
}

fn valid_wear_lead(lead: Lead, incoming: bool, checks: &Checks<'_, '_, '_>) -> bool {
    let Some(transition) = lead.extension.or(lead.motion) else {
        return false;
    };
    let delta = transition.curve.end() - transition.curve.start();
    let minimum = if incoming {
        MAX_WEAR_RADIUS_MM
    } else {
        2.0 * MAX_WEAR_RADIUS_MM
    };
    let post_allowance = checks
        .env
        .tolerance
        .share(chipwise_geom::tolerance::ToleranceStage::Post);
    matches!(transition.curve, Curve3::Line { .. })
        && delta.dot(transition.axis.get()).abs() <= CURVE_EPS
        && delta.length() > minimum + post_allowance
}

pub(super) struct Access {
    pub(super) start: ToolPose,
    pub(super) moves: Vec<Motion>,
    pub(super) selection: EntrySelection,
}

pub(super) fn air(checks: &Checks<'_, '_, '_>, pose: ToolPose) -> Result<bool, PlanError> {
    if checks.station_air(pose, checks.options.stock_margin)? {
        return Ok(true);
    }
    // A feed approach may terminate at the stock boundary. Match the swept
    // verifier at that interface, while keeping the configured margin on links.
    checks.station_air(pose, 0.0)
}

pub(super) fn axial_approach(
    checks: &Checks<'_, '_, '_>,
    from: ToolPose,
    to: ToolPose,
    has_previous_motion: bool,
) -> Result<Option<Vec<Motion>>, PlanError> {
    let Some(motion) = Motion::line(from.tip, to.tip, to.axis, MoveKind::Plunge) else {
        return Ok(Some(Vec::new()));
    };
    if checks.approach_stock_clear(motion)? && checks.line_clear(motion)? {
        if checks.options.allow_rapids_inside_stock_bound {
            let clear = checks.rapid_axial_breakpoint(to, from)?;
            let rapid = Motion::line(from.tip, clear.tip, to.axis, MoveKind::Rapid);
            let plunge = Motion::line(clear.tip, to.tip, to.axis, MoveKind::Plunge);
            return Ok(Some(rapid.into_iter().chain(plunge).collect()));
        }
        // The first posted block can start from the controller's tool-change
        // position. Only promote approaches whose start is established in
        // the same linked path.
        let kind =
            if has_previous_motion && checks.options.rapid_air_links && checks.air_rapid(motion)? {
                MoveKind::Rapid
            } else {
                motion.kind
            };
        Ok(Some(vec![Motion { kind, ..motion }]))
    } else {
        Ok(None)
    }
}

pub(super) fn candidates(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    index: usize,
    lead: Option<Lead>,
) -> Result<Vec<Access>, PlanError> {
    let samples = &pass.samples;
    let target = lead.map_or_else(|| at(&samples[0]), |lead| lead.outer);
    let rise = (checks.entry_stock_top(target) + checks.options.stock_margin + 4.0 * CURVE_EPS)
        .max(4.0 * CURVE_EPS);
    let incline_rises = || {
        let mut local = None;
        if checks.options.allow_rapids_inside_stock_bound {
            let upper = raised(target, rise);
            let near = checks.rapid_axial_breakpoint(target, upper)?;
            if near.tip != upper.tip {
                local = Some(near.tip.distance(target.tip).max(4.0 * CURVE_EPS));
            }
        }
        // The axial sweep only suggests a height. The entry and its access
        // still need their own stock and scene checks at each candidate.
        Ok::<_, PlanError>([local, Some(rise)].into_iter().flatten())
    };
    let first_lead = lead.and_then(|lead| lead.extension.or(lead.motion));
    let frame = if let Some(motion) = first_lead {
        let tangent = motion.curve.tangent_at(0.0);
        Unit3::new(target.axis.get().cross(tangent.get())).map(|side| EndFrame {
            pose: target,
            tangent,
            side,
        })
    } else {
        EndFrame::new(pass, true)
    };
    let diameter = 2.0 * checks.env.assembly.cutter().profile().max_radius();
    let mut choices = Vec::new();
    let style = &checks.options.entry[index];
    // The linear portion of the selected lead supplies a checked ramp runway.
    // Other entry styles use the cut endpoint and its frame.
    if lead.is_some()
        && !matches!(
            style,
            EntryStyle::RampAlongPass { .. } | EntryStyle::RampZigzag { .. }
        )
    {
        return Ok(choices);
    }
    let mut add = |path: Vec<Motion>| {
        if let Some(first) = path.first() {
            choices.push(Access {
                start: first.start(),
                moves: path,
                selection: EntrySelection::Style { index },
            });
        }
    };

    match style {
        EntryStyle::Helix {
            radius_fraction,
            ramp_angle,
        } => {
            if let Some(frame) = frame {
                let radius = diameter * radius_fraction;
                let sides = frame.sides(&samples[0], checks.options.lead_side);
                for rise in incline_rises()? {
                    let turns = (rise / (TAU * radius * ramp_angle.tan())).ceil().max(1.0);
                    if turns > f64::from(MAX_ENTRY_TURNS) {
                        continue;
                    }
                    let from = raised(target, rise).tip;
                    for side in sides.into_iter().flatten() {
                        if let Some(curve) = exact_helix(
                            from,
                            target.tip,
                            from + side * radius,
                            Unit3::new(frame.tangent.get().cross(side)).unwrap_or(target.axis),
                            turns as u32,
                        ) {
                            add(vec![Motion {
                                axis: target.axis,
                                curve,
                                kind: MoveKind::Ramp,
                            }]);
                        }
                    }
                }
            }
        }
        EntryStyle::RampAlongPass { ramp_angle } | EntryStyle::RampZigzag { ramp_angle } => {
            if let Some(frame) = frame {
                let travel = first_lead.map_or_else(
                    || {
                        straight_run(
                            pass,
                            frame,
                            checks
                                .env
                                .tolerance
                                .share(chipwise_geom::tolerance::ToleranceStage::Contact),
                        )
                    },
                    |motion| motion.curve.length(),
                );
                for rise in incline_rises()? {
                    let length = rise / ramp_angle.tan();
                    if length <= travel {
                        if let Some(motion) = Motion::line(
                            raised(target, rise).tip + frame.tangent.get() * length,
                            target.tip,
                            target.axis,
                            MoveKind::Ramp,
                        ) {
                            add(vec![motion]);
                        }
                    } else if matches!(style, EntryStyle::RampZigzag { .. }) && travel > CURVE_EPS {
                        let legs = (length / travel / 2.0).ceil().max(1.0) * 2.0;
                        if legs <= f64::from(MAX_ENTRY_TURNS) * 2.0 {
                            let run = length / legs;
                            let points = (0..=legs as u32)
                                .map(|i| {
                                    let axial = rise * (1.0 - f64::from(i) / legs);
                                    let lateral = f64::from(i % 2) * run;
                                    raised(target, axial).tip + frame.tangent.get() * lateral
                                })
                                .collect::<Vec<_>>();
                            add(lines(&points, target.axis, MoveKind::Ramp));
                        }
                    }
                }
            }
        }
        EntryStyle::FromOutsideStock { max_distance } => {
            if let Some(frame) = frame {
                // A section can contain multiple air/stock intervals. Test
                // actual swept access at each deterministic extension.
                for fraction in [0.125, 0.25, 0.5, 1.0] {
                    let outer = target.tip - frame.tangent.get() * (fraction * max_distance);
                    if let Some(motion) =
                        Motion::line(outer, target.tip, target.axis, MoveKind::Ramp)
                    {
                        add(vec![motion]);
                    }
                }
            }
            if checks.options.stock_linking == super::StockLinking::Incoming {
                // Try the shortest station provably outside the enclosure
                // before spending a sweep on ambiguous stations near stock.
                // The ramp and its approach still get their normal checks.
                choices.sort_by_key(|choice| {
                    !checks.station_outside_bound(choice.start, checks.options.stock_margin)
                });
            }
        }
        EntryStyle::Predrilled { points } => {
            for &point in points {
                if (point - target.tip).dot(target.axis.get()).abs() > CURVE_EPS {
                    continue;
                }
                let opening = ToolPose {
                    tip: point,
                    ..target
                };
                let above = raised(
                    opening,
                    (checks.entry_stock_top(opening)
                        + checks.options.stock_margin
                        + 4.0 * CURVE_EPS)
                        .max(checks.options.min_lift_height),
                );
                if let Some(mut approach) = axial_approach(checks, above, opening, false)? {
                    approach.extend(Motion::line(point, target.tip, target.axis, MoveKind::Ramp));
                    add(approach);
                }
            }
        }
        EntryStyle::Plunge => {
            if matches!(
                checks.env.assembly.cutter().shape(),
                CutterShape::Drill { .. }
            ) && let Some(motion) = Motion::line(
                raised(target, rise).tip,
                target.tip,
                target.axis,
                MoveKind::Plunge,
            ) {
                add(vec![motion]);
            }
        }
    }
    Ok(choices)
}

/// Build a ramp whose XY trace stays on a surviving route, including arcs.
pub(super) fn fixture_ramps(checks: &Checks<'_, '_, '_>, pass: &ResolvedPass) -> Vec<Access> {
    let target = at(&pass.samples[0]);
    if !matches!(
        checks.env.assembly.cutter().shape(),
        CutterShape::Flat { .. }
    ) || pass.samples.iter().any(|sample| sample.axis != target.axis)
    {
        return Vec::new();
    }
    let rise = (checks.stock_top(target) + checks.options.stock_margin + 4.0 * CURVE_EPS)
        .max(4.0 * CURVE_EPS);
    let run = rise / 8.0_f64.to_radians().tan();
    let axis = target.axis.get();
    let project = |point: Point3| point - axis * (point - target.tip).dot(axis);
    let mut route = Vec::new();
    let mut length = 0.0;
    for (index, pair) in pass.samples.windows(2).enumerate() {
        let curve = resolved_curve(pass, index, pair);
        let from = project(curve.start());
        let to = project(curve.end());
        if from.distance(to) <= CURVE_EPS {
            continue;
        }
        let level = match curve {
            Curve3::Line { .. } => Curve3::Line { from, to },
            Curve3::Arc { center, normal, .. }
            | Curve3::Helix {
                center,
                normal,
                turns: 0,
                ..
            } if normal.get().cross(axis).length() <= ANGULAR_EPS => Curve3::Arc {
                from,
                to,
                center: project(center),
                normal,
            },
            _ => break,
        };
        let next = level.length();
        if !next.is_finite() || next <= CURVE_EPS {
            break;
        }
        route.push(level);
        length += next;
        if length >= run {
            break;
        }
    }
    let legs = (run / length).ceil().max(1.0);
    if !legs.is_finite() || legs > f64::from(MAX_ENTRY_TURNS) {
        return Vec::new();
    }
    // Try both high-end locations. The fixture may obstruct an axial
    // approach at one end of the runway.
    [legs as u32, legs as u32 + 1]
        .into_iter()
        .filter_map(|legs| fixture_ramp(&route, run / f64::from(legs), rise, legs, target.axis))
        .collect()
}

fn fixture_ramp(route: &[Curve3], run: f64, rise: f64, legs: u32, axis: Unit3) -> Option<Access> {
    let mut remaining = run;
    let mut runway = Vec::new();
    for &curve in route {
        let length = curve.length();
        let end = curve.point_at(remaining.min(length));
        let segment = match curve {
            Curve3::Line { from, .. } => Curve3::Line { from, to: end },
            Curve3::Arc {
                from,
                center,
                normal,
                ..
            } => Curve3::Arc {
                from,
                to: end,
                center,
                normal,
            },
            Curve3::Helix { .. } => return None,
        };
        runway.push(segment);
        remaining -= length;
        if remaining <= CURVE_EPS {
            break;
        }
    }
    let length: f64 = runway.iter().map(Curve3::length).sum();
    if length <= CURVE_EPS {
        return None;
    }
    let mut moves = Vec::new();
    let step = rise / f64::from(legs);
    // Assemble from the cut up to air, then reverse the moves.
    for leg in 0..legs {
        let mut height = f64::from(leg) * step;
        for index in 0..runway.len() {
            let source = if leg % 2 == 0 {
                runway[index]
            } else {
                runway[runway.len() - 1 - index].reversed()
            };
            let start_shift = axis.get() * height;
            height += step * source.length() / length;
            let from = source.start() + start_shift;
            let to = source.end() + axis.get() * height;
            let curve = match source {
                Curve3::Line { .. } => Curve3::Line { from, to },
                Curve3::Arc { center, normal, .. } => Curve3::Helix {
                    from,
                    to,
                    center: center + start_shift,
                    normal,
                    turns: 0,
                },
                Curve3::Helix { .. } => return None,
            };
            if curve.validate(CURVE_EPS).is_err() {
                return None;
            }
            moves.push(Motion {
                axis,
                curve: curve.reversed(),
                kind: MoveKind::Ramp,
            });
        }
    }
    moves.reverse();
    Some(Access {
        start: moves.first()?.start(),
        moves,
        selection: EntrySelection::FixtureRamp,
    })
}

fn straight_run(pass: &ResolvedPass, frame: EndFrame, tolerance: f64) -> f64 {
    let t = frame.tangent.get();
    let u = frame.pose.axis.get();
    let mut length = 0.0;
    for (index, sample) in pass.samples[1..].iter().enumerate() {
        if !matches!(pass.curves.get(index), None | Some(Curve3::Line { .. })) {
            break;
        }
        let d = sample.tip - frame.pose.tip;
        let run = d.dot(t);
        // The candidate stays above the pass even when the guide itself
        // rises along the axis, so avoid assuming that run is already safe.
        if frame.pose.axis.angle_to(&sample.axis) > ANGULAR_EPS
            || run <= length
            || (d - t * run - u * d.dot(u)).length() > tolerance
        {
            break;
        }
        length = run;
    }
    length
}

fn exact_helix(
    from: Point3,
    to: Point3,
    center: Point3,
    normal: Unit3,
    turns: u32,
) -> Option<Curve3> {
    // Keep the original exact canonical endpoints. Curve3 interprets their
    // tolerance-coincident radial projections as an integer number of turns.
    let curve = Curve3::Helix {
        from,
        to,
        center,
        normal,
        turns: turns - 1,
    };
    curve.validate(CURVE_EPS).ok().map(|()| curve)
}

pub(super) fn lines(points: &[Point3], axis: Unit3, kind: MoveKind) -> Vec<Motion> {
    points
        .windows(2)
        .filter_map(|w| Motion::line(w[0], w[1], axis, kind))
        .collect()
}
