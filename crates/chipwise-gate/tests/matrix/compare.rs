//! Compare a job with its twin planned in a part frame moved by a known
//! rigid transform, with the mounting turned back so the machine holds the
//! same work: the twin's part-frame values are `twin` applied to the
//! reference's.
//!
//! Canonical tips, curve centers, contacts, hole tops and clearance surfaces,
//! and lowered TCP XYZ, arc centers, hole targets and spline controls, are
//! part-frame points (`lower.rs`, `lower_motion.rs`), so the twin's must be
//! the reference's moved by `twin`, with nothing fitted. Tool axes, normals
//! and directions, canonical and read back through the seated mounting, turn
//! with its rotation alone. Semantics, feeds, tags, rotary angles with their
//! winding, arc sweeps and timing are physical and must agree as they are.

use std::fmt::Debug;

use chipwise_geom::{Curve3, Part, Point3, PointIn, Rigid, Vec3, VecIn, glam::DMat4};
use chipwise_kinematics::{
    Joints, MachineModel, Setup,
    lower::{Lowered, LoweredItem, TcpMotion, TcpMove},
};
use chipwise_toolpath::{Clearance, Contact, MoveKind, Pose, Span, Toolpath};

use super::Passed;

/// Relative roundoff allowed in mm, radians, degrees and seconds.
const ROUNDOFF: f64 = 1e-9;

/// A part frame moved within itself: the twin's frame from the reference's.
pub(super) type Twin = Rigid<Part, Part>;

/// Every check below, canonical first, so the earliest stage that departs
/// is the one named.
pub(super) fn equivalent(
    reference: &Passed,
    twin: &Passed,
    transform: &Twin,
    machine: &MachineModel,
) -> Result<(), String> {
    canonical(&reference.path, &twin.path, transform).map_err(|error| {
        let cuts = match cuts(&reference.path, &twin.path, transform) {
            Ok(()) => "cutting poses agree".to_owned(),
            Err(error) => format!("cutting poses depart too, {error}"),
        };
        format!("canonical {error}; {cuts}")
    })?;
    seated(&reference.seated, &twin.seated, transform).map_err(|e| format!("seated {e}"))?;
    compare(&reference.lowered, &twin.lowered, transform).map_err(|e| format!("lowered {e}"))?;
    tool_axes(reference, twin, transform, machine).map_err(|e| format!("lowered {e}"))
}

/// A transform and the distance within which a moved point must land.
struct Moved<'a> {
    twin: &'a Twin,
    mm: f64,
}

impl<'a> Moved<'a> {
    /// Roundoff relative to the largest coordinate either job reaches.
    fn new(twin: &'a Twin, extent: f64) -> Self {
        let shift = twin.apply_point(PointIn::new(Point3::ZERO)).into_inner();
        Self {
            twin,
            mm: ROUNDOFF * (1.0 + extent + shift.abs().max_element()),
        }
    }

    fn point(&self, what: &str, reference: Point3, twin: Point3) -> Result<(), String> {
        let expected = self.twin.apply_point(PointIn::new(reference)).into_inner();
        near(what, expected, twin, self.mm)
    }

    fn direction(&self, what: &str, reference: Vec3, twin: Vec3) -> Result<(), String> {
        let expected = self.twin.apply_vec(VecIn::new(reference)).into_inner();
        near(what, expected, twin, ROUNDOFF)
    }

    fn pose(&self, what: &str, reference: &Pose, twin: &Pose) -> Result<(), String> {
        self.point(&format!("{what} tip"), reference.tip, twin.tip)?;
        self.direction(
            &format!("{what} axis"),
            reference.axis.get(),
            twin.axis.get(),
        )
    }

    fn curve(&self, reference: &Curve3, twin: &Curve3) -> Result<(), String> {
        self.point("start", reference.start(), twin.start())?;
        self.point("end", reference.end(), twin.end())?;
        match (reference, twin) {
            (Curve3::Line { .. }, Curve3::Line { .. }) => Ok(()),
            (
                Curve3::Arc {
                    center: c,
                    normal: n,
                    ..
                },
                Curve3::Arc {
                    center: d,
                    normal: m,
                    ..
                },
            ) => {
                self.point("center", *c, *d)?;
                self.direction("normal", n.get(), m.get())
            }
            (
                Curve3::Helix {
                    center: c,
                    normal: n,
                    turns: t,
                    ..
                },
                Curve3::Helix {
                    center: d,
                    normal: m,
                    turns: u,
                    ..
                },
            ) => {
                self.point("center", *c, *d)?;
                self.direction("normal", n.get(), m.get())?;
                same("turns", t, u)
            }
            (left, right) => Err(format!("curve: reference {left:?}, twin {right:?}")),
        }
    }

    fn clearance(&self, reference: &Clearance, twin: &Clearance) -> Result<(), String> {
        match (reference, twin) {
            (
                Clearance::Plane {
                    point: p,
                    normal: n,
                },
                Clearance::Plane {
                    point: q,
                    normal: m,
                },
            ) => {
                self.point("via point", *p, *q)?;
                self.direction("via normal", n.get(), m.get())
            }
            (
                Clearance::Cylinder {
                    point: p,
                    axis: a,
                    radius: r,
                },
                Clearance::Cylinder {
                    point: q,
                    axis: b,
                    radius: s,
                },
            ) => {
                self.point("via point", *p, *q)?;
                self.direction("via axis", a.get(), b.get())?;
                scalar("via radius", *r, *s, self.mm)
            }
            (
                Clearance::Sphere {
                    center: c,
                    radius: r,
                },
                Clearance::Sphere {
                    center: d,
                    radius: s,
                },
            ) => {
                self.point("via center", *c, *d)?;
                scalar("via radius", *r, *s, self.mm)
            }
            (left, right) => Err(format!("via: reference {left:?}, twin {right:?}")),
        }
    }
}

/// The canonical paths span by span: the same intent, feeds and tags at
/// moved poses.
pub(super) fn canonical(
    reference: &Toolpath,
    twin: &Toolpath,
    transform: &Twin,
) -> Result<(), String> {
    same("span count", reference.spans.len(), twin.spans.len())?;
    let bounds = reference.bounds();
    let extent = bounds.min.abs().max(bounds.max.abs()).max_element();
    let moved = Moved::new(transform, if extent.is_finite() { extent } else { 0.0 });
    for (index, (a, b)) in reference.spans.iter().zip(&twin.spans).enumerate() {
        span(a, b, &moved).map_err(|error| format!("span {index}: {error}"))?;
    }
    Ok(())
}

/// The tip and tool axis at each end of every cutting move, in order, as
/// resolution made them: entries, leads and links are the linker's.
pub(super) fn cutting_poses(path: &Toolpath) -> Vec<(Point3, Vec3)> {
    let mut poses = Vec::new();
    for span in &path.spans {
        match span {
            Span::ConstantAxis { axis, moves } => {
                for motion in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
                    poses.push((motion.curve.start(), axis.get()));
                    poses.push((motion.curve.end(), axis.get()));
                }
            }
            Span::Spline {
                axis,
                curve,
                kind: MoveKind::Cut,
                ..
            } => {
                poses.push((curve.start(), axis.get()));
                poses.push((curve.end(), axis.get()));
            }
            // Each sample's kind is that of the segment arriving at it.
            Span::Simultaneous { samples, .. } => {
                for pair in samples.windows(2) {
                    if pair[1].kind == MoveKind::Cut {
                        poses.extend(pair.iter().map(|s| (s.tip, s.axis.get())));
                    }
                }
            }
            _ => {}
        }
    }
    poses
}

/// The cutting poses alone, to tell a departure in linking from one in
/// the passes it links.
fn cuts(reference: &Toolpath, twin: &Toolpath, transform: &Twin) -> Result<(), String> {
    let (a, b) = (cutting_poses(reference), cutting_poses(twin));
    same("cutting pose count", a.len(), b.len())?;
    let extent = a
        .iter()
        .fold(0.0_f64, |max, (tip, _)| max.max(tip.abs().max_element()));
    let moved = Moved::new(transform, extent);
    for (index, ((p, u), (q, v))) in a.iter().zip(&b).enumerate() {
        let context = |error| format!("cutting pose {index}: {error}");
        moved.point("tip", *p, *q).map_err(context)?;
        moved.direction("axis", *u, *v).map_err(context)?;
    }
    Ok(())
}

fn span(reference: &Span, twin: &Span, moved: &Moved<'_>) -> Result<(), String> {
    match (reference, twin) {
        (Span::ConstantAxis { axis: p, moves: x }, Span::ConstantAxis { axis: q, moves: y }) => {
            moved.direction("axis", p.get(), q.get())?;
            same("move count", x.len(), y.len())?;
            for (index, (a, b)) in x.iter().zip(y).enumerate() {
                let context = |error| format!("move {index} ({:?}): {error}", a.kind);
                same("kind", a.kind, b.kind).map_err(context)?;
                same("feed", a.feed, b.feed).map_err(context)?;
                moved.curve(&a.curve, &b.curve).map_err(context)?;
                same("tag", &a.tag, &b.tag).map_err(context)?;
            }
            Ok(())
        }
        (
            Span::Spline {
                axis: p,
                curve: c,
                kind: k,
                feed: f,
                tag: t,
            },
            Span::Spline {
                axis: q,
                curve: d,
                kind: l,
                feed: g,
                tag: u,
            },
        ) => {
            same("kind", k, l)?;
            same("feed", f, g)?;
            moved.direction("axis", p.get(), q.get())?;
            for (a, b) in c.control_points().into_iter().zip(d.control_points()) {
                moved.point("control point", a, b)?;
            }
            same("tag", t, u)
        }
        (
            Span::Simultaneous {
                samples: x,
                rule: r,
            },
            Span::Simultaneous {
                samples: y,
                rule: s,
            },
        ) => {
            same("rule", r, s)?;
            same("sample count", x.len(), y.len())?;
            for (index, (a, b)) in x.iter().zip(y).enumerate() {
                let context = |error| format!("sample {index} ({:?}): {error}", a.kind);
                same("kind", a.kind, b.kind).map_err(context)?;
                same("feed", a.feed, b.feed).map_err(context)?;
                moved.point("tip", a.tip, b.tip).map_err(context)?;
                moved
                    .direction("axis", a.axis.get(), b.axis.get())
                    .map_err(context)?;
                contact(a.contact, b.contact, moved).map_err(context)?;
                same("tag", &a.tag, &b.tag).map_err(context)?;
            }
            Ok(())
        }
        (
            Span::Cycle {
                axis: p,
                cycle: c,
                holes: x,
            },
            Span::Cycle {
                axis: q,
                cycle: d,
                holes: y,
            },
        ) => {
            same("cycle", c, d)?;
            moved.direction("axis", p.get(), q.get())?;
            same("hole count", x.len(), y.len())?;
            for (index, (a, b)) in x.iter().zip(y).enumerate() {
                let context = |error| format!("hole {index}: {error}");
                moved.point("top", a.top, b.top).map_err(context)?;
                scalar("depth", a.depth, b.depth, moved.mm).map_err(context)?;
                scalar("retract", a.retract, b.retract, moved.mm).map_err(context)?;
            }
            Ok(())
        }
        (
            Span::Reposition {
                from: p,
                to: q,
                via: v,
                reason: r,
            },
            Span::Reposition {
                from: s,
                to: t,
                via: w,
                reason: u,
            },
        ) => {
            same("reason", r, u)?;
            moved.pose("from", p, s)?;
            moved.pose("to", q, t)?;
            moved.clearance(v, w)
        }
        (Span::Event(a), Span::Event(b)) => same("event", a, b),
        (left, right) => Err(format!(
            "span kind: reference {}, twin {}",
            span_kind(left),
            span_kind(right)
        )),
    }
}

fn span_kind(span: &Span) -> &'static str {
    match span {
        Span::ConstantAxis { .. } => "constant axis",
        Span::Spline { .. } => "spline",
        Span::Simultaneous { .. } => "simultaneous",
        Span::Cycle { .. } => "cycle",
        Span::Reposition { .. } => "reposition",
        Span::Event(_) => "event",
    }
}

fn contact(
    reference: Option<Contact>,
    twin: Option<Contact>,
    moved: &Moved<'_>,
) -> Result<(), String> {
    match (reference, twin) {
        (None, None) => Ok(()),
        (Some(a), Some(b)) => {
            moved.point("contact", a.point, b.point)?;
            moved.direction("contact normal", a.normal.get(), b.normal.get())
        }
        (left, right) => Err(format!("contact: reference {left:?}, twin {right:?}")),
    }
}

/// The seated mountings hold the same work: the twin's work frame of a
/// moved point is the reference's of the point, so the table, its rotaries
/// and the machine bodies see one physical part.
pub(super) fn seated(reference: &Setup, twin: &Setup, transform: &Twin) -> Result<(), String> {
    mounting(reference, twin, &Moved::new(transform, 0.0))
}

fn mounting(reference: &Setup, twin: &Setup, moved: &Moved<'_>) -> Result<(), String> {
    match (reference.table_from_work, twin.table_from_work) {
        (None, None) => {}
        (Some(a), Some(b)) => near(
            "table from work",
            Vec3::from_array(a),
            Vec3::from_array(b),
            moved.mm,
        )?,
        (a, b) => same("table from work", a, b)?,
    }
    same("work offset", reference.work_offset, twin.work_offset)?;
    let work = |setup: &Setup| DMat4::from_cols_array(&setup.work_from_part).transpose();
    let expected = work(reference);
    let actual = work(twin) * moved.twin.to_matrix();
    for column in 0..4 {
        let limit = if column == 3 { moved.mm } else { ROUNDOFF };
        near(
            &format!("work from part column {column}"),
            expected.col(column).truncate(),
            actual.col(column).truncate(),
            limit,
        )?;
    }
    Ok(())
}

fn extent(lowered: &Lowered) -> f64 {
    lowered
        .moves()
        .flat_map(|motion| [tip(&motion.from), tip(&motion.to)])
        .fold(0.0_f64, |max, point| max.max(point.abs().max_element()))
}

/// The lowered programs item by item and move by move, with their timing
/// and winding.
pub(super) fn compare(reference: &Lowered, twin: &Lowered, transform: &Twin) -> Result<(), String> {
    let (left, right) = (reference.moves().count(), twin.moves().count());
    if left != right {
        return Err(format!("move count: reference {left}, rotated {right}"));
    }
    let moved = Moved::new(transform, extent(reference));
    same("item count", reference.items.len(), twin.items.len())?;
    for (index, (a, b)) in reference.items.iter().zip(&twin.items).enumerate() {
        item(a, b, &moved).map_err(|error| format!("item {index}: {error}"))?;
    }
    for (index, (a, b)) in reference.moves().zip(twin.moves()).enumerate() {
        tcp_move(a, b, &moved).map_err(|error| {
            format!(
                "move {index} ({:?}, op {} span {} index {}): {error}",
                a.semantic, a.op, a.source.span, a.source.index
            )
        })?;
    }
    let (left, right) = (reference.splines.len(), twin.splines.len());
    if left != right {
        return Err(format!("spline count: reference {left}, rotated {right}"));
    }
    for (index, (a, b)) in reference.splines.iter().zip(&twin.splines).enumerate() {
        let context = |error| format!("spline {index}: {error}");
        same("op", a.op, b.op).map_err(context)?;
        same("source", a.source, b.source).map_err(context)?;
        for (p, q) in a
            .curve
            .control_points()
            .into_iter()
            .zip(b.curve.control_points())
        {
            moved.point("control point", p, q).map_err(context)?;
        }
    }
    same("ops", &reference.ops, &twin.ops)?;
    same("tools", &reference.tools, &twin.tools)?;
    same("findings", &reference.findings, &twin.findings)?;
    let total = reference.total_time_s;
    scalar(
        "total time",
        total,
        twin.total_time_s,
        ROUNDOFF * (1.0 + total.abs()),
    )?;
    same(
        "wound rotaries",
        reference.max_winding_deg.keys().collect::<Vec<_>>(),
        twin.max_winding_deg.keys().collect(),
    )?;
    for (address, &a) in &reference.max_winding_deg {
        let b = twin.max_winding_deg[address];
        scalar(
            &format!("{address} winding"),
            a,
            b,
            ROUNDOFF * (1.0 + a.abs()),
        )?;
    }
    Ok(())
}

/// What an item holds beyond its moves, which are compared on their own.
fn item(reference: &LoweredItem, twin: &LoweredItem, moved: &Moved<'_>) -> Result<(), String> {
    match (reference, twin) {
        (LoweredItem::Move(_), LoweredItem::Move(_)) => Ok(()),
        (LoweredItem::Cycle(a), LoweredItem::Cycle(b)) => {
            same("cycle", a.cycle, b.cycle)?;
            same("cycle source", a.source, b.source)?;
            rotaries("cycle", &a.rotaries, &b.rotaries)?;
            moved.direction("cycle axis", a.axis.get(), b.axis.get())?;
            same("hole count", a.holes.len(), b.holes.len())?;
            for (index, (p, q)) in a.holes.iter().zip(&b.holes).enumerate() {
                let context = |error| format!("hole {index}: {error}");
                moved.point("top", p.top, q.top).map_err(context)?;
                scalar("depth", p.depth, q.depth, moved.mm).map_err(context)?;
                scalar("retract", p.retract, q.retract, moved.mm).map_err(context)?;
            }
            Ok(())
        }
        (LoweredItem::Reposition(a), LoweredItem::Reposition(b)) => {
            same("reason", a.reason, b.reason)?;
            moved.clearance(&a.via, &b.via)
        }
        (LoweredItem::Event(a), LoweredItem::Event(b)) => same("event", a, b),
        (left, right) => Err(format!(
            "kind: reference {}, rotated {}",
            item_kind(left),
            item_kind(right)
        )),
    }
}

fn item_kind(item: &LoweredItem) -> &'static str {
    match item {
        LoweredItem::Move(_) => "move",
        LoweredItem::Cycle(_) => "cycle",
        LoweredItem::Reposition(_) => "reposition",
        LoweredItem::Event(_) => "event",
    }
}

fn tcp_move(a: &TcpMove, b: &TcpMove, moved: &Moved<'_>) -> Result<(), String> {
    if a.semantic != b.semantic {
        return Err(format!("semantic: rotated {:?}", b.semantic));
    }
    if a.feed != b.feed {
        return Err(format!(
            "feed: reference {:?}, rotated {:?}",
            a.feed, b.feed
        ));
    }
    same("spindle", a.spindle_rpm, b.spindle_rpm)?;
    same("tool", a.tool, b.tool)?;
    same("op", a.op, b.op)?;
    same("source", a.source, b.source)?;
    moved.point("from", tip(&a.from), tip(&b.from))?;
    moved.point("to", tip(&a.to), tip(&b.to))?;
    rotaries("from", &a.from, &b.from)?;
    rotaries("to", &a.to, &b.to)?;
    same("tag", &a.tag, &b.tag)?;
    same("flags", a.flags, b.flags)?;
    same("station count", a.stations.len(), b.stations.len())?;
    for (&left, &right) in a.stations.iter().zip(&b.stations) {
        scalar("station", left, right, ROUNDOFF)?;
    }
    let duration = a.duration_s;
    scalar(
        "duration",
        duration,
        b.duration_s,
        ROUNDOFF * (1.0 + duration),
    )?;
    // Total time alone misses compensating changes in individual blocks.
    let achievable = a.achievable_duration_s();
    scalar(
        "achievable duration",
        achievable,
        b.achievable_duration_s(),
        ROUNDOFF * (1.0 + achievable),
    )?;
    scalar(
        "start time",
        a.start_s,
        b.start_s,
        ROUNDOFF * (1.0 + a.start_s.abs()),
    )?;
    match (a.motion, b.motion) {
        (TcpMotion::Rapid, TcpMotion::Rapid) | (TcpMotion::Linear, TcpMotion::Linear) => Ok(()),
        (
            TcpMotion::Arc {
                center: c,
                normal: n,
                sweep: s,
            },
            TcpMotion::Arc {
                center: d,
                normal: m,
                sweep: t,
            },
        ) => {
            moved.point("arc center", Point3::from_array(c), Point3::from_array(d))?;
            moved.direction("arc normal", Vec3::from_array(n), Vec3::from_array(m))?;
            scalar("arc sweep", s, t, ROUNDOFF * (1.0 + s.abs()))
        }
        (left, right) => Err(format!("motion: reference {left:?}, rotated {right:?}")),
    }
}

/// The tool axis each move starts and ends at, read back through the
/// mounting each job was seated on: the twin's is the reference's turned.
fn tool_axes(
    reference: &Passed,
    twin: &Passed,
    transform: &Twin,
    machine: &MachineModel,
) -> Result<(), String> {
    let kinematics = |passed: &Passed| {
        machine
            .kinematics(&passed.seated)
            .map_err(|error| format!("kinematics for the seated mounting: {error}"))
    };
    let (a, b) = (kinematics(reference)?, kinematics(twin)?);
    let moved = Moved::new(transform, 0.0);
    let axis = |kinematics: &dyn chipwise_kinematics::Kinematics, joints: Joints| {
        Vec3::from_array(kinematics.forward(joints).axis)
    };
    for (index, (p, q)) in reference
        .lowered
        .moves()
        .zip(twin.lowered.moves())
        .enumerate()
    {
        for (what, x, y) in [("from axis", p.from, q.from), ("to axis", p.to, q.to)] {
            moved
                .direction(what, axis(a.as_ref(), x), axis(b.as_ref(), y))
                .map_err(|error| format!("move {index} ({:?}): {error}", p.semantic))?;
        }
    }
    Ok(())
}

fn tip(joints: &Joints) -> Point3 {
    Point3::new(joints[0], joints[1], joints[2])
}

fn rotaries(what: &str, a: &Joints, b: &Joints) -> Result<(), String> {
    for (slot, name) in [(3, "A"), (4, "B"), (5, "C")] {
        let limit = ROUNDOFF * (1.0 + a[slot].abs());
        scalar(&format!("{what} {name}"), a[slot], b[slot], limit)?;
    }
    Ok(())
}

fn same<T: PartialEq + Debug>(what: &str, reference: T, twin: T) -> Result<(), String> {
    if reference == twin {
        return Ok(());
    }
    Err(format!("{what}: reference {reference:?}, rotated {twin:?}"))
}

fn near(what: &str, expected: Vec3, actual: Vec3, limit: f64) -> Result<(), String> {
    let error = expected.distance(actual);
    if error <= limit {
        return Ok(());
    }
    Err(format!(
        "{what}: expected {:?}, rotated {:?} (off {error:.3e}, limit {limit:.1e})",
        expected.to_array(),
        actual.to_array()
    ))
}

fn scalar(what: &str, expected: f64, actual: f64, limit: f64) -> Result<(), String> {
    let error = (expected - actual).abs();
    if error <= limit {
        return Ok(());
    }
    Err(format!(
        "{what}: reference {expected}, rotated {actual} (off {error:.3e}, limit {limit:.1e})"
    ))
}

#[cfg(test)]
mod tests {
    use chipwise_geom::{Unit3, glam::DQuat};
    use chipwise_kinematics::lower::{MoveFlags, Source};
    use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, ToolId};

    use super::*;

    fn moved(rotation: DQuat, offset: Vec3) -> Twin {
        Rigid::from_rotation_translation(rotation, offset).unwrap()
    }

    /// A straight cut, then a half circle about +Z, with C held at 30 degrees.
    /// The twin's XYZ is turned by `rotation` and shifted by `offset`.
    fn twin(rotation: DQuat, offset: Vec3) -> Lowered {
        let turned = |p: Point3| rotation * p + offset;
        let joints = |p: Point3| [p.x, p.y, p.z, 0.0, 0.0, 30.0];
        let cut = |motion, from, to| {
            LoweredItem::Move(TcpMove {
                motion,
                semantic: MoveKind::Cut,
                from: joints(turned(from)),
                to: joints(turned(to)),
                feed: Feed::PerMinute(240.0),
                spindle_rpm: None,
                start_s: 0.0,
                duration_s: 0.0,
                achievable_duration_s: None,
                tool: 0,
                op: 0,
                stations: Box::default(),
                source: Source { span: 0, index: 0 },
                tag: None,
                flags: MoveFlags::default(),
            })
        };
        let arc = TcpMotion::Arc {
            center: turned(Point3::new(20.0, 5.0, 1.0)).to_array(),
            normal: (rotation * Vec3::Z).to_array(),
            sweep: std::f64::consts::PI,
        };
        let (a, b, c) = (
            Point3::Z,
            Point3::new(20.0, 0.0, 1.0),
            Point3::new(20.0, 10.0, 1.0),
        );
        Lowered {
            items: vec![cut(TcpMotion::Linear, a, b), cut(arc, b, c)],
            max_winding_deg: [("C".to_owned(), 30.0)].into(),
            ..Lowered::default()
        }
    }

    #[test]
    fn rotated_twin_matches_only_under_the_given_rotation() {
        let rotation = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
        let offset = Vec3::new(12.5, -7.25, 3.0);
        let reference = twin(DQuat::IDENTITY, Vec3::ZERO);
        let turned = moved(rotation, Vec3::ZERO);
        compare(&reference, &twin(rotation, Vec3::ZERO), &turned).unwrap();
        assert!(compare(&reference, &reference, &turned).is_err());
        // A moved frame carries its translation into every point, and only
        // under that translation.
        compare(
            &reference,
            &twin(rotation, offset),
            &moved(rotation, offset),
        )
        .unwrap();
        assert!(compare(&reference, &twin(rotation, offset), &turned).is_err());

        let shifted = twin(rotation, Vec3::splat(1e-6));
        let error = compare(&reference, &shifted, &turned).unwrap_err();
        assert!(
            error.starts_with("move 0 (Cut") && error.contains("from:"),
            "{error}"
        );
        let mutated = |change: fn(&mut TcpMove)| {
            let mut rotated = twin(rotation, Vec3::ZERO);
            let LoweredItem::Move(motion) = &mut rotated.items[1] else {
                unreachable!()
            };
            change(motion);
            compare(&reference, &rotated, &turned).unwrap_err()
        };
        let error = mutated(|motion| motion.feed = Feed::PerMinute(240.001));
        assert!(
            error.starts_with("move 1 (Cut") && error.contains("feed"),
            "{error}"
        );
        let error = mutated(|motion| {
            let TcpMotion::Arc { sweep, .. } = &mut motion.motion else {
                unreachable!()
            };
            *sweep += 1e-6;
        });
        assert!(
            error.starts_with("move 1 (Cut") && error.contains("arc sweep"),
            "{error}"
        );
        // A whole extra turn of the rotary is the same tool axis but another
        // winding, and timing is physical.
        let error = mutated(|motion| motion.to[5] += 360.0);
        assert!(error.contains("to C"), "{error}");
        let error = mutated(|motion| motion.duration_s += 1e-3);
        assert!(error.contains("duration"), "{error}");
        let error = mutated(|motion| {
            motion.achievable_duration_s = Some(motion.achievable_duration_s() + 1e-3);
        });
        assert!(error.contains("achievable duration"), "{error}");
        let error = mutated(|motion| motion.start_s += 1e-3);
        assert!(error.contains("start time"), "{error}");
        let mut wound = twin(rotation, Vec3::ZERO);
        wound.max_winding_deg.insert("C".to_owned(), 390.0);
        let error = compare(&reference, &wound, &turned).unwrap_err();
        assert!(error.contains("C winding"), "{error}");
    }

    /// A canonical line then an arc at one axis. The twin's points are moved
    /// by `transform`, its directions turned.
    fn canonical_twin(transform: &Twin) -> Toolpath {
        let point = |p: Point3| transform.apply_point(PointIn::new(p)).into_inner();
        let unit = |v: Vec3| Unit3::new(transform.apply_vec(VecIn::new(v)).into_inner()).unwrap();
        let motion = |curve, kind| Move {
            curve,
            kind,
            feed: Feed::PerMinute(240.0),
            tag: MoveTag::default(),
        };
        let (a, b, c) = (
            Point3::new(3.0, 0.0, 1.0),
            Point3::new(0.0, 3.0, 1.0),
            Point3::new(0.0, 0.0, 1.0),
        );
        Toolpath {
            op: OpId("op".into()),
            tool: ToolId("tool".into()),
            spans: vec![Span::ConstantAxis {
                axis: unit(Vec3::Z),
                moves: vec![
                    motion(Curve3::line(point(c), point(a)).unwrap(), MoveKind::Lead),
                    motion(
                        Curve3::Arc {
                            from: point(a),
                            to: point(b),
                            center: point(c),
                            normal: unit(Vec3::Z),
                        },
                        MoveKind::Cut,
                    ),
                ],
            }],
            tolerance: Default::default(),
        }
    }

    #[test]
    fn canonical_twin_matches_only_under_the_given_transform() {
        let transform = moved(
            DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
            Vec3::new(12.5, -7.25, 3.0),
        );
        let identity = Rigid::identity();
        let reference = canonical_twin(&identity);
        let twin = canonical_twin(&transform);
        canonical(&reference, &twin, &transform).unwrap();
        assert!(canonical(&reference, &twin, &identity).is_err());

        let mutated = |change: fn(&mut Move)| {
            let mut twin = twin.clone();
            let Span::ConstantAxis { moves, .. } = &mut twin.spans[0] else {
                unreachable!()
            };
            change(&mut moves[1]);
            canonical(&reference, &twin, &transform).unwrap_err()
        };
        let error = mutated(|motion| motion.feed = Feed::PerMinute(240.001));
        assert!(error.starts_with("span 0: move 1 (Cut): feed"), "{error}");
        let error = mutated(|motion| motion.kind = MoveKind::Link);
        assert!(error.contains("kind"), "{error}");
        let error = mutated(|motion| motion.tag.pass = Some(1));
        assert!(error.contains("tag"), "{error}");
        // The same points swept the other way round.
        let error = mutated(|motion| {
            let Curve3::Arc { normal, .. } = &mut motion.curve else {
                unreachable!()
            };
            *normal = -*normal;
        });
        assert!(error.contains("normal"), "{error}");
        // The same tips at another tool axis.
        let mut tilted = twin.clone();
        let Span::ConstantAxis { axis, .. } = &mut tilted.spans[0] else {
            unreachable!()
        };
        *axis = Unit3::new(DQuat::from_rotation_x(1e-6) * axis.get()).unwrap();
        let error = canonical(&reference, &tilted, &transform).unwrap_err();
        assert!(error.starts_with("span 0: axis"), "{error}");
    }

    #[test]
    fn seated_mountings_hold_the_same_work_only_when_turned_back() {
        let transform = moved(
            DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
            Vec3::new(12.5, -7.25, 3.0),
        );
        let moved_by = Moved::new(&transform, 10.0);
        let reference = Setup::default();
        let back = transform.inverse().to_matrix();
        let turned_back = Setup {
            work_from_part: back.transpose().to_cols_array(),
            ..Setup::default()
        };
        mounting(&reference, &turned_back, &moved_by).unwrap();
        let error = mounting(&reference, &reference, &moved_by).unwrap_err();
        assert!(error.starts_with("work from part"), "{error}");
        let seated = Setup {
            table_from_work: Some([0.0, 0.0, 1.0]),
            ..turned_back.clone()
        };
        assert!(mounting(&reference, &seated, &moved_by).is_err());
    }
}
