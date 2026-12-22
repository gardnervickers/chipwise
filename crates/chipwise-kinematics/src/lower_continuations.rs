//! Bounded lookahead over checked operation exits. Each extension starts
//! at the exact state left by its predecessor. No visited-set merging.
use super::*;
use std::sync::Arc;

// Each extra extension replays one operation, including validation, edge
// retries, certification and emission. A store hit consumes the same slot.
// The separate per-graph state and rejected-edge limits still apply.
const EXTRA_OPERATIONS: usize = 32;

#[derive(Clone)]
struct Step {
    entry: Carried,
    chosen: Arc<OperationLowering>,
    // Only meaningful for this exact prefix. Replaying a later operation
    // from another entry starts its search over.
    skipped: Vec<Joints>,
}

impl Step {
    fn alternative(&self) -> bool {
        self.chosen.more && self.chosen.exit.current.is_some()
    }
}

#[derive(Default)]
struct Score {
    interruptions: usize,
    seconds: f64,
}

impl Score {
    fn of(steps: &[Step]) -> Self {
        let mut total = Self::default();
        for step in steps {
            total.interruptions += step.chosen.interruptions;
            total.seconds += step.chosen.lowered.total_time_s;
        }
        total
    }

    fn improves(&self, incumbent: &Self) -> bool {
        self.interruptions
            .cmp(&incumbent.interruptions)
            .then_with(|| self.seconds.total_cmp(&incumbent.seconds))
            .is_lt()
    }
}

impl Lowered {
    pub(super) fn has_long_turn(&self, machine: &MachineModel) -> bool {
        self.items.iter().any(|item| {
            let LoweredItem::Reposition(turn) = item else {
                return false;
            };
            let Some((first, last)) = turn.expanded.first().zip(turn.expanded.last()) else {
                return false;
            };
            turn.reason == RepositionReason::Rewind
                || machine.rotaries().iter().any(|axis| {
                    let slot = axis.name.index();
                    (last.to[slot] - first.from[slot]).abs() > 180.0 + 1e-9
                })
        })
    }
}

impl LoweringError {
    fn can_change_with_entry(&self) -> bool {
        matches!(
            self,
            Self::WindingExhausted { .. }
                | Self::Singular { .. }
                | Self::RepositionBlocked { .. }
                | Self::MachineCollision { .. }
                | Self::TravelExceeded { .. }
                | Self::OrientationTolerance { .. }
                | Self::MissingIndexReposition { .. }
        )
    }
}

impl<'a> Env<'a> {
    pub(super) fn schedule(
        &self,
        paths: &[Toolpath],
        initial: Carried,
        store: Option<&dyn OperationStore>,
    ) -> Result<(Lowered, Carried), LoweringError> {
        let mut checkers = [None, None];
        let mut steps: Vec<Step> = Vec::new();
        let mut skipped = Vec::new();
        let mut best: Option<(Score, Vec<Step>)> = None;
        let mut blocked: Option<LoweringError> = None;
        let mut report = ContinuationReport::default();
        let mut exploring = false;
        loop {
            self.control.check()?;
            let op = steps.len();
            // On success only look back across an expensive turn or a
            // generated interruption. A cheap unambiguous path is done.
            let backtrack_before = if let Some(path) = paths.get(op) {
                if exploring {
                    if report.extra_operations == EXTRA_OPERATIONS {
                        report.limited = true;
                        break;
                    }
                    report.extra_operations += 1;
                }
                let mut entry = steps
                    .last()
                    .map_or(&initial, |step| &step.chosen.exit)
                    .clone();
                entry.park_after = self.park_after(path, paths.get(op + 1));
                // A trace holds the preferred operation for this entry.
                // An alternative depends on the suffix and never replaces it.
                let local = store.filter(|_| skipped.is_empty());
                let candidate = match local.and_then(|s| s.load(op, &entry)) {
                    Some(known) => Ok(known),
                    None => self
                        .operation(path, &entry, op, &mut checkers, &skipped)
                        .map_err(|err| err.at_operation(op))
                        .map(|result| {
                            let chosen = Arc::new(result);
                            if let Some(store) = local {
                                store.save(op, &entry, &chosen);
                            }
                            chosen
                        }),
                };
                match candidate {
                    Ok(chosen) => {
                        steps.push(Step {
                            entry,
                            chosen,
                            skipped: std::mem::take(&mut skipped),
                        });
                        continue;
                    }
                    Err(
                        error @ (LoweringError::WorkLimit { .. }
                        | LoweringError::ContinuationLimit { .. }),
                    ) if exploring => {
                        report.limited = true;
                        blocked.get_or_insert(error);
                    }
                    Err(error) if error.can_change_with_entry() => {
                        blocked.get_or_insert(error);
                    }
                    Err(error) => return Err(error),
                }
                op
            } else {
                let costly = steps.iter().rposition(|step| step.chosen.costly);
                let score = Score::of(&steps);
                if !exploring && costly.is_none() {
                    best = Some((score, std::mem::take(&mut steps)));
                    break;
                }
                if best.as_ref().is_none_or(|(prior, _)| score.improves(prior)) {
                    best = Some((score, steps.clone()));
                }
                // Explore the first alternatives from the ordinary route,
                // then exhaust this branch back to its fork, within budget.
                if !exploring {
                    let Some(index) = costly else { break };
                    index
                } else {
                    steps.len().saturating_sub(1)
                }
            };
            let Some(pivot) = steps[..backtrack_before]
                .iter()
                .rposition(Step::alternative)
            else {
                break;
            };
            steps.truncate(pivot + 1);
            let step = steps.pop().expect("selected exit");
            skipped = step.skipped;
            skipped.push(
                step.chosen
                    .exit
                    .current
                    .as_ref()
                    .expect("rotary exit")
                    .joints,
            );
            exploring = true;
        }

        drop(steps);
        let Some((_, winner)) = best else {
            let error = blocked.expect("no witness without a failed extension");
            if report.limited {
                return Err(LoweringError::ContinuationLimit {
                    witness: Box::new(error),
                });
            }
            return Err(error);
        };
        let mut carried = initial;
        let mut result = Lowered::default();
        for step in winner {
            self.control.check()?;
            result.append(&step.chosen.lowered)?;
            result.spans.push(OperationSpan {
                items: step.chosen.lowered.items.len(),
                entry: step.entry,
            });
            carried.clone_from(&step.chosen.exit);
            report.changed |= !step.skipped.is_empty();
        }
        result.continuation = report;
        self.control.check()?;
        Ok((result, carried))
    }

    fn park_after(&self, path: &Toolpath, next: Option<&Toolpath>) -> bool {
        self.options.xyz_entry_clearance_z.is_some() && next.is_none()
            || self.options.table_clearance_z.is_some()
                && next.is_none_or(|next| {
                    next.tool != path.tool
                        || next
                            .spans
                            .iter()
                            .take_while(|span| matches!(span, Span::Event(_)))
                            .any(|span| {
                                matches!(span, Span::Event(MachineEvent::ToolChange { .. }))
                            })
                })
    }
}
