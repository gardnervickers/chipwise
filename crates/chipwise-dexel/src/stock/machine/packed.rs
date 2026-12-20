//! Lossless fallback for paths too large to keep as full ray-solver records.
//! Only translations can be rebuilt from the exact start, delta and axis.
//! Check every layer including its resulting bounds before admitting it.
//! Missing layers, changing axes and representation limits leave oversized
//! paths uncached.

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

    fn shift() -> (Layer, RecordedSweep) {
        let layer = Layer {
            low: 0.,
            high: 1.,
            max_radius: 1.,
            component: Component::Cutter,
            radius: Radius::Linear {
                at_low: 1.,
                slope: 0.,
            },
        };
        (
            layer,
            RecordedSweep {
                sweep: Sweep::translated([[0.; 3], [1., 0., 0.], [0., 0., 1.]], layer),
                motion: 11,
                f0: 0.,
                f1: 1.,
                component: layer.component,
                collision: false,
                rotary: true,
            },
        )
    }

    #[test]
    fn encountering_a_turn_keeps_the_original_batch() {
        use crate::sweep::{Outer, Turn};
        let (layer, record) = shift();
        let [turn, _] = Turn::halves(
            [0.; 3],
            [1., 0., 0.],
            [0., 0., 1.],
            0.2,
            [2., 3.],
            1.,
            Outer::Top,
        );
        let turned = RecordedSweep {
            sweep: Sweep::turned(turn, layer),
            ..record
        };
        let records = [record, turned, record];
        assert!(Packed::new(&records, 11, &[vec![layer]]).is_none());
        assert!(
            records
                .iter()
                .zip([record, turned, record])
                .all(|(a, b)| a.same(&b))
        );
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn motion_limit_applies_to_the_local_index() {
        let (layer, mut record) = shift();
        record.motion += u32::MAX as usize;
        let tools = [vec![layer]];
        let packed = Packed::new(&[record], 11, &tools).unwrap();
        let mut out = Vec::new();
        packed.append(&mut out, 11).unwrap();
        assert!(record.same(&out[0]));
        assert!(Packed::new(&out, 10, &tools).is_none());
        assert!(record.same(&out[0]));
    }

    #[test]
    fn exhausting_fraction_ids_never_publishes_a_prefix() {
        struct Refuse;
        impl CompiledStore for Refuse {
            fn lookup(&self, _: &[u8; 32]) -> Option<Arc<CompiledPath>> {
                None
            }
            fn insert(&self, _: [u8; 32], _: Arc<CompiledPath>) {
                panic!("unrepresentable batch was cached")
            }
        }
        let (layer, record) = shift();
        let tools = [vec![layer]];
        let capacity = usize::from(u16::MAX) + 1;
        let make = |i: usize| RecordedSweep {
            f0: i as f64 / (capacity + 1) as f64,
            f1: (i + 1) as f64 / (capacity + 1) as f64,
            ..record
        };
        let mut compiler = SweepCompiler {
            sweeps: Vec::new(),
            tools: &tools,
            grid: Grid::with_pitch([0.; 3], [2.; 3], 1.).unwrap(),
            compiled: Some(&Refuse),
        };
        let count = MAX_PATH_BYTES / size_of::<RecordedSweep>() + 1;
        compiler
            .toolpath(
                11,
                || Some([7; 32]),
                |compiler| {
                    compiler.sweeps.reserve(count);
                    compiler.sweeps.extend((0..capacity).map(make));
                    let packed = Packed::new(&compiler.sweeps, 11, &tools).unwrap();
                    assert_eq!(packed.fractions.len(), capacity);
                    assert_eq!(packed.shifts.last().unwrap().fractions, u16::MAX);
                    compiler.sweeps.resize(count, make(capacity));
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(compiler.sweeps.len(), count);
        for (i, actual) in compiler.sweeps.iter().enumerate() {
            assert!(actual.same(&make(i.min(capacity))));
        }
    }
}
