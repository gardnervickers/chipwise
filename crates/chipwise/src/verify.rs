//! Layer 5: simulation of the posted program, and its findings.

use std::{collections::BTreeMap, sync::Arc};

use chipwise_dexel::stock::StockTransfer;
use chipwise_finding::Finding;
use chipwise_sim::motion::MotionProgram;

use crate::{
    CancellationToken, Document, Engine, Error, Plan, Rev,
    frame::setup_frame,
    program::has_collision,
    replay::{Replay, ReplayError, ReplayInput, SUPERSEDED},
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
        self.replay
            .program_findings
            .iter()
            .chain(&self.replay.stock_findings)
            .chain(&self.replay.blank_note)
    }

    /// The decoded motion, in the setup work frame.
    pub fn motion(&self) -> &MotionProgram {
        &self.replay.motion
    }

    /// The stock as the program leaves it, in the setup work frame.
    pub fn stock(&self) -> &chipwise_sim::verdict::Simulation {
        &self.replay.stock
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
        if plan.rev() != document.rev() {
            return Err(Error::Stale);
        }
        replay(document, plan, setup, None, control, &self.replay)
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
        if plan.rev() != document.rev() {
            return Err(Error::Stale);
        }
        let planned = plan.planned();
        let mut setups = Vec::<Simulation>::new();
        for program in &planned.programs {
            if program.toolpaths.is_empty() {
                continue;
            }
            let transfer = setups
                .last()
                .filter(|previous| {
                    !has_collision(planned, previous.setup())
                        && !previous.findings().any(|finding| {
                            finding.blocks_post() || chipwise_verify::stops_decoding(finding)
                        })
                })
                .and_then(|previous| {
                    let this = setup_frame(planned, Some(&program.setup)).ok()?;
                    let other = setup_frame(planned, Some(previous.setup())).ok()?;
                    StockTransfer::new(previous.stock(), this.transform_into(other))
                });
            let simulation = replay(
                document,
                plan,
                &program.setup,
                transfer,
                control,
                &self.replay,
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
    transfer: Option<StockTransfer<'_>>,
    control: &SimControl,
    memo: &crate::replay::ReplayMemo,
) -> Result<Simulation, Error> {
    let planned = plan.planned();
    // A host names its operations in the job.
    let mut operation_names: BTreeMap<_, _> = planned
        .job
        .operations
        .iter()
        .filter(|operation| !operation.name.is_empty())
        .map(|operation| (operation.id.clone(), operation.name.clone()))
        .collect();
    // A visit of a multi-orientation operation goes by that operation's name.
    for (visit, parent) in &planned.visit_of {
        if let Some(name) = operation_names.get(parent).cloned() {
            operation_names.insert(visit.clone(), name);
        }
    }
    Replay::build(ReplayInput {
        setup,
        part: document.part().inner(),
        planned,
        operation_names: &operation_names,
        transfer,
        memo: Some(memo),
        canceled: control.cancel.flag(),
        timing: &|_, _| {},
    })
    .map(|replay| Simulation {
        setup: setup.to_owned(),
        replay: Arc::new(replay),
    })
    .map_err(|error| match error {
        _ if control.cancel.is_cancelled() => Error::Canceled,
        ReplayError::Unavailable(message) if message == SUPERSEDED => Error::Canceled,
        ReplayError::Unavailable(message) => Error::Simulation(message),
        ReplayError::NothingToReplay { findings } => Error::Simulation(
            findings
                .iter()
                .map(Finding::text)
                .collect::<Vec<_>>()
                .join("; "),
        ),
    })
}
