//! Independent ring samples and dependent angle refinement probes.

use chipwise_geom::Point3;

pub(super) struct Probes<'a, Point, Batch> {
    /// Pre-move stock is only available during chronological replay.
    pub(super) prior: Option<&'a dyn Fn(Point3) -> bool>,
    pub(super) point: Point,
    pub(super) batch: Option<Batch>,
}

pub(super) struct Scratch {
    points: [Point3; 64],
    indices: [u8; 64],
    inside: [bool; 64],
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            points: [Point3::ZERO; 64],
            indices: [0; 64],
            inside: [false; 64],
        }
    }
}

impl Scratch {
    pub(super) fn sampled_angles(
        &mut self,
        masks: &mut [u64],
        angles: &[(f64, f64, f64)],
        sample: impl Fn(f64, f64) -> Option<Point3>,
        batch: &impl Fn(&[Point3], &mut [bool]),
    ) {
        let Self {
            points,
            indices,
            inside,
        } = self;
        for (angles, mask) in angles.chunks(64).zip(masks) {
            let mut count = 0;
            for (i, &(_, sin, cos)) in angles.iter().enumerate() {
                if let Some(point) = sample(sin, cos) {
                    points[count] = point;
                    indices[count] = i as u8;
                    count += 1;
                }
            }
            let inside = &mut inside[..count];
            if count != 0 {
                batch(&points[..count], inside);
            }
            *mask = 0;
            for (&i, &mut present) in indices.iter().zip(inside) {
                *mask |= u64::from(present) << i;
            }
        }
    }
}

/// Sector indices that differ from the preceding sector, excluding the seam.
pub(super) fn transitions(masks: &[u64], len: usize) -> impl Iterator<Item = usize> + '_ {
    let mut previous = masks.first().copied().unwrap_or_default() & 1;
    masks.iter().enumerate().flat_map(move |(word, &mask)| {
        let mut changes = mask ^ ((mask << 1) | previous);
        previous = mask >> 63;
        if word + 1 == masks.len() && !len.is_multiple_of(64) {
            changes &= (1 << (len % 64)) - 1;
        }
        std::iter::from_fn(move || {
            if changes == 0 {
                return None;
            }
            let sector = changes.trailing_zeros() as usize;
            changes &= changes - 1;
            Some(word * 64 + sector)
        })
    })
}
