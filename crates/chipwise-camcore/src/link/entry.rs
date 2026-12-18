use std::f64::consts::TAU;

use chipwise_contact::ToolPose;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Point3, Unit3, Vec3, tolerance::ToleranceStage};
use chipwise_toolpath::{Feed, MAX_WEAR_RADIUS_MM, MoveKind, PoseSample};

use crate::pipeline::{PlanError, ResolvedPass, resolved_curve};

use super::{
    EntrySelection, EntryStyle, LeadSelection, LeadShape, LeadSide, LeadStyle,
    check::{ANGULAR_EPS, CURVE_EPS, Checks, Motion, at, raised},
    runway::{MAX_RAMP_MOVES, level_runway, ramp_on_runway, skin_ramps},
};

const LEAD_SCALES: [f64; 3] = [1.0, 0.5, 0.25];
const MAX_ENTRY_TURNS: u32 = 256;
/// Height above the skin over a start where a drop beside stock slows from
/// its fast feed to a plunge, in mm.
const AXIAL_SKIN_RESERVE_MM: f64 = 0.2;
/// Halvings in the search for the stock's height under a cutter's core.
const CORE_HALVINGS: usize = 6;
/// Halvings in the search for the lowest height over a start that is over
/// the operation's own cut.
const OWN_COLUMN_HALVINGS: usize = 12;
/// Steps, in mm back from the end of a descent, at which its air may end.
const AIR_STEP_MM: f64 = 0.1;
/// Least time in seconds feeding a whole descent as a link must save
/// before its air is looked for.
const AIR_MIN_SAVING_S: f64 = 0.05;
/// Sweep in radians within which a helix entry turns whole.
const HELIX_SWEEP_EPS: f64 = 1.0e-3;
/// Discs a cutter is read as, from its tip to where it is full width.
const DISC_RINGS: usize = 4;
/// Steps up a cutter's profile in the search for where it is full width.
const RING_STEPS: usize = 64;

#[derive(Clone, Copy)]
pub(super) struct Lead {
    pub(super) outer: ToolPose,
    pub(super) motion: Option<Motion>,
    pub(super) extension: Option<Motion>,
    /// Vertical arc on the outer end of a composed lead.
    pub(super) vertical: Option<Motion>,
    pub(super) selection: LeadSelection,
}

impl Lead {
    /// Does this preserve the requested lead, including a deliberate choice
    /// to omit it? A shortened lead or a different shape is a fallback.
    pub(super) fn requested(self, styles: &[LeadStyle]) -> bool {
        let Some(&wanted) = styles.first().filter(|s| **s != LeadStyle::None) else {
            return self.motion.is_none();
        };
        match self.selection {
            LeadSelection::Style {
                index: 0,
                scale: 1.0,
            } => true,
            // A strategy may also offer its original horizontal shape
            // with a turn up off the floor. Retain every other dimension.
            LeadSelection::Style { index, scale: 1.0 } => matches!(
                (wanted, styles.get(index)),
                (LeadStyle::Shape(shape), Some(LeadStyle::Shape(raised)))
                    if shape.vertical_radius == 0.0 && raised.vertical_radius > 0.0
                        && *raised == LeadShape { vertical_radius: raised.vertical_radius, ..shape }
            ),
            _ => false,
        }
    }

    pub(super) fn motions(self, incoming: bool) -> impl Iterator<Item = Motion> {
        if incoming {
            [self.vertical, self.extension, self.motion]
        } else {
            [self.motion, self.extension, self.vertical]
        }
        .into_iter()
        .flatten()
    }

    /// The lateral motion farthest from the cut.
    pub(super) fn outermost(self) -> Option<Motion> {
        self.vertical.or(self.extension).or(self.motion)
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
                // A normal square to the side, as at the start of a pass
                // on a symmetric profile, prefers neither. The roundoff of
                // the frame it was found in must not pick one.
                if sample
                    .contact
                    .is_some_and(|c| c.normal.get().dot(left) < -ANGULAR_EPS)
                {
                    [Some(-left), Some(left)]
                } else {
                    [Some(left), Some(-left)]
                }
            }
        }
    }

    fn lead(self, style: LeadStyle, size: f64, side: Vec3, incoming: bool) -> Option<Lead> {
        if let LeadStyle::Shape(shape) = style {
            return self.shaped(shape, size, side, incoming);
        }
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
            LeadStyle::Shape(_) | LeadStyle::None => None,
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
            vertical: None,
            selection: LeadSelection::None,
        })
    }

    fn shaped(self, shape: LeadShape, size: f64, side: Vec3, incoming: bool) -> Option<Lead> {
        let [arc, line, vertical] = super::lead::curves(
            shape,
            size,
            self.pose.tip,
            self.tangent.get(),
            side,
            self.pose.axis.get(),
            incoming,
        )?
        .map(|curve| {
            curve.map(|curve| Motion {
                axis: self.pose.axis,
                curve,
                kind: MoveKind::Lead,
            })
        });
        // Without an arc the line is the motion that meets the cut.
        let (motion, extension) = if arc.is_some() {
            (arc, line)
        } else {
            (line, None)
        };
        let outer = vertical.or(extension).or(motion)?;
        Some(Lead {
            outer: if incoming { outer.start() } else { outer.end() },
            motion,
            extension,
            vertical,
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
            vertical: None,
            selection: LeadSelection::None,
        }];
    }
    let styles = if incoming {
        &checks.options.leads.inbound
    } else {
        &checks.options.leads.outbound
    };
    let mut candidates = Vec::new();
    let mut terminal = LeadSelection::Axial;
    for (index, &style) in styles.iter().enumerate() {
        // Wear compensation changes on a straight move in the cut plane.
        let style = match style {
            LeadStyle::Shape(shape) if wear => LeadStyle::Shape(LeadShape {
                vertical_radius: 0.0,
                ..shape
            }),
            style => style,
        };
        if style == LeadStyle::None {
            terminal = LeadSelection::None;
            break;
        }
        let Some(frame) = EndFrame::new(pass, incoming) else {
            break;
        };
        for scale in LEAD_SCALES {
            let sides = frame.sides(sample, checks.options.leads.side);
            for side in sides.into_iter().flatten().take(
                if matches!(
                    style,
                    LeadStyle::TangentLine { .. }
                        | LeadStyle::Ramp { .. }
                        | LeadStyle::TangentArc { vertical: true, .. }
                ) || matches!(style, LeadStyle::Shape(shape) if shape.radius == 0.0 && !shape.perpendicular)
                {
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
    let split = if incoming {
        pass.split_before
    } else {
        pass.split_after
    };
    if !wear
        && (!checks.options.leads.require_lateral
            || split.is_some_and(crate::pipeline::SplitReason::at_obstacle))
    {
        candidates.push(Lead {
            outer: at(sample),
            motion: None,
            extension: None,
            vertical: None,
            selection: terminal,
        });
    }
    candidates
}

fn valid_wear_lead(lead: Lead, incoming: bool, checks: &Checks<'_, '_, '_>) -> bool {
    let Some(transition) = lead.outermost() else {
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

impl Access {
    pub(super) fn descent(
        &self,
        checks: &Checks<'_, '_, '_>,
        approach: Vec<Motion>,
    ) -> Result<Vec<Motion>, PlanError> {
        if self.selection == EntrySelection::RampToDrop {
            // The entire column already has its travel proof and feed.
            // Keep the short wall approach at its checked ramp feed.
            let mut moves = through_air(checks, approach)?;
            moves.extend_from_slice(&self.moves);
            return Ok(moves);
        }
        through_air(
            checks,
            approach.into_iter().chain(self.moves.iter().copied()),
        )
    }
}

pub(super) fn air(checks: &Checks<'_, '_, '_>, pose: ToolPose) -> Result<bool, PlanError> {
    if checks.station_air(pose, checks.options.stock.margin)? {
        return Ok(true);
    }
    // A feed approach may terminate at the stock boundary. Match the swept
    // verifier at that interface, while keeping the configured margin on links.
    checks.station_air(pose, 0.0)
}

pub(super) fn axial_motion(
    checks: &Checks<'_, '_, '_>,
    from: ToolPose,
    to: ToolPose,
) -> Option<Motion> {
    // Down a column this operation has already cut there is nothing to
    // plunge into: the descent is fed as a lead, as a withdrawal up it is.
    let fed = if checks.over_own_cut(to) {
        MoveKind::Lead
    } else {
        MoveKind::Plunge
    };
    Motion::line(from.tip, to.tip, to.axis, fed)
}

pub(super) fn axial_approach(
    checks: &Checks<'_, '_, '_>,
    from: ToolPose,
    to: ToolPose,
    has_previous_motion: bool,
) -> Result<Option<Vec<Motion>>, PlanError> {
    let Some(motion) = axial_motion(checks, from, to) else {
        return Ok(Some(Vec::new()));
    };
    let fed = motion.kind;
    // The first approach of a path splits like any other. Its rapid part
    // starts at the top of this same column, where the post has already
    // positioned the tool, as it does for the hole strategies that have
    // always rapid-positioned their first approach.
    if !checks.options.stock.allow_rapids_inside_stock_bound {
        // Check the fed remainder and the scene first; only then prove the
        // rapid part, with the rapid margin.
        let split = |clear: ToolPose| {
            Motion::line(from.tip, clear.tip, to.axis, MoveKind::Rapid)
                .zip(Motion::line(clear.tip, to.tip, to.axis, fed))
        };
        let proposed = checks.axial_breakpoint(to, from, false)?;
        if proposed.tip != from.tip
            && let Some((_, plunge)) = split(proposed)
            && checks.stock_clear(plunge, false, 0.0)?
            && checks.line_clear(motion)?
        {
            // The proof may settle on a higher split than the height read
            // proposed. Its longer fed part is then checked as well.
            let proved = checks.axial_breakpoint(to, from, true)?;
            if proved.tip != from.tip
                && let Some((rapid, plunge)) = split(proved)
                && (proved.tip == proposed.tip || checks.stock_clear(plunge, false, 0.0)?)
            {
                return Ok(Some(vec![rapid, plunge]));
            }
        }
    }
    if checks.stock_clear(motion, false, 0.0)? && checks.line_clear(motion)? {
        if checks.options.stock.allow_rapids_inside_stock_bound {
            let clear = checks.rapid_axial_breakpoint(to, from)?;
            let rapid = Motion::line(from.tip, clear.tip, to.axis, MoveKind::Rapid);
            let plunge = Motion::line(clear.tip, to.tip, to.axis, MoveKind::Plunge);
            return Ok(Some(rapid.into_iter().chain(plunge).collect()));
        }
        // The first posted block can start from the controller's tool-change
        // position. Only promote approaches whose start is established in
        // the same linked path.
        let kind = if has_previous_motion
            && checks.options.transfers.rapid_air_links
            && checks.air_rapid(motion)?
        {
            MoveKind::Rapid
        } else {
            motion.kind
        };
        Ok(Some(vec![Motion { kind, ..motion }]))
    } else {
        Ok(None)
    }
}

/// Feed the proven clear prefix of a checked descent as a link. Keep the
/// plunge or ramp feed from the point where the approach loses its
/// non-cutting travel margin.
pub(super) fn through_air(
    checks: &Checks<'_, '_, '_>,
    moves: impl IntoIterator<Item = Motion>,
) -> Result<Vec<Motion>, PlanError> {
    let mut moves = moves.into_iter();
    let mut out = Vec::new();
    // Without a stock model nothing is known to be air.
    if checks.entry_screen.is_some() || checks.virtual_stock {
        out.extend(moves);
        return Ok(out);
    }
    for motion in moves.by_ref() {
        match motion.kind {
            MoveKind::Rapid | MoveKind::Link => out.push(motion),
            MoveKind::Plunge | MoveKind::Ramp => {
                let air = air_length(checks, motion)?;
                let length = motion.curve.length();
                if air >= length - CURVE_EPS {
                    out.push(Motion {
                        kind: MoveKind::Link,
                        ..motion
                    });
                    continue;
                }
                match split(motion.curve, air) {
                    Some((above, below)) => out.extend([
                        Motion {
                            curve: above,
                            kind: MoveKind::Link,
                            ..motion
                        },
                        Motion {
                            curve: below,
                            ..motion
                        },
                    ]),
                    None => out.push(motion),
                }
                break;
            }
            _ => {
                out.push(motion);
                break;
            }
        }
    }
    out.extend(moves);
    Ok(out)
}

/// A circumscribed cylinder mesh has arbitrary angular phase. Promote a
/// straight prefix over intact round stock only when the same promotion
/// works for *every* phase. For each band, try the end caps and a radial
/// separating plane at the closest point of its swept centre line. The
/// actual sweep is still required. Other models keep their own stock proof.
fn phase_independent_air(
    checks: &Checks<'_, '_, '_>,
    curve: Curve3,
    tool: Unit3,
    margin: f64,
) -> bool {
    let (
        Some(stock),
        Some(chipwise_stockview::StockBlank::Cylinder { start, end, .. }),
        Curve3::Line { from, to },
    ) = (checks.stock, checks.stock_blank, curve)
    else {
        return true;
    };
    let Some(axis) = Unit3::new(end - start) else {
        return false;
    };
    let support = |n| stock.source.cylinder_support(from, n);
    let Some(cap) = support(axis) else {
        return true;
    };
    let travel = to - from;
    let radial = |v: Vec3| v - axis.get() * v.dot(axis.get());
    let delta = radial(travel);
    checks.bands.iter().all(|band| {
        let clears = |n: Unit3, height: f64| {
            let along = tool.get().dot(n.get());
            let bottom = (along * band.z_low).min(along * band.z_high)
                + travel.dot(n.get()).min(0.0)
                - band.r_max * tool.get().cross(n.get()).length();
            bottom > height + margin
        };
        if clears(axis, cap) || support(-axis).is_some_and(|height| clears(-axis, height)) {
            return true;
        }
        let at = radial(from - start + tool.get() * band.z_low.midpoint(band.z_high));
        let t = if delta.length_squared() > 0.0 {
            (-at.dot(delta) / delta.length_squared()).clamp(0., 1.)
        } else {
            0.
        };
        Unit3::new(at + delta * t)
            .is_some_and(|n| support(n).is_some_and(|height| clears(n, height)))
    })
}

/// Length of the start of a fed move proved clear by the approach travel
/// margin. The live height field proposes it; a stock sweep proves it.
fn air_length(checks: &Checks<'_, '_, '_>, motion: Motion) -> Result<f64, PlanError> {
    let length = motion.curve.length();
    // A promoted prefix is a non-cutting link. Keep it outside both the
    // stock model's uncertainty and the downstream motion error, even
    // when the finishing operation itself can feed right to the boundary.
    let margin = checks.approach_travel_margin();
    // Not worth the proofs where the whole move fed as a link would save
    // next to nothing.
    let kind = motion.kind;
    let skip = move |feeds: crate::pipeline::MoveFeeds| {
        let minutes = |kind| match feeds.for_kind(kind) {
            Feed::PerMinute(feed) if feed > 0.0 => length / feed,
            _ => 0.0,
        };
        60.0 * (minutes(kind) - minutes(MoveKind::Link)) < AIR_MIN_SAVING_S
    };
    let skipped = skip(checks.job.feeds);
    if let Some(log) = &checks.options.runtime.timing_log {
        log.keep(move |now| skip(now) == skipped);
    }
    if skipped {
        return Ok(0.0);
    }
    let profile = checks.env.assembly.cutter().profile();
    let radius = profile.max_radius();
    let mut proposed = length;
    if let Some(live) = checks.live {
        // A rounded end stands clear of stock beside it that is higher
        // than its tip, so the cutter is read as stacked discs up to where
        // it reaches its full radius.
        let (low, high) = profile.z_range();
        let full = (0..=RING_STEPS)
            .map(|step| low + (high - low) * step as f64 / RING_STEPS as f64)
            .find(|&z| {
                profile
                    .radius_at(z)
                    .is_some_and(|r| r >= radius - CURVE_EPS)
            })
            .unwrap_or(low);
        let mut rings: Vec<_> = (0..=DISC_RINGS)
            .map(|ring| low + (full - low) * ring as f64 / DISC_RINGS as f64)
            .filter_map(|z| Some((z - low, profile.radius_at(z)?)))
            .collect();
        // For a flat end every ring is the same disc at the same height.
        rings.dedup();
        let step = (0.25 * radius).clamp(0.05, 0.5);
        let samples = (length / step).ceil().max(1.0) as usize;
        let clear = |s: f64| {
            let pose = ToolPose {
                tip: motion.curve.point_at(s),
                axis: motion.axis,
            };
            rings.iter().all(|&(height, ring)| {
                live.below_disc(pose.tip, pose.axis, ring + margin, height - margin)
            })
        };
        proposed = 0.0;
        for i in 0..=samples {
            let s = length * i as f64 / samples as f64;
            if !clear(s) {
                break;
            }
            proposed = s;
        }
    }
    // The air ends a whole number of steps before the end of the move. The
    // stock proves each trial, and from wherever the height field's guess
    // starts the search ends on the fewest proved steps, so the answer
    // does not depend on how the field's grid lies under the move.
    // A rigid transform can round a whole number of steps down by
    // an ulp. Include a boundary trial in either frame. The swept proof
    // below still applies the full physical margin at the actual station.
    let steps = (length - margin) / AIR_STEP_MM;
    let last = (steps + 32.0 * f64::EPSILON * steps.abs().max(1.0)).floor();
    if last < 0.0 {
        return Ok(0.0);
    }
    let last = last as i64;
    let air = |step: i64| length - step as f64 * AIR_STEP_MM;
    let proved = |step: i64| -> Result<bool, PlanError> {
        let above = if step == 0 {
            Some(motion.curve)
        } else {
            split(motion.curve, air(step)).map(|(above, _)| above)
        };
        match above {
            Some(curve) if !phase_independent_air(checks, curve, motion.axis, margin) => Ok(false),
            Some(curve) => checks.stock_clear(
                Motion {
                    curve,
                    kind: MoveKind::Link,
                    ..motion
                },
                false,
                margin,
            ),
            None => Ok(false),
        }
    };
    // Fewer steps prove only if more do. `clear` is proved and `blocked`
    // is not, with -1 standing for no step at all.
    let first = (((length - proposed) / AIR_STEP_MM).ceil() as i64).clamp(0, last);
    let (mut clear, mut blocked);
    let mut reach = 1;
    if proved(first)? {
        clear = first;
        loop {
            let trial = clear - reach;
            if trial < 0 {
                blocked = -1;
                break;
            }
            if !proved(trial)? {
                blocked = trial;
                break;
            }
            clear = trial;
            reach *= 2;
        }
    } else {
        blocked = first;
        loop {
            let trial = (blocked + reach).min(last);
            if trial == blocked {
                return Ok(0.0);
            }
            if proved(trial)? {
                clear = trial;
                break;
            }
            blocked = trial;
            reach *= 2;
        }
    }
    while clear - blocked > 1 {
        let middle = blocked + (clear - blocked) / 2;
        if proved(middle)? {
            clear = middle;
        } else {
            blocked = middle;
        }
    }
    Ok(air(clear))
}

/// A curve cut in two at arc length `s`, or `None` where either part would
/// not be a valid curve.
pub(super) fn split(curve: Curve3, s: f64) -> Option<(Curve3, Curve3)> {
    let length = curve.length();
    if !(CURVE_EPS..length - CURVE_EPS).contains(&s) {
        return None;
    }
    let middle = match curve {
        // Coordinates the line does not change stay exactly as they are.
        Curve3::Line { from, to } => from + (to - from) * (s / length),
        _ => curve.point_at(s),
    };
    let (above, below) = match curve {
        Curve3::Line { from, to } => (
            Curve3::Line { from, to: middle },
            Curve3::Line { from: middle, to },
        ),
        Curve3::Arc {
            from,
            to,
            center,
            normal,
        } => (
            Curve3::Arc {
                from,
                to: middle,
                center,
                normal,
            },
            Curve3::Arc {
                from: middle,
                to,
                center,
                normal,
            },
        ),
        Curve3::Helix {
            from,
            to,
            center,
            normal,
            ..
        } => {
            let sweep = curve.sweep()?;
            // A constant pitch shares the sweep as it shares the length.
            let turns = |part: f64| ((part / TAU).ceil() - 1.0).max(0.0) as u32;
            let first = sweep * s / length;
            let axis = normal.get();
            (
                Curve3::Helix {
                    from,
                    to: middle,
                    center,
                    normal,
                    turns: turns(first),
                },
                Curve3::Helix {
                    from: middle,
                    to,
                    center: center + axis * (middle - center).dot(axis),
                    normal,
                    turns: turns(sweep - first),
                },
            )
        }
    };
    // A part whose ends a tolerance apart would read as a whole turn more
    // or less is not split.
    let whole = |part: &Curve3, expected: f64| {
        part.validate(CURVE_EPS).is_ok()
            && (part.length() - expected).abs() <= 1e-6 * length.max(1.0)
    };
    (whole(&above, s) && whole(&below, length - s)).then_some((above, below))
}

/// A straight fed drop onto the start of a pass that stands beside stock:
/// a wall that still carries its allowance, or the next row's uncut band.
/// No station there is open air below the top of that stock, so the tool
/// starts above it and feeds down. The cutter inside its outer rim is
/// proved clear of stock down to the skin over the start, so only the rim
/// shaves on the way, and the last of the drop is a plunge through the skin.
pub(super) fn drop_beside_stock(
    checks: &Checks<'_, '_, '_>,
    target: ToolPose,
) -> Result<Option<Access>, PlanError> {
    let radius = checks.env.assembly.cutter().profile().max_radius();
    // A small cutter gives up two fifths of its radius at the most.
    let rim = checks
        .options
        .transfers
        .drop_beside_stock_rim
        .min(0.4 * radius);
    let Some(live) = checks.live.filter(|_| rim > 0.0) else {
        return Ok(None);
    };
    let Some(over_cutter) = checks.live_top(target, radius) else {
        return Ok(None);
    };
    let core = radius - rim;
    let tolerance = checks.env.tolerance.total();
    let start = over_cutter.max(0.0) + checks.live_reserve();
    let axis = target.axis.get();
    let top = target.tip + axis * start;
    let over_core = match live.top_inside_disc(target.tip, target.axis, core) {
        Some(height) => height.max(0.0),
        // The height field is too coarse to have samples wholly inside
        // this core. Ask the stock itself for the lowest height it proves
        // the core clear down to.
        None => {
            let proved =
                |height: f64| live.excludes_axial_cylinder(target.tip + axis * height, top, core);
            let (mut clear, mut blocked) = (start, 0.0);
            for _ in 0..CORE_HALVINGS {
                let middle = 0.5 * (clear + blocked);
                if proved(middle) {
                    clear = middle;
                } else {
                    blocked = middle;
                }
            }
            clear
        }
    };
    let skin = over_core + tolerance + AXIAL_SKIN_RESERVE_MM;
    // Nothing to gain where the stock beside the start is no higher than
    // the skin over it: the ordinary entries start that low already.
    if start - skin <= checks.live_reserve() {
        return Ok(None);
    }
    let above_skin = target.tip + axis * skin;
    if !live.excludes_axial_cylinder(above_skin, top, core) {
        return Ok(None);
    }
    let moves: Vec<_> = [
        Motion::line(top, above_skin, target.axis, MoveKind::Ramp),
        Motion::line(above_skin, target.tip, target.axis, MoveKind::Plunge),
    ]
    .into_iter()
    .flatten()
    .collect();
    Ok(moves.first().map(|first| Access {
        start: first.start(),
        moves: moves.clone(),
        selection: EntrySelection::DropBesideStock,
    }))
}

/// The zero wall-engagement case of a fed drop. A short row beside an
/// obstacle may have no runway even when only the finishing skin remains.
/// The drop starts in air and is no deeper than that skin plus tolerance.
pub(super) fn drop_through_skin(
    checks: &Checks<'_, '_, '_>,
    target: ToolPose,
    pass: u32,
) -> Result<Option<Access>, PlanError> {
    let Some(stock) = checks.finish_stock else {
        return Ok(None);
    };
    let limits = stock.limits_for(pass);
    if checks.options.transfers.drop_beside_stock_rim <= 0.0
        || checks.options.stock.finish_wall
        || limits.skin_mm <= 0.0
        || !matches!(
            checks.env.assembly.cutter().shape(),
            CutterShape::Flat { .. } | CutterShape::Bull { .. }
        )
    {
        return Ok(None);
    }
    let start = raised(target, limits.skin_mm + checks.env.tolerance.total());
    let Some(drop) = Motion::line(start.tip, target.tip, target.axis, MoveKind::Plunge) else {
        return Ok(None);
    };
    if checks.station_air(start, 0.0)? && stock.link_clear(drop.curve, drop.axis, pass)? {
        return Ok(Some(Access {
            start,
            moves: vec![drop],
            selection: EntrySelection::DropThroughSkin,
        }));
    }
    Ok(None)
}

/// A drop down a column this operation has already cut over the start of a
/// pass, with a plunge through only the uncut material below that column.
/// The access starts at the lowest height over the start that is over one
/// of the operation's own cuts, so the approach to it feeds down cut space.
pub(super) fn drop_down_own_column(
    checks: &Checks<'_, '_, '_>,
    target: ToolPose,
) -> Option<Access> {
    let cutter = checks.env.assembly.cutter();
    if checks.options.transfers.drop_beside_stock_rim <= 0.0
        || !matches!(
            cutter.shape(),
            CutterShape::Flat { .. }
                | CutterShape::Ball { .. }
                | CutterShape::Bull { .. }
                | CutterShape::Drill { .. }
        )
    {
        return None;
    }
    let axis = target.axis.get();
    let over = |height: f64| {
        checks.over_own_cut(ToolPose {
            tip: target.tip + axis * height,
            axis: target.axis,
        })
    };
    // An unsupported plunge deeper than the cutter is wide loads its end
    // like a drill's; one diameter is a conservative bound.
    let deepest = 2.0 * cutter.profile().max_radius();
    if over(0.0) || !over(deepest) {
        return None;
    }
    // Over a cut at one height is over it at every height above.
    let (mut covered, mut uncovered) = (deepest, 0.0);
    for _ in 0..OWN_COLUMN_HALVINGS {
        let middle = 0.5 * (covered + uncovered);
        if over(middle) {
            covered = middle;
        } else {
            uncovered = middle;
        }
    }
    let start = target.tip + axis * covered;
    let plunge = Motion::line(start, target.tip, target.axis, MoveKind::Plunge)?;
    Some(Access {
        start: ToolPose {
            tip: start,
            axis: target.axis,
        },
        moves: vec![plunge],
        selection: EntrySelection::DropDownOwnColumn,
    })
}

fn outside_offsets(maximum: f64) -> impl Iterator<Item = f64> {
    [0.125, 0.25, 0.5, 1.0]
        .into_iter()
        .map(move |scale| scale * maximum)
}

pub(super) fn candidates(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    index: usize,
    lead: Option<Lead>,
) -> Result<Vec<Access>, PlanError> {
    let limits = checks
        .finish_stock
        .map(|stock| stock.limits_for(pass.info.id));
    let samples = &pass.samples;
    let target = lead.map_or_else(|| at(&samples[0]), |lead| lead.outer);
    let stock_top = checks.entry_stock_top(target) + 4.0 * CURVE_EPS;
    // The top of an entry is where travel arrives over the stock.
    let rise = (stock_top + checks.travel_margin(checks.options.stock.margin)).max(4.0 * CURVE_EPS);
    let cutter_radius = checks.env.assembly.cutter().profile().max_radius();
    let slope = |angle: f64| angle.tan();
    let ramp_rises = |footprint: &dyn Fn(f64) -> Option<f64>| {
        // Candidate descent heights above the entry, lowest first; the global
        // rise from the stock enclosure is always last. Finishing tries a fed
        // descent in local air before committing to a long ramp. The live
        // stock under the entry's own footprint proposes the height just
        // above it: `footprint` gives the stock top above the target under
        // an entry that descends the given rise. Each height only proposes
        // an entry: the caller still sweeps the descent and its access
        // against stock and scene.
        let mut heights = Vec::with_capacity(6);
        if let Some(limits) = limits {
            let top = stock_top.max(4.0 * CURVE_EPS);
            let tolerance = checks.env.tolerance;
            heights.extend([
                tolerance.share(ToleranceStage::Contact).min(top),
                (limits.skin_mm + tolerance.total()).min(top),
                top,
            ]);
        }
        let reserve = checks.live_reserve();
        let mut live = footprint(0.0).map(|top| top.max(0.0) + reserve);
        // A longer descent covers more ground, which can stand higher.
        for _ in 0..4 {
            let Some(height) = live else { break };
            match footprint(height).map(|top| top.max(0.0) + reserve) {
                Some(next) if next > height + CURVE_EPS => live = Some(next),
                _ => break,
            }
        }
        if let Some(height) = live {
            heights.push(height.max(4.0 * CURVE_EPS));
        } else {
            // Without a height field, probe the column over the target.
            let upper = raised(target, rise);
            let near = checks.axial_breakpoint(target, upper, false)?;
            if near.tip != upper.tip {
                heights.push(near.tip.distance(target.tip).max(4.0 * CURVE_EPS));
            }
        }
        heights.retain(|&height| height < rise);
        heights.sort_by(f64::total_cmp);
        heights.dedup_by(|later, earlier| *later <= *earlier);
        heights.push(rise);
        Ok::<_, PlanError>(heights)
    };
    let first_lead = lead.and_then(Lead::outermost);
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
    let style = &checks.options.entry.styles[index];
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
                let sides = frame.sides(&samples[0], checks.options.leads.side);
                let mut helices = Vec::new();
                for side in sides.into_iter().flatten() {
                    // The cutter stays over a disc around the helix axis.
                    let center = ToolPose {
                        tip: target.tip + side * radius,
                        ..target
                    };
                    let disc = |_| checks.live_top(center, radius + cutter_radius);
                    let normal = Unit3::new(frame.tangent.get().cross(side)).unwrap_or(target.axis);
                    for rise in ramp_rises(&disc)? {
                        // The helix turns only as far as its rise needs at
                        // the ramp angle, and starts that far back round
                        // its circle. Near a whole number of turns it
                        // turns whole, from over the start of the cut.
                        let sweep = rise / (radius * slope(*ramp_angle));
                        let whole = (sweep / TAU).ceil().max(1.0);
                        if whole > f64::from(MAX_ENTRY_TURNS) {
                            continue;
                        }
                        let middle = raised(center, rise).tip;
                        let part = whole * TAU - sweep;
                        let curve = if part > HELIX_SWEEP_EPS && TAU - part > HELIX_SWEEP_EPS {
                            // Back round the circle over the start of the cut.
                            let above = raised(target, rise).tip;
                            let circle = Curve3::Arc {
                                from: above,
                                to: above,
                                center: middle,
                                normal: -normal,
                            };
                            let from = circle.point_at((TAU - part) * radius);
                            let curve = Curve3::Helix {
                                from,
                                to: target.tip,
                                center: middle,
                                normal,
                                turns: whole as u32 - 1,
                            };
                            curve.validate(CURVE_EPS).ok().map(|()| curve)
                        } else {
                            exact_helix(
                                raised(target, rise).tip,
                                target.tip,
                                middle,
                                normal,
                                whole as u32,
                            )
                        };
                        if let Some(curve) = curve {
                            helices.push((
                                rise,
                                Motion {
                                    axis: target.axis,
                                    curve,
                                    kind: MoveKind::Ramp,
                                },
                            ));
                        }
                    }
                }
                // The lowest start on either side first.
                helices.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (_, helix) in helices {
                    add(vec![helix]);
                }
            }
        }
        EntryStyle::RampAlongPass { ramp_angle } | EntryStyle::RampZigzag { ramp_angle } => {
            if let Some(frame) = frame {
                let tolerance = checks.env.tolerance.share(ToleranceStage::Contact);
                // Where the pass climbs along its first straight run, as
                // over a holding tab, a ramp must not dip under it: what
                // the pass leaves standing there is stock, not the part,
                // so no gouge check would catch the cut.
                let profile = if first_lead.is_none() {
                    straight_profile(pass, frame, tolerance)
                } else {
                    Vec::new()
                };
                let travel = first_lead.map_or_else(
                    || profile.last().map_or(0.0, |&(run, _)| run),
                    |motion| motion.curve.length(),
                );
                // The run before the pass first rises above its start.
                let level = profile
                    .iter()
                    .position(|&(_, climb)| climb > tolerance)
                    .map_or(travel, |index| {
                        index.checked_sub(1).map_or(0.0, |before| profile[before].0)
                    });
                let clears_pass = |length: f64, rise: f64| {
                    let ramp = |run: f64| rise * run / length;
                    let mut last = (0.0, 0.0);
                    for &(run, climb) in &profile {
                        if run >= length {
                            // The pass's height where the ramp ends.
                            let at = last.1 + (climb - last.1) * (length - last.0) / (run - last.0);
                            return at <= rise + tolerance;
                        }
                        if climb > ramp(run) + tolerance {
                            return false;
                        }
                        last = (run, climb);
                    }
                    true
                };
                let zigzag = matches!(style, EntryStyle::RampZigzag { .. });
                let run = |rise: f64| {
                    let length = rise / slope(*ramp_angle);
                    let reach = if length <= travel || !zigzag {
                        length
                    } else {
                        level
                    };
                    checks.live_run(target, frame.tangent.get() * reach, cutter_radius)
                };
                for rise in ramp_rises(&run)? {
                    let length = rise / slope(*ramp_angle);
                    if length <= travel && clears_pass(length, rise) {
                        if let Some(motion) = Motion::line(
                            raised(target, rise).tip + frame.tangent.get() * length,
                            target.tip,
                            target.axis,
                            MoveKind::Ramp,
                        ) {
                            add(vec![motion]);
                        }
                    } else if zigzag {
                        // The last leg is the lowest. Use the whole run
                        // where that leg clears the pass, else only the
                        // level part of it.
                        let legs_over = |reach: f64| (length / reach / 2.0).ceil().max(1.0) * 2.0;
                        let whole = legs_over(travel);
                        let reach =
                            if travel > CURVE_EPS && clears_pass(length / whole, rise / whole) {
                                travel
                            } else {
                                level
                            };
                        if reach <= CURVE_EPS {
                            continue;
                        }
                        let legs = legs_over(reach);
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
        EntryStyle::RampBeforePass { ramp_angle } => {
            if let Some(frame) = frame {
                let run = |rise: f64| {
                    let length = rise / slope(*ramp_angle);
                    checks.live_run(target, frame.tangent.get() * -length, cutter_radius)
                };
                for rise in ramp_rises(&run)? {
                    // An adjacent wall can put the blank's support plane
                    // far above the finishing layer. It cannot justify a
                    // run-in hundreds of millimetres before the stroke.
                    if limits.is_some_and(|limits| {
                        rise > limits.max_depth_mm + checks.env.tolerance.total()
                    }) {
                        continue;
                    }
                    let length = rise / slope(*ramp_angle);
                    if let Some(motion) = Motion::line(
                        raised(target, rise).tip - frame.tangent.get() * length,
                        target.tip,
                        target.axis,
                        MoveKind::Ramp,
                    ) {
                        add(vec![motion]);
                    }
                }
            }
        }
        EntryStyle::RampThroughSkin { ramp_angle } => {
            if let Some(limits) = limits
                && !pass.info.prepared_entry
                && pass.info.wear.is_none()
                && pass.samples.iter().all(|p| p.kind == MoveKind::Cut)
            {
                // The forward approach was blocked. A one-way row can
                // still have an open far end. Descend back along it, then
                // run the entire requested stroke at depth. Only extend
                // past that end when outside entry is enabled and the
                // extension itself sweeps air.
                if let Some((axis, run)) = super::runway::open_row(pass, target) {
                    let outside =
                        checks.options.entry.styles[..index]
                            .iter()
                            .find_map(|s| match s {
                                EntryStyle::FromOutsideStock { max_distance } => {
                                    Some(*max_distance)
                                }
                                _ => None,
                            });
                    let ext = outside.into_iter().flat_map(outside_offsets);
                    for extra in std::iter::once(0.0).chain(ext) {
                        let length = run + extra;
                        let height = (length * chipwise_trig::tan(*ramp_angle)).min(rise);
                        let foot = ToolPose {
                            tip: target.tip + axis.get() * length,
                            ..target
                        };
                        if height < limits.skin_mm
                            || height <= CURVE_EPS
                            || !checks.station_air(foot, checks.options.stock.margin)?
                        {
                            continue;
                        }
                        let top = raised(foot, height).tip;
                        if extra > 0.0 {
                            let over_end = target.tip.lerp(top, run / length);
                            let Some(extension) =
                                Motion::line(top, over_end, target.axis, MoveKind::Ramp)
                            else {
                                continue;
                            };
                            if !checks.stock_clear(extension, false, 0.0)? {
                                continue;
                            }
                        }
                        if let Some(motion) =
                            Motion::line(top, target.tip, target.axis, MoveKind::Ramp)
                        {
                            add(vec![motion]);
                        }
                    }
                }
                skin_ramps(
                    pass,
                    target,
                    *ramp_angle,
                    limits,
                    checks.env.tolerance.total(),
                    add,
                );
            }
        }
        EntryStyle::RampFollowingPass { ramp_angle } => {
            let runway = |rise: f64| {
                let mut remaining = rise / slope(*ramp_angle);
                let mut top = f64::NEG_INFINITY;
                for (index, pair) in pass.samples.windows(2).take(MAX_RAMP_MOVES).enumerate() {
                    let curve = resolved_curve(pass, index, pair);
                    top = top.max(
                        match curve {
                            Curve3::Line { from, to } => checks.live_run(
                                ToolPose {
                                    tip: from,
                                    ..target
                                },
                                to - from,
                                cutter_radius,
                            )?,
                            Curve3::Arc { from, center, .. }
                            | Curve3::Helix { from, center, .. } => checks.live_top(
                                ToolPose {
                                    tip: center,
                                    ..target
                                },
                                center.distance(from) + cutter_radius,
                            )?,
                        } + (curve.start() - target.tip).dot(target.axis.get()),
                    );
                    remaining -= curve.length();
                    if remaining <= 0.0 {
                        break;
                    }
                }
                Some(top)
            };
            for rise in ramp_rises(&runway)? {
                if let Some(moves) = ramp_following_pass(pass, target, rise, *ramp_angle) {
                    add(moves);
                }
            }
        }
        EntryStyle::FromOutsideStock { max_distance } => {
            if let Some(frame) = frame {
                // A section can contain multiple air/stock intervals. Test
                // actual swept access at each deterministic extension.
                let tolerance = checks.env.tolerance.share(ToleranceStage::Contact);
                for distance in outside_offsets(*max_distance) {
                    let outer = target.tip - frame.tangent.get() * distance;
                    // A closed pass comes back to its start along this
                    // line. Where it rides up there, as over a holding tab,
                    // a run-in at the start's depth would cut what the pass
                    // leaves standing.
                    if pass_rides_over(pass, target, outer, cutter_radius, tolerance) {
                        continue;
                    }
                    if let Some(motion) =
                        Motion::line(outer, target.tip, target.axis, MoveKind::Ramp)
                    {
                        add(vec![motion]);
                    }
                }
            }
            // Keep extensions shortest first. The enclosure can prove
            // a station clear cheaply, but a rotated box alone must never
            // give a longer extension priority over a shorter safe one.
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
                        + checks.travel_margin(checks.options.stock.margin)
                        + 4.0 * CURVE_EPS)
                        .max(checks.options.transfers.min_lift_height),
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
    let rise = (checks.entry_stock_top(target)
        + checks.travel_margin(checks.options.stock.margin)
        + 4.0 * CURVE_EPS)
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
    let moves = ramp_on_runway(&runway, rise, legs as usize, axis)?;
    Some(Access {
        start: moves.first()?.start(),
        moves,
        selection: EntrySelection::FixtureRamp,
    })
}

/// Whether a fixed-axis pass rides higher than its start anywhere a cutter
/// of `radius` reaches on a level move from `outer` to the start. Where the
/// start pose itself reaches is the pass's own cut and does not count.
fn pass_rides_over(
    pass: &ResolvedPass,
    target: ToolPose,
    outer: Point3,
    radius: f64,
    tolerance: f64,
) -> bool {
    if pass
        .samples
        .iter()
        .any(|sample| target.axis.angle_to(&sample.axis) > ANGULAR_EPS)
    {
        return false;
    }
    let u = target.axis.get();
    let climb = |point: Point3| (point - target.tip).dot(u);
    let level = |point: Point3| point - u * climb(point);
    let (from, to) = (level(outer), target.tip);
    let run = to - from;
    let length_squared = run.length_squared();
    if length_squared <= CURVE_EPS * CURVE_EPS {
        return false;
    }
    let off_run = |point: Point3| {
        let along = ((point - from).dot(run) / length_squared).clamp(0.0, 1.0);
        (from + run * along).distance(point)
    };
    pass.samples.windows(2).any(|pair| {
        let (a, b) = (pair[0].tip, pair[1].tip);
        if climb(a) <= tolerance && climb(b) <= tolerance {
            return false;
        }
        // Sampled an eighth of the cutter radius apart, so a climb is seen
        // within that distance of where it starts.
        let steps = (level(a).distance(level(b)) / (radius / 8.0))
            .ceil()
            .clamp(1.0, 256.0);
        (0..=steps as u32).any(|step| {
            let point = a.lerp(b, f64::from(step) / steps);
            let flat = level(point);
            climb(point) > tolerance
                && flat.distance(target.tip) >= radius
                && off_run(flat) < radius
        })
    })
}

/// The pass's first straight run as (distance along the tangent, height
/// above the start along the tool axis) at each of its samples.
fn straight_profile(pass: &ResolvedPass, frame: EndFrame, tolerance: f64) -> Vec<(f64, f64)> {
    let t = frame.tangent.get();
    let u = frame.pose.axis.get();
    let mut length = 0.0;
    let mut profile = Vec::new();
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
        profile.push((run, d.dot(u)));
    }
    profile
}

fn ramp_following_pass(
    pass: &ResolvedPass,
    target: ToolPose,
    rise: f64,
    ramp_angle: f64,
) -> Option<Vec<Motion>> {
    let axis = target.axis;
    let needed = rise / ramp_angle.tan();
    let (runway, length) = level_runway(pass, target, needed);
    if length <= CURVE_EPS {
        return None;
    }
    let traversals = (needed / length).ceil().max(1.0);
    if !traversals.is_finite() || traversals * runway.len() as f64 > MAX_RAMP_MOVES as f64 {
        return None;
    }
    ramp_on_runway(&runway, rise, traversals as usize, axis)
}

pub(super) fn exact_helix(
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

#[cfg(test)]
mod tests {
    use crate::pattern::PassInfo;

    use super::*;

    #[test]
    fn a_run_in_under_a_tab_at_the_end_of_a_loop_is_seen() {
        // A loop that leaves along +X and comes back to its start along
        // the same line, over a tab between 0.8 and 2 mm before the start.
        let axis = Unit3::Z;
        let at = |x: f64, y: f64, z: f64| PoseSample {
            tip: Point3::new(x, y, z),
            axis,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            tag: Default::default(),
            contact: None,
        };
        let loop_of = |tab: f64| ResolvedPass {
            info: PassInfo::cut(0, 0.0),
            samples: vec![
                at(0.0, 0.0, 0.0),
                at(3.0, 0.0, 0.0),
                at(3.0, 3.0, 0.0),
                at(-3.0, 3.0, 0.0),
                at(-3.0, 0.0, 0.0),
                at(-2.0, 0.0, tab),
                at(-1.2, 0.0, tab),
                at(-0.8, 0.0, 0.0),
                at(0.0, 0.0, 0.0),
            ],
            curves: Vec::new(),
            guide_parameters: None,
            axis_decisions: Vec::new(),
            off_contact: Vec::new(),
            split_before: None,
            split_after: None,
        };
        let target = ToolPose {
            tip: Point3::ZERO,
            axis,
        };
        let rides_over = |pass: &ResolvedPass, back: f64| {
            pass_rides_over(pass, target, Point3::new(-back, 0.0, 0.0), 0.4, 1e-6)
        };
        let tabbed = loop_of(0.4);
        // The cutter on a 0.5 mm run-in reaches back to 0.9 mm, onto the tab.
        assert!(rides_over(&tabbed, 0.5));
        assert!(rides_over(&tabbed, 4.0));
        // A 0.2 mm run-in stops short of it.
        assert!(!rides_over(&tabbed, 0.2));
        // Without the tab nothing stands in the way.
        assert!(!rides_over(&loop_of(0.0), 4.0));
    }

    #[test]
    fn a_normal_square_to_the_side_prefers_neither_in_any_frame() {
        // A pass along +X whose tool points up +Z has its left along +Y.
        let frame = EndFrame {
            pose: ToolPose {
                tip: Point3::ZERO,
                axis: Unit3::Z,
            },
            tangent: Unit3::X,
            side: Unit3::Y,
        };
        let sides = |normal: Vec3| {
            let sample = PoseSample {
                tip: Point3::ZERO,
                axis: Unit3::Z,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.0),
                tag: Default::default(),
                contact: Some(chipwise_toolpath::Contact {
                    point: Point3::ZERO,
                    normal: Unit3::new(normal).unwrap(),
                }),
            };
            frame.sides(&sample, LeadSide::Auto)
        };
        let (left, right) = (Some(Vec3::Y), Some(-Vec3::Y));
        // Straight up, or off it by the roundoff of a turned part frame
        // either way, the normal leaves the default order.
        for lean in [0.0, 5e-16, -5e-16, -1e-13] {
            assert_eq!(sides(Vec3::new(0.0, lean, 1.0)), [left, right], "{lean}");
        }
        // A wall that faces right is entered from the right first.
        for lean in [-1e-9, -0.2, -1.0] {
            assert_eq!(sides(Vec3::new(0.0, lean, 1.0)), [right, left], "{lean}");
        }
        assert_eq!(sides(Vec3::new(0.0, 0.2, 1.0)), [left, right]);
    }

    #[test]
    fn a_descent_splits_into_parts_that_join_and_add_up() {
        let axis = Unit3::Z;
        let center = Point3::new(1.0, 0.0, 2.5);
        let from = Point3::new(2.0, 0.0, 2.5);
        let line = Curve3::Line {
            from,
            to: Point3::new(1.0, 2.0, 0.0),
        };
        // Two and a half turns down to the far side of the circle.
        let helix = Curve3::Helix {
            from,
            to: Point3::ZERO,
            center,
            normal: axis,
            turns: 2,
        };
        for curve in [line, helix] {
            let length = curve.length();
            for share in [0.1, 0.45, 0.5, 0.93] {
                let (above, below) = split(curve, share * length).unwrap();
                assert_eq!(above.start(), curve.start());
                assert_eq!(above.end(), below.start());
                assert_eq!(below.end(), curve.end());
                assert!((above.length() - share * length).abs() < 1e-9);
                assert!((above.length() + below.length() - length).abs() < 1e-9);
            }
            assert!(split(curve, 0.0).is_none());
            assert!(split(curve, length).is_none());
        }
    }

    #[test]
    fn floor_ramp_follows_a_checked_circle_at_bounded_descent() {
        let tip = Point3::X;
        let axis = Unit3::Z;
        let sample = PoseSample {
            tip,
            axis,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            tag: Default::default(),
            contact: None,
        };
        let ring = Curve3::arc_from_center(tip, tip, Point3::ZERO, axis, CURVE_EPS).unwrap();
        let pass = ResolvedPass {
            info: PassInfo::cut(0, 0.0),
            samples: vec![sample.clone(), sample],
            curves: vec![ring],
            guide_parameters: None,
            axis_decisions: Vec::new(),
            off_contact: Vec::new(),
            split_before: None,
            split_after: None,
        };
        let ramp_angle = 3.0_f64.to_radians();
        let moves = ramp_following_pass(&pass, ToolPose { tip, axis }, 0.5, ramp_angle).unwrap();
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].start().tip, tip + 0.5 * Point3::Z);
        assert_eq!(moves[0].end().tip, moves[1].start().tip);
        assert_eq!(moves[1].end().tip, tip);
        for motion in moves {
            assert!(matches!(motion.curve, Curve3::Helix { .. }));
            let run = motion.curve.radius().unwrap() * motion.curve.sweep().unwrap();
            let rise = motion.start().tip.z - motion.end().tip.z;
            assert!(rise > 0.0 && rise.atan2(run) <= ramp_angle);
        }
    }
}
