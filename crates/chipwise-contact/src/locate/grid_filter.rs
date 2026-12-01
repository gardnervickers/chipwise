//! Radial candidate packets over shared grid bounds.

use chipwise_geom::Vec2;
use pulp::{Arch, Simd, WithSimd};

use crate::ContactBackend;

/// Grid centers and candidate bounds in flat, contiguous columns.
///
/// Each pair in the min and max arrays holds the X and Y columns,
/// respectively. All candidate columns have the same length.
pub struct RadialPacket<'a> {
    /// Query centers, in output order.
    pub centers: &'a [[f64; 2]],
    /// Candidate minimum X and Y coordinates.
    pub min: [&'a [f64]; 2],
    /// Candidate maximum X and Y coordinates.
    pub max: [&'a [f64]; 2],
    /// Squared radial limit for each candidate, including its padding.
    pub reach_squared: &'a [f64],
}

/// A surviving (query, candidate) pair. Slots index the input buffers.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct RadialMatch {
    /// Query slot in the centers buffer.
    pub query: u32,
    /// Candidate slot in the bounds buffers.
    pub candidate: u32,
    /// Radial distance squared for the built-in host backends.
    pub distance_squared: f64,
}

/// Conservative radial broad phase for a packet of contact queries.
///
/// Preserve every intersecting lane and return matches in ascending
/// (query, candidate) order. A custom implementation may keep uncertain
/// lanes. The CPU recomputes their exact distances and owns refinement.
/// The distance field is informational for custom implementations.
pub trait CandidateCull: Sync {
    /// Replaces the response buffer with the surviving pairs.
    fn radial_candidates(&self, packet: RadialPacket<'_>, matches: &mut Vec<RadialMatch>);
}

/// Scalar radial packet processing.
pub struct ScalarCull;

/// Runtime-dispatched SIMD radial packet processing.
pub struct SimdCull;

impl CandidateCull for ScalarCull {
    fn radial_candidates(&self, packet: RadialPacket<'_>, matches: &mut Vec<RadialMatch>) {
        matches.clear();
        for (query, &center) in packet.centers.iter().enumerate() {
            packet.scalar(0, query, center.into(), matches);
        }
    }
}

impl CandidateCull for SimdCull {
    fn radial_candidates(&self, packet: RadialPacket<'_>, matches: &mut Vec<RadialMatch>) {
        matches.clear();
        let arch = ContactBackend::Simd.arch();
        if matches!(arch, Arch::Scalar) {
            ScalarCull.radial_candidates(packet, matches);
        } else {
            arch.dispatch(Filter { packet, matches });
        }
    }
}

impl CandidateCull for ContactBackend {
    fn radial_candidates(&self, packet: RadialPacket<'_>, matches: &mut Vec<RadialMatch>) {
        match self {
            Self::Scalar => ScalarCull.radial_candidates(packet, matches),
            Self::Simd => SimdCull.radial_candidates(packet, matches),
        }
    }
}

#[derive(Default)]
pub(super) struct GridBounds {
    pub index: Vec<u32>,
    min: [Vec<f64>; 2],
    max: [Vec<f64>; 2],
    reach_squared: Vec<f64>,
}

impl GridBounds {
    pub(super) fn clear(&mut self) {
        self.index.clear();
        for axis in 0..2 {
            self.min[axis].clear();
            self.max[axis].clear();
        }
        self.reach_squared.clear();
    }

    pub(super) fn push(&mut self, index: u32, min: Vec2, max: Vec2, reach: f64) {
        self.index.push(index);
        for axis in 0..2 {
            self.min[axis].push(min[axis]);
            self.max[axis].push(max[axis]);
        }
        self.reach_squared.push(reach * reach);
    }

    pub(super) fn filter(
        &self,
        centers: &[[f64; 2]],
        backend: ContactBackend,
        custom: Option<&dyn CandidateCull>,
        out: &mut Vec<RadialMatch>,
    ) {
        let packet = || RadialPacket {
            centers,
            min: [self.min[0].as_slice(), self.min[1].as_slice()],
            max: [self.max[0].as_slice(), self.max[1].as_slice()],
            reach_squared: &self.reach_squared,
        };
        if let Some(custom) =
            custom.filter(|_| centers.iter().all(|&c| Vec2::from_array(c).is_finite()))
        {
            custom.radial_candidates(packet(), out);
            let packet = packet();
            out.retain_mut(|hit| {
                let slot = hit.candidate as usize;
                hit.distance_squared =
                    packet.distance_squared(slot, centers[hit.query as usize].into());
                hit.distance_squared <= self.reach_squared[slot]
            });
        } else {
            backend.radial_candidates(packet(), out);
        }
    }
}

impl RadialPacket<'_> {
    fn distance_squared(&self, i: usize, center: Vec2) -> f64 {
        let min = Vec2::new(self.min[0][i], self.min[1][i]);
        let max = Vec2::new(self.max[0][i], self.max[1][i]);
        let delta = center - center.clamp(min, max);
        delta.length_squared()
    }

    fn scalar(&self, start: usize, query: usize, center: Vec2, out: &mut Vec<RadialMatch>) {
        for i in start..self.reach_squared.len() {
            let distance_squared = self.distance_squared(i, center);
            if distance_squared <= self.reach_squared[i] {
                out.push(RadialMatch {
                    query: query as u32,
                    candidate: i as u32,
                    distance_squared,
                });
            }
        }
    }
}

struct Filter<'a> {
    packet: RadialPacket<'a>,
    matches: &'a mut Vec<RadialMatch>,
}

impl WithSimd for Filter<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let lanes = S::F64_LANES;
        let end = self.packet.reach_squared.len() / lanes * lanes;
        let zero = simd.splat_f64s(0.0);
        for (query, &center) in self.packet.centers.iter().enumerate() {
            if !Vec2::from_array(center).is_finite() {
                self.packet.scalar(0, query, center.into(), self.matches);
                continue;
            }
            let centers = center.map(|x| simd.splat_f64s(x));
            for start in (0..end).step_by(lanes) {
                let load = |column: &[f64]| simd.partial_load_f64s(&column[start..start + lanes]);
                let square_delta = |i: usize| {
                    let x = centers[i];
                    let lo = load(self.packet.min[i]);
                    let hi = load(self.packet.max[i]);
                    // The sign of a zero distance vanishes upon squaring.
                    let delta = simd.max_f64s(
                        zero,
                        simd.max_f64s(simd.sub_f64s(lo, x), simd.sub_f64s(x, hi)),
                    );
                    simd.mul_f64s(delta, delta)
                };
                let distance = simd.add_f64s(square_delta(0), square_delta(1));
                let keep = simd.less_than_or_equal_f64s(distance, load(self.packet.reach_squared));
                let mut values = [0.0; 4];
                simd.partial_store_f64s(
                    &mut values[..lanes],
                    simd.select_f64s_m64s(keep, distance, simd.splat_f64s(-1.0)),
                );
                for (lane, &distance_squared) in values[..lanes].iter().enumerate() {
                    if distance_squared >= 0.0 {
                        self.matches.push(RadialMatch {
                            query: query as u32,
                            candidate: (start + lane) as u32,
                            distance_squared,
                        });
                    }
                }
            }
            self.packet.scalar(end, query, center.into(), self.matches);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radial_packet_keeps_distance_bits_and_order_for_mixed_lanes() {
        let min = [-0.0, 0.0, -2.0, f64::MIN_POSITIVE, -1e200];
        let max = [0.0, 2.0, -1.0, 4.0, -1e180];
        let centers = [
            [-0.0, 0.0],
            [0.0, -0.0],
            [f64::from_bits(0x7ff8_0000_0000_0042), 0.0],
            [f64::MAX, -f64::MAX],
            [-1.0, 1.0],
        ];
        let packet = || RadialPacket {
            centers: &centers,
            min: [&min, &min],
            max: [&max, &max],
            reach_squared: &[0.0, 1.0, 4.0, 8.0, f64::INFINITY],
        };
        let mut scalar = Vec::new();
        let mut simd = Vec::new();
        ScalarCull.radial_candidates(packet(), &mut scalar);
        SimdCull.radial_candidates(packet(), &mut simd);
        let bits = |hits: Vec<RadialMatch>| {
            hits.into_iter()
                .map(|hit| (hit.query, hit.candidate, hit.distance_squared.to_bits()))
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(scalar), bits(simd));
    }
}
