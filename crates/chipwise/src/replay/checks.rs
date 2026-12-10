//! Clearance findings for a decoded posted program. The lowering trace
//! establishes the part, blank, mount, kinematics, assemblies, fixture
//! meshes and their clearances. Replay also reads the actual tool number
//! assignments, fixture applicability, authorized removals and carried stock.

use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_geom::removal::RemovalVolumes;
use chipwise_stockview::StockSnapshot;
use std::sync::{Arc, Mutex, Weak};

use super::*;

struct Key {
    decoded: decoded::Inputs,
    checks: [u8; 32],
    entry: Option<Weak<dyn StockSnapshot>>,
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.decoded == other.decoded
            && self.checks == other.checks
            && match (&self.entry, &other.entry) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (None, None) => true,
                _ => false,
            }
    }
}

pub(super) struct Findings(Mutex<TraceStore<Key, (), Arc<[Finding]>>>);

impl Findings {
    pub(super) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.0.lock().expect("replay traces").stats()
    }
}

impl Default for Findings {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(32, 8 << 20)))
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
}

impl Query<'_> {
    fn key(&self, decoded: decoded::Inputs) -> Option<Key> {
        let fixtures: Vec<_> = self
            .lowered
            .fixtures
            .iter()
            .map(|f| (&f.name, &f.operations))
            .collect();
        let context = self.context;
        Some(Key {
            decoded,
            checks: input_key(&(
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
            ))?,
            entry: self.entry.map(Arc::downgrade),
        })
    }

    pub(super) fn run(
        &self,
        evidence: &crate::program::LoweringEvidence,
        decoded: Option<decoded::Inputs>,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
    ) -> Result<Vec<Finding>, String> {
        if canceled.load(Ordering::Relaxed) {
            return Err(SUPERSEDED.into());
        }
        let cache = memo.zip(decoded.and_then(|id| self.key(id)));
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
        let findings = fixture_findings(
            self.lowered,
            self.machine,
            self.motion,
            self.frame,
            self.context,
            canceled,
        )?;
        let findings = self.finish(
            &evidence.replay_part,
            &evidence.replay_blank,
            memo.map(|memo| &memo.gouges),
            canceled,
            findings,
        )?;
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
