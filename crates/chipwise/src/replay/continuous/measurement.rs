//! Reuse the complete chronological command source for a single bounded
//! measurement. Only the persistent spatial index is restricted.

use super::{Budget, Incoming, Reason, StockAt, Stop};
use chipwise_dexel::stock::inspect::{Request, SweepRange, Window};
use chipwise_verify::continuous::append_window;

const GROUP: usize = 32;

impl StockAt<'_> {
    pub(in crate::replay) fn window<'a>(
        &self,
        request: Request<'a>,
        budget: &mut Budget<'_>,
    ) -> Result<Window<'a>, Stop> {
        self.window_with_ranges(request, budget, None)
    }

    pub(in crate::replay) fn range_count(&self) -> usize {
        let mut count = self.count.div_ceil(GROUP);
        let mut stage = self.source;
        for _ in 0..32 {
            let Incoming::Transfer(prior, _) = &stage.incoming else {
                break;
            };
            stage = prior;
            count = count.saturating_add(prior.motion.moves.len().div_ceil(GROUP));
        }
        count
    }

    pub(in crate::replay) fn window_with_ranges<'a>(
        &self,
        request: Request<'a>,
        budget: &mut Budget<'_>,
        mut index: Option<(&mut Vec<SweepRange>, &mut usize)>,
    ) -> Result<Window<'a>, Stop> {
        let building = index.as_ref().is_some_and(|(ranges, _)| ranges.is_empty());
        let mut next = 0;
        // Stage binding allows at most 32 transfers. Keep only references
        // to immutable stages and their exact maps on this walk.
        let mut stage = self.source;
        let mut later = [stage; 32];
        let mut maps = [[0.; 16]; 32];
        let mut depth = 0;
        let mut window = loop {
            budget.charge(1)?;
            if !stage.complete {
                return Err(Stop::Unknown(Reason::History));
            }
            match &stage.incoming {
                Incoming::Missing(reason) => return Err(Stop::Unknown(*reason)),
                Incoming::Transfer(prior, map) => {
                    if depth == maps.len() {
                        return Err(Stop::Unknown(Reason::History));
                    }
                    later[depth] = stage;
                    maps[depth] = *map;
                    depth += 1;
                    stage = prior;
                }
                Incoming::Blank(seed) => {
                    break Window::new(seed.clone(), request, &maps[..depth], budget)?;
                }
            }
        };
        loop {
            if stage.key.is_none() {
                return Err(Stop::Unknown(Reason::History));
            }
            let (count, last) = if depth == 0 {
                (self.count, self.last)
            } else {
                (stage.motion.moves.len(), 1.)
            };
            let moves = &stage.motion.moves[..count];
            let apply = |window, moves: &[_], last, budget: &mut Budget<'_>| {
                append_window(
                    window,
                    stage.machine.as_ref(),
                    moves,
                    &stage.tools,
                    last,
                    0.002,
                    budget,
                )
            };
            if let Some((ranges, skipped)) = index.as_mut() {
                for (i, group) in moves.chunks(GROUP).enumerate() {
                    budget.charge(1)?;
                    if building {
                        window.begin_range();
                    } else {
                        let prior = ranges.get(next).ok_or(Stop::Unknown(Reason::History))?;
                        next += 1;
                        if window.skip_disjoint(*prior) {
                            **skipped += group.len();
                            continue;
                        }
                    }
                    let end = if i + 1 == count.div_ceil(GROUP) {
                        last
                    } else {
                        1.
                    };
                    window = apply(window, group, end, budget)?;
                    if building {
                        if ranges.len() == ranges.capacity() {
                            return Err(Stop::Unknown(Reason::Memory));
                        }
                        ranges.push(window.end_range()?);
                    }
                }
            } else {
                window = apply(window, moves, last, budget)?;
            }
            if depth == 0 {
                return Ok(window);
            }
            window = window.remount(budget)?;
            depth -= 1;
            stage = later[depth];
        }
    }
}

#[cfg(test)]
mod tests;
