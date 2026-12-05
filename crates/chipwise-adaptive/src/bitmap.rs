//! Material bitmap: one bit per fine cell, set where removable stock remains.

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

    pub fn row(&self, y: usize) -> &[u64] {
        &self.words[y * self.stride..(y + 1) * self.stride]
    }

    pub fn count(&self) -> u64 {
        self.words.iter().map(|w| u64::from(w.count_ones())).sum()
    }

    /// Word index and mask for each word of bits `x0..=x1` in row `y`,
    /// clipped to the grid.
    fn span(&self, y: i64, x0: i64, x1: i64, mut each: impl FnMut(usize, u64)) {
        if y < 0 || y >= self.height as i64 {
            return;
        }
        let x1 = x1.min(self.width as i64 - 1);
        let x0 = x0.max(0);
        if x1 < x0 {
            return;
        }
        let (x0, x1) = (x0 as usize, x1 as usize);
        let base = y as usize * self.stride;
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

    /// Row spans of the cells whose centres lie in a disc. Coordinates are in
    /// cells; cell `(i, j)` is centred at `(i + 0.5, j + 0.5)`.
    fn disc_rows(cx: f64, cy: f64, r: f64, mut each: impl FnMut(i64, i64, i64)) {
        let j0 = (cy - r - 0.5).ceil() as i64;
        let j1 = (cy + r - 0.5).floor() as i64;
        for j in j0..=j1 {
            let dy = j as f64 + 0.5 - cy;
            let half = (r * r - dy * dy).max(0.0).sqrt();
            let i0 = (cx - half - 0.5).ceil() as i64;
            let i1 = (cx + half - 0.5).floor() as i64;
            if i1 >= i0 {
                each(j, i0, i1);
            }
        }
    }

    /// Material cells under the disc.
    pub fn disc_count(&self, cx: f64, cy: f64, r: f64) -> u64 {
        let mut total = 0u64;
        Self::disc_rows(cx, cy, r, |j, i0, i1| {
            self.span(j, i0, i1, |w, mask| {
                total += u64::from((self.words[w] & mask).count_ones());
            });
        });
        total
    }

    /// Removes the material under the disc and returns how many cells it held.
    pub fn disc_clear(&mut self, cx: f64, cy: f64, r: f64) -> u64 {
        let mut hits: Vec<(usize, u64)> = Vec::new();
        Self::disc_rows(cx, cy, r, |j, i0, i1| {
            self.span(j, i0, i1, |w, mask| {
                if self.words[w] & mask != 0 {
                    hits.push((w, mask));
                }
            });
        });
        let mut total = 0u64;
        for (w, mask) in hits {
            total += u64::from((self.words[w] & mask).count_ones());
            self.words[w] &= !mask;
        }
        total
    }

    /// Clears bits `x0..=x1` of row `y`.
    pub fn clear_span(&mut self, y: i64, x0: i64, x1: i64) {
        let mut masks: Vec<(usize, u64)> = Vec::new();
        self.span(y, x0, x1, |w, mask| masks.push((w, mask)));
        for (w, mask) in masks {
            self.words[w] &= !mask;
        }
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
            for pair in crossings.chunks_exact(2) {
                let i0 = (pair[0] - 0.5).ceil() as i64;
                let i1 = (pair[1] - 0.5).floor() as i64;
                let mut masks: Vec<(usize, u64)> = Vec::new();
                self.span(j as i64, i0, i1, |w, mask| masks.push((w, mask)));
                for (w, mask) in masks {
                    self.words[w] |= mask;
                }
            }
        }
    }
}
