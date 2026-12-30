//! Lowering one toolpath reads the setup-wide inputs, its own path, the
//! stock it starts on in an indexed setup, and the joints, spindle and tool
//! position the toolpath before it leaves. Each toolpath's lowering is kept
//! under the content of those inputs, so an edit to one toolpath relowers
//! only the toolpaths whose inputs it changes.

use crate::traces::{TraceStore, input_key};
use crate::{chain, chain::ChainError, engine::environment::ProgramGeometry};
use chipwise_cutter::Assembly;
use chipwise_geom::TriMesh;
use chipwise_kinematics::lower::LowerControl;
use chipwise_kinematics::lower::{Carried, OperationLowering, OperationStore};
use chipwise_kinematics::{Joints, LoweringError, MachineModel, Setup};
use chipwise_stockview::{StockSnapshot, StockView};
use chipwise_toolpath::Toolpath;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, atomic::Ordering};
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

type Stocks = BTreeMap<String, Arc<dyn StockSnapshot>>;

pub struct MotionInputs<'a> {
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
    pub fn blend_scene(&self) -> chain::BlendScene<'_> {
        chain::BlendScene {
            part: &self.env.part,
            fixtures: self.fixtures,
            allowance: self.allowance,
            blank: self.env.stock.blank(),
            blank_tolerance: self.env.stock.tolerance(),
        }
    }

    pub fn tools(&self) -> BTreeMap<String, chain::LowerTool<'_>> {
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

    fn keys(&self) -> Option<MotionKeys> {
        // Bind the material actually passed to lowering. ProgramGeometry's
        // authored blank alone cannot identify a replaced stock view.
        let body = match self.body_stock {
            Some(stock) => (
                Some(stock.material_fingerprint()?),
                stock.continuous_stock()?.fingerprint()?,
                None,
            ),
            None => (
                None,
                self.env.stock.continuous_stock()?.fingerprint()?,
                Some(self.env.stock.tolerance()),
            ),
        };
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
            body,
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
        let mut published = Vec::with_capacity(self.paths.len());
        let operations = self
            .paths
            .iter()
            .map(|path| {
                let material = if self.indexes.is_empty() {
                    None
                } else {
                    match self.incoming.get(&path.op.0) {
                        Some(stock) => Some((
                            stock.material_fingerprint()?,
                            stock.continuous_stock()?.fingerprint()?,
                        )),
                        None => None,
                    }
                };
                // Also retain the ordered path identity independent of stock.
                // Replay can bind its canonical predecessor without serializing
                // every path again. Lowering still binds its own material.
                let path = input_key(path)?;
                published.push(path);
                input_key(&(path, material))
            })
            .collect::<Option<Vec<_>>>()?;
        let motion = input_key(&(scope, &operations))?;
        Some(MotionKeys {
            published: input_key(&published)?,
            scope,
            operations,
            motion,
        })
    }

    fn lower(
        &self,
        canceled: Option<&AtomicBool>,
        memo: Option<MotionMemo<'_>>,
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
                traces: memo.lowerings,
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
            stock: self
                .body_stock
                .map_or(&self.env.stock as &dyn StockView, |stock| stock),
            tools: &tools,
            remember: memo
                .filter(|_| self.body_stock.is_none())
                .map(|memo| (memo.clearances, &built_from)),
        };
        let control = LowerControl {
            cancel: canceled,
            progress: None,
        };
        let mut output = if let Some(store) = &store
            && let Some((clearances, scene_id)) = input.remember
            && let Some(scene_id) = scene_id.identity()
            && store.traces.is_enabled()
        {
            // input.remember requires an original analytic blank. The
            // chain also checks indexed handoffs before using a proof.
            chipwise_chain::LowerRequest {
                paths: input.paths,
                machine: input.machine,
                setup: input.setup,
                tolerance: input.tolerance,
                scene: input.scene,
                stock: &self.env.stock,
                tools: input.tools,
            }
            .lower_cached(
                &control,
                store,
                clearances,
                scene_id,
                chain::clearance_policy(self.indexes, self.incoming),
            )
        } else if let Some(store) = &store {
            chain::lower_operations(input, &control, self.indexes, self.incoming, store)
        } else if self.preview {
            chain::lower_collision_preview(input, &control, self.indexes, self.incoming)
        } else if self.indexes.is_empty() {
            chain::lower(input, &control)
        } else {
            chain::lower_indexed(input, &control, self.indexes, self.incoming)
        }?;
        for &(operation, requested) in self.roughing_clearances {
            output.require_rapid_clearance(operation, requested)?;
        }
        check_cancel()?;
        Ok(output)
    }
}

const LOWER_BYTES: usize = 64 * 1024 * 1024;

/// Content keys of one setup's lowering inputs.
#[derive(Clone)]
pub struct MotionKeys {
    /// Ordered path content before material and lowering state are added.
    pub published: [u8; 32],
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
    pub fn scope(&self) -> [u8; 32] {
        self.scope
    }

    /// The key of each operation's lowering in `lowered`, when it was
    /// lowered one operation at a time.
    pub fn operation_keys(&self, lowered: &chipwise_kinematics::Lowered) -> Option<Vec<[u8; 32]>> {
        // An operation's own key does not name a terminal branch
        // selected by what follows. Keep only the whole setup trace.
        (!lowered.continuation.changed && lowered.spans.len() == self.operations.len())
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

pub struct LoweringTraces {
    entries: Mutex<TraceStore<[u8; 32], (), Arc<OperationLowering>>>,
    reused: AtomicUsize,
    lowered: AtomicUsize,
}

impl LoweringTraces {
    fn is_enabled(&self) -> bool {
        self.entries.lock().expect("lowering traces").is_enabled()
    }

    pub fn stats(&self) -> crate::traces::TraceStats {
        self.entries.lock().expect("lowering traces").stats()
    }

    pub fn counts(&self) -> (usize, usize) {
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

/// Caches for an individual lowering, borrowed from the host replay memo.
#[derive(Clone, Copy)]
pub struct MotionMemo<'a> {
    pub lowerings: &'a LoweringTraces,
    pub clearances: &'a chain::ClearanceMemo,
}

/// Keep a key with the borrowed request that produced it. Host callers
/// cannot publish a different lowering under this identity.
pub struct Request<'a, 'b> {
    inputs: &'b MotionInputs<'a>,
    keys: Option<MotionKeys>,
}

impl<'a> MotionInputs<'a> {
    pub fn request(&self, identify: bool) -> Request<'a, '_> {
        Request {
            inputs: self,
            keys: identify.then(|| self.keys()).flatten(),
        }
    }
}

impl Request<'_, '_> {
    pub fn keys(&self) -> Option<&MotionKeys> {
        self.keys.as_ref()
    }

    pub fn lower(
        &self,
        cancel: Option<&AtomicBool>,
        memo: Option<MotionMemo<'_>>,
    ) -> Result<chain::LowerOutput, ChainError> {
        // Motion keys include both the sampled and continuous stock
        // identities. The analytic-only scene memo is filtered separately.
        self.inputs.lower(cancel, memo, self.keys())
    }

    pub fn select(
        &self,
        cancel: &AtomicBool,
        memo: Option<MotionMemo<'_>>,
    ) -> Result<BoundMotion, ChainError> {
        let key = self
            .keys()
            .ok_or("Cannot identify the material for the rotary motion")?
            .motion;
        if self.inputs.preview {
            return Err("Preview motion cannot bind a rotary schedule".into());
        }
        let output = self.lower(Some(cancel), memo)?;
        let mut indexes = self.inputs.indexes.clone();
        for movement in output.lowered.moves() {
            let id = &output.lowered.ops[movement.op].0;
            if let Some(index) = indexes.get_mut(id) {
                index[3..].copy_from_slice(&movement.to[3..]);
            }
        }
        Ok(BoundMotion {
            key,
            output,
            indexes,
        })
    }
}

/// A checked solution and its input identity. Neither can be replaced
/// independently. No posting or release authority is attached.
pub struct BoundMotion {
    key: [u8; 32],
    output: chain::LowerOutput,
    indexes: BTreeMap<String, Joints>,
}

impl BoundMotion {
    pub fn checked(&self, key: Option<[u8; 32]>) -> Result<&chain::LowerOutput, ChainError> {
        if key != Some(self.key) {
            return Err("The selected rotary motion no longer matches the setup".into());
        }
        Ok(&self.output)
    }
}

#[derive(Default)]
pub struct RotaryBindings {
    entries: BTreeMap<String, BoundMotion>,
    restored: bool,
}
impl RotaryBindings {
    pub(crate) fn missing() -> Self {
        Self {
            restored: true,
            ..Self::default()
        }
    }
    pub fn insert(&mut self, setup: String, selected: BoundMotion) -> bool {
        self.entries.insert(setup, selected).is_none()
    }
    pub fn get(&self, setup: &str) -> Option<&BoundMotion> {
        self.entries.get(setup)
    }
    pub fn index(&self, setup: &str, op: &str) -> Option<Joints> {
        self.get(setup)?.indexes.get(op).copied()
    }
}

impl crate::Planned {
    // An index request is modulo a turn. Even a single fixed path may have
    // multiple machine realizations. Resolve it before reporting its winding.
    // Only a refusal can trigger new canonical proposals.
    #[doc(hidden)]
    pub fn requires_motion(&self) -> bool {
        use chipwise_toolpath::Span;
        self.programs.iter().any(|p| {
            !p.rotary_indexes.is_empty()
                || p.toolpaths.iter().any(|t| {
                    t.spans.iter().any(|span| match span {
                        Span::Simultaneous { .. } => true,
                        Span::Reposition { from, to, .. } => from.axis != to.axis,
                        _ => false,
                    })
                })
        })
    }

    #[doc(hidden)]
    pub fn checked_selection(&self, setup: &str) -> Result<Option<&BoundMotion>, ChainError> {
        if self.motion.restored && self.requires_motion() {
            return Err("Rotary motion must be planned again from the saved job and part".into());
        }
        let bound = self.motion.get(setup);
        if bound.is_none() && !self.motion.entries.is_empty() {
            return Err("The selected rotary motion no longer matches the setup".into());
        }
        Ok(bound)
    }

    /// Attach the checked schedule and publish its actual physical indexes.
    /// The geometric representatives used as input remain unchanged.
    #[doc(hidden)]
    pub fn bind_motion(&mut self, bindings: RotaryBindings) -> Result<(), String> {
        if self.motion.restored || !self.motion.entries.is_empty() {
            return Err("Replan from the authored job to replace a rotary selection".into());
        }
        if bindings.entries.is_empty() {
            return Ok(());
        }
        if self
            .programs
            .iter()
            .any(|p| !p.toolpaths.is_empty() && bindings.get(&p.setup).is_none())
        {
            return Err("Incomplete rotary selection".into());
        }
        for operation in &mut self.job.operations {
            if let Some(selected) = bindings.get(&operation.setup)
                && let Some(&joints) = selected.indexes.get(&operation.id)
            {
                operation.readouts["rotaryIndex"] =
                    crate::engine::indexed::words(&selected.output.machine, joints);
            }
        }
        // CLI plan JSON and the axis preview consume this second projection.
        for setup in self.plan["setups"].as_array_mut().into_iter().flatten() {
            let Some(selected) = setup["id"].as_str().and_then(|id| bindings.get(id)) else {
                continue;
            };
            for op in setup["operations"].as_array_mut().into_iter().flatten() {
                if let Some(&joints) = op["id"].as_str().and_then(|id| selected.indexes.get(id)) {
                    op["readouts"]["rotaryIndex"] =
                        crate::engine::indexed::words(&selected.output.machine, joints);
                }
            }
        }
        self.motion = bindings;
        Ok(())
    }

    /// Fixed index in XYZABC slots, including the selected physical turn
    /// when the program passed machine qualification. Until then only the
    /// geometric planning representative is available.
    pub fn rotary_index(&self, setup: &str, operation: &str) -> Option<Joints> {
        self.motion.index(setup, operation).or_else(|| {
            self.programs
                .iter()
                .find(|p| p.setup == setup)?
                .rotary_indexes
                .get(operation)
                .copied()
        })
    }
}

#[test]
fn motion_identity_tracks_the_supplied_analytic_source() {
    use chipwise_geom::{Aabb3, Point3, tolerance::ToleranceBudget};
    use chipwise_stockview::{AnalyticStock, StockBlank};

    let blank = |height| {
        StockBlank::Box(Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(1., 1., height),
        })
    };
    let tolerance = ToleranceBudget::finishing();
    let mut env = ProgramGeometry {
        part: crate::engine::environment::box_mesh(Point3::ZERO, Point3::ONE).unwrap(),
        machine: chipwise_kinematics::profiles::named("xyz").unwrap(),
        stock: AnalyticStock::new(blank(2.), tolerance.total()).unwrap(),
        blank: blank(2.),
        tolerance,
    };
    let key = |env: &ProgramGeometry| {
        let inputs = MotionInputs {
            env,
            machine: &env.machine,
            body_stock: None,
            mount: &Setup::default(),
            paths: &[],
            fixtures: &[],
            assemblies: &BTreeMap::new(),
            allowance: 0.,
            preview: false,
            indexes: &BTreeMap::new(),
            incoming: &BTreeMap::new(),
            roughing_clearances: &[],
        };
        let scene = inputs.blend_scene();
        assert_eq!(scene.blank, env.stock.blank());
        assert_eq!(scene.blank_tolerance, env.stock.tolerance());
        inputs.keys().unwrap().motion
    };
    let first = key(&env);
    // Keep authored blank and tolerance unchanged. A different live
    // provider cannot inherit the old lowering, even at a one-bit edit.
    env.stock = AnalyticStock::new(blank(2_f64.next_up()), tolerance.total()).unwrap();
    assert_ne!(first, key(&env));
    env.stock = AnalyticStock::new(blank(2.), tolerance.total().next_up()).unwrap();
    assert_ne!(first, key(&env));
    env.stock = AnalyticStock::new(blank(2.), tolerance.total()).unwrap();
    assert_eq!(first, key(&env));
}
