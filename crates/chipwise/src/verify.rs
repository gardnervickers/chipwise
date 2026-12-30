//! Layer 5: simulation of the posted program, and its findings.

use std::{collections::BTreeMap, sync::Arc};

use chipwise_finding::Finding;
use chipwise_sim::motion::MotionProgram;

use crate::{
    CancellationToken, Document, Engine, Error, Plan, Rev,
    frame::setup_frame,
    program::has_collision,
    replay::{Handover, Previous, Replay, ReplayError, ReplayInput},
};

/// How the host stops one [Engine::simulate] or [Engine::verify] call.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct SimControl {
    /// Cancel this to stop the replay. It returns [Error::Canceled].
    pub cancel: CancellationToken,
}

/// One setup's posted program, replayed against its stock.
#[derive(Clone)]
pub struct Simulation {
    setup: String,
    replay: Arc<Replay>,
}

impl Simulation {
    pub fn setup(&self) -> &str {
        &self.setup
    }

    /// Everything the replay found, in the order it found it: the program's
    /// own findings, then the stock's.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.replay.findings()
    }

    /// The decoded motion, in the setup work frame.
    pub fn motion(&self) -> &MotionProgram {
        &self.replay.motion
    }

    /// Continuous stock at a decoded move cursor, in setup coordinates.
    /// An unposted fallback has no decoded clock.
    pub fn stock_at(
        &self,
        cursor: crate::replay::DecodedCursor,
    ) -> Result<crate::replay::StockAt<'_>, ReplayError> {
        self.replay.stock_at(cursor)
    }

    /// Continuous assembly check of this setup's actual replay stream.
    /// [Self::posted] distinguishes decoded from fallback motion.
    pub fn continuous_stock(&self) -> &crate::replay::StockAudit {
        self.replay.continuous_stock()
    }

    /// Sampled stock as the program leaves it, in the setup work frame.
    /// Its collision list alone does not certify assembly clearance.
    pub fn stock(&self) -> &chipwise_sim::verdict::Simulation {
        &self.replay.stock
    }

    /// Whether this stock includes the complete posted replay of each setup
    /// with toolpaths through this one, in machining order.
    pub fn stock_chain_complete(&self) -> bool {
        self.replay.stock_coverage.is_complete()
    }

    /// Whether the program itself was replayed. A setup the post refused
    /// replays its planned motion, and cannot be posted.
    pub fn posted(&self) -> bool {
        self.replay.program.is_some()
    }

    /// The replay record, for crates of this workspace.
    #[doc(hidden)]
    pub fn replay(&self) -> &Replay {
        &self.replay
    }
}

/// The replay of every setup of one plan.
#[derive(Clone)]
pub struct Verification {
    rev: Rev,
    plan: Plan,
    setups: Vec<Simulation>,
}

impl Verification {
    /// The document revision this verification was made from.
    pub fn rev(&self) -> Rev {
        self.rev
    }

    /// Each setup's simulation, in machining order.
    pub fn setups(&self) -> &[Simulation] {
        &self.setups
    }

    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.setups.iter().flat_map(Simulation::findings)
    }

    /// Whether `plan` is the plan this verification replayed.
    pub(crate) fn covers(&self, plan: &Plan) -> bool {
        self.plan.same(plan)
    }
}

impl Engine {
    /// Post one setup as it will be exported and replay the program
    /// against the setup's blank.
    pub fn simulate(
        &self,
        document: &Document,
        plan: &Plan,
        setup: &str,
        control: &SimControl,
    ) -> Result<Simulation, Error> {
        if !plan.matches_document(document) {
            return Err(Error::Stale);
        }
        replay(document, plan, setup, None, control, &self.replay, None)
    }

    /// Replay every setup that has toolpaths, in machining order. A setup
    /// starts from the stock the setup before it left when that replay has
    /// nothing blocking and ran to the end; otherwise from its blank, with a
    /// finding saying so.
    pub fn verify(
        &self,
        document: &Document,
        plan: &Plan,
        control: &SimControl,
    ) -> Result<Verification, Error> {
        if !plan.matches_document(document) {
            return Err(Error::Stale);
        }
        let planned = plan.planned();
        let mut lineage = crate::replay::Lineage::new(planned, plan.target(document));
        let mut setups = Vec::<Simulation>::new();
        for program in &planned.programs {
            if program.toolpaths.is_empty() {
                continue;
            }
            let handover: Option<Handover> = setups
                .last()
                .filter(|previous| {
                    !has_collision(planned, previous.setup())
                        && previous.replay.can_transfer_stock()
                })
                .and_then(|previous| {
                    let this = setup_frame(planned, Some(&program.setup)).ok()?;
                    let other = setup_frame(planned, Some(previous.setup())).ok()?;
                    Some(Handover {
                        stock: (
                            Arc::clone(&previous.replay) as _,
                            this.transform_into(other),
                        ),
                        coverage: previous.replay.stock_coverage.clone(),
                    })
                });
            let previous = || handover.clone();
            let simulation = replay(
                document,
                plan,
                &program.setup,
                Some(&previous),
                control,
                &self.replay,
                Some(&mut lineage),
            )?;
            setups.push(simulation);
        }
        Ok(Verification {
            rev: document.rev(),
            plan: plan.clone(),
            setups,
        })
    }
}

fn replay(
    document: &Document,
    plan: &Plan,
    setup: &str,
    previous: Previous<'_>,
    control: &SimControl,
    memo: &crate::replay::ReplayMemo,
    lineage: Option<&mut crate::replay::Lineage<'_>>,
) -> Result<Simulation, Error> {
    let planned = plan.planned();
    // A host names its operations in the job.
    let operation_names: BTreeMap<_, _> = planned
        .job
        .operations
        .iter()
        .filter(|operation| !operation.name.is_empty())
        .map(|operation| (operation.id.clone(), operation.name.clone()))
        .collect();
    Replay::build_in(
        ReplayInput {
            setup,
            part: plan.target(document),
            planned,
            operation_names: &operation_names,
            previous,
            memo: Some(memo),
            canceled: control.cancel.flag(),
            timing: &|_, _| {},
        },
        lineage,
    )
    .map(|replay| Simulation {
        setup: setup.to_owned(),
        replay: Arc::new(replay),
    })
    .map_err(|error| match error {
        _ if control.cancel.is_cancelled() => Error::Canceled,
        ReplayError::Canceled => Error::Canceled,
        ReplayError::Failed(finding) => Error::Simulation(vec![*finding]),
        ReplayError::NothingToReplay { findings } => Error::Simulation(findings),
    })
}
