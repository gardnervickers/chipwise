//! Reversible material changes for a level search. One scratch raster per
//! level, independent of candidate count. A rejection copies back only the
//! affected window. No stock escapes the level.
use super::{Bitmap, Contact};
use crate::P;
use std::ops::Range;

pub(crate) struct Trial {
    pub stock: Bitmap,
    dirty: Option<[Range<usize>; 2]>,
}

impl Trial {
    pub fn new(stock: &Bitmap) -> Self {
        Self {
            stock: stock.clone(),
            dirty: None,
        }
    }

    pub fn sweep(&mut self, a: P, b: P, r: f64) -> Contact {
        let contact = self.stock.sweep_clear(a, b, r);
        if contact.cells > 0 {
            // Include the extremal centres at both ends, even on a word seam.
            let bounds = |k: usize, scale: usize, limit: usize| {
                let first = ((a[k].min(b[k]) - r - 1.) as usize / scale).min(limit);
                let end = ((a[k].max(b[k]) + r + 1.).ceil() as usize)
                    .div_ceil(scale)
                    .min(limit);
                first..end
            };
            let rect = [
                bounds(0, 64, self.stock.stride),
                bounds(1, 1, self.stock.height),
            ];
            match &mut self.dirty {
                None => self.dirty = Some(rect),
                Some(old) => {
                    for (existing, new) in old.iter_mut().zip(rect) {
                        existing.start = existing.start.min(new.start);
                        existing.end = existing.end.max(new.end);
                    }
                }
            }
        }
        contact
    }

    pub fn discard(&mut self, incoming: &Bitmap) {
        if let Some(rect) = self.dirty.take() {
            copy(rect, incoming, &mut self.stock)
        }
    }

    pub fn commit(&mut self, live: &mut Bitmap) {
        if let Some(rect) = self.dirty.take() {
            copy(rect, &self.stock, live)
        }
    }
}

fn copy([x, y]: [Range<usize>; 2], from: &Bitmap, to: &mut Bitmap) {
    for row in y {
        let at = row * from.stride;
        let words = at + x.start..at + x.end;
        to.words[words.clone()].copy_from_slice(&from.words[words]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_sweeps_rewind_across_rows_and_word_boundaries() {
        let mut live = Bitmap::new(201, 31);
        live.fill_even_odd(&[vec![[0., 0.], [201., 0.], [201., 31.], [0., 31.]]]);
        let mut trial = Trial::new(&live);
        let mut reference = live.clone();
        for (a, b, r) in [
            ([-4., 3.], [64., 8.5], 0.5),
            ([63., 5.], [133., 26.], 6.),
            ([196., -3.], [206., 19.], 7.),
        ] {
            trial.sweep(a, b, r);
            trial.sweep(b, [12., 22.], r);
            trial.discard(&live);
            assert_eq!(trial.stock.words, live.words);
            trial.sweep(a, b, r);
            trial.commit(&mut live);
            reference.sweep_clear(a, b, r);
            assert_eq!(live.words, reference.words);
            assert_eq!(trial.stock.words, live.words);
        }
    }
}
