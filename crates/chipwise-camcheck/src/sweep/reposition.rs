//! Part-frame playback of clearance requests. Machine routes belong to lowering.
use chipwise_toolpath::{Clearance, Feed, Pose};

use super::{Intent, MOVE_LIMIT, SpanReplay};
use crate::Error;

impl SpanReplay<'_> {
    pub(super) fn reposition(
        &mut self,
        from: Pose,
        to: Pose,
        via: Clearance,
        tolerance: f64,
    ) -> Result<(), Error> {
        let remaining = MOVE_LIMIT.saturating_sub(self.motion.moves.len());
        let legs = via
            .replay_legs(from, to, tolerance, remaining)
            .map_err(|e| self.invalid(e.message()))?;
        for leg in legs {
            self.interpolate(
                leg.item,
                leg.from,
                leg.to,
                Intent::untagged(leg.kind, Feed::Rapid),
                None,
            )?;
        }
        Ok(())
    }
}
