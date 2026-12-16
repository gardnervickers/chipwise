//! Material bitmap: one bit per fine cell, set where removable stock remains.

mod sweep;
mod trial;
pub(crate) use sweep::Contact;
pub(crate) use trial::Trial;

#[derive(Clone)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    stride: usize,
    words: Vec<u64>,
}

impl Bitmap {
    pub fn new(width: usize, height: usize) -> Self {
        let stride = width.div_ceil(64);
        Self {
            width,
            height,
            stride,
            words: vec![0; stride * height],
        }
    }

    pub fn count(&self) -> u64 {
        self.words.iter().map(|w| u64::from(w.count_ones())).sum()
    }

    /// Word index and mask for each word of bits `x0..=x1` in row `y`,
    /// clipped to the grid.
    fn span(&self, y: i64, x0: i64, x1: i64, each: impl FnMut(usize, u64)) {
        Self::words_of(self.width, self.height, self.stride, y, x0, x1, each);
    }

    fn words_of(
        width: usize,
        height: usize,
        stride: usize,
        y: i64,
        x0: i64,
        x1: i64,
        mut each: impl FnMut(usize, u64),
    ) {
        if y < 0 || y >= height as i64 {
            return;
        }
        let x1 = x1.min(width as i64 - 1);
        let x0 = x0.max(0);
        if x1 < x0 {
            return;
        }
        let (x0, x1) = (x0 as usize, x1 as usize);
        let base = y as usize * stride;
        let (w0, w1) = (x0 / 64, x1 / 64);
        let head = !0u64 << (x0 % 64);
        let tail = !0u64 >> (63 - x1 % 64);
        if w0 == w1 {
            each(base + w0, head & tail);
        } else {
            each(base + w0, head);
            for w in w0 + 1..w1 {
                each(base + w, !0);
            }
            each(base + w1, tail);
        }
    }

    /// Whether the `size`-cell block at block coordinates `(i, j)` holds
    /// any material.
    pub fn block_any(&self, i: usize, j: usize, size: usize) -> bool {
        let x = i * size;
        let mask = ((1u64 << size) - 1) << (x % 64);
        (0..size).any(|k| self.words[(j * size + k) * self.stride + x / 64] & mask != 0)
    }

    /// Require every cell of the enclosing square to be live. A clipped
    /// patch or even a partial earlier cut rules out a fresh opening.
    pub fn solid_square(&self, [x, y]: [f64; 2], half: f64) -> bool {
        let (x0, x1) = (floor(x - half), ceil(x + half) - 1);
        let (y0, y1) = (floor(y - half), ceil(y + half) - 1);
        x0 >= 0
            && y0 >= 0
            && x1 < self.width as i64
            && y1 < self.height as i64
            && (y0..=y1).all(|j| {
                let mut full = true;
                self.span(j, x0, x1, |i, mask| full &= self.words[i] & mask == mask);
                full
            })
    }

    /// Even-odd fill of `rings` (cell coordinates), sampled at cell centres.
    pub fn fill_even_odd(&mut self, rings: &[Vec<[f64; 2]>]) {
        let mut crossings: Vec<f64> = Vec::new();
        for j in 0..self.height {
            let y = j as f64 + 0.5;
            crossings.clear();
            for ring in rings {
                for (k, a) in ring.iter().enumerate() {
                    let b = ring[(k + 1) % ring.len()];
                    if (a[1] <= y) != (b[1] <= y) {
                        crossings.push(a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                    }
                }
            }
            crossings.sort_by(f64::total_cmp);
            for pair in crossings.as_chunks::<2>().0 {
                let i0 = ceil(pair[0] - 0.5);
                let i1 = floor(pair[1] - 0.5);
                let mut masks: Vec<(usize, u64)> = Vec::new();
                self.span(j as i64, i0, i1, |w, mask| masks.push((w, mask)));
                for (w, mask) in masks {
                    self.words[w] |= mask;
                }
            }
        }
    }
}

/// `x.floor() as i64`, without the library call the baseline x86-64
/// target makes for `floor`: the cast truncates toward zero, and one step
/// down corrects a negative fraction. Exact for every input, including
/// NaN and values past the integer range, where the casts saturate alike.
#[inline]
fn floor(x: f64) -> i64 {
    let t = x as i64;
    if t as f64 > x { t.saturating_sub(1) } else { t }
}

/// `x.ceil() as i64`; see [floor].
#[inline]
fn ceil(x: f64) -> i64 {
    let t = x as i64;
    if (t as f64) < x {
        t.saturating_add(1)
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn integer_floor_and_ceil_match_the_library() {
        let mut values = vec![
            0.0,
            -0.0,
            0.5,
            -0.5,
            1.0,
            -1.0,
            1.0 - f64::EPSILON,
            -1.0 + f64::EPSILON,
            2.5e15 + 0.5,
            -2.5e15 - 0.5,
            1e19,
            -1e19,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        values.extend((-2000..2000).map(|k| k as f64 * 0.0137 - 0.5));
        for x in values {
            assert_eq!(super::floor(x), x.floor() as i64, "floor {x}");
            assert_eq!(super::ceil(x), x.ceil() as i64, "ceil {x}");
        }
    }
}
