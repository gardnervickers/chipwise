//! Closed cutter sweeps, in fine cell units.

use super::{Bitmap, ceil, floor};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Contact {
    pub cells: u64,
    /// Deepest remaining centre measured from the right edge of the cut.
    pub width: f64,
}

impl Bitmap {
    pub(crate) fn contact(&self, a: [f64; 2], b: [f64; 2], r: f64) -> Contact {
        sweep(self.width, self.height, self.stride, a, b, r, |i, mask| {
            self.words[i] & mask
        })
    }

    /// Report contact with incoming material and remove exactly those cells.
    pub(crate) fn sweep_clear(&mut self, a: [f64; 2], b: [f64; 2], r: f64) -> Contact {
        sweep(self.width, self.height, self.stride, a, b, r, |i, mask| {
            let hit = self.words[i] & mask;
            self.words[i] &= !mask;
            hit
        })
    }
}

/// Include both closed endpoint discs even when a nearly tangent
/// projection lands just inside the straight section.
#[cold]
fn outside([u, v]: [f64; 2], [z, w]: [f64; 2], [dx, dy]: [f64; 2], len2: f64, r2: f64) -> bool {
    if u * u + v * v <= r2 || z * z + w * w <= r2 {
        return false;
    }
    let dot = u * dx + v * dy;
    let cross = dx * v - dy * u;
    dot <= 0.0 || dot >= len2 || cross * cross > r2 * len2
}

fn sweep(
    width: usize,
    height: usize,
    stride: usize,
    a: [f64; 2],
    b: [f64; 2],
    r: f64,
    mut visit: impl FnMut(usize, u64) -> u64,
) -> Contact {
    // Always rasterize upwards (rightwards on a horizontal), so reversing a
    // move changes the engagement direction but never its set of cells.
    let reverse = a[1] > b[1] || (a[1] == b[1] && a[0] > b[0]);
    let (lo, hi) = if reverse { (b, a) } else { (a, b) };
    let dx = hi[0] - lo[0];
    let dy = hi[1] - lo[1];
    let len2 = dx * dx + dy * dy;
    let length = len2.sqrt();
    let inv = if length == 0.0 { 0.0 } else { 1.0 / length };
    let tangent = r * dx * inv;
    let slope = if dy == 0.0 { 0.0 } else { dx / dy };
    // The straight edges solve x*dy - y*dx = +/- r*length. Split off
    // |dx| before dividing to avoid subtracting large nearly equal terms
    // for shallow slopes. length - |dx| = dy^2 / (length + |dx|).
    let side = if dy == 0.0 {
        0.0
    } else {
        r * dy / (length + dx.abs())
    };
    let offset = r.copysign(dx);
    // A tangent solved for x can round to either side of a centre.
    // Search slightly outwards and decide only the ambiguous boundary
    // cells by squared distance. The search margin never enlarges the cut.
    let margin = 32.0 * f64::EPSILON * (1.0 + lo[0].abs() + hi[0].abs() + r);
    let mut result = Contact::default();
    let mut deepest = f64::NEG_INFINITY;
    let j0 = ceil(lo[1] - r - 0.5).max(0);
    let j1 = floor(hi[1] + r - 0.5).min(height as i64 - 1);
    for j in j0..=j1 {
        let y = j as f64 + 0.5;
        let v = y - lo[1];
        let w = y - hi[1];
        if v < -r || w > r {
            continue;
        }
        let half = |h: f64| (r * r - h * h).max(0.0).sqrt();
        // Each row of the convex sweep is a single interval. Its two
        // endpoints transition from a cap to a tangent and back to a cap
        // at opposite vertical offsets from the segment endpoints.
        let left = if dy == 0.0 || v <= tangent {
            lo[0] - half(v)
        } else if w >= tangent {
            hi[0] - half(w)
        } else {
            lo[0] + (v - offset) * slope - side
        };
        let right = if dy == 0.0 || w >= -tangent {
            hi[0] + half(w)
        } else if v <= -tangent {
            lo[0] + half(v)
        } else {
            lo[0] + (v + offset) * slope + side
        };
        let excluded = |x: f64| outside([x - lo[0], v], [x - hi[0], w], [dx, dy], len2, r * r);
        // Shift centres to positive integers. Truncation suffices because
        // words_of clips everything to the left of column zero.
        let mut i0 = (left + 0.5 - margin) as i64;
        let mut i1 = ((right + 0.5 + margin) as i64).max(0) - 1;
        let first = i0 as f64 + 0.5;
        let last = i1 as f64 + 0.5;
        if first - left <= margin && excluded(first) {
            i0 = i0.saturating_add(1);
        }
        if right - last <= margin && excluded(last) {
            i1 -= 1;
        }
        let base = j as usize * stride;
        Bitmap::words_of(width, height, stride, j, i0, i1, |i, mask| {
            let hits = visit(i, mask);
            if hits != 0 {
                result.cells += u64::from(hits.count_ones());
                // Width varies monotonically along each word.
                let bit = if reverse {
                    63 - hits.leading_zeros()
                } else {
                    hits.trailing_zeros()
                };
                let x = ((i - base) * 64 + bit as usize) as f64 + 0.5;
                let cross = dx * v - dy * (x - lo[0]);
                deepest = deepest.max(if reverse { -cross } else { cross });
            }
        });
    }
    if result.cells != 0 {
        result.width = if length == 0.0 {
            2.0 * r
        } else {
            r + deepest / length
        };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock(width: usize, height: usize) -> Bitmap {
        let mut material = Bitmap::new(width, height);
        for y in 0..height {
            Bitmap::words_of(
                width,
                height,
                material.stride,
                y as i64,
                0,
                width as i64,
                |i, mask| material.words[i] = mask,
            );
        }
        material
    }

    // Scalar point/segment distance using the projected length, with no
    // scanline rounding. Avoid division in the closed-boundary comparison.
    fn check(stock: &mut Bitmap, a: [f64; 2], b: [f64; 2], r: f64) {
        let mut expected = stock.clone();
        let mut contact = Contact::default();
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dy * dy;
        for j in 0..stock.height {
            for i in 0..stock.width {
                let mask = 1_u64 << (i % 64);
                let word = &mut expected.words[j * stock.stride + i / 64];
                if *word & mask == 0 {
                    continue;
                }
                let x = i as f64 + 0.5 - a[0];
                let y = j as f64 + 0.5 - a[1];
                let t = x * dx + y * dy;
                let inside = if t <= 0.0 {
                    x * x + y * y <= r * r
                } else if t >= len2 {
                    (x - dx).powi(2) + (y - dy).powi(2) <= r * r
                } else {
                    (x * x + y * y) * len2 - t * t <= r * r * len2
                };
                if inside {
                    *word &= !mask;
                    contact.cells += 1;
                    let width = if len2 == 0.0 {
                        2.0 * r
                    } else {
                        r - (x * dy - y * dx) / len2.sqrt()
                    };
                    contact.width = contact.width.max(width);
                }
            }
        }
        let measured = stock.contact(a, b, r);
        let removed = stock.sweep_clear(a, b, r);
        assert_eq!(measured.cells, removed.cells);
        assert_eq!(measured.width, removed.width);
        assert_eq!(measured.cells, contact.cells, "{a:?} -> {b:?} r={r}");
        assert!(
            (measured.width - contact.width).abs() < 1e-11,
            "{measured:?} vs {contact:?}"
        );
        assert_eq!(stock.words, expected.words);
        for after in [
            stock.contact(b, a, r),
            stock.contact(b, b, r),
            stock.contact(a, a, r),
        ] {
            assert_eq!(after.cells, 0);
            assert_eq!(after.width, 0.0);
        }
    }

    #[test]
    fn width_uses_the_directed_side_and_incoming_stock() {
        let mut material = Bitmap::new(129, 41);
        let (a, b, r) = ([2.5, 19.5], [96.5, 19.5], 8.0);
        material.words[13 * material.stride + 1] = 1; // (64.5, 13.5)
        assert_eq!(material.contact(a, b, r).width, 2.0);
        assert_eq!(material.contact(b, a, r).width, 14.0);
        assert_eq!(material.sweep_clear(a, b, r).width, 2.0);
        assert_eq!(material.contact(b, a, r).width, 0.0);
    }

    #[test]
    fn nearly_tangent_motion_still_clears_the_endpoint_disc() {
        let mut material = Bitmap::new(128, 90);
        let a = [88.5, 82.5];
        let b = [118.11614543376626, 60.287890924682806];
        // The centre at a + (3, 4) lies exactly on the cap. Its projection
        // falls just inside the segment where squared line distance can
        // round above 25.
        material.words[86 * material.stride + 1] = 1 << (91 - 64);
        assert_eq!(material.sweep_clear(b, a, 5.0).cells, 1);
        assert_eq!(material.contact(a, a, 5.0).cells, 0);
    }

    #[test]
    fn closed_caps_and_tangencies() {
        for (a, b, r) in [
            ([40.5, 5.5], [12.5, 26.5], 1.0),
            ([15.5, 6.5], [27.5, 22.5], 5.0),
            ([63.5, 27.5], [63.5, 27.5], 5.0),
            ([1.5, 6.5], [128.5, 6.5], 1.0),
            ([63.5, 0.5], [63.5, 22.5], 0.0),
            ([62.5, 3.5], [65.5, 3.5], 1.0_f64.next_down()),
            ([65.5, 3.5], [65.5, 15.5], 1.0_f64.next_down()),
            ([-7.5, 25.5], [140.5, 25.5 + 1.0e-10], 4.0),
            ([12.5, 6.5], [12.5, 6.5], 0.0),
        ] {
            check(&mut stock(131, 40), a, b, r);
            check(&mut stock(131, 40), b, a, r);
        }
    }

    #[test]
    fn clipped_sparse_sweeps_and_chronological_turns() {
        let mut seed = 3_u32;
        let mut sample = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 10) as f64 / (1 << 22) as f64
        };
        for r in [0.23, 0.99, 3.0, 16.125, 128.0] {
            let mut material = stock(137, 77);
            for i in (0..material.height).step_by(3) {
                Bitmap::words_of(
                    material.width,
                    material.height,
                    material.stride,
                    i as i64,
                    0,
                    80,
                    |word, mask| material.words[word] &= !mask,
                );
            }
            for _ in 0..40 {
                let mut left = material.clone();
                let mut a = [sample() * 180.0 - 20.0, sample() * 100.0 - 15.0];
                check(&mut left, a, a, r);
                for step in [0.1, 1.0, 40.0, 200.0] {
                    let b = [
                        a[0] + step * (sample() - 0.5),
                        a[1] + step * (sample() - 0.5),
                    ];
                    check(&mut left, a, b, r);
                    a = b;
                }
            }
        }
    }
}
