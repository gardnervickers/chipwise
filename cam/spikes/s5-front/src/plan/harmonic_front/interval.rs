use super::{Block, CertifiedFront, Point};

impl CertifiedFront {
    pub(super) fn contour_after(&self, lead: usize, at: Point) -> Result<&[Point], Block> {
        contour_after(&self.trial.chain, lead, at, self.stopped)
    }
}

fn contour_after(
    chain: &[Point],
    lead: usize,
    at: Point,
    stopped: Option<Block>,
) -> Result<&[Point], Block> {
    // A certified prefix may contain only lead motion. The contour starts
    // at the seam and needs at least one accepted chord beyond it.
    chain.get(lead..).filter(|arc| arc.len() >= 2).ok_or_else(|| {
        stopped.unwrap_or(Block {
            at,
            reason: "the trial stopped before the loaded contour",
        })
    })
}

