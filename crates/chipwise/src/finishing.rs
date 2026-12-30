//! Opt-in comparison of traversal orders for a prepared parallel finish.
//! This layer reads verified replays. It neither plans nor releases a program.
//!
//! Use one immutable document, the same physical setup and tooling, and one
//! final operation in a single setup. Supply the same contact paths, region,
//! rim cuts, direction and axis policy to all planners. Only traversal may
//! differ. These external inputs and the surface measurement are the caller's
//! responsibility. Use private engines with stock recording for each trial.
//! Keep the original available until the confirmed result passes shared release.
use crate::{
    Document, Plan, Rev, Verification, post,
    strategy::{OpKind, boundary::Permissions},
};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Weak};

/// Independent assessment of this exact replay under the caller's fixed
/// coverage, scallop, tolerance, clearance and orientation requirements.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Assessment {
    /// Price only. Can justify a fresh audit, never a selection.
    Unmeasured,
    /// Includes incomplete or inconclusive measurements.
    Failed,
    /// All requested checks passed independently of ordinary verification.
    Passed,
}

/// Evidence for the operations before the finish and the timed split.
#[derive(serde::Serialize)]
pub struct History {
    material: String,
    cuts: String,
    nc: String,
    end: usize,
    prep_s: f64,
    finish_s: f64,
}

fn prefix(text: &str, end: usize) -> Option<String> {
    let mut lines = text.lines();
    let mut hash = Sha256::new();
    for _ in 0..end {
        hash.update(lines.next()?.as_bytes());
        hash.update(b"\n");
    }
    Some(format!("{:x}", hash.finalize()))
}

// Compare what lowering actually used. A machine name in an immutable
// document can resolve to different profiles on two private engines.
// Use the same exact-value encoder as lowering, including loaded meshes.
// Omit the motion itself and unused catalog entries.
fn conditions(
    plan: &Plan,
    program: &chipwise_cam::SetupProgram,
    setup: &crate::program::LoweredSetup,
) -> Option<[u8; 32]> {
    let machine = &setup.lowering.machine;
    // Body mounts and clearances are in the machine record. The meshes
    // themselves may be external to that record.
    let bodies: Vec<_> = machine
        .bodies()
        .iter()
        .map(|b| (&b.name, &b.mesh))
        .collect();
    let fixtures: Vec<_> = setup
        .fixtures
        .iter()
        .map(|f| (&f.name, &f.mesh, &f.operations, f.clearance_mm))
        .collect();
    let tools = program
        .toolpaths
        .iter()
        .map(|path| {
            let id = &path.tool.0;
            let definition = setup.definitions.get(id)?;
            let holder = setup.library.holder_for(definition);
            if definition.holder.is_some() && holder.is_none() {
                return None;
            }
            Some((
                &path.op,
                id,
                definition,
                holder,
                setup.assignments.get(id)?,
                setup.assemblies.get(id)?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    chipwise_cam::traces::input_key(&(
        // A feeds-only profile can use a different model for lowering.
        plan.job().machine_definition().ok()?,
        machine.machine(),
        bodies,
        setup.lowering.setup(),
        fixtures,
        setup.fixture_clearance_mm,
        tools,
        &program.work_offset,
        &program.rotary_indexes,
        &program.allowances,
        &program.authorized_removal,
    ))
}

/// A light record of a posted, complete replay. Does not retain the plan,
/// stock or NC text. It cannot substitute for a verification at release.
pub struct PreparedFinish {
    snapshot: Arc<Rev>,
    conditions: [u8; 32],
    operation: String,
    predecessors: Vec<String>,
    stock: Weak<chipwise_sim::verdict::Simulation>,
    history: History,
    program: String,
    seconds: f64,
    assessment: Assessment,
}

/// A strictly faster trial awaiting a separate rebuild and audit.
#[must_use]
pub struct Proposal(PreparedFinish);

impl PreparedFinish {
    /// Read a clean replay of a prepared job. The final operation must be
    /// the named parallel finish. Use [crate::PlanControl::record_stock].
    /// Check the resolved machine, setup, tools, fixture and operation
    /// constraints as well as the incoming stock and preceding program.
    /// Missing or mismatched evidence makes the comparison unavailable.
    /// The host still owns the region, external axis field and assessment.
    pub fn capture(
        document: &Document,
        plan: &Plan,
        verification: &Verification,
        finish: &str,
        assessment: Assessment,
    ) -> Result<Self, String> {
        if !plan.matches_document(document) || !verification.covers(plan) {
            return Err("finish comparison requires the same document and verified plan".into());
        }
        let [setup] = verification.setups() else {
            return Err("expected one replay".into());
        };
        let planned = plan.planned();
        let [program] = planned.programs.as_slice() else {
            return Err("expected one setup".into());
        };
        let replay = setup.replay();
        if !setup.posted()
            || !setup.stock_chain_complete()
            || verification.findings().next().is_some()
            || plan.planning_findings().next().is_some()
            || plan.retained_contacts().next().is_some()
        {
            return Err("incomplete or unresolved finishing replay".into());
        }
        let ops = &document.job().operations;
        let Some((last, prior)) = replay.ops.split_last() else {
            return Err("empty replay".into());
        };
        let authored = ops
            .iter()
            .map(|op| &op.id)
            .collect::<std::collections::BTreeSet<_>>();
        if authored.len() != ops.len()
            || prior.is_empty()
            || last != finish
            || ops.len() != replay.ops.len()
            || ops.iter().any(|op| {
                !op.enabled
                    || op.setup != setup.setup()
                    || !replay.ops.contains(&op.id)
                    || (op.id == finish && op.kind != OpKind::ParallelFinish)
            })
        {
            return Err(
                "expected a complete prepared job ending in the requested parallel finish".into(),
            );
        }
        let lowering = replay.lowering.as_ref().ok_or("missing posted lowering")?;
        let conditions = conditions(plan, program, lowering.setup())
            .ok_or("missing finishing setup or tooling evidence")?;
        let incoming = program
            .stock_before
            .get(finish)
            .ok_or("missing incoming stock")?;
        let material = incoming
            .material_fingerprint()
            .ok_or("missing material identity")?;
        let cuts = incoming
            .cutting_fingerprint()
            .ok_or("missing cutting history")?;
        let end = setup
            .motion()
            .moves
            .iter()
            .filter(|m| m.op.is_some_and(|id| id < prior.len()))
            .map(|m| m.line)
            .max()
            .ok_or("missing preparation motion")?;
        let seconds = replay.machine_total.ok_or("missing controller timing")?;
        let finish_s = *replay
            .machine_ops
            .get(finish)
            .ok_or("missing finishing time")?;
        let prep_s = prior
            .iter()
            .map(|id| replay.machine_ops.get(id).copied())
            .sum::<Option<f64>>()
            .ok_or("missing preparation timing")?;
        if !(end > 0 && prep_s > 0. && finish_s > 0. && (seconds - prep_s - finish_s).abs() < 1e-8)
        {
            return Err("inconsistent controller timing".into());
        }
        let text = replay_text(plan.target(document), plan, setup)?;
        let hex = |v: [u8; 32]| v.iter().map(|b| format!("{b:02x}")).collect::<String>();
        Ok(Self {
            snapshot: Arc::clone(document.snapshot()),
            conditions,
            operation: finish.into(),
            predecessors: prior.to_vec(),
            stock: Arc::downgrade(&replay.stock),
            program: replay.program.clone().ok_or("missing program identity")?,
            seconds,
            assessment,
            history: History {
                material: hex(material),
                cuts: hex(cuts),
                nc: prefix(&text, end).ok_or("truncated preparation")?,
                end,
                prep_s,
                finish_s,
            },
        })
    }

    /// Controller seconds for the complete job.
    pub fn seconds(&self) -> f64 {
        self.seconds
    }
    /// Executable identity of the posted replay.
    pub fn program(&self) -> &str {
        &self.program
    }
    /// Incoming stock and program evidence for reports.
    pub fn history(&self) -> &History {
        &self.history
    }
    /// Check the released text against the executable and exact preceding
    /// lines. Use the same post options as verification. Even a header
    /// comment change can invalidate the preparation prefix.
    pub fn matches_output(&self, text: &str) -> bool {
        post::program_identity(text) == self.program
            && prefix(text, self.history.end).as_ref() == Some(&self.history.nc)
    }
    fn comparable(&self, other: &Self) -> bool {
        let (a, b) = (&self.history, &other.history);
        Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && self.conditions == other.conditions
            && self.operation == other.operation
            && self.predecessors == other.predecessors
            && a.material == b.material
            && a.cuts == b.cuts
            && a.nc == b.nc
            && a.end == b.end
            && a.prep_s == b.prep_s
    }
    /// Consider only an authorized traversal of the same prepared operation.
    /// Discard the speculative engine and its results before rebuilding.
    pub fn propose(&self, candidate: Self, permissions: Permissions) -> Option<Proposal> {
        (permissions.reverse_passes
            && permissions.recut_rims
            && self.assessment == Assessment::Passed
            && candidate.assessment != Assessment::Failed
            && self.comparable(&candidate)
            && candidate.seconds < self.seconds
            && self.program != candidate.program)
            .then_some(Proposal(candidate))
    }
    /// Keep each trial [Self::propose] accepts, fastest first, ties in trial
    /// order. Equal executables stay separate because source evidence can
    /// differ. Audit fresh rebuilds in order until [Proposal::confirms]
    /// succeeds. Ranking alone cannot qualify or release a program.
    pub fn rank<T>(
        &self,
        trials: impl IntoIterator<Item = (T, PreparedFinish)>,
        permissions: Permissions,
    ) -> Vec<(T, Proposal)> {
        let mut ranked: Vec<_> = trials
            .into_iter()
            .filter_map(|(tag, trial)| Some((tag, self.propose(trial, permissions)?)))
            .collect();
        ranked.sort_by(|(_, a), (_, b)| a.0.seconds.total_cmp(&b.0.seconds));
        ranked
    }
}

#[cfg(test)]
impl PreparedFinish {
    /// The same preparation and stock with another executable and total.
    fn variant(&self, program: &str, seconds: f64, assessment: Assessment) -> Self {
        let h = &self.history;
        Self {
            snapshot: Arc::clone(&self.snapshot),
            conditions: self.conditions,
            operation: self.operation.clone(),
            predecessors: self.predecessors.clone(),
            stock: self.stock.clone(),
            history: History {
                material: h.material.clone(),
                cuts: h.cuts.clone(),
                nc: h.nc.clone(),
                end: h.end,
                prep_s: h.prep_s,
                finish_s: seconds - h.prep_s,
            },
            program: program.into(),
            seconds,
            assessment,
        }
    }
}

impl Proposal {
    /// Require a matching independently measured replay. Reject replay-stock
    /// reuse, including clones. A distinct allocation alone cannot establish
    /// an independent rebuild. The host must still use an isolated engine.
    pub fn confirms(self, fresh: &PreparedFinish) -> bool {
        let trial = self.0;
        fresh.assessment == Assessment::Passed
            && trial.comparable(fresh)
            && trial.program == fresh.program
            && trial.seconds == fresh.seconds
            && trial.history.finish_s == fresh.history.finish_s
            && !Weak::ptr_eq(&trial.stock, &fresh.stock)
    }
}

// Reuse the shared lowering to hash the same preparation prefix as the
// previous experiments. Replay identity excludes comments and whitespace.
fn replay_text(
    part: &chipwise_cam::Part,
    plan: &Plan,
    setup: &crate::Simulation,
) -> Result<String, String> {
    let planned = plan.planned();
    let [program] = planned.programs.as_slice() else {
        return Err("expected one setup".into());
    };
    let options = post::tcp_options(planned, None)?;
    let dialect = post::lookup(&planned.job.postprocessor)?;
    let header = post::PostHeader {
        number: post::program_number(
            planned.effective_post_options.program_number,
            post::setup_index(planned, program),
        )?,
        comment: None,
        operation_names: &planned
            .job
            .operations
            .iter()
            .filter(|op| !op.name.is_empty())
            .map(|op| (op.id.clone(), op.name.clone()))
            .collect(),
    };
    let text = post::post_setup_reusing(
        part,
        planned,
        program,
        dialect.as_ref(),
        &options,
        header,
        setup.replay().lowering.as_ref(),
    )
    .map_err(|e| format!("post failed: {e:?}"))?
    .text;
    if setup.replay().program.as_ref() != Some(&post::program_identity(&text)) {
        return Err("program identity differs from decoded replay".into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALLOW: Permissions = Permissions {
        reverse_passes: true,
        recut_rims: true,
    };
    fn record(doc: &Document, seconds: f64) -> PreparedFinish {
        PreparedFinish {
            snapshot: Arc::clone(doc.snapshot()),
            conditions: [0; 32],
            operation: "finish".into(),
            predecessors: vec!["prep".into()],
            stock: Weak::new(),
            history: History {
                material: "material".into(),
                cuts: "cuts".into(),
                nc: "prefix".into(),
                end: 2,
                prep_s: 1.,
                finish_s: seconds - 1.,
            },
            program: format!("program {seconds}"),
            seconds,
            assessment: Assessment::Passed,
        }
    }
    fn document() -> Document {
        let part =
            crate::Part::from_step(include_bytes!("../../../cam/fixtures/coupons/bank.step"))
                .unwrap();
        Document::new(part, crate::Job::default())
    }
    #[test]
    fn identical_numbers_are_not_identical_snapshots() {
        let doc = document();
        let other = Document::new(doc.part().clone(), doc.job().clone());
        assert_eq!(doc.rev(), other.rev());
        let original = record(&doc, 3.);
        assert!(original.propose(record(&other, 2.), ALLOW).is_none());
        let mut copy = doc.clone();
        assert!(original.propose(record(&copy, 2.), ALLOW).is_some());
        copy.edit(|_| {});
        assert!(original.propose(record(&copy, 2.), ALLOW).is_none());
    }
    #[test]
    fn only_comparable_faster_trials_justify_rebuilding() {
        let doc = document();
        let mut original = record(&doc, 3.);
        for change in [
            |r: &mut PreparedFinish| r.conditions[0] ^= 1,
            |r: &mut PreparedFinish| r.history.material.push('x'),
            |r: &mut PreparedFinish| r.history.cuts.push('x'),
            |r: &mut PreparedFinish| r.history.nc.push('x'),
            |r: &mut PreparedFinish| r.history.end += 1,
            |r: &mut PreparedFinish| r.history.prep_s += 0.1,
            |r: &mut PreparedFinish| r.predecessors.push("earlier".into()),
            |r: &mut PreparedFinish| r.operation.push('x'),
            |r: &mut PreparedFinish| r.assessment = Assessment::Failed,
            |r: &mut PreparedFinish| r.seconds = 3.,
            |r: &mut PreparedFinish| r.seconds = 4.,
        ] {
            let mut trial = record(&doc, 2.);
            change(&mut trial);
            assert!(original.propose(trial, ALLOW).is_none());
        }
        for deny in [
            Permissions {
                reverse_passes: false,
                ..ALLOW
            },
            Permissions {
                recut_rims: false,
                ..ALLOW
            },
        ] {
            assert!(original.propose(record(&doc, 2.), deny).is_none());
        }
        let mut quote = record(&doc, 2.);
        quote.assessment = Assessment::Unmeasured;
        assert!(original.propose(quote, ALLOW).is_some());
        original.assessment = Assessment::Unmeasured;
        assert!(original.propose(record(&doc, 2.), ALLOW).is_none());
    }
    #[test]
    fn ranking_keeps_eligible_trials_fastest_first_in_stable_order() {
        let doc = document();
        let original = record(&doc, 3.);
        let trial =
            |program: &str, seconds, assessment| original.variant(program, seconds, assessment);
        let mut mismatched = trial("m", 1., Assessment::Passed);
        mismatched.history.nc.push('x');
        let ranked = original.rank(
            [
                ("tie a", trial("same", 2., Assessment::Passed)),
                ("slower", trial("s", 4., Assessment::Passed)),
                ("quote", trial("q", 1.5, Assessment::Unmeasured)),
                ("equal", trial("e", 3., Assessment::Passed)),
                ("failed", trial("f", 1., Assessment::Failed)),
                ("mismatched", mismatched),
                ("original", trial(&original.program, 1., Assessment::Passed)),
                ("tie b", trial("same", 2., Assessment::Passed)),
            ],
            ALLOW,
        );
        let tags: Vec<_> = ranked.iter().map(|(tag, _)| *tag).collect();
        assert_eq!(tags, ["quote", "tie a", "tie b"]);
        assert_eq!(ranked[1].1.0.program, ranked[2].1.0.program);
        let deny = Permissions {
            recut_rims: false,
            ..ALLOW
        };
        let unauthorized = [("x", trial("x", 2., Assessment::Passed))];
        assert!(original.rank(unauthorized, deny).is_empty());
    }
    #[test]
    fn output_checks_preparation_even_when_executable_is_identical() {
        let mut r = record(&document(), 2.);
        let program = "G61\nG1 X3 (prep)\nG1 X5";
        r.program = post::program_identity(program);
        r.history.nc = prefix(program, 2).unwrap();
        assert!(r.matches_output(program));
        assert!(!r.matches_output("G61\nG1 X3 (other)\nG1 X5"));
        assert!(!r.matches_output("G61\nG1 X3 (prep)\nG1 X7"));
        assert!(prefix("G61", 2).is_none());
    }
}

#[cfg(test)]
#[path = "finishing/tests.rs"]
mod replay_tests;
