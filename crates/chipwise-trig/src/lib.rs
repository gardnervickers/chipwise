//! Transcendental functions that give the same bits on every platform.
//!
//! The standard `f64` methods call the platform's math library, whose last
//! bits differ between targets (glibc on x86_64 Linux, Apple's libm on
//! aarch64 macOS). Planning decisions compare such values against
//! thresholds, so those differences change toolpaths. These wrappers use
//! the pure-Rust `libm` crate instead, which computes the same result on
//! every target. `sqrt`, `mul_add`, `abs`, `floor` and friends are exact
//! under IEEE 754 and need no wrapper.

pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}

pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}

/// `(sin(x), cos(x))`, like `f64::sin_cos`.
pub fn sin_cos(x: f64) -> (f64, f64) {
    libm::sincos(x)
}

pub fn tan(x: f64) -> f64 {
    libm::tan(x)
}

pub fn asin(x: f64) -> f64 {
    libm::asin(x)
}

pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}

pub fn atan(x: f64) -> f64 {
    libm::atan(x)
}

/// `y.atan2(x)`.
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

/// `x.hypot(y)`.
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
}

pub fn exp(x: f64) -> f64 {
    libm::exp(x)
}

/// Natural logarithm, like `f64::ln`.
pub fn ln(x: f64) -> f64 {
    libm::log(x)
}

pub fn log2(x: f64) -> f64 {
    libm::log2(x)
}

pub fn log10(x: f64) -> f64 {
    libm::log10(x)
}

/// `x.powf(y)`.
pub fn powf(x: f64, y: f64) -> f64 {
    libm::pow(x, y)
}

pub fn cbrt(x: f64) -> f64 {
    libm::cbrt(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pinned bit patterns: a libm bump that changes results fails here
    /// before it moves toolpaths on any platform.
    #[test]
    fn results_are_pinned() {
        let cases = [
            (sin(1.3089969389957472), 0x3feee8dd4748bf15_u64),
            (cos(1.3089969389957472), 0x3fd0907dc1930690),
            (acos(0.6), 0x3fedac670561bb50),
            (atan2(1.0, 3.0), 0x3fd4978fa3269ee1),
            (hypot(3.0, 4.0), 0x4014000000000000),
        ];
        for (index, (value, bits)) in cases.into_iter().enumerate() {
            assert_eq!(value.to_bits(), bits, "case {index}: {value:e}");
        }
        assert_eq!(sin_cos(0.5), (sin(0.5), cos(0.5)));
    }
}
