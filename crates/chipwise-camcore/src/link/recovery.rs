//! Recover the reachable part of an obstacle-clipped cut. A blocked
//! departure belongs to the preceding cut, not every later approach.

use std::{collections::BTreeMap, ops::Range};

use chipwise_toolpath::Clearance;

use crate::pipeline::{
    EntryBlock, LinkRefusal, OmittedCut, OmittedInterval, PlanError, PlanErrorKind, ResolvedPass,
    SplitReason, Stage,
};

use super::{
    check::Checks,
    delivery::Station,
    links::{Outcome, State},
    order::PieceOrder,
    trim::Run,
};

/// Back off in mm along the cut. Try sub-millimetre retreats before
/// sacrificing a full millimetre of a short finishing stroke.
const TRIM_BACK_MM: [f64; 7] = [0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

pub(super) fn obstruction(error: &PlanError) -> bool {
    error.stage == Stage::Linking
        && matches!(
            error.kind,
            PlanErrorKind::NoAdmissibleEntry | PlanErrorKind::CollisionUnresolved
        )
}

impl State {
    // The same checkpoint that rolls back a refusal also restores its
    // preview budget. A large band still counts every rejected piece.
    pub(super) fn omit(&mut self, error: PlanError, pass: Option<&ResolvedPass>, partial: bool) {
        let error = match pass {
            Some(pass)
                if self.left_out.len() + self.entry_refusals.len() < OmittedCut::MAX_TRACES =>
            {
                error.with_cut(pass)
            }
            _ => error,
        };
        if partial {
            self.entry_refusals.push(error);
        } else {
            self.left_out.push(error);
        }
    }
}

struct BlockedExit {
    reason: PlanError,
    can_shorten: bool,
}

/// Key by resolved piece, since the two sides of a split share a pass ID.
#[derive(Default)]
pub(super) struct Recovery(BTreeMap<usize, BlockedExit>);

impl Recovery {
    /// Only after exhausting continuations and failing the final retract
    /// do we know that the previous cut has stranded the tool.
    pub(super) fn blocked_exit(
        &mut self,
        state: &State,
        checks: &Checks<'_, '_, '_>,
        passes: &[ResolvedPass],
        reason: PlanError,
    ) -> Result<(), PlanError> {
        let Some(last) = state.reports.last() else {
            return Err(reason);
        };
        if !checks.options.schedule.skip_unlinkable || !obstruction(&reason) {
            if reason.link_refusal == Some(LinkRefusal::FinalRetract) {
                let pass = &passes[last.piece_index];
                return Err(if last.reversed {
                    reason.with_cut(&super::order::reverse_piece(pass))
                } else {
                    reason.with_cut(pass)
                });
            }
            return Err(reason);
        }
        // At most one search for a shorter exit, even if the rechecked
        // departure fails again against a subsequent rolling snapshot.
        let can_shorten = !self.0.contains_key(&last.piece_index);
        self.0.insert(
            last.piece_index,
            BlockedExit {
                reason,
                can_shorten,
            },
        );
        Ok(())
    }

    pub(super) fn link(
        &self,
        state: &mut State,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        item: PieceOrder,
        retry_after_prefix: bool,
    ) -> Result<bool, PlanError> {
        let blocked = self.0.get(&item.index);
        let clipped_end = pass.split_after.is_some_and(SplitReason::at_obstacle);
        let (error, partial) = if let Some(exit) = blocked {
            if !exit.can_shorten || !clipped_end {
                return Err(exit.reason.clone());
            }
            (exit.reason.clone(), false)
        } else {
            match state.piece(checks, surface, pass, item, retry_after_prefix) {
                Ok(Outcome::Cut(())) => return Ok(true),
                Ok(Outcome::NoEntry(error)) => (error, true),
                Err(error) => (error, false),
            }
        };
        // A rolling prefix may remove the obstruction. Retry against its
        // successor before shortening a piece or reporting partial coverage.
        if retry_after_prefix && error.kind == PlanErrorKind::NoAdmissibleEntry {
            return Err(error);
        }
        let retry = obstruction(&error) && error.pose_hit.is_none();
        let attempt = Attempt {
            checks,
            surface,
            item,
            retry_after_prefix,
        };
        if retry && attempt.try_shorter(state, pass, None, &error, blocked.is_some())? {
            return Ok(true);
        }
        if retry
            && blocked.is_none()
            && checks.options.schedule.skip_unlinkable
            && checks.options.runtime.entry_probe.is_none()
            && matches!(
                error.link_refusal,
                Some(
                    LinkRefusal::CutStockClearance
                        | LinkRefusal::Entry {
                            block: Some(EntryBlock::Holder),
                            ..
                        }
                )
            )
            && let Some(runs) = super::trim::stock_runs(checks, pass)?
            && attempt.keep_clear_runs(state, pass, runs)?
        {
            return Ok(true);
        }
        if partial {
            state.omit(error, Some(pass), true);
            return Ok(false);
        }
        Err(error)
    }
}

struct Attempt<'a, 'p, 'job, 'env> {
    checks: &'a Checks<'p, 'job, 'env>,
    surface: Clearance,
    item: PieceOrder,
    retry_after_prefix: bool,
}

impl Attempt<'_, '_, '_, '_> {
    /// Try the candidate with the entire linker. A closer approach can
    /// still strand the tool at the far end. Roll back failed trials,
    /// including their clearance history and partial-coverage notes.
    fn try_cut(&self, state: &mut State, pass: &ResolvedPass) -> Result<(), PlanError> {
        let mark = state.checkpoint(self.checks.cut_track);
        let diagnostics = self.checks.link_diagnostics();
        let result = match state.piece(
            self.checks,
            self.surface,
            pass,
            self.item,
            self.retry_after_prefix,
        ) {
            Ok(Outcome::Cut(())) if pass.split_after.is_some_and(SplitReason::at_obstacle) => {
                state.prove_finish(self.checks, self.surface)
            }
            Ok(Outcome::Cut(())) => Ok(()),
            Ok(Outcome::NoEntry(error)) | Err(error) => Err(error),
        };
        if result.is_err() {
            state.restore(mark, self.checks.cut_track);
            self.checks.restore_link_diagnostics(diagnostics);
        }
        result
    }

    fn try_shorter(
        &self,
        state: &mut State,
        pass: &ResolvedPass,
        source: Option<&Run>,
        refusal: &PlanError,
        keep_entry: bool,
    ) -> Result<bool, PlanError> {
        let mut previous = None;
        for back in TRIM_BACK_MM {
            let Some(retained) = pass.retained_after_backoff(back, keep_entry) else {
                break;
            };
            let Some(shorter) = retained.piece(pass) else {
                break;
            };
            // On an arc several distances can end at the same sample.
            if previous.as_ref() == Some(&shorter) {
                continue;
            }
            match self.try_cut(state, &shorter) {
                Ok(()) => {
                    for gap in retained.omitted(pass) {
                        let original = source.map_or_else(
                            || gap.clone(),
                            |source| source.original(gap.start)..source.original(gap.end),
                        );
                        let piece = Run::from_interval(gap).piece(pass);
                        self.omit_interval(state, refusal.clone(), piece.as_ref(), original);
                    }
                    return Ok(true);
                }
                Err(error) if obstruction(&error) => previous = Some(shorter),
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    fn omit_interval(
        &self,
        state: &mut State,
        mut error: PlanError,
        part: Option<&ResolvedPass>,
        source: Range<Station>,
    ) {
        error.omitted = None;
        let mut cut = OmittedCut::piece(&error);
        cut.interval = Some(OmittedInterval {
            piece_index: self.item.index,
            reversed: self.item.reversed,
            start: (source.start.segment, source.start.fraction),
            end: (source.end.segment, source.end.fraction),
        });
        error.omitted = Some(Box::new(cut));
        state.omit(error, part, false);
    }

    fn keep_clear_runs(
        &self,
        state: &mut State,
        pass: &ResolvedPass,
        runs: Vec<super::trim::Run>,
    ) -> Result<bool, PlanError> {
        let mark = state.checkpoint(self.checks.cut_track);
        let before = state.reports.len();
        for run in runs {
            if let Some(at) = run.blocked {
                let mut error = self.checks.error(at, PlanErrorKind::CollisionUnresolved,
                    "Could not verify shank and holder clearance from stock on this stretch. Check tool reach and remaining stock.");
                error.link_refusal = Some(LinkRefusal::CutStockClearance);
                self.omit_interval(state, error, run.piece(pass).as_ref(), run.interval());
                continue;
            }
            let Some(piece) = run.piece(pass) else {
                state.restore(mark, self.checks.cut_track);
                return Ok(false);
            };
            if let Err(error) = self.try_cut(state, &piece) {
                if !obstruction(&error) {
                    return Err(error);
                }
                if !self.try_shorter(state, &piece, Some(&run), &error, false)? {
                    self.omit_interval(state, error, Some(&piece), run.interval());
                }
            }
        }
        if state.reports.len() == before {
            state.restore(mark, self.checks.cut_track);
            return Ok(false);
        }
        Ok(true)
    }
}
