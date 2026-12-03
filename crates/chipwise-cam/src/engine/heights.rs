//! Applies resolved operation heights to milling links and finished motion.
//! Hole cycles read their heights in the hole adapter instead.
//!
//! The linker stays in charge of safety: a retract height only sets the
//! minimum transfer plane, and a feed height only turns rapid descent below
//! it into fed motion. Neither can make a move lower than the linker proved.

use chipwise_camcore::link::{ClearanceChoice, LinkOptions};
use chipwise_geom::{Curve3, Point3, PointIn};
use chipwise_toolpath::{Feed, Move, MoveKind, Span, Toolpath};

use super::{
    frame::OperationFrame,
    spec::heights::{Resolved, Retraction, Slot},
};

/// Smallest piece kept when a rapid is split at the feed height, in mm.
const SPLIT_EPSILON: f64 = 1e-6;

pub(crate) struct MillingHeights {
    resolved: Resolved,
    origin: Point3,
    axis: Point3,
    frame: OperationFrame,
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
            frame,
        }
    }

    fn level(&self, point: Point3) -> f64 {
        (point - self.origin).dot(self.axis)
    }

    /// Retract height becomes the minimum transfer plane, and full
    /// retraction sends every transfer up to it.
    pub(crate) fn link(&self, options: &mut LinkOptions) -> Result<(), String> {
        if let Some(z) = self.resolved.at(Slot::Retract) {
            if options.clearance != ClearanceChoice::Auto {
                return Err("This strategy sets its own clearance surface, so it cannot use a retract height.".into());
            }
            options.minimum_transfer_plane_point = Some(
                self.frame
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
