//! Directed enclosures for arithmetic on the declared f64 input values.

use super::{Interval, Reason, Stop};
use std::ops::{Add, Mul, Sub};

impl Interval {
    pub(super) fn exact(x: f64) -> Self {
        Self { low: x, high: x }
    }

    pub(super) fn finite(self) -> Result<Self, Stop> {
        if !self.low.is_finite() || !self.high.is_finite() || self.low > self.high {
            return Err(Stop::Unknown(Reason::Numeric));
        }
        Ok(self)
    }

    pub(super) fn reciprocal(self) -> Result<Self, Stop> {
        if self.low <= 0. && self.high >= 0. {
            return Err(Stop::Unknown(Reason::Numeric));
        }
        Self {
            low: self.high.recip().next_down(),
            high: self.low.recip().next_up(),
        }
        .finite()
    }

    pub(super) fn square(self) -> Self {
        let bound = self * self;
        Self {
            low: bound.low.max(0.),
            ..bound
        }
    }

    pub(super) fn width(self) -> f64 {
        if self.low == self.high {
            0.
        } else {
            (self.high - self.low).next_up()
        }
    }
}

impl Add for Interval {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self {
            low: (self.low + rhs.low).next_down(),
            high: (self.high + rhs.high).next_up(),
        }
    }
}

impl Sub for Interval {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self {
            low: (self.low - rhs.high).next_down(),
            high: (self.high - rhs.low).next_up(),
        }
    }
}

impl Mul for Interval {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        let products = [
            self.low * rhs.low,
            self.low * rhs.high,
            self.high * rhs.low,
            self.high * rhs.high,
        ];
        if products.iter().any(|p| !p.is_finite()) {
            return Self {
                low: f64::NEG_INFINITY,
                high: f64::INFINITY,
            };
        }
        Self {
            low: products
                .into_iter()
                .fold(f64::INFINITY, f64::min)
                .next_down(),
            high: products
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max)
                .next_up(),
        }
    }
}
