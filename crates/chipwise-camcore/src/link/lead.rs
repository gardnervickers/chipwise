//! Lead geometry at a cut endpoint. The linker checks each candidate.

use chipwise_contact::ToolPose;
use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_toolpath::{MAX_WEAR_RADIUS_MM, MoveKind, PoseSample};

use crate::pipeline::ResolvedPass;

use super::{
    LeadSelection, LeadShape, LeadSide, LeadStyle,
    check::{ANGULAR_EPS, CURVE_EPS, Checks, Motion, at},
    entry::exact_helix,
    links::endpoint_tangent,
};

const LEAD_SCALES: [f64; 3] = [1.0, 0.5, 0.25];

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
    pub(super) fn bare(outer: ToolPose) -> Self {
        Self {
            outer,
            motion: None,
            extension: None,
            vertical: None,
            selection: LeadSelection::None,
        }
    }

    /// All banks, sizes and sweeps at one position in the style list
    /// are alternatives of the same automatic lead.
    pub(super) fn roll_index(self, styles: &[LeadStyle]) -> Option<usize> {
        let LeadSelection::Style { index, .. } = self.selection else {
            return None;
        };
        matches!(styles.get(index), Some(LeadStyle::SurfaceRoll { .. })).then_some(index)
    }

    /// Does this preserve the requested lead, including a deliberate choice
    /// to omit it? A shortened lead or a different shape is a fallback.
    pub(super) fn requested(self, styles: &[LeadStyle]) -> bool {
        let Some(&wanted) = styles.first().filter(|s| **s != LeadStyle::None) else {
            return self.motion.is_none();
        };
        if self.roll_index(styles) == Some(0) {
            return true;
        }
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
pub(super) struct EndFrame {
    pub(super) pose: ToolPose,
    pub(super) tangent: Unit3,
    pub(super) side: Unit3,
}

impl EndFrame {
    pub(super) fn new(pass: &ResolvedPass, incoming: bool) -> Option<Self> {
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

    pub(super) fn sides(self, normal: Option<Unit3>, preference: LeadSide) -> [Option<Vec3>; 2] {
        let left = self.side.get();
        match preference {
            LeadSide::Left => [Some(left), None],
            LeadSide::Right => [Some(-left), None],
            LeadSide::Auto => {
                // A normal square to the side, as at the start of a pass
                // on a symmetric profile, prefers neither. The roundoff of
                // the frame it was found in must not pick one.
                if normal.is_some_and(|n| n.get().dot(left) < -ANGULAR_EPS) {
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
                line(p + (t * direction + u * chipwise_trig::tan(angle)) * (length * size))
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
            LeadStyle::Shape(_) | LeadStyle::SurfaceRoll { .. } | LeadStyle::None => None,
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
        let [arc, line, vertical] = curves(
            shape,
            size,
            self.pose.tip,
            self.tangent.get(),
            side,
            if self.tangent.get().dot(self.pose.axis.get()).abs() <= ANGULAR_EPS {
                self.pose.axis.get()
            } else {
                self.tangent.get().cross(self.side.get())
            },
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

pub(super) fn choices(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    incoming: bool,
) -> Vec<Lead> {
    LeadEnd::new(pass, incoming, checks).choices(checks)
}

/// A run remembers just its endpoint. Most departures are consumed by
/// direct turns, so defer building the candidate curves until needed.
#[derive(Clone, Copy)]
pub(super) struct LeadEnd {
    pose: ToolPose,
    contact: Option<Unit3>,
    tangent: Option<Unit3>,
    plane: Option<Unit3>,
    incoming: bool,
    wear: bool,
    prepared: bool,
    split_at_obstacle: bool,
}

impl LeadEnd {
    pub(super) fn new(pass: &ResolvedPass, incoming: bool, checks: &Checks<'_, '_, '_>) -> Self {
        let (sample, split) = if incoming {
            (&pass.samples[0], pass.split_before)
        } else {
            (
                pass.samples.last().expect("resolved endpoint"),
                pass.split_after,
            )
        };
        let opts = &checks.options.leads;
        let styles = if incoming {
            &opts.inbound
        } else {
            &opts.outbound
        };
        let surface = opts.at_run_ends
            || styles
                .iter()
                .any(|s| matches!(s, LeadStyle::SurfaceRoll { .. }));
        let flat = styles.iter().any(|s| {
            !matches!(s, LeadStyle::None | LeadStyle::SurfaceRoll { .. })
                && !(opts.at_run_ends && matches!(s, LeadStyle::Shape(_)))
        });
        Self {
            pose: at(sample),
            contact: sample.contact.map(|c| c.normal),
            tangent: if surface {
                SurfaceEnd::new(pass, incoming).map(|end| end.tangent)
            } else {
                None
            },
            plane: if flat {
                EndFrame::new(pass, incoming).map(|f| f.tangent)
            } else {
                None
            },
            incoming,
            wear: pass.info.wear.is_some(),
            prepared: pass.info.prepared_entry,
            split_at_obstacle: split.is_some_and(crate::pipeline::SplitReason::at_obstacle),
        }
    }

    fn frame(self, surface: bool) -> Option<EndFrame> {
        let tangent = if surface { self.tangent? } else { self.plane? };
        let side = Unit3::new(self.pose.axis.get().cross(tangent.get()))
            .or_else(|| Unit3::new(self.contact?.get().cross(tangent.get())))?;
        Some(EndFrame {
            pose: self.pose,
            tangent,
            side,
        })
    }

    pub(super) fn choices(self, checks: &Checks<'_, '_, '_>) -> Vec<Lead> {
        let Self {
            pose,
            contact,
            incoming,
            wear,
            ..
        } = self;
        if self.prepared && !wear {
            return vec![Lead::bare(pose)];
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
            if let LeadStyle::SurfaceRoll { radius } = style {
                // Compensation must start and stop on a straight segment.
                if !wear && let Some(tangent) = self.tangent {
                    let end = SurfaceEnd {
                        tangent,
                        normal: contact.unwrap_or(pose.axis),
                        axis: pose.axis,
                        tip: pose.tip,
                    };
                    for plane in end.planes(incoming) {
                        let scales: &[f64] = if incoming {
                            &[1., 2., 0.5, 0.25]
                        } else {
                            &LEAD_SCALES
                        };
                        for &scale in scales {
                            for back in [false, true] {
                                let Some(curve) = end.arc(incoming, radius * scale, plane, back)
                                else {
                                    continue;
                                };
                                let motion = Motion {
                                    axis: pose.axis,
                                    curve,
                                    kind: MoveKind::Lead,
                                };
                                candidates.push(Lead {
                                    outer: if incoming {
                                        motion.start()
                                    } else {
                                        motion.end()
                                    },
                                    motion: Some(motion),
                                    extension: None,
                                    vertical: None,
                                    selection: LeadSelection::Style { index, scale },
                                });
                            }
                        }
                    }
                }
                continue;
            }
            let Some(frame) = self
                .frame(checks.options.leads.at_run_ends && matches!(style, LeadStyle::Shape(_)))
            else {
                continue;
            };
            for scale in LEAD_SCALES {
                let sides = frame.sides(contact, checks.options.leads.side);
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
        if !wear && (!checks.options.leads.require_lateral || self.split_at_obstacle) {
            candidates.push(Lead {
                outer: pose,
                motion: None,
                extension: None,
                vertical: None,
                selection: terminal,
            });
        }
        candidates.retain(|lead| {
            let (from, to) = if incoming {
                (lead.outer, pose)
            } else {
                (pose, lead.outer)
            };
            super::attachment::connects(from, to, lead.motions(incoming))
        });
        candidates
    }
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

/// The end of the actual directed cut, in part coordinates. A surface
/// pass may climb, descend or be nearly axial. Flattening this tangent
/// to the spindle plane would put a corner exactly at first contact.
#[derive(Clone, Copy)]
struct SurfaceEnd {
    tangent: Unit3,
    normal: Unit3,
    axis: Unit3,
    tip: Point3,
}

impl SurfaceEnd {
    fn new(pass: &ResolvedPass, incoming: bool) -> Option<Self> {
        let last = pass.samples.len().checked_sub(2)?;
        if pass.info.prepared_entry || (!pass.curves.is_empty() && pass.curves.len() != last + 1) {
            return None;
        }
        let i = if incoming { 0 } else { last };
        let pair = &pass.samples[i..=i + 1];
        if pair[1].kind != MoveKind::Cut
            || pair[0].axis != pair[1].axis
            || !(pair[1].tip - pair[0].tip).is_finite()
            || pass
                .curves
                .get(i)
                .is_some_and(|curve| curve.start() != pair[0].tip || curve.end() != pair[1].tip)
        {
            return None;
        }
        let end = if incoming { &pair[0] } else { &pair[1] };
        Some(Self {
            tangent: endpoint_tangent(pass, None, incoming)?,
            normal: end.contact.map_or(end.axis, |c| c.normal),
            axis: end.axis,
            tip: end.tip,
        })
    }

    fn projected(self, reference: Unit3) -> Option<Unit3> {
        let t = self.tangent.get();
        Unit3::new(t.cross(reference.get()).cross(t))
    }

    /// Turn laterally first where possible. Banking the arc raises its
    /// outer end when a level entry is still buried. Keep the contact and
    /// spindle sections as fallbacks for confined approaches.
    fn planes(self, incoming: bool) -> Vec<Unit3> {
        let mut planes: Vec<Unit3> = Vec::new();
        let add = |planes: &mut Vec<Unit3>, v: Unit3| {
            // A trimmed edge may carry the normal of a neighbouring
            // triangle. Offer both sides and let the actual sweep decide.
            if !planes
                .iter()
                .any(|p| p.get().dot(v.get()) >= 1. - ANGULAR_EPS)
            {
                planes.push(v);
            }
        };
        let up = self.projected(self.axis);
        if incoming && let Some(up) = up {
            let side = up.get().cross(self.tangent.get());
            for a in [0.0_f64, 5., 10., 20., 30., 45.] {
                let (s, c) = chipwise_trig::sin_cos(a.to_radians());
                for sign in [1., -1.] {
                    if let Some(dir) = Unit3::new(up.get() * s + side * (sign * c)) {
                        add(&mut planes, dir);
                    }
                }
            }
        }
        for dir in [self.projected(self.normal), up].into_iter().flatten() {
            add(&mut planes, dir);
        }
        planes
    }

    /// A quarter turn starts outside the stroke. A half turn starts over
    /// the same station if there is no room past the end.
    fn arc(self, incoming: bool, radius: f64, outward: Unit3, back: bool) -> Option<Curve3> {
        if !radius.is_finite() || radius <= CURVE_EPS {
            return None;
        }
        let tangent = self.tangent.get();
        let normal = Unit3::new(tangent.cross(outward.get()))?;
        let center = self.tip + outward.get() * radius;
        let outer = if back {
            center + outward.get() * radius
        } else {
            center + tangent * if incoming { -radius } else { radius }
        };
        let (from, to) = if incoming {
            (outer, self.tip)
        } else {
            (self.tip, outer)
        };
        Curve3::arc_from_center(from, to, center, normal, CURVE_EPS).ok()
    }
}

/// Curves of a lead at a cut endpoint, each in its direction of travel and
/// listed from the cut outward: the horizontal arc, the line, then the
/// vertical arc. `tangent` is the cut's travel direction at `end`, `side` the
/// unit direction of the clear side and `axis` the tool axis.
fn curves(
    shape: LeadShape,
    scale: f64,
    end: Point3,
    tangent: Vec3,
    side: Vec3,
    axis: Vec3,
    incoming: bool,
) -> Option<[Option<Curve3>; 3]> {
    // A lead-in lies behind the start of the cut and a lead-out ahead of its end.
    let away = tangent * if incoming { -1.0 } else { 1.0 };
    let directed = |inner: Point3, outer: Point3| {
        if incoming {
            (outer, inner)
        } else {
            (inner, outer)
        }
    };
    let arc = |inner: Point3, outer: Point3, center: Point3| {
        let (from, to) = directed(inner, outer);
        let normal = Unit3::new((from - center).cross(to - center))?;
        Curve3::arc_from_center(from, to, center, normal, CURVE_EPS).ok()
    };
    let mut outer = end;
    // Unit direction in which the lead leaves its outer end.
    let mut leaving = away;
    let mut curves = [None; 3];

    let radius = shape.radius * scale;
    if radius > 0.0 {
        let (sin, cos) = chipwise_trig::sin_cos(shape.sweep);
        let center = end + side * radius;
        let radial = away * sin - side * cos;
        let start = center + radial * radius;
        // The same turn serves both ends, and it also fixes the plane of a
        // half circle, whose endpoints alone do not.
        let (from, to) = directed(end, start);
        let normal = Unit3::new(tangent.cross(side))?;
        curves[0] = Some(Curve3::arc_from_center(from, to, center, normal, CURVE_EPS).ok()?);
        outer = start;
        leaving = if shape.perpendicular {
            radial
        } else {
            away * cos + side * sin
        };
    } else if shape.perpendicular {
        leaving = side;
    }

    let length = shape.line_length * scale;
    if length > 0.0 {
        let start = outer + leaving * length;
        let (from, to) = directed(outer, start);
        curves[1] = Some(Curve3::line(from, to).ok()?);
        outer = start;
    }

    let rise = shape.vertical_radius * scale;
    if rise > 0.0 {
        let center = outer + axis * rise;
        curves[2] = Some(arc(outer, center + leaving * rise, center)?);
    }
    curves.iter().any(Option::is_some).then_some(curves)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::PassInfo;
    use chipwise_geom::glam::DQuat;
    use chipwise_toolpath::{Contact, Feed};
    use std::f64::consts::FRAC_PI_2;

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
        let sides = |normal: Vec3| frame.sides(Unit3::new(normal), LeadSide::Auto);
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

    fn normal_arc(pass: &ResolvedPass, incoming: bool, radius: f64) -> Option<Curve3> {
        let end = SurfaceEnd::new(pass, incoming)?;
        end.arc(incoming, radius, end.projected(end.normal)?, false)
    }

    fn cut(curve: Curve3, axis: Unit3, normal: Option<Unit3>) -> ResolvedPass {
        let sample = |tip| PoseSample {
            tip,
            axis,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            tag: Default::default(),
            contact: normal.map(|normal| Contact { point: tip, normal }),
        };
        ResolvedPass {
            info: PassInfo::cut(0, 0.0),
            samples: vec![sample(curve.start()), sample(curve.end())],
            curves: vec![curve],
            guide_parameters: None,
            axis_decisions: vec![],
            off_contact: vec![],
            split_before: None,
            split_after: None,
        }
    }

    fn check_turn(pass: &ResolvedPass, incoming: bool, tangent: Vec3, outward: Vec3) {
        let radius = 1.75;
        let arc = normal_arc(pass, incoming, radius).unwrap();
        let (joint, outer, tip, sign) = if incoming {
            (arc.length(), 0.0, pass.samples.first().unwrap().tip, -1.0)
        } else {
            (0.0, arc.length(), pass.samples.last().unwrap().tip, 1.0)
        };
        assert_eq!(arc.point_at(joint), tip);
        assert!((arc.sweep().unwrap() - FRAC_PI_2).abs() < 1e-12);
        assert!((arc.radius().unwrap() - radius).abs() < 1e-12);
        assert!(arc.tangent_at(joint).get().distance(tangent) < 1e-12);
        assert!(arc.tangent_at(outer).get().distance(outward * sign) < 1e-12);
        let expected = tip + (outward + tangent * sign) * radius;
        assert!(arc.point_at(outer).distance(expected) < 1e-12);
    }

    #[test]
    fn sloping_row_uses_each_ends_own_reference_in_any_indexed_frame() {
        for turn in [
            DQuat::IDENTITY,
            DQuat::from_rotation_x(FRAC_PI_2),
            DQuat::from_axis_angle(Vec3::new(1., -2., 3.).normalize(), 1.2),
        ] {
            let p = Point3::new(-3., 7., 12.);
            let tangent = turn * Vec3::new(0.6, 0., 0.8);
            let axis = Unit3::new(turn * Vec3::Z).unwrap();
            let wall = Unit3::new(turn * Vec3::Y + tangent * 0.1).unwrap();
            let mut pass = cut(Curve3::line(p, p + tangent * 5.).unwrap(), axis, Some(wall));
            pass.curves.clear(); // Implicit line.
            pass.samples[1].contact = None;
            check_turn(&pass, true, tangent, turn * Vec3::Y);
            check_turn(&pass, false, tangent, turn * Vec3::new(-0.8, 0., 0.6));
        }
    }

    #[test]
    fn closed_circle_uses_the_directed_tangent_even_at_a_coincident_seam() {
        let p = Point3::X * 3.;
        let circle = Curve3::arc_from_center(p, p, Point3::ZERO, Unit3::Z, CURVE_EPS).unwrap();
        for (curve, tangent) in [(circle, Vec3::Y), (circle.reversed(), -Vec3::Y)] {
            let pass = cut(curve, Unit3::Z, Some(Unit3::X));
            for incoming in [true, false] {
                check_turn(&pass, incoming, tangent, Vec3::X);
            }
        }
    }

    #[test]
    fn axial_contacts_follow_different_end_tangents_of_a_curved_cut() {
        let arc = Curve3::arc_from_center(Point3::X, Point3::Y, Point3::ZERO, Unit3::Z, CURVE_EPS)
            .unwrap();
        let pass = cut(arc, Unit3::Z, Some(Unit3::Z));
        check_turn(&pass, true, Vec3::Y, Vec3::Z);
        check_turn(&pass, false, -Vec3::X, Vec3::Z);
    }

    #[test]
    fn axial_travel_needs_a_transverse_normal() {
        let line = Curve3::line(Point3::ZERO, Point3::Z).unwrap();
        let pass = cut(line, Unit3::Z, Some(Unit3::NEG_Y));
        for incoming in [true, false] {
            check_turn(&pass, incoming, Vec3::Z, -Vec3::Y);
            assert!(normal_arc(&cut(line, Unit3::Z, None), incoming, 1.).is_none());
            let parallel = cut(line, Unit3::X, Some(Unit3::Z));
            assert!(normal_arc(&parallel, incoming, 1.).is_none());
        }
    }

    #[test]
    fn undefined_motion_or_radius_cannot_produce_a_lead() {
        let line = Curve3::line(Point3::ZERO, Point3::X).unwrap();
        let mut pass = cut(line, Unit3::Z, None);
        for radius in [f64::NAN, f64::INFINITY, -1., 0., CURVE_EPS / 2.] {
            assert!(normal_arc(&pass, true, radius).is_none());
        }
        pass.samples[1].axis = Unit3::Y;
        assert!(normal_arc(&pass, false, 1.).is_none());
        pass.samples[1] = pass.samples[0].clone();
        assert!(normal_arc(&pass, true, 1.).is_none());
        pass.curves.clear();
        assert!(normal_arc(&pass, true, 1.).is_none());
        pass.samples.pop();
        assert!(normal_arc(&pass, false, 1.).is_none());
    }
}
