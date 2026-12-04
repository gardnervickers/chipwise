#!/usr/bin/env python3
"""Measure kernel exclusions and shallow-cut timing in a scratch S5 evaluator."""

import argparse
from pathlib import Path

from build import replace_once


def edit(path, replacements):
    source = path.read_text()
    for old, new in replacements:
        source = replace_once(source, old, new)
    path.write_text(source)


def instrument(source):
    edit(source / "eval/grid.rs", [
        ("    pub(super) fn stamp(&mut self, at: Point, radius: f64) -> usize {", """
    pub(super) fn stamp(&mut self, at: Point, radius: f64) -> usize {
        self.stamp_counted(at, radius, None)
    }

    pub(super) fn stamp_counted(&mut self, at: Point, radius: f64, mut removed_into: Option<&mut Self>) -> usize {"""),
        ("            for (bits, mask) in self.span(row, left, right) {\n                removed +=", """            if let Some(removed_into) = &mut removed_into {
                for ((bits, mask), (saved, _)) in self.span(row, left, right)
                    .zip(removed_into.span(row, left, right)) {
                    *saved |= *bits & mask;
                }
            }
            for (bits, mask) in self.span(row, left, right) {
                removed +="""),
    ])
    edit(source / "eval.rs", [
        ("    pub reachable_residue_spans: Vec<[Point; 4]>,", """    pub reachable_residue_spans: Vec<[Point; 4]>,
    pub overcap_spans: Vec<[Point; 4]>,
    pub overcap_samples: usize,
    pub overcap_length_mm: f64,"""),
        ("        reachable_residue_spans: Vec::new(),", """        reachable_residue_spans: Vec::new(),
        overcap_spans: Vec::new(),
        overcap_samples: 0,
        overcap_length_mm: 0.0,"""),
        ("    let mut reversal = Reversals::new(2.0 * radius);", """    let mut overcap = Mask::empty(lattice);
    let mut reversal = Reversals::new(2.0 * radius);"""),
        ("                run.removed += material.stamp(point, radius);", """                let beyond_cap = !spike && angle > 1.25 * aim;
                if beyond_cap {
                    result.overcap_samples += 1;
                    result.overcap_length_mm += weight * frame.mm_per_unit;
                }
                run.removed += material.stamp_counted(point, radius, beyond_cap.then_some(&mut overcap));"""),
        ("        let cutting_time = if is_cut {", """        // The production slot tags admit these planar cuts above the dumped
        // floor. Count their motion time without stamping that floor.
        let shallow_cut = spike && motion.kind.is_cut_pass() && interval.is_none()
            && motion.is_planar_at(path[motion.chord_index].z_chart_depth);
        let cutting_time = if shallow_cut {
            duration
        } else if is_cut {"""),
        ("    result.reachable_residue_spans = material", """    overcap.subtract(&retained_buffer);
    overcap.intersect(&reachable);
    result.overcap_spans = overcap.horizontal_spans().into_iter()
        .map(|[[left, bottom], [right, top]]| [[left, top], [right, top], [right, bottom], [left, bottom]])
        .collect();
    result.reachable_residue_spans = material"""),
        ("            .chain(self.reachable_residue_spans.iter_mut().flatten())", """            .chain(self.reachable_residue_spans.iter_mut().flatten())
            .chain(self.overcap_spans.iter_mut().flatten())"""),
    ])
    edit(source / "eval/residue.rs", [
        ("    let path_data = |evaluation: &Evaluation| -> Result<Value, String> {\n        let spans: Vec<_> = evaluation\n            .reachable_residue_spans", """    let spans_in_cells = |spans: &[[Point; 4]]| -> Result<Vec<[i32; 3]>, String> {
        spans"""),
        ("            .collect::<Result<_, _>>()?;\n        let strokes:", """            .collect()
    };
    let path_data = |evaluation: &Evaluation| -> Result<Value, String> {
        let spans = spans_in_cells(&evaluation.reachable_residue_spans)?;
        let strokes:"""),
        ('        "kernel": path_data(kernel)?,', '''        "kernel": path_data(kernel)?,
        "kernel_overcap_spans": spans_in_cells(&kernel.overcap_spans)?,
        "kernel_overcap_samples": kernel.overcap_samples,
        "kernel_overcap_length_mm": kernel.overcap_length_mm,'''),
    ])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="src directory of a scratch 22L10 evaluator")
    instrument(parser.parse_args().source)
