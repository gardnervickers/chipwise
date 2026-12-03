//! Chronological sliver and cleanup measurements on the evaluator's stock.

use std::ops::Range;

use serde::Serialize;

use super::grid::{CELLS_PER_RADIUS, Mask};

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Slivers {
    count: usize,
    area_mm2: f64,
}

#[derive(Default, Serialize)]
struct Cleanup {
    count: usize,
    length_mm: f64,
    blended_s: f64,
}

#[derive(Serialize)]
struct AfterPass {
    first_chord: usize,
    last_chord: usize,
    reachable_mm2: f64,
    slivers: Slivers,
    length_mm: f64,
    blended_s: f64,
    removed_mm2: f64,
    removed_sliver_mm2: f64,
    cleanup: bool,
}

#[derive(Serialize)]
pub(crate) struct Report {
    initial_reachable_mm2: f64,
    final_slivers: Slivers,
    cleanup: Cleanup,
    after_passes: Vec<AfterPass>,
}

pub(super) struct Gate {
    report: Report,
    eligible: Mask,
    snapshot: Option<Snapshot>,
    passes: Vec<[usize; 2]>,
    length: f64,
    seconds: f64,
    radius: f64,
    aim_width: f64,
    units: f64,
    cell_area: f64,
}

struct Snapshot {
    stock_cells: usize,
    reachable_cells: usize,
    thin: Mask,
    thin_cells: usize,
    slivers: Slivers,
}

impl Gate {
    pub(super) fn new(
        material: &Mask,
        reachable: &Mask,
        retained: &Mask,
        passes: Vec<[usize; 2]>,
        radius: f64,
        aim_rad: f64,
        units: f64,
    ) -> Self {
        let mut eligible = reachable.clone();
        eligible.subtract(retained);
        let cell_area = (radius / CELLS_PER_RADIUS * units).powi(2);
        Self {
            report: Report {
                initial_reachable_mm2: material.intersection_count(&eligible) as f64 * cell_area,
                final_slivers: Slivers::default(),
                cleanup: Cleanup::default(),
                after_passes: Vec::with_capacity(passes.len()),
            },
            eligible,
            snapshot: None,
            passes,
            length: 0.0,
            seconds: 0.0,
            radius,
            aim_width: radius * (1.0 - aim_rad.cos()),
            units,
            cell_area,
        }
    }

    pub(super) fn begin_chord(&mut self, chord: usize, stock: &Mask) {
        if self
            .passes
            .get(self.report.after_passes.len())
            .is_some_and(|[first, _]| *first == chord)
        {
            self.snapshot(stock, stock.count());
        }
    }

    pub(super) fn cut(&mut self, length: f64, seconds: f64) {
        self.length += length;
        self.seconds += seconds;
    }

    pub(super) fn end_chord(&mut self, chord: usize, stock: &Mask) {
        let Some(&[first_chord, last_chord]) = self.passes.get(self.report.after_passes.len())
        else {
            return;
        };
        if chord != last_chord {
            return;
        }
        let stock_cells = stock.count();
        let (removed, thin_removed) = self.snapshot.as_ref().map_or((0, 0), |before| {
            (
                before.stock_cells.saturating_sub(stock_cells),
                before.thin_cells - before.thin.intersection_count(stock),
            )
        });
        let length = std::mem::take(&mut self.length);
        let seconds = std::mem::take(&mut self.seconds);
        let cleanup = removed > 0
            && removed == thin_removed
            && (length < 6.0 * self.radius
                || removed as f64 * self.cell_area
                    < 0.20 * self.aim_width * length * self.units.powi(2));
        let length_mm = length * self.units;
        if cleanup {
            self.report.cleanup.count += 1;
            self.report.cleanup.length_mm += length_mm;
            self.report.cleanup.blended_s += seconds;
        }
        self.snapshot(stock, stock_cells);
        if let Some(after) = &self.snapshot {
            self.report.after_passes.push(AfterPass {
                first_chord,
                last_chord,
                reachable_mm2: after.reachable_cells as f64 * self.cell_area,
                slivers: after.slivers,
                length_mm,
                blended_s: seconds,
                removed_mm2: removed as f64 * self.cell_area,
                removed_sliver_mm2: thin_removed as f64 * self.cell_area,
                cleanup,
            });
        }
    }

    pub(super) fn finish(mut self, stock: &Mask) -> Report {
        self.snapshot(stock, stock.count());
        if let Some(final_snapshot) = self.snapshot {
            self.report.final_slivers = final_snapshot.slivers;
        }
        self.report
    }

    fn snapshot(&mut self, stock: &Mask, stock_cells: usize) {
        // The replay only subtracts from stock. An unchanged cell count
        // implies an unchanged stock mask, including across intervening links.
        if self
            .snapshot
            .as_ref()
            .is_some_and(|prior| prior.stock_cells == stock_cells)
        {
            return;
        }
        let mut reachable = stock.clone();
        reachable.intersect(&self.eligible);
        let reachable_cells = reachable.count();
        let (count, thin) = thin_components(&reachable);
        let thin_cells = thin.count();
        self.snapshot = Some(Snapshot {
            stock_cells,
            reachable_cells,
            thin,
            thin_cells,
            slivers: Slivers {
                count,
                area_mm2: thin_cells as f64 * self.cell_area,
            },
        });
    }
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        let predecessor = parents[i];
        parents[i] = parents[predecessor];
        i = parents[i];
    }
    i
}

fn thin_components(mask: &Mask) -> (usize, Mask) {
    let mut rows: Vec<Range<usize>> = Vec::with_capacity(mask.rows());
    let mut runs: Vec<Range<usize>> = Vec::new();
    for row in 0..mask.rows() {
        let start = runs.len();
        runs.extend(mask.row_spans(row));
        rows.push(start..runs.len());
    }
    let mut parents: Vec<usize> = (0..runs.len()).collect();
    for pair in rows.windows(2) {
        let (mut a, mut b) = (pair[0].start, pair[1].start);
        while a < pair[0].end && b < pair[1].end {
            if runs[a].start < runs[b].end && runs[b].start < runs[a].end {
                let [x, y] = [root(&mut parents, a), root(&mut parents, b)];
                parents[x.max(y)] = x.min(y);
            }
            if runs[a].end < runs[b].end {
                a += 1;
            } else {
                b += 1;
            }
        }
    }
    // A component is thin if no disc of diameter R/4 fits. Sampling disc
    // centres between four neighbouring stock samples gives an aligned
    // 16-cell strip a width of R/4. Widths near the threshold are raster
    // estimates. Connected components use shared cell edges.
    let offsets = thickness_disc();
    let mut thick = vec![false; runs.len()];
    for (row, indices) in rows.iter().enumerate() {
        for i in indices.clone() {
            let component = root(&mut parents, i);
            if !thick[component] {
                thick[component] = disk_fits(&runs, &rows, row, &runs[i], &offsets);
            }
        }
    }
    let mut thin = mask.clone();
    thin.subtract(mask);
    let mut count = 0;
    for (row, indices) in rows.iter().enumerate() {
        for i in indices.clone() {
            let component = root(&mut parents, i);
            if !thick[component] {
                let run = &runs[i];
                thin.set_span(row, run.start, run.end);
                count += usize::from(i == component);
            }
        }
    }
    (count, thin)
}

fn thickness_disc() -> Vec<(isize, usize, usize)> {
    let radius = CELLS_PER_RADIUS / 8.0;
    let first = (0.5 - radius).ceil() as isize;
    let last = (0.5 + radius).floor() as isize;
    let mut slices: Vec<_> = (first..=last)
        .map(|y| {
            let half = (radius * radius - (y as f64 - 0.5).powi(2)).sqrt();
            (
                y,
                (half - 0.5).floor() as usize,
                (half + 0.5).floor() as usize,
            )
        })
        .collect();
    // Distant rows rule out narrow strips with fewer span searches.
    slices.sort_unstable_by(|a, b| {
        (b.0 as f64 - 0.5)
            .abs()
            .total_cmp(&(a.0 as f64 - 0.5).abs())
    });
    slices
}

fn disk_fits(
    runs: &[Range<usize>],
    rows: &[Range<usize>],
    row: usize,
    span: &Range<usize>,
    offsets: &[(isize, usize, usize)],
) -> bool {
    let left = (CELLS_PER_RADIUS / 8.0 - 0.5).floor() as usize;
    let right = (CELLS_PER_RADIUS / 8.0 + 0.5).floor() as usize;
    let mut x = span.start + left;
    let end = span.end.saturating_sub(right);
    'centres: while x < end {
        for &(dy, left, right) in offsets {
            let Some(indices) = row.checked_add_signed(dy).and_then(|row| rows.get(row)) else {
                return false;
            };
            let row_runs = &runs[indices.clone()];
            let first = row_runs.partition_point(|r| r.end <= x + right);
            let Some(candidate) = row_runs.get(first) else {
                return false;
            };
            if candidate.start + left > x {
                x = candidate.start + left;
                continue 'centres;
            }
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::grid::Lattice;
    use crate::section::Point;

    fn rectangle([x0, y0]: Point, [x1, y1]: Point) -> Vec<Point> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    #[test]
    fn sliver_threshold_and_cleanup_follow_stock_chronology() {
        let radius = 64.0;
        let lattice = Lattice::new([0.0, 0.0], [120.0, 80.0], radius).unwrap();
        let narrow = rectangle([0.0, 0.0], [80.0, 15.0]);
        let threshold = rectangle([0.0, 20.0], [80.0, 36.0]);
        let small = rectangle([90.0, 30.0], [93.0, 33.0]);
        let mut stock = Mask::region(lattice, &[narrow.clone(), threshold.clone(), small]);
        let (count, thin) = thin_components(&stock);
        assert_eq!(count, 2);
        assert_eq!(thin.count(), 1_209);

        let mut gate = Gate::new(
            &stock,
            &stock.clone(),
            &Mask::empty(lattice),
            vec![[1, 1], [2, 2]],
            radius,
            0.8,
            1.0,
        );
        gate.begin_chord(1, &stock);
        gate.cut(80.0, 2.0);
        stock.subtract(&Mask::region(lattice, &[narrow]));
        gate.end_chord(1, &stock);
        gate.begin_chord(2, &stock);
        gate.cut(80.0, 2.0);
        stock.subtract(&Mask::region(lattice, &[threshold]));
        gate.end_chord(2, &stock);

        let report = gate.finish(&stock);
        assert_eq!(report.initial_reachable_mm2, 2_489.0);
        assert_eq!(report.final_slivers.count, 1);
        assert_eq!(report.final_slivers.area_mm2, 9.0);
        assert!(report.after_passes[0].cleanup);
        assert!(!report.after_passes[1].cleanup);
        assert_eq!(report.cleanup.count, 1);
        assert_eq!(report.cleanup.length_mm, 80.0);
        assert_eq!(report.cleanup.blended_s, 2.0);
    }
}
