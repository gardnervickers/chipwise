//! Clearance findings for a decoded posted program. The posted program's
//! key covers the lowering's: the part, blank, mount, kinematics,
//! assemblies, fixture meshes and their clearances. Replay also reads the
//! actual tool number assignments, fixture applicability, authorized
//! removals and the material of the carried stock.

use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_geom::removal::RemovalVolumes;
use chipwise_sim::motion::MotionStretch;
use chipwise_stockview::StockSnapshot;
use rayon::prelude::*;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use super::*;

pub(super) struct Findings(Mutex<TraceStore<[u8; 32], (), Arc<[Finding]>>>);

impl Findings {
    pub(super) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.0.lock().expect("replay traces").stats()
    }
}

impl Default for Findings {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(1024, 32 << 20)))
    }
}

pub(super) struct Query<'a> {
    pub(super) lowered: &'a LoweredSetup,
    pub(super) machine: &'a dyn Kinematics,
    pub(super) motion: &'a MotionProgram,
    pub(super) frame: &'a Frame,
    pub(super) context: &'a Context<'a>,
    pub(super) removal: Option<&'a BTreeMap<String, RemovalVolumes>>,
    pub(super) entry: Option<&'a Arc<dyn StockSnapshot>>,
    /// The decoded program's stretches, one operation each, whose findings
    /// are checked and kept one stretch at a time.
    pub(super) stretches: &'a [MotionStretch],
}

impl Query<'_> {
    fn key(&self, program: [u8; 32]) -> Option<[u8; 32]> {
        input_key(&(program, self.checks()?))
    }

    /// Everything the checks read besides the decoded motion and what the
    /// lowering's inputs name.
    fn checks(&self) -> Option<[u8; 32]> {
        let fixtures: Vec<_> = self
            .lowered
            .fixtures
            .iter()
            .map(|f| (&f.name, &f.operations))
            .collect();
        let context = self.context;
        let entry = match self.entry {
            Some(stock) => Some(stock.material_fingerprint()?),
            None => None,
        };
        input_key(&(
            entry,
            (
                context.setup,
                context.ops,
                context.tolerance,
                context.mesh_deflection,
                context.excess,
                self.frame.origin,
                self.frame.rows,
                self.removal,
                &self.lowered.assignments,
                fixtures,
                self.lowered.fixture_clearance_mm,
            ),
        ))
    }

    pub(super) fn run(
        &self,
        evidence: &crate::program::LoweringEvidence,
        program: Option<[u8; 32]>,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
    ) -> Result<Vec<Finding>, String> {
        if canceled.load(Ordering::Relaxed) {
            return Err(SUPERSEDED.into());
        }
        let cache = memo.zip(program.and_then(|key| self.key(key)));
        if let Some((memo, key)) = &cache {
            let known = memo
                .findings
                .0
                .lock()
                .expect("clearance findings")
                .get(key, |_, _| true)
                .cloned();
            if let Some(known) = known {
                return Ok(known.to_vec());
            }
        }
        let findings = if self.stretches.is_empty() {
            self.of_motion(evidence, memo, canceled)?
        } else {
            self.by_stretch(evidence, memo, canceled)?
        };
        if let Some((memo, key)) = cache {
            // Serialized size charges strings and other variable-size fields.
            let bytes = serde_json::to_vec(&findings).map_or(usize::MAX, |v| {
                v.len()
                    .saturating_add(std::mem::size_of_val(findings.as_slice()))
            });
            memo.findings.0.lock().expect("clearance findings").insert(
                key,
                (),
                findings.clone().into(),
                bytes,
            );
        }
        Ok(findings)
    }

    /// The findings of this query's motion, sorted by time.
    fn of_motion(
        &self,
        evidence: &crate::program::LoweringEvidence,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
    ) -> Result<Vec<Finding>, String> {
        let findings = fixture_findings(
            self.lowered,
            self.machine,
            self.motion,
            self.frame,
            self.context,
            canceled,
        )?;
        self.finish(
            &evidence.replay_part,
            &evidence.replay_blank,
            memo.map(|memo| &memo.gouges),
            canceled,
            findings,
        )
    }

    /// The findings of each stretch on its own clock and lines, kept under
    /// the stretch's decoding, the lowering's setup-wide inputs and the
    /// checks, then put on the program's clock and lines and merged in time
    /// order, operation by operation. The stretches are checked at once;
    /// they are merged in program order whatever order they finish in.
    fn by_stretch(
        &self,
        evidence: &crate::program::LoweringEvidence,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
    ) -> Result<Vec<Finding>, String> {
        let scope = evidence
            .operations
            .as_ref()
            .map(|(scope, _)| *scope)
            .zip(self.checks());
        let found: Vec<_> = self
            .stretches
            .par_iter()
            .map(|stretch| self.stretch(stretch, scope, evidence, memo, canceled))
            .collect();
        let mut all = Vec::new();
        for (stretch, found) in self.stretches.iter().zip(found) {
            all.extend(found?.iter().map(|finding| {
                let mut finding = finding.clone();
                finding.t = finding.t.map(|t| t + stretch.offset);
                finding.line = finding.line.map(|line| line + stretch.line_offset);
                finding
            }));
        }
        all.sort_by(|a, b| a.t.unwrap_or(0.).total_cmp(&b.t.unwrap_or(0.)));
        Ok(all)
    }

    /// The findings of one stretch on its own clock and lines.
    fn stretch(
        &self,
        stretch: &MotionStretch,
        scope: Option<([u8; 32], [u8; 32])>,
        evidence: &crate::program::LoweringEvidence,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
    ) -> Result<Arc<[Finding]>, String> {
        let local = stretch.local(self.motion);
        let ops: BTreeSet<&String> = local
            .moves
            .iter()
            .filter_map(|motion| self.context.ops.get(motion.op?))
            .collect();
        let cache = memo
            .zip(scope.zip(stretch.key))
            .and_then(|(memo, ((scope, checks), key))| {
                Some((memo, input_key(&(key, scope, checks, &ops))?))
            });
        let known = cache.and_then(|(memo, key)| {
            memo.findings
                .0
                .lock()
                .expect("clearance findings")
                .get(&key, |_, _| true)
                .cloned()
        });
        if let Some(known) = known {
            return Ok(known);
        }
        let query = Query {
            motion: &local,
            stretches: &[],
            ..*self
        };
        let found: Arc<[Finding]> = query.of_motion(evidence, memo, canceled)?.into();
        if let Some((memo, key)) = cache {
            let bytes = serde_json::to_vec(&*found).map_or(usize::MAX, |v| {
                v.len().saturating_add(std::mem::size_of_val(&*found))
            });
            memo.findings.0.lock().expect("clearance findings").insert(
                key,
                (),
                Arc::clone(&found),
                bytes,
            );
        }
        Ok(found)
    }
}

impl Query<'_> {
    pub(super) fn finish(
        &self,
        part: &chipwise_geom::TriMesh,
        blank: &chipwise_stockview::AnalyticStock,
        memo: Option<&GougeMemo>,
        canceled: &AtomicBool,
        mut findings: Vec<Finding>,
    ) -> Result<Vec<Finding>, String> {
        let Self {
            lowered,
            machine,
            motion,
            frame,
            context,
            removal,
            entry,
            ..
        } = *self;
        let superseded = || SUPERSEDED.to_owned();
        let tip_to_part = |tip: [f64; 3]| frame.model(tip);
        let assemblies = tool_assemblies(lowered, motion);
        findings.extend(part_findings(
            part, removal, lowered, machine, motion, frame, context, memo, canceled,
        )?);
        let model = &lowered.lowering.machine;
        if !model.bodies().is_empty() {
            let meshes: Vec<_> = lowered
                .fixtures
                .iter()
                .map(|fixture| fixture.as_mesh())
                .collect();
            let scene = chain::machine_scene(part, &meshes, blank, entry.map(Arc::as_ref))?;
            let backend = scene.backend();
            let checker =
                MachineBodyChecker::with_backend(model, lowered.lowering.setup(), backend)
                    .map_err(|error| error.to_string())?;
            let obstacles: Vec<_> = scene.obstacles().collect();
            let bodies: Vec<_> = assemblies
                .iter()
                .map(|assembly| {
                    assembly
                        .map(|assembly| BodyAssembly::with_backend(assembly, backend))
                        .transpose()
                        .map_err(|error| error.to_string())
                })
                .collect::<Result<_, _>>()?;
            let mut per_move = Vec::with_capacity(motion.moves.len());
            for movement in &motion.moves {
                if canceled.load(Ordering::Relaxed) {
                    return Err(superseded());
                }
                let assembly = movement
                    .tool
                    .and_then(|tool| bodies.get(tool))
                    .and_then(Option::as_ref);
                per_move.push((
                    movement.op,
                    clearance::machine_collision(
                        &checker,
                        &obstacles,
                        assembly,
                        machine,
                        movement,
                        &tip_to_part,
                    )
                    .map(|collision| clearance::machine_finding(&collision, movement, context)),
                ));
            }
            findings.extend(separate_contacts(per_move));
        }
        findings.sort_by(|a, b| a.t.unwrap_or(0.).total_cmp(&b.t.unwrap_or(0.)));
        Ok(findings)
    }
}
