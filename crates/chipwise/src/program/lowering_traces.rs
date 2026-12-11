//! Lowering carries the previous operation's joints, spindle, active tool and
//! clock into the next. The ordered paths of the setup are one stage input.

use super::*;
use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_geom::TriMesh;
use chipwise_kinematics::lower::{LowerPrefix, OperationBoundary};
use chipwise_kinematics::{Joints, LoweringError, MachineModel, Setup};
use chipwise_stockview::StockSnapshot;
use chipwise_toolpath::Toolpath;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, Weak, atomic::Ordering};

type Stocks = BTreeMap<String, Arc<dyn StockSnapshot>>;
pub(super) type StockReads = BTreeMap<String, Weak<dyn StockSnapshot>>;

pub(super) struct MotionInputs<'a> {
    pub env: &'a ProgramGeometry,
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
        let paths = self
            .paths
            .iter()
            .map(input_key)
            .collect::<Option<Vec<_>>>()?;
        let full = input_key(&(scope, &paths))?;
        Some(MotionKeys { scope, paths, full })
    }

    pub(super) fn lower(
        &self,
        canceled: Option<&AtomicBool>,
        memo: Option<&ReplayMemo>,
        keys: Option<&MotionKeys>,
    ) -> Result<(chain::LowerOutput, Option<Arc<()>>), ChainError> {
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
        let cache = memo
            .zip(keys)
            .filter(|_| !self.preview)
            .map(|(memo, keys)| (&memo.lowerings, keys));
        let previous = cache.and_then(|(cache, keys)| {
            let mut entries = cache.entries.lock().expect("lowering traces");
            entries.best_verified(|_, reads, saved| {
                if saved.keys.scope != keys.scope || !self.still_reads(reads) {
                    return None;
                }
                let matched = saved
                    .keys
                    .paths
                    .iter()
                    .zip(&keys.paths)
                    .take_while(|(a, b)| a == b)
                    .count();
                let exact = saved.keys.full == keys.full;
                (exact || matched > 0).then(|| ((matched, exact), (Arc::clone(saved), matched)))
            })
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
            stock: &self.env.stock,
            tools: &tools,
            remember: memo.map(|memo| (&memo.clearances, &built_from)),
        };
        let control = LowerControl {
            cancel: canceled,
            progress: None,
        };
        let mut boundaries = Vec::new();
        let mut output = if cache.is_some() {
            let prefix = LowerPrefix {
                previous: previous
                    .as_ref()
                    .map(|(saved, count)| (&saved.lowered, &saved.boundaries[..*count])),
                record: &mut boundaries,
            };
            chain::lower_operations(input, &control, self.indexes, self.incoming, prefix)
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
        let identity = cache.map(|(cache, keys)| {
            let matched = previous.as_ref().map_or(0, |(_, n)| *n);
            cache.reused.fetch_add(matched, Ordering::Relaxed);
            cache
                .lowered
                .fetch_add(keys.paths.len() - matched, Ordering::Relaxed);
            if let Some((saved, _)) = previous
                && saved.keys.full == keys.full
            {
                return Arc::clone(&saved.identity);
            }
            let id = Arc::new(());
            let reads = self.stock_reads();
            let bytes = retained_bytes(&output.lowered, &boundaries, keys, &reads);
            if bytes <= LOWER_BYTES {
                let saved = SavedMotion {
                    keys: keys.clone(),
                    lowered: output.lowered.clone(),
                    boundaries,
                    identity: Arc::clone(&id),
                };
                cache.entries.lock().expect("lowering traces").insert(
                    keys.full,
                    reads,
                    Arc::new(saved),
                    bytes,
                );
            }
            id
        });
        Ok((output, identity))
    }

    pub(super) fn stock_reads(&self) -> StockReads {
        if self.indexes.is_empty() {
            BTreeMap::new()
        } else {
            self.incoming
                .iter()
                .map(|(op, stock)| (op.clone(), Arc::downgrade(stock)))
                .collect()
        }
    }

    pub(super) fn still_reads(&self, reads: &StockReads) -> bool {
        self.indexes.is_empty()
            || (self.incoming.len() == reads.len()
                && self.incoming.iter().all(|(op, current)| {
                    reads
                        .get(op)
                        .is_some_and(|known| known.ptr_eq(&Arc::downgrade(current)))
                }))
    }
}

const LOWER_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct MotionKeys {
    scope: [u8; 32],
    paths: Vec<[u8; 32]>,
    pub full: [u8; 32],
}

struct SavedMotion {
    keys: MotionKeys,
    lowered: chipwise_kinematics::Lowered,
    boundaries: Vec<OperationBoundary>,
    identity: Arc<()>,
}

// The trace stores only motion, with offsets into its arrays for each
// boundary. Machine/part/fixture meshes and stock snapshots stay with
// their owners. Vector clones retain the used elements.
fn retained_bytes(
    motion: &chipwise_kinematics::Lowered,
    boundaries: &[OperationBoundary],
    keys: &MotionKeys,
    reads: &StockReads,
) -> usize {
    use chipwise_kinematics::LoweredItem;
    use std::mem::{size_of, size_of_val};
    let mut bytes = size_of::<SavedMotion>()
        + size_of_val(boundaries)
        + size_of_val(keys.paths.as_slice())
        + size_of_val(motion.items.as_slice())
        + size_of_val(motion.splines.as_slice())
        + size_of_val(motion.findings.as_slice())
        + size_of_val(motion.tools.as_slice())
        + size_of_val(motion.ops.as_slice());
    bytes += motion.ops.iter().map(|op| op.0.len()).sum::<usize>()
        + motion
            .tools
            .iter()
            .map(|tool| tool.id.0.len())
            .sum::<usize>()
        + reads.keys().map(|id| id.len() + 96).sum::<usize>();
    for item in &motion.items {
        bytes += match item {
            LoweredItem::Move(_) => 0,
            LoweredItem::Cycle(cycle) => {
                size_of_val(cycle.expanded.as_slice()) + size_of_val(cycle.holes.as_slice())
            }
            LoweredItem::Reposition(reposition) => size_of_val(reposition.expanded.as_slice()),
            LoweredItem::Event(MachineEvent::ToolChange { tool, .. }) => tool.0.len(),
            LoweredItem::Event(MachineEvent::Comment(text)) => text.len(),
            LoweredItem::Event(_) => 0,
        };
    }
    bytes
        + motion
            .moves()
            .filter_map(|movement| movement.tag.as_ref())
            .map(|tag| size_of_val(tag.source.as_slice()))
            .sum::<usize>()
}

pub(crate) struct LoweringTraces {
    entries: Mutex<TraceStore<[u8; 32], StockReads, Arc<SavedMotion>>>,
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
            entries: Mutex::new(TraceStore::new(4, LOWER_BYTES)),
            reused: Default::default(),
            lowered: Default::default(),
        }
    }
}
