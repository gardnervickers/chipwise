//! Partition a directed level contour, then lower only the failed windows.

use std::ops::Range;

use crate::section::Point;

use super::{Block, Contour, distance, inventory::mark};

pub(super) struct Limits {
    pub(super) minimum_length: f64,
    pub(super) minimum_advance: f64,
    pub(super) minimum_removal: usize,
}

pub(super) trait Certifier {
    type Run;

    fn start(&mut self, from: Point, to: Point) -> Result<Self::Run, Block>;
    fn chord(
        &mut self,
        run: &mut Self::Run,
        from: Point,
        to: Point,
        allowance: bool,
    ) -> Result<(), Block>;
    /// Commit and return the number of directed body chords consumed.
    /// A shorter prefix may be used when only it has a certified departure.
    fn emit(
        &mut self,
        run: Self::Run,
        body: &[Point],
        guide: &[Point],
        allowance: bool,
    ) -> Result<usize, Block>;
    fn possible_removal(&self, guide: &[Point]) -> usize;
    fn lower(&mut self, guide: &[Point], advance: f64) -> Vec<Contour>;
    fn gap(&mut self, block: Block);
}

struct Failed {
    chords: Range<usize>,
    block: Block,
}

pub(super) fn chord_count(contour: &Contour) -> usize {
    contour
        .points
        .len()
        .saturating_sub(usize::from(!contour.closed))
}

/// Partition a window of directed chord indices. `emit` commits to the live
/// stock before any child is retraced. On a failed `chord`, the certified
/// prefix must remain ready for `emit`. A failed `emit` leaves stock unchanged.
pub(super) fn split<C: Certifier>(
    contour: &Contour,
    window: Range<usize>,
    advance: f64,
    limits: &Limits,
    certifier: &mut C,
) {
    let end = window.end.min(chord_count(contour));
    if window.start >= end {
        return;
    }
    let guide: Vec<_> = (window.start..=end)
        .map(|i| contour.points[i % contour.points.len()])
        .collect();
    visit(&guide, advance, limits, certifier);
}

fn visit<C: Certifier>(guide: &[Point], advance: f64, limits: &Limits, certifier: &mut C) {
    mark("split.window");
    let possible = certifier.possible_removal(guide);
    if possible == 0 {
        return;
    }

    let failed = partition(guide, false, limits.minimum_length, certifier);
    for Failed { chords, block } in failed {
        let window = &guide[chords.start..=chords.end];
        let possible = certifier.possible_removal(window);
        if possible == 0 {
            continue;
        }
        let smaller = advance * 0.5;
        if smaller < limits.minimum_advance || possible < limits.minimum_removal {
            mark("split.terminal_allowance");
            for failed in partition(window, true, limits.minimum_length, certifier) {
                let rest = &window[failed.chords.start..=failed.chords.end];
                if certifier.possible_removal(rest) > 0 {
                    let at = rest[rest.len() / 2];
                    certifier.gap(Block { at, ..failed.block });
                }
            }
            continue;
        }

        mark("split.lowered_window");
        let children = certifier.lower(window, smaller);
        if children.is_empty() {
            certifier.gap(Block {
                at: window[window.len() / 2],
                ..block
            });
        }
        for child in children {
            split(&child, 0..chord_count(&child), smaller, limits, certifier);
        }
    }
}

fn partition<C: Certifier>(
    guide: &[Point],
    allowance: bool,
    minimum_length: f64,
    certifier: &mut C,
) -> Vec<Failed> {
    let mut failed: Vec<Failed> = Vec::new();
    let mut record = |chords: Range<usize>, block: Block| {
        if let Some(previous) = failed.last_mut().filter(|f| f.chords.end == chords.start) {
            previous.chords.end = chords.end;
        } else {
            failed.push(Failed { chords, block });
        }
    };
    let mut i = 0;
    while i + 1 < guide.len() {
        let first = i;
        let mut run = match certifier.start(guide[i], guide[i + 1]) {
            Ok(run) => run,
            Err(block) => {
                i += 1;
                record(first..i, block);
                continue;
            }
        };
        let mut length = 0.0;
        let mut stopped = None;
        while i + 1 < guide.len() {
            let [a, b] = [guide[i], guide[i + 1]];
            if let Err(block) = certifier.chord(&mut run, a, b, allowance) {
                stopped = Some(block);
                break;
            }
            length += distance(a, b);
            i += 1;
        }
        if i > first {
            let result = if length >= minimum_length {
                certifier.emit(run, &guide[first..=i], guide, allowance)
            } else {
                Err(Block {
                    at: guide[first],
                    reason: "certified front run below the minimum pass length",
                })
            };
            match result {
                Ok(consumed) => {
                    mark("split.emitted_run");
                    if consumed < i - first {
                        // The uncommitted suffix needs its own roll-in and
                        // is evaluated on the live post-prefix stock.
                        i = first + consumed.max(1);
                    }
                }
                Err(block) => record(first..i, block),
            }
            // A new roll-in and the current committed stock can certify the
            // first chord that failed after the preceding prefix.
            continue;
        }
        if let Some(block) = stopped {
            record(i..i + 1, block);
            i += 1;
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        emitted: Vec<(Point, Point)>,
        lowered: Vec<(Point, Point, f64)>,
        gaps: Vec<Block>,
    }

    impl Certifier for Recorder {
        type Run = ();

        fn start(&mut self, _: Point, _: Point) -> Result<Self::Run, Block> {
            Ok(())
        }

        fn chord(
            &mut self,
            _: &mut (),
            from: Point,
            to: Point,
            allowance: bool,
        ) -> Result<(), Block> {
            if from == [1.0, 0.0] && to == [2.0, 0.0] && !allowance {
                return Err(Block {
                    at: to,
                    reason: "engagement above normal ceiling",
                });
            }
            Ok(())
        }

        fn emit(&mut self, _: (), body: &[Point], _: &[Point], _: bool) -> Result<usize, Block> {
            self.emitted.push((body[0], body[body.len() - 1]));
            Ok(body.len() - 1)
        }

        fn possible_removal(&self, _: &[Point]) -> usize {
            4
        }

        fn lower(&mut self, guide: &[Point], advance: f64) -> Vec<Contour> {
            assert_eq!(self.emitted.len(), 2);
            self.lowered
                .push((guide[0], guide[guide.len() - 1], advance));
            vec![Contour {
                points: guide.iter().map(|p| [p[0], advance]).collect(),
                closed: false,
            }]
        }

        fn gap(&mut self, block: Block) {
            self.gaps.push(block);
        }
    }

    #[test]
    fn lower_only_the_blocked_window_after_the_normal_runs() {
        let mut recorder = Recorder::default();
        let contour = Contour {
            points: (0..=3).map(|x| [f64::from(x), 0.0]).collect(),
            closed: false,
        };
        let limits = Limits {
            minimum_length: 0.5,
            minimum_advance: 0.1,
            minimum_removal: 4,
        };
        split(&contour, 0..3, 0.4, &limits, &mut recorder);
        assert_eq!(recorder.lowered, [([1.0, 0.0], [2.0, 0.0], 0.2)]);
        assert_eq!(
            recorder.emitted,
            [
                ([0.0, 0.0], [1.0, 0.0]),
                ([2.0, 0.0], [3.0, 0.0]),
                ([1.0, 0.2], [2.0, 0.2])
            ],
        );
        assert!(recorder.gaps.is_empty());
    }
}
