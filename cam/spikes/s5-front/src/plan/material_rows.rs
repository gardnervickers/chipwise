use std::rc::Rc;

use crate::section::Point;

use super::{Material, row_masks};

// Copy-on-write unit for trial stock and the vertical extent of the index.
const BAND_ROWS: usize = 16;

#[derive(Clone)]
pub(super) struct StockRows {
    bands: Rc<Vec<Rc<Band>>>,
    words_per_row: usize,
    pub(super) population: usize,
}

#[derive(Clone)]
struct Band {
    words: Vec<u64>,
    occupied_rows: Vec<u8>,
}

impl StockRows {
    pub(super) fn new(words_per_row: usize, words: Vec<u64>) -> Self {
        let population = words.iter().map(|word| word.count_ones() as usize).sum();
        let bands = words
            .chunks((BAND_ROWS * words_per_row).max(1))
            .map(|words| {
                let mut occupied_rows = vec![0; words_per_row];
                for row in words.chunks_exact(words_per_row) {
                    for (count, &word) in occupied_rows.iter_mut().zip(row) {
                        *count += u8::from(word != 0);
                    }
                }
                Rc::new(Band {
                    words: words.to_vec(),
                    occupied_rows,
                })
            })
            .collect();
        Self {
            bands: Rc::new(bands),
            words_per_row,
            population,
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &u64> {
        self.bands.iter().flat_map(|band| &band.words)
    }

    pub(super) fn row(&self, y: usize) -> &[u64] {
        if self.words_per_row == 0 {
            return &[];
        }
        let offset = (y % BAND_ROWS) * self.words_per_row;
        &self.bands[y / BAND_ROWS].words[offset..offset + self.words_per_row]
    }

    pub(super) fn replace(&mut self, y: usize, x: usize, old: u64, new: u64) {
        let band = Rc::make_mut(&mut Rc::make_mut(&mut self.bands)[y / BAND_ROWS]);
        let word = &mut band.words[(y % BAND_ROWS) * self.words_per_row + x];
        debug_assert_eq!(*word, old);
        *word = new;
        let rows = &mut band.occupied_rows[x];
        *rows = *rows - u8::from(old != 0) + u8::from(new != 0);
        self.population = self.population - old.count_ones() as usize + new.count_ones() as usize;
    }

    fn band_has_stock(&self, band: usize, mut columns: impl Iterator<Item = usize>) -> bool {
        let occupied = &self.bands[band].occupied_rows;
        columns.any(|x| occupied[x] != 0)
    }
}

impl Material {
    pub(super) fn stamp_disc(&mut self, p: Point, changes: &mut Option<&mut Vec<(usize, u64)>>) {
        let r = self.radius;
        let (lo, hi) = self.range(1, p[1] - r, p[1] + r, true);
        // Each original span has dx <= sqrt(r²). An empty rectangle
        // strip needs neither a square root nor an exact span.
        let extent = (r * r).sqrt();
        let (left, right) = self.range(0, p[0] - extent, p[0] + extent, true);
        if left == right || lo == hi {
            return;
        }
        let horizontal = row_masks(left, right);
        for band in (lo / BAND_ROWS)..hi.div_ceil(BAND_ROWS) {
            if !self
                .bits
                .band_has_stock(band, horizontal.clone().map(|(word, _)| word))
            {
                continue;
            }
            let bottom = lo.max(band * BAND_ROWS);
            let top = hi.min((band + 1) * BAND_ROWS);
            for y in bottom..top {
                let row = self.bits.row(y);
                if !horizontal.clone().any(|(word, mask)| row[word] & mask != 0) {
                    continue;
                }
                let dy = self.coord(1, y) - p[1];
                let dx = (r * r - dy * dy).max(0.0).sqrt();
                let (start, end) = self.range(0, p[0] - dx, p[0] + dx, true);
                for (word, mask) in row_masks(start, end) {
                    let old = self.bits.row(y)[word];
                    let new = old & !mask;
                    if new != old {
                        if let Some(journal) = changes.as_mut() {
                            journal.push((y * self.words + word, old));
                        }
                        self.bits.replace(y, word, old, new);
                    }
                }
            }
        }
    }
}
