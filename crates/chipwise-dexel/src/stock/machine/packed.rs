//! Lossless fallback for paths too large to keep as full ray-solver records.
//! Only translations can be rebuilt from the exact start, delta and axis.
//! Check every layer including its resulting bounds before admitting it.
//! Missing layers, turns and representation limits leave the path uncached.

use super::*;
use crate::sweep::Sweep;

// Per-path work limits, independent of available host space. Bound the
// linear search through candidate layers and the dictionary to u16 ids.
const MAX_LAYERS: usize = 64;

struct Shift {
    inputs: [[f64; 3]; 3],
    motion: u32,
    // Low bits carry collision and rotary status in original sweep order.
    layer: u16,
    fractions: u16,
}

pub(super) struct Packed {
    shifts: Box<[Shift]>,
    fractions: Box<[[f64; 2]]>,
    layers: Box<[Layer]>,
}

impl Packed {
    pub(super) fn bytes(&self) -> usize {
        size_of_val(&*self.shifts) + size_of_val(&*self.fractions) + size_of_val(&*self.layers)
    }

    pub(super) fn new(
        records: &[RecordedSweep],
        first: usize,
        tools: &[Vec<Layer>],
    ) -> Option<Self> {
        if records.len() > MAX_PATH_BYTES / size_of::<Shift>()
            || tools.iter().map(Vec::len).sum::<usize>() > MAX_LAYERS
        {
            return None;
        }
        let layers: Box<[_]> = tools.iter().flatten().copied().collect();
        let mut ids = std::collections::HashMap::new();
        let mut fractions = Vec::new();
        let mut shifts = Vec::with_capacity(records.len());
        for r in records {
            let inputs = r.sweep.shift()?;
            let layer = layers
                .iter()
                .position(|l| l.component == r.component && r.sweep.matches_layer(*l))?;
            let pair = [r.f0, r.f1];
            let id = match ids.entry(pair.map(f64::to_bits)) {
                std::collections::hash_map::Entry::Occupied(e) => *e.get(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let id = u16::try_from(fractions.len()).ok()?;
                    fractions.push(pair);
                    *e.insert(id)
                }
            };
            shifts.push(Shift {
                inputs,
                motion: r.motion.checked_sub(first)?.try_into().ok()?,
                layer: (layer as u16) << 2 | (r.rotary as u16) << 1 | r.collision as u16,
                fractions: id,
            });
        }
        let packed = Self {
            shifts: shifts.into_boxed_slice(),
            fractions: fractions.into_boxed_slice(),
            layers,
        };
        (packed.bytes() + size_of::<CompiledPath>() <= MAX_PATH_BYTES).then_some(packed)
    }

    pub(super) fn append(
        &self,
        out: &mut Vec<RecordedSweep>,
        first: usize,
    ) -> Result<(), SweepError> {
        self.append_with_room(out, first, super::super::MAX_SWEEPS - out.len())
    }

    fn append_with_room(
        &self,
        out: &mut Vec<RecordedSweep>,
        first: usize,
        remaining: usize,
    ) -> Result<(), SweepError> {
        super::super::check_batch_motion(remaining, first, |i| {
            self.shifts.get(i).map(|r| r.motion as usize)
        })?;
        out.extend(self.shifts.iter().map(|s| {
            let layer = self.layers[(s.layer >> 2) as usize];
            let [f0, f1] = self.fractions[s.fractions as usize];
            RecordedSweep {
                sweep: Sweep::translated(s.inputs, layer),
                motion: first + s.motion as usize,
                f0,
                f1,
                component: layer.component,
                collision: s.layer & 1 != 0,
                rotary: s.layer & 2 != 0,
            }
        }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::{CircularRadius, Component, Radius};

    #[test]
    fn packed_shifts_rebind_only_the_motion_base() {
        let mut layers = vec![];
        let mut records = vec![];
        for (i, radius) in [
            Radius::Linear {
                at_low: 1.0,
                slope: -0.0,
            },
            Radius::Sphere {
                radius: 2.0,
                center: 1.0,
            },
            Radius::Circular(CircularRadius::new(0.0, 3.0, 0.0, 3.0)),
        ]
        .into_iter()
        .enumerate()
        {
            let layer = Layer {
                low: 0.0,
                high: 1.0,
                max_radius: 3.0,
                component: [Component::Cutter, Component::Holder, Component::Shank][i],
                radius,
            };
            // Identical axial interval and component, different envelope.
            layers.push(Layer {
                max_radius: 4.0,
                ..layer
            });
            layers.push(layer);
            for j in 0..3 {
                let inputs = [[1.0, 2.0, -0.0], [0.25, 1e-18, -0.3], [0.0, 0.6, 0.8]];
                records.push(RecordedSweep {
                    sweep: Sweep::translated(inputs, layer),
                    motion: 20 + i * 5,
                    f0: [0.0, -0.0, 0.25][j],
                    f1: 0.75,
                    component: layer.component,
                    collision: i != 0 || j == 2,
                    rotary: j != 0,
                });
            }
        }
        assert!(Packed::new(&records, 21, &[layers.clone()]).is_none());
        let mut candidates = layers.clone();
        candidates.resize(MAX_LAYERS, layers[0]);
        assert!(Packed::new(&records, 20, &[candidates.clone()]).is_some());
        candidates.push(layers[0]);
        assert!(Packed::new(&records, 20, &[candidates]).is_none());
        let packed = Packed::new(&records, 20, &[layers]).unwrap();
        assert_eq!(packed.fractions.len(), 3);
        let mut out = Vec::new();
        let err = packed
            .append_with_room(&mut out, 9, records.len() - 1)
            .unwrap_err();
        assert_eq!(err.motion, Some(19));
        assert!(out.is_empty());
        packed.append_with_room(&mut out, 9, records.len()).unwrap();
        assert_eq!(out.len(), records.len());
        for (expected, got) in records.iter_mut().zip(out) {
            expected.motion -= 11;
            assert!(expected.same(&got));
        }
    }
}
