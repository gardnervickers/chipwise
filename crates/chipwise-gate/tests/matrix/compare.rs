//! Compare a lowered job with its twin planned in a part frame turned by a
//! known rotation: rotated XYZ is `rotation` times reference XYZ.
//!
//! Lowered TCP XYZ, arc centers and normals and spline controls are
//! part-frame values (`lower.rs`, `lower_motion.rs`), so the twin's must be
//! the reference's turned by `rotation`, with no translation and nothing
//! fitted. Semantics, feeds, rotary angles and arc sweeps are physical and
//! must agree as they are. Cycle and reposition motion is checked move by
//! move through `Lowered::moves`.

use chipwise_geom::{Point3, Vec3, glam::DQuat};
use chipwise_kinematics::{
    Joints,
    lower::{Lowered, TcpMotion, TcpMove},
};

/// Relative roundoff allowed in mm, radians and degrees.
const ROUNDOFF: f64 = 1e-9;

pub(super) fn compare(
    reference: &Lowered,
    rotated: &Lowered,
    rotation: DQuat,
) -> Result<(), String> {
    let (left, right) = (reference.moves().count(), rotated.moves().count());
    if left != right {
        return Err(format!("move count: reference {left}, rotated {right}"));
    }
    let extent = reference
        .moves()
        .flat_map(|motion| [tip(&motion.from), tip(&motion.to)])
        .fold(0.0_f64, |max, point| max.max(point.abs().max_element()));
    let mm = ROUNDOFF * (1.0 + extent);
    for (index, (a, b)) in reference.moves().zip(rotated.moves()).enumerate() {
        tcp_move(a, b, rotation, mm).map_err(|error| {
            format!(
                "move {index} ({:?}, op {} span {} index {}): {error}",
                a.semantic, a.op, a.source.span, a.source.index
            )
        })?;
    }
    let (left, right) = (reference.splines.len(), rotated.splines.len());
    if left != right {
        return Err(format!("spline count: reference {left}, rotated {right}"));
    }
    for (index, (a, b)) in reference.splines.iter().zip(&rotated.splines).enumerate() {
        for (p, q) in a
            .curve
            .control_points()
            .into_iter()
            .zip(b.curve.control_points())
        {
            near("control point", rotation * p, q, mm)
                .map_err(|error| format!("spline {index}: {error}"))?;
        }
    }
    Ok(())
}

fn tcp_move(a: &TcpMove, b: &TcpMove, rotation: DQuat, mm: f64) -> Result<(), String> {
    if a.semantic != b.semantic {
        return Err(format!("semantic: rotated {:?}", b.semantic));
    }
    if a.feed != b.feed {
        return Err(format!(
            "feed: reference {:?}, rotated {:?}",
            a.feed, b.feed
        ));
    }
    near("from", rotation * tip(&a.from), tip(&b.from), mm)?;
    near("to", rotation * tip(&a.to), tip(&b.to), mm)?;
    rotaries("from", &a.from, &b.from)?;
    rotaries("to", &a.to, &b.to)?;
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
            let turned = |v| rotation * Vec3::from_array(v);
            near("arc center", turned(c), Vec3::from_array(d), mm)?;
            near("arc normal", turned(n), Vec3::from_array(m), ROUNDOFF)?;
            scalar("arc sweep", s, t, ROUNDOFF * (1.0 + s.abs()))
        }
        (left, right) => Err(format!("motion: reference {left:?}, rotated {right:?}")),
    }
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
    use chipwise_kinematics::lower::{LoweredItem, MoveFlags, Source};
    use chipwise_toolpath::{Feed, MoveKind};

    use super::*;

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
            ..Lowered::default()
        }
    }

    #[test]
    fn rotated_twin_matches_only_under_the_given_rotation() {
        let rotation = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
        let reference = twin(DQuat::IDENTITY, Vec3::ZERO);
        compare(&reference, &twin(rotation, Vec3::ZERO), rotation).unwrap();
        assert!(compare(&reference, &reference, rotation).is_err());

        let shifted = twin(rotation, Vec3::splat(1e-6));
        let error = compare(&reference, &shifted, rotation).unwrap_err();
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
            compare(&reference, &rotated, rotation).unwrap_err()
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
    }
}
