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
    chain
        .get(lead..)
        .filter(|arc| arc.len() >= 2)
        .ok_or_else(|| {
            stopped.unwrap_or(Block {
                at,
                reason: "the trial stopped before the loaded contour",
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_harmonic_lead_requires_an_accepted_contour_chord() {
        let chain = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]];
        let stopped = Block {
            at: chain[2],
            reason: "engagement ceiling",
        };
        for seam in [2, 3, 4] {
            let failure = contour_after(&chain, seam, chain[0], Some(stopped)).unwrap_err();
            assert_eq!(failure.at, stopped.at);
            assert_eq!(failure.reason, stopped.reason);
        }
        assert_eq!(
            contour_after(&chain, 1, chain[0], None).unwrap(),
            &chain[1..]
        );
    }
}
