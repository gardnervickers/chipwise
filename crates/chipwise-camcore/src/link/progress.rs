//! The stock and certificates belonging to the accepted prefix of a link attempt.
//!
//! With fixed workholding and removal-only machining, a previous snapshot
//! contains the current material. A successful clearance or upper-bound
//! stock check therefore remains conservative. A refusal can require replay.
//! Nothing from a rejected piece or a superseded attempt is replayed.

use std::{sync::Arc, time::Instant};

use chipwise_geom::{Point3, tolerance::ToleranceUse};
use chipwise_stockview::{CommitOptions, StockError, StockView, ToolTable};
use chipwise_toolpath::Toolpath;

use super::{LinkProfile, StandardLinker, StockLinking, check::StockCertificates, links::State};
use crate::{
    motion::{MotionHead, MotionTrial},
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};

const BATCH_PIECES: usize = 16;
const LOCAL_BATCH_PIECES: usize = 64;

pub(super) type BatchTrial = MotionTrial<Option<Arc<dyn StockView>>>;

pub(super) struct Progress<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    source: Option<&'a dyn StockView>,
    motion: MotionHead<Option<Arc<dyn StockView>>>,
    tools: ToolTable,
    replay_last: bool,
    require_commit: bool,
    pub(super) batch_size: usize,
    pub(super) certificates: StockCertificates,
    pub(super) commits: usize,
}

impl<'a, 'job, 'env> Progress<'a, 'job, 'env> {
    pub(super) fn new(
        linker: &StandardLinker<'a>,
        job: &'a OpInput<'job>,
        env: &'a PlanEnv<'env>,
        mode: StockLinking,
    ) -> Self {
        let options = &linker.options;
        let rolling = mode == StockLinking::Rolling;
        let require_commit = rolling && options.stock.finish.is_some();
        let local = options.stock.local_clearance;
        let batch_size = if !rolling {
            usize::MAX
        } else if require_commit {
            1
        } else if local && options.transfers.prefer_local_link {
            LOCAL_BATCH_PIECES
        } else {
            BATCH_PIECES
        };
        let source = linker.stock.filter(|_| mode != StockLinking::Incoming);
        #[cfg(test)]
        let source = source.filter(|_| linker.test_fault != super::TestFault::SkipStockCommits);
        let mut tools = ToolTable::new();
        if source.is_some() {
            tools.insert(job.tool.clone(), env.assembly.clone());
        }
        Self {
            job,
            env,
            source,
            tools,
            batch_size,
            require_commit,
            // Native holes and on-demand checks only need intermediate stock.
            replay_last: rolling && (local || !linker.local_stock),
            motion: MotionHead::new(None),
            certificates: StockCertificates::default(),
            commits: 0,
        }
    }

    pub(super) fn begin(&self) -> BatchTrial {
        self.motion.fork()
    }

    pub(super) fn successor(&self) -> Option<&dyn StockView> {
        self.motion.state().as_deref()
    }

    pub(super) fn can_retry(&self, state: &State, from: usize) -> bool {
        // A scheduled piece can be left out entirely. Advancing the cursor
        // alone cannot change the material a retry would see.
        self.source.is_some() && state.spans.len() > from
    }

    pub(super) fn rewind(&mut self) {
        self.motion = MotionHead::new(None);
        self.certificates = StockCertificates::default();
        self.commits = 0;
    }

    /// Advance only after all cuts, connections and departures in the batch
    /// have passed. The caller can retry the blocked piece with fresh proofs.
    pub(super) fn advance(
        &mut self,
        state: &State,
        mut trial: BatchTrial,
        last: bool,
        profile: &mut Option<LinkProfile>,
        error: impl FnOnce(StockError) -> PlanError,
    ) -> Result<(), PlanError> {
        let from = trial.end();
        if state.spans.len() == from {
            return Ok(());
        }
        let Some(source) = trial
            .state()
            .as_deref()
            .or(self.source)
            .filter(|_| !last || self.replay_last)
        else {
            return self.publish(trial, state.spans.len());
        };
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let path = Toolpath {
            op: self.job.op.clone(),
            tool: self.job.tool.clone(),
            spans: state.spans[from..].to_vec(),
            tolerance: ToleranceUse::default(),
        };
        let start = profile.as_ref().map(|_| Instant::now());
        let result = source.commit(
            &path,
            &self.tools,
            CommitOptions {
                budget: self.env.tolerance,
                ..CommitOptions::default()
            },
        );
        if let Some((profile, start)) = profile.as_mut().zip(start) {
            profile.commit_time += start.elapsed();
        }
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let next = match result {
            Ok(next) => next,
            Err(StockError::AnalyticCommit) if !self.require_commit => {
                // No successor exists. Retry with the original evidence,
                // which can still refuse the cut.
                self.publish(trial, state.spans.len())?;
                self.source = None;
                return Ok(());
            }
            Err(err) => return Err(error(err)),
        };
        if let Some(collision) = next.last_commit().and_then(|r| r.collisions.first()) {
            if state.has_findings_from(from) {
                // An uncertified preview may remove stock with the shank or
                // holder. Such removal must never open a later route.
                return self.publish(trial, state.spans.len());
            }
            return Err(PlanError::new(
                &self.job.op,
                Stage::Linking,
                Some(Point3::from_array(collision.location)),
                PlanErrorKind::CollisionUnresolved,
                format!(
                    "Stock replay found a collision in a linked batch. Check entry, cutter reach and clearance. {collision:?}"
                ),
            ));
        }
        *trial.state_mut() = Some(next);
        self.publish(trial, state.spans.len())?;
        self.commits += 1;
        if let Some(profile) = profile {
            profile.stock_certificate_hits += self.certificates.hits();
        }
        self.certificates = StockCertificates::default();
        Ok(())
    }

    fn publish(&mut self, mut trial: BatchTrial, end: usize) -> Result<(), PlanError> {
        trial.record(end);
        self.motion
            .publish(
                trial,
                || self.env.cancellation.check(&self.job.op, Stage::Linking),
                || {
                    PlanError::new(
                        &self.job.op,
                        Stage::Linking,
                        None,
                        PlanErrorKind::InvalidInput,
                        "Linked motion no longer follows the accepted prefix.",
                    )
                },
            )
            .map_err(|(error, _)| error)?;
        Ok(())
    }
}
