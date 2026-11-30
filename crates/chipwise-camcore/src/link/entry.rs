use std::f64::consts::TAU;

use chipwise_contact::ToolPose;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_toolpath::{MoveKind, PoseSample};

use crate::pipeline::{PlanError, ResolvedPass};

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
    pub(super) selection: LeadSelection,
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

    fn lead(self, style: LeadStyle, size: f64, side: Vec3, incoming: bool) -> Option<Motion> {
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
            LeadStyle::TangentArc { radius, vertical } => {
                let r = radius * size;
                let side = if vertical { u } else { side };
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
        Some(Motion {
            axis: self.pose.axis,
            curve,
            kind: MoveKind::Lead,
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
    if pass.info.prepared_entry {
        return vec![Lead {
            outer: at(sample),
            motion: None,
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
                if let Some(motion) = frame.lead(style, scale, side, incoming) {
                    candidates.push(Lead {
                        outer: if incoming {
                            motion.start()
                        } else {
                            motion.end()
                        },
                        motion: Some(motion),
                        selection: LeadSelection::Style { index, scale },
                    });
                }
            }
        }
    }
    candidates.push(Lead {
        outer: at(sample),
        motion: None,
        selection: terminal,
    });
    candidates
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
) -> Result<Option<Vec<Motion>>, PlanError> {
    let Some(motion) = Motion::line(from.tip, to.tip, to.axis, MoveKind::Plunge) else {
        return Ok(Some(Vec::new()));
    };
    if checks.stock_clear(motion, false, 0.0)? && checks.line_clear(motion)? {
        Ok(Some(vec![motion]))
    } else {
        Ok(None)
    }
}

pub(super) fn candidates(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    index: usize,
) -> Result<Vec<Access>, PlanError> {
    let samples = &pass.samples;
    let target = at(&samples[0]);
    let rise = (checks.stock_top(target) + checks.options.stock_margin + 4.0 * CURVE_EPS)
        .max(4.0 * CURVE_EPS);
    let frame = EndFrame::new(pass, true);
    let diameter = 2.0 * checks.env.assembly.cutter().profile().max_radius();
    let mut choices = Vec::new();
    let style = &checks.options.entry[index];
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
                let turns = (rise / (TAU * radius * ramp_angle.tan())).ceil().max(1.0);
                if turns <= f64::from(MAX_ENTRY_TURNS) {
                    let from = raised(target, rise).tip;
                    for side in frame
                        .sides(&samples[0], checks.options.lead_side)
                        .into_iter()
                        .flatten()
                    {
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
                let length = rise / ramp_angle.tan();
                let travel = straight_run(
                    pass,
                    frame,
                    checks
                        .env
                        .tolerance
                        .share(chipwise_geom::tolerance::ToleranceStage::Contact),
                );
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
                    (checks.stock_top(opening) + checks.options.stock_margin + 4.0 * CURVE_EPS)
                        .max(checks.options.min_lift_height),
                );
                if let Some(mut approach) = axial_approach(checks, above, opening)? {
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
