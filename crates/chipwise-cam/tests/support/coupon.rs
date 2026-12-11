//! A coupon and its suggested job, for tests that plan only the operations
//! they name. The including test also includes `support/wavefront.rs`.

use chipwise_cam::{Job, Operation, Part, Planned, Planner, analyse_step};
use serde_json::Value;

use super::wavefront;

/// A coupon with its suggested job. Tests enable what they plan.
pub struct Coupon {
    pub part: Part,
    pub suggested: Job,
}

impl Coupon {
    pub fn open(step: &[u8]) -> Self {
        Self::open_with(step, Job::default())
    }

    /// A coupon with the job suggested from `job`, such as one that names
    /// the setups the operator sets up.
    pub fn open_with(step: &[u8], job: Job) -> Self {
        let part = analyse_step(step).unwrap();
        let mut planner = Planner::default();
        let job = planner.with_suggested_setups(&part, job).unwrap();
        let suggested = planner
            .outline(&part, job, wavefront::registry())
            .unwrap()
            .job;
        Self { part, suggested }
    }

    /// The suggested operation of this kind in a setup.
    pub fn suggestion(&self, setup: &str, kind: &str) -> String {
        let mut found = self
            .suggested
            .operations
            .iter()
            .filter(|op| op.setup == setup && op.kind.as_str() == kind);
        let op = found
            .next()
            .unwrap_or_else(|| panic!("{setup} has no {kind}"));
        assert!(found.next().is_none(), "{setup} has several {kind}");
        op.id.clone()
    }

    /// A job that runs exactly these operations, in this order. Suggested
    /// operations are named by ID; others are added.
    pub fn job(&self, sequence: Vec<Operation>) -> Job {
        let mut job = self.suggested.clone();
        job.prefs.keep_operation_order = true;
        for op in &mut job.operations {
            op.enabled = false;
        }
        for (place, step) in sequence.into_iter().enumerate() {
            let op = match job.operations.iter().position(|op| op.id == step.id) {
                Some(index) => &mut job.operations[index],
                None => {
                    job.operations.push(step);
                    job.operations.last_mut().unwrap()
                }
            };
            op.enabled = true;
            op.order = Some(place as u32);
        }
        job
    }

    #[allow(dead_code)]
    pub fn plan(&self, sequence: Vec<Operation>) -> Planned {
        self.plan_with(&mut Planner::default(), self.job(sequence))
    }

    /// Plan a job with a planner that keeps its earlier results.
    #[allow(dead_code)]
    pub fn plan_with(&self, planner: &mut Planner, job: Job) -> Planned {
        planner
            .plan_preview_with_registry(&self.part, job, wavefront::registry())
            .unwrap()
    }

    #[allow(dead_code)]
    pub fn outline(&self, sequence: Vec<Operation>) -> Planned {
        Planner::default()
            .outline(&self.part, self.job(sequence), wavefront::registry())
            .unwrap()
    }
}

/// A suggested operation, by ID. Planning gives it the suggestion's kind.
pub fn suggested(id: &str) -> Operation {
    Operation {
        id: id.into(),
        ..Operation::new(chipwise_cam::spec::OpKind::Facing)
    }
}

pub fn outcome<'a>(planned: &'a Planned, id: &str) -> &'a Value {
    planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no outcome"))
}

#[allow(dead_code)]
pub fn geometry<'a>(planned: &'a Planned, id: &str) -> &'a Value {
    planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["operations"].as_array().unwrap())
        .find(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no geometry"))
}

/// The IDs of a setup's toolpaths, in program order.
#[allow(dead_code)]
pub fn program(planned: &Planned, setup: &str) -> Vec<String> {
    planned
        .programs
        .iter()
        .find(|program| program.setup == setup)
        .unwrap_or_else(|| panic!("{setup} has no program"))
        .toolpaths
        .iter()
        .map(|path| path.op.0.clone())
        .collect()
}
