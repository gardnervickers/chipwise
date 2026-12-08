//! A coupon and the operations its recognized targets offer, for tests that
//! plan only the operations they name. The including test also includes
//! `support/wavefront.rs`.

use std::hash::{DefaultHasher, Hash, Hasher};

use chipwise_cam::{Job, Operation, Part, Planned, Planner, analyse_step};
use serde_json::{Value, json};

use super::wavefront;

/// A coupon with its setups and candidates. Tests author what they plan.
pub struct Coupon {
    pub part: Part,
    /// The outlined job with nothing enabled: setups and stock.
    pub base: Job,
    /// Each setup's candidates, with the setup's ID added.
    pub candidates: Vec<Value>,
}

impl Coupon {
    pub fn open(step: &[u8]) -> Self {
        Self::open_with(step, Job::default())
    }

    /// A coupon whose candidates are offered from `job`, such as one that
    /// names the setups the operator sets up.
    pub fn open_with(step: &[u8], job: Job) -> Self {
        let part = analyse_step(step).unwrap();
        let outline = Planner::default()
            .outline(&part, job, wavefront::registry())
            .unwrap();
        let candidates = outline.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| {
                setup["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|candidate| {
                        let mut candidate = candidate.clone();
                        candidate["setup"] = setup["id"].clone();
                        candidate
                    })
            })
            .collect();
        let mut base = outline.job;
        for op in &mut base.operations {
            op.enabled = false;
        }
        Self {
            part,
            base,
            candidates,
        }
    }

    /// The operation ID that authors the one candidate of this kind in a
    /// setup.
    pub fn candidate(&self, setup: &str, kind: &str) -> String {
        let mut found = self
            .candidates
            .iter()
            .filter(|candidate| candidate["setup"] == setup && candidate["kind"] == kind);
        let candidate = found
            .next()
            .unwrap_or_else(|| panic!("{setup} has no {kind}"));
        assert!(found.next().is_none(), "{setup} has several {kind}");
        authored_id(candidate["id"].as_str().unwrap())
    }

    /// The operation IDs that author every candidate of this kind in a
    /// setup, in the candidates' order.
    #[allow(dead_code)]
    pub fn candidates_of(&self, setup: &str, kind: &str) -> Vec<String> {
        self.candidates
            .iter()
            .filter(|candidate| candidate["setup"] == setup && candidate["kind"] == kind)
            .map(|candidate| authored_id(candidate["id"].as_str().unwrap()))
            .collect()
    }

    /// The operation ID that authors the candidate with this name.
    #[allow(dead_code)]
    pub fn named(&self, name: &str) -> String {
        let candidate = self
            .candidates
            .iter()
            .find(|candidate| candidate["name"] == name)
            .unwrap_or_else(|| panic!("no candidate is named {name}"));
        authored_id(candidate["id"].as_str().unwrap())
    }

    /// A job that runs exactly these operations, in this order. An
    /// operation named only by a candidate's authored ID cuts that
    /// candidate.
    pub fn job(&self, sequence: Vec<Operation>) -> Job {
        let mut job = self.base.clone();
        job.prefs.keep_operation_order = true;
        for (place, mut op) in sequence.into_iter().enumerate() {
            if op.geometry.is_none()
                && op.targets.is_none()
                && let Some(candidate) = self
                    .candidates
                    .iter()
                    .find(|candidate| authored_id(candidate["id"].as_str().unwrap()) == op.id)
            {
                op.setup = candidate["setup"].as_str().unwrap().into();
                op.kind = candidate["kind"].as_str().unwrap().into();
                op.geometry = Some(json!({"template": candidate["id"]}));
            }
            op.enabled = true;
            op.order = Some(place as u32);
            job.operations.push(op);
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

/// The stable UUID a test gives the operation it authors from a candidate.
pub fn authored_id(candidate: &str) -> String {
    let half = |salt: u8| {
        let mut hasher = DefaultHasher::new();
        (salt, candidate).hash(&mut hasher);
        hasher.finish()
    };
    uuid::Uuid::from_u64_pair(half(0), half(1)).to_string()
}

/// The operation that cuts a candidate, by its authored ID.
pub fn candidate_op(id: &str) -> Operation {
    Operation {
        id: id.into(),
        ..Operation::default()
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
