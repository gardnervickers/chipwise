//! Lowering one toolpath reads the setup-wide inputs, its own path, the
//! stock it starts on in an indexed setup, and the joints, spindle and tool
//! position the toolpath before it leaves. Each toolpath's lowering is kept
//! under the content of those inputs, so an edit to one toolpath relowers
//! only the toolpaths whose inputs it changes.

use super::*;
use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_geom::TriMesh;
use chipwise_kinematics::lower::{Carried, OperationLowering, OperationStore};
use chipwise_kinematics::{Joints, LoweringError, MachineModel, Setup};
use chipwise_stockview::StockSnapshot;
use chipwise_toolpath::Toolpath;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, atomic::Ordering};

type Stocks = BTreeMap<String, Arc<dyn StockSnapshot>>;

pub(super) struct MotionInputs<'a> {
    pub env: &'a ProgramGeometry,
    pub body_stock: Option<&'a dyn StockSnapshot>,
    pub machine: &'a MachineModel,
    pub mount: &'a Setup,
    pub paths: &'a [Toolpath],
    pub fixtures: &'a [chain::FixtureMesh<'a>],
    pub assemblies: &'a BTreeMap<String, Assembly>,
    pub allowance: f64,
    pub preview: bool,
    pub indexes: &'a BTreeMap<String, Joints>,
    pub incoming: &'a Stocks,
    pub roughing_clearances: &'a [(&'a String, Option<f64>)],
}

impl MotionInputs<'_> {
    pub(super) fn blend_scene(&self) -> chain::BlendScene<'_> {
        chain::BlendScene {
            part: &self.env.part,
            fixtures: self.fixtures,
            allowance: self.allowance,
            blank: self.env.blank,
            blank_tolerance: self.env.tolerance.total(),
        }
    }

    pub(super) fn tools(&self) -> BTreeMap<String, chain::LowerTool<'_>> {
        self.assemblies
            .iter()
            .map(|(id, assembly)| {
                (
                    id.clone(),
                    chain::LowerTool {
                        assembly,
                        axis_lever_mm: None,
                    },
                )
            })
            .collect()
    }

    pub(super) fn keys(&self) -> Option<MotionKeys> {
        // BlendScene names analytic blanks only. Never reuse that proof
        // for a selected body's (possibly equal) enclosing box.
        if self.body_stock.is_some() {
            return None;
        }
        // The machine record may reference STL files. Key the geometry
        // actually loaded, including the empty mesh list of an unseated setup.
        let bodies: Vec<(&str, &TriMesh)> = self
            .machine
            .bodies()
            .iter()
            .map(|body| (body.name.as_str(), &body.mesh))
            .collect();
        let fixtures: Vec<_> = self
            .fixtures
            .iter()
            .map(|fixture| (fixture.name, fixture.mesh, fixture.clearance_mm))
            .collect();
        let scope = input_key(&(
            self.machine.machine(),
            bodies,
            self.mount,
            fixtures,
            self.assemblies,
            self.allowance,
            self.preview,
            self.indexes,
            self.roughing_clearances,
            &self.env.part,
            self.env.blank,
            self.env.tolerance,
            // Indexed lowering constructs its per-operation geometry from
            // this mapping before it visits the first operation.
            (!self.indexes.is_empty()).then(|| {
                self.paths
                    .iter()
                    .map(|path| (&path.op, &path.tool))
                    .collect::<Vec<_>>()
            }),
        ))?;
        // An indexed toolpath clears its repositions against the material
        // it starts on, named by its content.
        let operations = self
            .paths
            .iter()
            .map(|path| {
                let material = if self.indexes.is_empty() {
                    None
                } else {
                    match self.incoming.get(&path.op.0) {
                        Some(stock) => Some(stock.material_fingerprint()?),
                        None => None,
                    }
                };
                input_key(&(path, material))
            })
            .collect::<Option<Vec<_>>>()?;
        let motion = input_key(&(scope, &operations))?;
        Some(MotionKeys {
            scope,
            operations,
            motion,
        })
    }

    pub(super) fn lower(
        &self,
        canceled: Option<&AtomicBool>,
        memo: Option<&ReplayMemo>,
        keys: Option<&MotionKeys>,
    ) -> Result<chain::LowerOutput, ChainError> {
        let check_cancel = || {
            if canceled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                Err(ChainError::Lowering(LoweringError::Canceled))
            } else {
                Ok(())
            }
        };
        check_cancel()?;
        // Preview may retry all operations without machine bodies. It always
        // runs from the beginning so strict and nominal motion cannot mix.
        let store = memo
            .zip(keys)
            .filter(|_| !self.preview)
            .map(|(memo, keys)| Keyed {
                traces: &memo.lowerings,
                keys,
            });
        let scene = chain::clearance_scene(&self.env.part, self.fixtures, self.allowance)
            .map_err(|error| error.to_string())?;
        let built_from = self.blend_scene();
        let tools = self.tools();
        let input = chain::LowerInput {
            paths: self.paths,
            machine: self.machine,
            setup: self.mount,
            tolerance: self.env.tolerance,
            scene: &scene,
            stock: self.body_stock.map_or(
                &self.env.stock as &dyn chipwise_stockview::StockView,
                |stock| stock,
            ),
            tools: &tools,
            remember: memo
                .filter(|_| self.body_stock.is_none())
                .map(|memo| (&memo.clearances, &built_from)),
        };
        let control = LowerControl {
            cancel: canceled,
            progress: None,
        };
        let mut output = if let Some(store) = &store {
            chain::lower_operations(input, &control, self.indexes, self.incoming, store)
        } else if self.preview {
            chain::lower_collision_preview(input, &control, self.indexes, self.incoming)
        } else if self.indexes.is_empty() {
            chain::lower(input, &control)
        } else {
            chain::lower_indexed(input, &control, self.indexes, self.incoming)
        }?;
        for &(operation, requested) in self.roughing_clearances {
            output.require_xyz_rapid_clearance(operation, requested);
        }
        check_cancel()?;
        Ok(output)
    }
}

const LOWER_BYTES: usize = 64 * 1024 * 1024;

/// Content keys of one setup's lowering inputs.
#[derive(Clone)]
pub(super) struct MotionKeys {
    scope: [u8; 32],
    operations: Vec<[u8; 32]>,
    /// The whole lowering's inputs, which name its motion.
    pub motion: [u8; 32],
}

/// One setup's view of the lowering store: an operation's entry is keyed
/// by the setup-wide inputs, the operation's own inputs and the state it
/// is entered with, never by its position.
struct Keyed<'a> {
    traces: &'a LoweringTraces,
    keys: &'a MotionKeys,
}

impl Keyed<'_> {
    fn key(&self, op: usize, carried: &Carried) -> Option<[u8; 32]> {
        self.keys.operation(op, carried)
    }
}

impl MotionKeys {
    /// The key of operation `op`'s lowering from `carried`, which names
    /// that lowering's content.
    fn operation(&self, op: usize, carried: &Carried) -> Option<[u8; 32]> {
        input_key(&(self.scope, self.operations.get(op)?, carried))
    }

    /// The setup-wide part of every operation's key.
    pub(super) fn scope(&self) -> [u8; 32] {
        self.scope
    }

    /// The key of each operation's lowering in `lowered`, when it was
    /// lowered one operation at a time.
    pub(super) fn operation_keys(
        &self,
        lowered: &chipwise_kinematics::Lowered,
    ) -> Option<Vec<[u8; 32]>> {
        (lowered.spans.len() == self.operations.len())
            .then(|| {
                lowered
                    .spans
                    .iter()
                    .enumerate()
                    .map(|(op, span)| self.operation(op, &span.entry))
                    .collect()
            })
            .flatten()
    }
}


impl OperationStore for Keyed<'_> {
    fn load(&self, op: usize, carried: &Carried) -> Option<Arc<OperationLowering>> {
        let known = self.key(op, carried).and_then(|key| {
            self.traces
                .entries
                .lock()
                .expect("lowering traces")
                .get(&key, |_, _| true)
                .cloned()
        });
        let counter = match known {
            Some(_) => &self.traces.reused,
            None => &self.traces.lowered,
        };
        counter.fetch_add(1, Ordering::Relaxed);
        known
    }

    fn save(&self, op: usize, carried: &Carried, lowered: &Arc<OperationLowering>) {
        if let Some(key) = self.key(op, carried) {
            let bytes = lowered.estimated_bytes() + size_of::<[u8; 32]>();
            self.traces.entries.lock().expect("lowering traces").insert(
                key,
                (),
                Arc::clone(lowered),
                bytes,
            );
        }
    }
}

pub(crate) struct LoweringTraces {
    entries: Mutex<TraceStore<[u8; 32], (), Arc<OperationLowering>>>,
    reused: AtomicUsize,
    lowered: AtomicUsize,
}

impl LoweringTraces {
    pub(crate) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.entries.lock().expect("lowering traces").stats()
    }

    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.reused.load(Ordering::Relaxed),
            self.lowered.load(Ordering::Relaxed),
        )
    }
}

impl Default for LoweringTraces {
    fn default() -> Self {
        Self {
            entries: Mutex::new(TraceStore::new(1024, LOWER_BYTES)),
            reused: Default::default(),
            lowered: Default::default(),
        }
    }
}
