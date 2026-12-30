//! Bind nominal setup-frame stock to one immutable stage of one program.
//! Never use the sampled grid, or its cache key, as the history of a cut.

use super::{
    AtomicBool, Frame, Kinematics, LoweredSetup, MotionProgram, Ordering, Part, Planned, Playback,
    Replay, ReplayError, Setup, SetupProgram, Simulation, StockShape, SweptStock, Tool,
    previous_program,
};
use chipwise_cam::traces::{Trace, TraceStats, TraceStore, input_key};
use chipwise_dexel::stock::{
    proof::{Budget, Prefix, Reason, Stop},
    seed,
};
use chipwise_kinematics::Transform;
use chipwise_verify::continuous::{StockAudit, append_motion, verify_stock_motion};
use std::sync::{Arc, Mutex, Weak};

mod measurement;
#[cfg(test)]
mod timing;

type Key = [u8; 32];

/// Session-owned, completed decoded checks only. The key names every
/// immutable input including prior stages, so there are no dynamic reads.
/// Retain the typed result, never a prefix, grid, planner decision, report
/// or authorization. Rebuild findings in the current setup context.
pub(super) struct Audits(Mutex<TraceStore<Key, (), StockAudit>>);

impl Default for Audits {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(16, 512 << 10)))
    }
}

impl Audits {
    pub fn stats(&self) -> TraceStats {
        self.0.lock().expect("continuous checks").stats()
    }
}

/// An insertion is outstanding until the rest of this replay succeeds.
pub(super) struct PendingAudit<'a> {
    cache: &'a Audits,
    key: Key,
}

impl PendingAudit<'_> {
    pub fn publish(self, result: &StockAudit, canceled: &AtomicBool) -> Result<(), ReplayError> {
        let saved = result.clone();
        let bytes = size_of::<Trace<Key, (), StockAudit>>()
            + saved.issues.capacity() * size_of::<chipwise_verify::continuous::StockIssue>();
        let mut store = self.cache.0.lock().expect("continuous checks");
        if canceled.load(Ordering::Relaxed) {
            return Err(ReplayError::Canceled);
        }
        store.insert(self.key, (), saved, bytes);
        Ok(())
    }
}

/// Cursor on the lowered playback clock, in program order. Progress is
/// the parameter passed to JointMove::pose, never elapsed seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlannedCursor {
    /// All earlier moves. Excludes this move's starting pose.
    Before(usize),
    /// Also include this move through the given fraction, including zero.
    Through(usize, f64),
    /// The complete program, including the last pose.
    End,
}

/// Cursor on the posted, decoded clock. A physical line can expand into
/// several moves. A planned index has no implicit correspondence here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DecodedCursor {
    /// All earlier moves, excluding this move's starting pose.
    Before(usize),
    /// Include this move from its starting pose through progress in [0,1].
    Through(usize, f64),
    /// The complete decoded program.
    End,
}

impl PlannedCursor {
    /// Interpret the existing playback move-index clock. An integer includes
    /// the starting pose of that move, except the terminal count means End.
    pub fn from_playback_clock(clock: f64, count: usize) -> Result<Self, ReplayError> {
        if !clock.is_finite()
            || clock < 0.
            || clock > count as f64
            || (count as u64) > (1_u64 << 53)
        {
            return Err("Invalid planned stock clock".into());
        }
        if clock == count as f64 {
            Ok(Self::End)
        } else {
            Ok(Self::Through(clock as usize, clock.fract()))
        }
    }
}

#[derive(Clone, Copy)]
enum Cursor {
    Before(usize),
    Through(usize, f64),
    End,
}

impl Cursor {
    fn range(self, count: usize) -> Result<(usize, f64), ReplayError> {
        match self {
            Self::Before(i) if i < count => Ok((i, 1.)),
            Self::Through(i, u) if i < count && (0. ..=1.).contains(&u) => Ok((i + 1, u)),
            Self::End => Ok((count, 1.)),
            _ => Err("Invalid stock move index or progress".into()),
        }
    }
}

/// A single point in an immutable program. Pin this handle for all parts of
/// a measurement. The caller separately owns its publication generation.
/// Geometry is commanded motion in the zero-angle setup frame in mm.
pub struct StockAt<'a> {
    source: &'a MotionSource,
    key: Key,
    count: usize,
    last: f64,
}

impl StockAt<'_> {
    /// Identity of this exact source, ordered lineage, clock and cursor.
    /// Does not include the inspection domain, requested metric or budget.
    pub fn key(&self) -> Key {
        self.key
    }

    /// Whether the clock indexes a posted and decoded program.
    pub fn is_decoded(&self) -> bool {
        self.source.posted.is_some()
    }

    /// Setup of the measurement frame.
    pub fn setup(&self) -> &str {
        &self.source.setup
    }

    /// Number of moves in this stage's program, not the number before the cursor.
    pub fn move_count(&self) -> usize {
        self.source.motion.moves.len()
    }

    /// Reconstruct the prefix from the original solid and the issued commands.
    /// Unknown history never falls back to an inherited grid or a new blank.
    pub fn prefix(&self, budget: &mut Budget<'_>) -> Result<Prefix, Stop> {
        self.prefix_with_target(0.002, budget)
    }

    /// Set the subdivision target in mm. Each envelope retains the actual
    /// bound even when the target cannot be achieved. A request for source
    /// precision must also check the resulting prefix uncertainty.
    pub fn prefix_with_target(&self, target: f64, budget: &mut Budget<'_>) -> Result<Prefix, Stop> {
        if !target.is_finite() || target <= 0. {
            return Err(Stop::Invalid);
        }
        self.source.append(self.count, self.last, target, budget)
    }
}

impl Playback {
    pub(super) fn bound_source(&self) -> Result<&Arc<MotionSource>, ReplayError> {
        let source = self
            .source
            .as_ref()
            .ok_or("Playback stock source unavailable")?;
        source.validate(&self.motion, &self.tools, &self.ops, self.machine.as_ref())?;
        Ok(source)
    }

    /// Bind to the nominal lowered path, never to the posted program.
    pub fn stock_at(&self, cursor: PlannedCursor) -> Result<StockAt<'_>, ReplayError> {
        let source = self.bound_source()?;
        source.bind(match cursor {
            PlannedCursor::Before(i) => Cursor::Before(i),
            PlannedCursor::Through(i, u) => Cursor::Through(i, u),
            PlannedCursor::End => Cursor::End,
        })
    }
}

impl Replay {
    /// Bind to the decoded stream. A post failure's fallback is on the
    /// planned clock and cannot answer even a decoded End request.
    pub fn stock_at(&self, cursor: DecodedCursor) -> Result<StockAt<'_>, ReplayError> {
        let source = &self.stock_coverage.source;
        if source.posted.is_none() || self.program.as_deref() != source.program.as_deref() {
            return Err("This setup has no decoded stock clock".into());
        }
        source.validate(&self.motion, &self.tools, &self.ops, self.machine.as_ref())?;
        source.bind(match cursor {
            DecodedCursor::Before(i) => Cursor::Before(i),
            DecodedCursor::Through(i, u) => Cursor::Through(i, u),
            DecodedCursor::End => Cursor::End,
        })
    }

    /// Immutable result at build time. See [Replay::program] for whether
    /// the source was posted or planned fallback motion. A later change
    /// to a public field never re-verifies the edited stream.
    pub fn continuous_stock(&self) -> &StockAudit {
        &self.audit
    }
}

/// Replay handover must name exactly the same owner as the sampled stock.
/// The source contains motion and tool inputs only. It retains no grids,
/// scenes, authorization, or generated assembly history index.
pub(super) fn same_owner(stock: &SweptStock, expected: &Weak<Simulation>) -> bool {
    expected
        .upgrade()
        .is_some_and(|old| std::ptr::eq(stock, AsRef::<SweptStock>::as_ref(old.as_ref())))
}

enum Incoming {
    Blank(Prefix),
    Transfer(Arc<MotionSource>, Transform),
    Missing(Reason),
}

pub(super) struct MotionSource {
    setup: String,
    motion: Arc<MotionProgram>,
    machine: Box<dyn Kinematics>,
    tools: Vec<Tool>,
    ops: Vec<String>,
    frame: Frame,
    posted: Option<Key>,
    program: Option<String>,
    unavailable_id: uuid::Uuid,
    plan_key: Option<Key>,
    audit_key: Option<Key>,
    key: Option<Key>,
    incoming: Incoming,
    complete: bool,
    depth: usize,
}

/// Lives only inside a single Engine::verify call. The immutable borrows
/// prevent edits or address reuse between successive setups. Even on a
/// match, the supplied handover must prove its own independent identity.
pub(crate) struct Lineage<'a> {
    planned: &'a Planned,
    part: &'a Part,
    last: Option<(String, Key)>,
}

impl<'a> Lineage<'a> {
    pub fn new(planned: &'a Planned, part: &'a Part) -> Self {
        Self {
            planned,
            part,
            last: None,
        }
    }
}

pub(super) struct Stage<'a> {
    pub part: &'a Part,
    pub planned: &'a Planned,
    pub program: &'a SetupProgram,
    pub frame: Frame,
    pub lowered: &'a LoweredSetup,
    pub motion: &'a Arc<MotionProgram>,
    pub tools: &'a [Tool],
    pub published: Option<Key>,
    pub posted: Option<Key>,
    pub labels: Option<Key>,
    pub identity: Option<&'a str>,
    pub complete: bool,
    pub prior: Option<(&'a Arc<MotionSource>, Transform)>,
}

// Preserve all published fields, including the validation limits. The
// snapshot objects are not serialized. Incoming geometry is bound separately.
fn publication(program: &SetupProgram, paths: Option<Key>) -> Option<Key> {
    let SetupProgram {
        setup,
        work_offset,
        toolpaths,
        allowances,
        authorized_removal,
        omitted,
        rotary_indexes,
        incoming_stock: _,
        stock_before: _,
        entry_stock: _,
    } = program;
    // Independent replay and the untraced path use the same representation.
    let paths = paths.or_else(|| {
        let ordered = toolpaths
            .iter()
            .map(input_key)
            .collect::<Option<Vec<_>>>()?;
        input_key(&ordered)
    })?;
    input_key(&(
        setup,
        work_offset,
        paths,
        toolpaths.options(),
        allowances,
        authorized_removal,
        omitted,
        rotary_indexes,
    ))
}

impl Stage<'_> {
    pub fn source(
        self,
        canceled: &AtomicBool,
        lineage: Option<&mut Lineage<'_>>,
    ) -> Result<Arc<MotionSource>, ReplayError> {
        let cancel = || canceled.load(Ordering::Relaxed);
        if cancel() {
            return Err(ReplayError::Canceled);
        }
        let mut budget = Budget::new(16 << 20, 32 << 20, &cancel);
        let previous = previous_program(self.planned, &self.program.setup);
        // Match the whole upstream branch, not merely the final setup ID.
        // A same-revision sibling can have a different first setup followed
        // by identical intermediate toolpaths.
        let lineage = lineage
            .filter(|l| std::ptr::eq(l.planned, self.planned) && std::ptr::eq(l.part, self.part));
        let saved = lineage
            .as_ref()
            .and_then(|l| l.last.as_ref())
            .filter(|(setup, _)| previous.is_some_and(|p| p.setup == *setup));
        let mut plan_key = saved.map(|(_, key)| *key).or_else(|| {
            input_key(&(
                &self.planned.job,
                self.part.bbox,
                &self.planned.effective_post_options,
            ))
        });
        let mut prior_key = None;
        let programs = if saved.is_some() {
            std::slice::from_ref(self.program)
        } else {
            self.planned.programs.as_slice()
        };
        for program in programs {
            if cancel() {
                return Err(ReplayError::Canceled);
            }
            if program.toolpaths.is_empty() {
                continue;
            }
            let indexes = program
                .toolpaths
                .iter()
                .map(|op| self.planned.rotary_index(&program.setup, &op.op.0))
                .collect::<Vec<_>>();
            prior_key = plan_key;
            let published = self
                .published
                .filter(|_| std::ptr::eq(program, self.program));
            plan_key = prior_key
                .and_then(|key| input_key(&(key, publication(program, published)?, indexes)));
            if program.setup == self.program.setup {
                break;
            }
        }
        if let Some(cache) = lineage {
            cache.last = plan_key.map(|key| (self.program.setup.clone(), key));
        }
        let incoming = match (previous, self.prior) {
            (None, None) => match self.blank(&mut budget) {
                Ok(prefix) => Incoming::Blank(prefix),
                Err(Stop::Canceled) => return Err(ReplayError::Canceled),
                Err(Stop::Unknown(reason)) => Incoming::Missing(reason),
                Err(Stop::Invalid) => Incoming::Missing(Reason::Unsupported),
            },
            (Some(program), Some((prior, map)))
                if prior.complete
                    && prior.depth < 32
                    && prior.setup == program.setup
                    && prior.posted.is_some() == self.posted.is_some()
                    && prior.plan_key.is_some()
                    && prior.plan_key == prior_key
                    && self.frame.transform_into(prior.frame) == map =>
            {
                Incoming::Transfer(Arc::clone(prior), map)
            }
            _ => Incoming::Missing(Reason::History),
        };
        let (depth, incoming_key) = match &incoming {
            Incoming::Blank(prefix) => (0, prefix.fingerprint()),
            Incoming::Transfer(parent, map) => (
                parent.depth + 1,
                parent.key.and_then(|key| input_key(&(key, map))),
            ),
            Incoming::Missing(_) => (0, None),
        };
        let lowered = &self.lowered.lowering;
        let machine = lowered
            .machine
            .kinematics(&Setup::default())
            .map_err(|e| e.to_string())?;
        // Bind actual decoded moves after rebinding the tool table. The
        // audit proves contact or separation for the ordered geometries
        // at geometric parameters. It never contains elapsed times.
        let moves = self.motion.stock_keys(canceled);
        let ops: Vec<_> = lowered.lowered.ops.iter().map(|op| op.0.clone()).collect();
        let commands = moves.and_then(|(path, _)| {
            input_key(&(
                "commanded-stock/v3",
                path,
                self.frame.origin,
                self.frame.rows,
                lowered.machine.machine(),
                lowered.setup(),
                self.tools,
                &ops,
                &self.motion.tools,
                self.motion.timing,
                self.motion.moves.len(),
                self.complete,
            ))
        });
        // Delivery, inspection and predecessor validation always retain
        // the full program identity including its actual clock.
        let key = (|| {
            input_key(&(
                self.posted,
                plan_key?,
                incoming_key?,
                commands?,
                self.motion.total,
                moves?.1,
            ))
        })();
        let audit_key = (|| {
            key?;
            self.posted?;
            let entry = match &incoming {
                Incoming::Transfer(parent, map) => input_key(&(parent.audit_key?, map))?,
                _ => incoming_key?,
            };
            input_key(&(
                "stock-sweep/v1",
                entry,
                commands?,
                self.labels?,
                &self.program.setup,
                &self.program.work_offset,
                &self.program.authorized_removal,
                &self.program.allowances,
                &self.planned.effective_post_options,
            ))
        })();
        if cancel() {
            return Err(ReplayError::Canceled);
        }
        Ok(Arc::new(MotionSource {
            setup: self.program.setup.clone(),
            motion: Arc::clone(self.motion),
            machine,
            tools: self.tools.to_vec(),
            ops,
            frame: self.frame,
            posted: self.posted,
            plan_key,
            audit_key,
            key,
            program: self.identity.map(str::to_owned),
            unavailable_id: if key.is_none() {
                uuid::Uuid::new_v4()
            } else {
                uuid::Uuid::nil()
            },
            incoming,
            complete: self.complete,
            depth,
        }))
    }

    fn blank(&self, budget: &mut Budget<'_>) -> Result<Prefix, Stop> {
        use chipwise_cam::Stock;
        let stock = &self.planned.job.stock;
        let bbox = self.part.bbox;
        let prefix = match stock {
            // Use original triangles, before any sampling or display welding.
            Stock::Mesh { mesh, .. } => {
                seed::triangles_until(&mesh.positions, &mesh.triangles, budget)?
            }
            _ => {
                let shape = if let Some(bar) = stock.bar(bbox).map_err(|_| Stop::Invalid)? {
                    StockShape::Cylinder {
                        start: bar.start,
                        end: bar.end,
                        radius: bar.radius,
                    }
                } else {
                    let bounds = stock.bounds(bbox).map_err(|_| Stop::Invalid)?;
                    StockShape::Box {
                        min: bounds.min,
                        max: bounds.max,
                    }
                };
                seed::shape(shape)
            }
        }
        .ok_or(Stop::Unknown(Reason::Unsupported))?;
        let frame = Frame {
            origin: [0.; 3],
            rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        };
        let map = self.frame.transform_into(frame);
        if map == chipwise_kinematics::IDENTITY {
            return Ok(prefix);
        }
        budget.reserve(seed::MOUNT_BYTES)?;
        seed::remount(&prefix, map).ok_or(Stop::Unknown(Reason::Unsupported))
    }
}

impl MotionSource {
    pub fn transferred(&self) -> bool {
        matches!(self.incoming, Incoming::Transfer(..))
    }

    fn validate(
        &self,
        motion: &Arc<MotionProgram>,
        tools: &[Tool],
        ops: &[String],
        machine: &dyn Kinematics,
    ) -> Result<(), ReplayError> {
        let binding = |m: &dyn Kinematics, t: &[Tool]| {
            input_key(&(
                m.kind(),
                m.sweep_family(),
                m.follows_rigid_chain(),
                m.work_from_part(),
                m.rotary(),
                t,
            ))
        };
        if !Arc::ptr_eq(motion, &self.motion)
            || ops != self.ops
            || binding(machine, tools)
                .is_none_or(|key| Some(key) != binding(self.machine.as_ref(), &self.tools))
        {
            return Err("The public replay no longer matches its bound stock motion".into());
        }
        Ok(())
    }

    fn bind(&self, cursor: Cursor) -> Result<StockAt<'_>, ReplayError> {
        let (count, last) = cursor.range(self.motion.moves.len())?;
        let kind: u8 = match cursor {
            Cursor::Before(_) => 0,
            Cursor::Through(..) => 1,
            Cursor::End => 2,
        };
        let key = input_key(&(self.key, self.unavailable_id.as_bytes(), kind, count, last))
            .ok_or("Stock prefix cannot be identified")?;
        Ok(StockAt {
            source: self,
            key,
            count,
            last,
        })
    }

    fn incoming(&self, target: f64, budget: &mut Budget<'_>) -> Result<Prefix, Stop> {
        budget.charge(1)?;
        match &self.incoming {
            Incoming::Blank(seed) => Ok(seed.clone()),
            Incoming::Transfer(prior, map) => {
                let prefix = prior.append(prior.motion.moves.len(), 1., target, budget)?;
                budget.reserve(seed::MOUNT_BYTES)?;
                seed::remount(&prefix, *map).ok_or(Stop::Unknown(Reason::Unsupported))
            }
            Incoming::Missing(reason) => Err(Stop::Unknown(*reason)),
        }
    }

    fn append(
        &self,
        count: usize,
        last: f64,
        target: f64,
        budget: &mut Budget<'_>,
    ) -> Result<Prefix, Stop> {
        budget.charge(1)?;
        if !self.complete {
            return Err(Stop::Unknown(Reason::History));
        }
        let incoming = self.incoming(target, budget)?;
        if self.key.is_none() {
            return Err(Stop::Unknown(Reason::History));
        }
        append_motion(
            incoming,
            self.machine.as_ref(),
            &self.motion.moves[..count],
            &self.tools,
            last,
            target,
            budget,
        )
    }

    pub fn check<'a>(
        &self,
        cache: Option<&'a Audits>,
        canceled: &AtomicBool,
    ) -> Result<(StockAudit, Option<PendingAudit<'a>>), ReplayError> {
        let Some((cache, key)) = cache
            .zip(self.audit_key)
            .filter(|_| self.complete && self.posted.is_some())
        else {
            return Ok((self.fresh_check(canceled)?, None));
        };
        let complete = |audit: &StockAudit| {
            audit.stopped.is_none() && audit.checked == self.motion.moves.len()
        };
        {
            let mut store = cache.0.lock().expect("continuous checks");
            if canceled.load(Ordering::Relaxed) {
                return Err(ReplayError::Canceled);
            }
            if let Some(audit) = store.get(&key, |_, audit| complete(audit)) {
                return Ok((audit.clone(), None));
            }
        }
        let result = self.fresh_check(canceled)?;
        let pending = complete(&result).then_some(PendingAudit { cache, key });
        Ok((result, pending))
    }

    fn fresh_check(&self, canceled: &AtomicBool) -> Result<StockAudit, ReplayError> {
        let cancel = || canceled.load(Ordering::Relaxed);
        let mut budget = Budget::new(64 << 20, 64 << 20, &cancel);
        let moves = &self.motion.moves;
        let result = self.incoming(0.02, &mut budget).and_then(|prefix| {
            verify_stock_motion(prefix, self.machine.as_ref(), moves, &self.tools, canceled)
        });
        match result {
            _ if cancel() => Err(ReplayError::Canceled),
            Err(Stop::Canceled) => Err(ReplayError::Canceled),
            Err(Stop::Invalid) => Err("Invalid continuous stock motion".into()),
            Err(Stop::Unknown(reason)) => Ok(StockAudit::unavailable(moves.len(), reason)),
            Ok(mut audit) => {
                if !self.complete {
                    audit.stopped.get_or_insert(Reason::History);
                }
                Ok(audit)
            }
        }
    }
}
