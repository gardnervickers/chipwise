//! Radial reach filter for queries sharing a grid block's candidate bounds.

use chipwise_geom::Vec2;
use pulp::{Arch, Simd, WithSimd};

#[derive(Default)]
pub(super) struct GridBounds {
    index: Vec<u32>,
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

    pub(super) fn filter(&self, center: Vec2, arch: Arch, out: &mut Vec<u32>) {
        if !center.is_finite() || matches!(arch, Arch::Scalar) {
            self.scalar(0, center, out);
        } else {
            arch.dispatch(Filter {
                bounds: self,
                center,
                out,
            });
        }
    }

    fn scalar(&self, start: usize, center: Vec2, out: &mut Vec<u32>) {
        for i in start..self.index.len() {
            let min = Vec2::new(self.min[0][i], self.min[1][i]);
            let max = Vec2::new(self.max[0][i], self.max[1][i]);
            let delta = center - center.clamp(min, max);
            if delta.length_squared() <= self.reach_squared[i] {
                out.push(self.index[i]);
            }
        }
    }
}

struct Filter<'a> {
    bounds: &'a GridBounds,
    center: Vec2,
    out: &'a mut Vec<u32>,
}

impl WithSimd for Filter<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let lanes = S::F64_LANES;
        let end = self.bounds.index.len() / lanes * lanes;
        let center = self.center.to_array().map(|x| simd.splat_f64s(x));
        for start in (0..end).step_by(lanes) {
            let load = |column: &[f64]| simd.partial_load_f64s(&column[start..start + lanes]);
            let square_delta = |i: usize| {
                let x = center[i];
                let lo = load(&self.bounds.min[i]);
                let hi = load(&self.bounds.max[i]);
                // The scalar clamp yields the nearest endpoint or x.
                // Use the unsigned distance to that endpoint. Finite input
                // differences cannot produce NaN. The sign of zero vanishes
                // on squaring, including on ISAs with different max ties.
                let delta = simd.max_f64s(
                    simd.splat_f64s(0.0),
                    simd.max_f64s(simd.sub_f64s(lo, x), simd.sub_f64s(x, hi)),
                );
                simd.mul_f64s(delta, delta)
            };
            let distance = simd.add_f64s(square_delta(0), square_delta(1));
            let keep = simd.less_than_or_equal_f64s(distance, load(&self.bounds.reach_squared));
            let mut flags = [0.0; 4];
            simd.partial_store_f64s(
                &mut flags[..lanes],
                simd.select_f64s_m64s(keep, simd.splat_f64s(1.0), simd.splat_f64s(0.0)),
            );
            for (lane, flag) in flags[..lanes].iter().enumerate() {
                if *flag != 0.0 {
                    self.out.push(self.bounds.index[start + lane]);
                }
            }
        }
        self.bounds.scalar(end, self.center, self.out);
    }
}
