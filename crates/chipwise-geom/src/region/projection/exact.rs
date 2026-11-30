//! Ordering line intersections without rounding their rational coordinates.
//!
//! Coordinates stay as floating-point expansions until boundary topology is
//! fixed. This lets several different pairs of edges name a common junction.

use crate::Point2;
use std::cmp::Ordering;

#[derive(Clone)]
struct Expansion(Vec<f64>);

impl Expansion {
    fn scalar(value: f64) -> Self {
        Self(vec![value])
    }

    fn add_part(&mut self, mut carry: f64) {
        // The error-free TwoSum transform grows a nonoverlapping expansion
        // from its least significant component to its most significant one.
        self.0.retain_mut(|part| {
            let sum = *part + carry;
            let rounded_part = sum - carry;
            let rounded_carry = sum - rounded_part;
            *part = (*part - rounded_part) + (carry - rounded_carry);
            carry = sum;
            *part != 0.0
        });
        if carry != 0.0 {
            self.0.push(carry);
        }
    }

    fn subtract(mut self, other: &Self) -> Self {
        for part in &other.0 {
            self.add_part(-part);
        }
        self
    }

    fn multiply(&self, other: &Self) -> Self {
        let mut product = Self(Vec::new());
        for &a in &self.0 {
            for &b in &other.0 {
                let rounded = a * b;
                product.add_part(a.mul_add(b, -rounded));
                product.add_part(rounded);
            }
        }
        product
    }

    fn negate(&mut self) {
        for part in &mut self.0 {
            *part = -*part;
        }
    }

    fn sign(&self) -> Ordering {
        let leading = self.0.last().copied().unwrap_or(0.0);
        if leading == 0.0 {
            Ordering::Equal
        } else {
            leading.total_cmp(&0.0)
        }
    }

    fn rounded(&self) -> f64 {
        self.0.iter().sum()
    }
}

fn determinant(a: Point2, b: Point2, c: Point2) -> Expansion {
    let difference = |u, v| Expansion::scalar(u).subtract(&Expansion::scalar(v));
    difference(a.x, c.x)
        .multiply(&difference(b.y, c.y))
        .subtract(&difference(a.y, c.y).multiply(&difference(b.x, c.x)))
}

pub(super) struct Intersection {
    numerator: [Expansion; 2],
    denominator: Expansion,
}

impl Intersection {
    pub(super) fn new([a, b]: [Point2; 2], [c, d]: [Point2; 2]) -> Option<Self> {
        let a_side = determinant(c, d, a);
        let b_side = determinant(c, d, b);
        let mut denominator = a_side.clone().subtract(&b_side);
        if denominator.sign() == Ordering::Equal {
            return None;
        }
        let mut numerator = std::array::from_fn(|axis| {
            Expansion::scalar(b[axis])
                .multiply(&a_side)
                .subtract(&Expansion::scalar(a[axis]).multiply(&b_side))
        });
        if denominator.sign() == Ordering::Less {
            denominator.negate();
            for component in &mut numerator {
                component.negate();
            }
        }
        Some(Self {
            numerator,
            denominator,
        })
    }

    pub(super) fn compare_vertex(&self, point: Point2, axis: usize) -> Ordering {
        self.numerator[axis]
            .clone()
            .subtract(&self.denominator.multiply(&Expansion::scalar(point[axis])))
            .sign()
    }

    pub(super) fn compare_intersection(&self, other: &Self, axis: usize) -> Ordering {
        self.numerator[axis]
            .multiply(&other.denominator)
            .subtract(&other.numerator[axis].multiply(&self.denominator))
            .sign()
    }

    pub(super) fn position(&self) -> Point2 {
        let denominator = self.denominator.rounded();
        Point2::new(
            self.numerator[0].rounded() / denominator,
            self.numerator[1].rounded() / denominator,
        )
    }
}
