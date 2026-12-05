//! Applies resolved operation heights to milling links and finished motion.
//! Hole cycles read their heights in the hole adapter instead.
//!
//! The linker stays in charge of safety: a retract height only sets the
//! minimum transfer plane, and a feed height only turns rapid descent below
//! it into fed motion. Neither can make a move lower than the linker proved.

use chipwise_camcore::link::{ClearanceChoice, LinkOptions};
use chipwise_geom::{Curve3, Point3, PointIn, Unit3};
use chipwise_toolpath::{Clearance, Feed, Move, MoveKind, Span, Toolpath};

use serde_json::{Value, json};

use super::{
    frame::OperationFrame,
    spec::heights::{HeightFrame, HeightSurface, Resolved, Retraction, Slot},
};

/// Smallest piece kept when a rapid is split at the feed height, in mm.
const SPLIT_EPSILON: f64 = 1e-6;

pub(crate) struct MillingHeights {
    resolved: Resolved,
    origin: Point3,
    axis: Point3,
    /// The operation's chart, for heights that are planes across its axis.
    frame: Option<OperationFrame>,
}

impl MillingHeights {
    pub(crate) fn new(resolved: Resolved, frame: OperationFrame) -> Self {
        Self {
            resolved,
            origin: frame
                .frame
                .apply_point(PointIn::new(Point3::ZERO))
                .into_inner(),
            axis: frame.axis.get(),
            frame: Some(frame),
        }
    }

    /// Heights that are radii about the rotary axis the operation turns
    /// the part about.
    pub(crate) fn turning(resolved: Resolved) -> Self {
        Self {
            origin: Point3::from_array(resolved.axis_point),
            axis: Point3::from_array(resolved.axis_direction),
            resolved,
            frame: None,
        }
    }

    fn level(&self, point: Point3) -> f64 {
        (point - self.origin).dot(self.axis)
    }

    /// Retract height becomes the minimum transfer plane, and full
    /// retraction sends every transfer up to it. A clearance radius about
    /// the rotary becomes the cylinder links stay outside.
    pub(crate) fn link(&self, options: &mut LinkOptions) -> Result<(), String> {
        let Some(frame) = &self.frame else {
            if let Some(radius) = self.resolved.at(Slot::Clearance) {
                if options.clearance != ClearanceChoice::Auto {
                    return Err("This strategy sets its own clearance surface, so it cannot use a clearance height.".into());
                }
                let axis = Unit3::new(self.axis)
                    .ok_or("The rotary axis for the clearance height is invalid.")?;
                if !(radius.is_finite() && radius > 0.0) {
                    return Err("The clearance radius must be above the rotary axis.".into());
                }
                options.clearance = ClearanceChoice::Explicit(Clearance::Cylinder {
                    point: self.origin,
                    axis,
                    radius,
                });
            }
            return Ok(());
        };
        if let Some(z) = self.resolved.at(Slot::Retract) {
            if options.clearance != ClearanceChoice::Auto {
                return Err("This strategy sets its own clearance surface, so it cannot use a retract height.".into());
            }
            options.minimum_transfer_plane_point = Some(
                frame
                    .frame
                    .apply_point(PointIn::new(Point3::new(0.0, 0.0, z)))
                    .into_inner(),
            );
        }
        if self.resolved.retraction == Some(Retraction::Full) {
            options.full_retract_between_pieces = true;
        }
        Ok(())
    }

    /// Rapid descent below the feed height becomes fed at the plunge rate.
    pub(crate) fn feed(&self, path: &mut Toolpath, plunge_mm_min: f64) {
        if self.frame.is_none() {
            return;
        }
        let Some(feed_z) = self.resolved.at(Slot::Feed) else {
            return;
        };
        for span in &mut path.spans {
            let Span::ConstantAxis { moves, .. } = span else {
                continue;
            };
            if !moves.iter().any(|mv| mv.kind == MoveKind::Rapid) {
                continue;
            }
            let mut out = Vec::with_capacity(moves.len() + 4);
            for mv in moves.drain(..) {
                self.split(mv, feed_z, plunge_mm_min, &mut out);
            }
            *moves = out;
        }
    }

    fn split(&self, mv: Move, feed_z: f64, plunge: f64, out: &mut Vec<Move>) {
        let Curve3::Line { from, to } = mv.curve else {
            out.push(mv);
            return;
        };
        let (start, end) = (self.level(from), self.level(to));
        // Only non-rising rapids that end below the feed height change.
        if mv.kind != MoveKind::Rapid
            || end >= feed_z - SPLIT_EPSILON
            || end > start + SPLIT_EPSILON
        {
            out.push(mv);
            return;
        }
        let fed = |from: Point3| {
            let mut tag = mv.tag.clone();
            tag.rapid_clearance_certified = false;
            Move {
                curve: Curve3::Line { from, to },
                kind: MoveKind::Link,
                feed: Feed::PerMinute(plunge),
                tag,
            }
        };
        if start > feed_z + SPLIT_EPSILON {
            let at = from.lerp(to, (start - feed_z) / (start - end));
            out.push(Move {
                curve: Curve3::Line { from, to: at },
                ..mv.clone()
            });
            out.push(fed(at));
        } else {
            out.push(fed(from));
        }
    }
}

/// Levels along the operation axis that a planned toolpath actually used,
/// so the client can show real numbers for heights left automatic.
#[derive(Default)]
struct Used {
    clearance: Option<f64>,
    retract: Option<f64>,
    feed: Option<(f64, f64)>,
    top: Option<f64>,
    bottom: Option<f64>,
}

/// Two levels closer than this are the same plane, in mm.
const SAME_LEVEL: f64 = 1e-6;

impl Used {
    fn high(slot: &mut Option<f64>, z: f64) {
        *slot = Some(slot.map_or(z, |was| was.max(z)));
    }

    fn low(slot: &mut Option<f64>, z: f64) {
        *slot = Some(slot.map_or(z, |was| was.min(z)));
    }

    fn motion(&mut self, kind: MoveKind, start: f64, end: f64) {
        match kind {
            MoveKind::Rapid => {
                Self::high(&mut self.clearance, start.max(end));
                if (start - end).abs() <= SAME_LEVEL {
                    Self::low(&mut self.retract, end);
                } else if end < start {
                    self.feed = Some(
                        self.feed
                            .map_or((end, end), |(lo, hi)| (lo.min(end), hi.max(end))),
                    );
                }
            }
            MoveKind::Cut => {
                Self::high(&mut self.top, start.max(end));
                Self::low(&mut self.bottom, start.min(end));
            }
            MoveKind::Retract => Self::high(&mut self.clearance, start.max(end)),
            kind if kind.is_cutting() => Self::low(&mut self.bottom, start.min(end)),
            _ => {}
        }
    }

    fn json(&self) -> Value {
        let round = |z: f64| (z * 1000.0).round() / 1000.0;
        let mut out = serde_json::Map::new();
        for (key, level, how) in [
            (
                "clearance",
                self.clearance,
                "highest rapid in this toolpath; moves between toolpaths can go higher",
            ),
            ("retract", self.retract, "lowest rapid transfer"),
            ("top", self.top, "highest cut"),
            ("bottom", self.bottom, "deepest cut"),
        ] {
            if let Some(z) = level {
                out.insert(key.into(), json!({"z": round(z), "how": how}));
            }
        }
        if let Some((_, hi)) = self.feed {
            // Rapids stop at many levels; the highest is the level below
            // which no motion is rapid descent.
            let feed = json!({"z": round(hi), "how": "highest level a rapid descent stops at"});
            out.insert("feed".into(), feed);
        }
        Value::Object(out)
    }
}

/// What a planned toolpath used for each height, the reference levels it
/// was measured against, and the chart they live in: along the operation's
/// own axis, or as radii from the rotary axis for an operation that turns
/// the part while it cuts. A safe cylinder or sphere the tool reaches
/// before the part turns to another orientation is reported apart from the
/// planes of a fixed-axis operation. `None` when the setup has no chart
/// for heights.
pub(crate) fn report(kind: &str, setup: &Value, path: &Toolpath) -> Option<Value> {
    let frame = HeightFrame::for_operation(kind, setup).ok()?;
    let level = |p: Point3| frame.level_of([p.x, p.y, p.z]);
    let round = |z: f64| (z * 1000.0).round() / 1000.0;
    let mut used = Used::default();
    let mut between: Option<Value> = None;
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for mv in moves {
                    used.motion(mv.kind, level(mv.curve.start()), level(mv.curve.end()));
                }
            }
            Span::Spline { curve, kind, .. } => {
                used.motion(*kind, level(curve.start()), level(curve.end()));
            }
            Span::Simultaneous { samples, .. } => {
                for pair in samples.windows(2) {
                    used.motion(pair[1].kind, level(pair[0].tip), level(pair[1].tip));
                }
            }
            Span::Cycle { axis, holes, .. } => {
                for hole in holes {
                    let r = level(hole.top);
                    let tip = level(hole.top + axis.get() * -hole.depth);
                    Used::high(
                        &mut used.clearance,
                        level(hole.top + axis.get() * hole.retract),
                    );
                    Used::low(&mut used.retract, r);
                    Used::low(&mut used.bottom, tip);
                }
            }
            Span::Reposition { via, .. } if frame.surface == HeightSurface::Cylinder => {
                if let Clearance::Cylinder { radius, .. } = via {
                    Used::high(&mut used.clearance, *radius);
                }
            }
            Span::Reposition { via, .. } if between_orientations(via).is_some() => {
                between = between_orientations(via);
            }
            Span::Reposition { from, to, .. } => {
                Used::high(&mut used.clearance, level(from.tip).max(level(to.tip)));
            }
            Span::Event(_) => {}
        }
    }
    if frame.surface == HeightSurface::Cylinder {
        let line = &setup["rotary_line"];
        return Some(json!({
            "used": used.json(),
            "levels": {
                "stockTop": round(frame.stock_top),
                "modelTop": round(frame.model_top),
                "modelBottom": round(frame.model_bottom),
            },
            "chart": {
                "surface": "cylinder",
                "point": line["point"],
                "axis": line["direction"],
                "along": line["along"],
            },
        }));
    }
    let mut used = used.json();
    if let Some(between) = between {
        used["between"] = between;
    }
    Some(json!({
        "used": used,
        "levels": {
            "stockTop": round(frame.stock_top),
            "stockBottom": round(frame.stock_bottom),
            "modelTop": round(frame.model_top),
            "modelBottom": round(frame.model_bottom),
        },
        "chart": {
            "originModel": setup["origin_model"],
            "rotation": setup["rotation"],
            "min": [setup["stock"]["min"][0], setup["stock"]["min"][1]],
            "max": [setup["stock"]["max"][0], setup["stock"]["max"][1]],
        },
    }))
}

/// The safe surface a reposition between orientations reaches, as a
/// heights readout entry: a cylinder about the rotary the part turns
/// inside, or a sphere about the pivot. None for a plane, which is one of
/// the operation's own heights.
pub(crate) fn between_orientations(via: &Clearance) -> Option<Value> {
    let round = |z: f64| (z * 1000.0).round() / 1000.0;
    match via {
        Clearance::Plane { .. } => None,
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => Some(json!({
            "surface": "cylinder", "radius": round(*radius),
            "point": point.to_array().map(round), "axis": axis.get().to_array(),
            "how": "safe cylinder around the rotary that the part turns inside between orientations",
        })),
        Clearance::Sphere { center, radius } => Some(json!({
            "surface": "sphere", "radius": round(*radius), "center": center.to_array().map(round),
            "how": "safe sphere around the pivot that the tool turns outside between orientations",
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_levels_come_from_the_motion() {
        let mut used = Used::default();
        // Up to clearance, across at the transfer plane, rapid down, then cut.
        used.motion(MoveKind::Rapid, 2.0, 17.0);
        used.motion(MoveKind::Rapid, 6.0, 6.0);
        used.motion(MoveKind::Rapid, 6.0, 4.0);
        used.motion(MoveKind::Rapid, 6.0, 2.5);
        used.motion(MoveKind::Plunge, 4.0, -3.0);
        used.motion(MoveKind::Cut, -3.0, -3.0);
        used.motion(MoveKind::Ramp, -3.0, -18.0);
        used.motion(MoveKind::Link, -18.0, -18.0);
        assert_eq!(
            used.json(),
            json!({
                "clearance": {"z": 17.0, "how": "highest rapid in this toolpath; moves between toolpaths can go higher"},
                "retract": {"z": 6.0, "how": "lowest rapid transfer"},
                "feed": {"z": 4.0, "how": "highest level a rapid descent stops at"},
                "top": {"z": -3.0, "how": "highest cut"},
                "bottom": {"z": -18.0, "how": "deepest cut"},
            })
        );
        assert_eq!(Used::default().json(), json!({}));
    }
}
