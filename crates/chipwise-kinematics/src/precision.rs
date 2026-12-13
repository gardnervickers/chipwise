//! Linear coordinate grids shared by fixed-axis planning and NC output.

/// The post splits its allowance between linearization and rounding.
/// Linear and rotary words each get half of the rounding allowance.
#[derive(Clone, Copy, Debug)]
pub struct PostPrecision {
    linearization: f64,
    rounding: f64,
    first: usize,
}

const SCALES: [f64; 10] = [1., 10., 100., 1_000., 10_000., 100_000., 1e6, 1e7, 1e8, 1e9];

impl PostPrecision {
    /// Allocate the post stage's tolerance in millimetres.
    pub fn new(share: f64) -> Self {
        let linearization = share * 0.5;
        let rounding = share - linearization;
        let first = SCALES
            .iter()
            .position(|scale| 1.0 / scale * 3.0_f64.sqrt() * 0.5 <= rounding * 0.5)
            .unwrap_or(SCALES.len());
        Self {
            linearization,
            rounding,
            first,
        }
    }

    /// A post consuming a lowered program independently may use a looser
    /// rounding budget. Require agreement even on coarser grids in that case.
    /// An impossible budget still offers no evidence.
    pub(crate) fn including_coarser_grids(mut self) -> Self {
        if self.first < SCALES.len() {
            self.first = 0;
        }
        self
    }

    /// Maximum chord error in mm.
    pub fn linearization_mm(self) -> f64 {
        self.linearization
    }

    /// Maximum combined rounding error in mm.
    pub fn rounding_mm(self) -> f64 {
        self.rounding
    }

    /// Whether all three linear words fit their share of the error budget.
    pub fn allows_linear(self, decimals: usize) -> bool {
        (self.first..SCALES.len()).contains(&decimals)
    }

    /// True when every supported post grid gives all the coordinates
    /// the same word. A decimal boundary at one precision can be the
    /// centre of a cell at the next, so checking the finest is insufficient.
    pub fn same_linear_word(self, values: &[f64]) -> bool {
        let Some((&first, rest)) = values.split_first() else {
            return false;
        };
        if self.first == SCALES.len() || !values.iter().all(|x| x.abs() <= 1e6) {
            return false;
        }
        rest.iter().all(|&x| x == first)
            || SCALES[self.first..].iter().rev().all(|&scale| {
                let word = ticks(first, scale);
                rest.iter().all(|&x| ticks(x, scale) == word)
            })
    }
}

// Fixed-decimal formatting rounds to nearest, ties to even. At most
// 1e15 ticks are representable here, so half-integers are exact. Only
// a product rounded to a half-integer can hide which side it came from.
// A fused multiply-add recovers the sign of the lost remainder.
fn ticks(value: f64, scale: f64) -> f64 {
    let scaled = value * scale;
    if scaled.fract().abs() == 0.5 {
        let remainder = value.mul_add(scale, -scaled);
        if remainder > 0.0 {
            return scaled.ceil();
        }
        if remainder < 0.0 {
            return scaled.floor();
        }
    }
    scaled.round_ties_even()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_grid_does_not_prove_equivalence() {
        let precision = PostPrecision::new(1e-12);
        assert!(!precision.allows_linear(9));
        assert!(!precision.same_linear_word(&[0., 0.]));
    }
}
