//! The stock questions one operation's planner asked, with their answers.
//!
//! A planner reads incoming stock only through the [StockView] it is given.
//! Planning is deterministic, so a planner given the same answers to every
//! question it asked produces the same result. A later plan whose incoming
//! stock answers every recorded question the same way can therefore reuse
//! the result although cuts elsewhere changed the stock. A live view is
//! replayable when every question asked of it is recorded too: distance
//! sources and clearance scenes log theirs, and a trial commit is replayed
//! on the other stock with the questions asked of its successor. A swept
//! check is one question, asked again whole, when its motion can be kept.
//! Questions whose arguments cannot be kept make the record opaque, and the
//! operation keeps the whole-stock key.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use crate::{CancellationToken, traces::input_key};

use chipwise_contact::ContactBackend;
use chipwise_geom::{Aabb2, Aabb3, ChartGeometry, Point2, Point3, TriMesh, Unit3};
use chipwise_stockview::{
    CommitOptions, CommitRecord, ContactHeights, Engagement, EngagementBand, EngagementDensity,
    FrozenSourceLog, Grid2, HeightField, Occupancy, PlaneFrame, PlaneSection, Pose, Presence,
    ProbeResult, Profile, Region, RoundFootprint, SampledRest, SourceLog, StockBlank,
    StockDistance, StockError, StockHandoff, StockReadTiles, StockScenes, StockSnapshot, StockView,
    SweptAnswer, SweptQuery, ToolTable, Toolpath,
    motion::{FrozenMotionLog, MotionBudget, MotionLog, MotionSource},
};

mod inputs;
use inputs::TrialInputs;

type Answer<T> = Result<T, StockError>;
type Check = Box<dyn Fn(&dyn StockView) -> bool + Send + Sync>;
/// Replays a trial commit on another stock: no answer when the outcome
/// differs, else the successor to check, if the commit succeeded.
type Replay = Box<dyn Fn(&dyn StockView) -> Option<Option<Arc<dyn StockView>>> + Send + Sync>;

// A large record falls back to the complete snapshot key. The retained
// evidence and the operation result also share the read table's byte budget.
const MAX_EVIDENCE_BYTES: usize = 16 * 1024 * 1024;

// A matching operation key certifies material queries, even if a different
// sequence of cuts produced it. Trial commits, cutting history and the last
// commit record still require the candidate's answers.
enum Evidence {
    Material(Check),
    /// Material questions asked of a distance source, and where on the
    /// planner's snapshot they were read. A candidate snapshot with the same
    /// material there answers them all without being asked.
    Footprinted {
        tiles: Arc<StockReadTiles>,
        verify: Check,
    },
    Replay(Check),
    /// The candidate must re-answer all continuous decisions on its own
    /// chronology, even when every sampled ray agrees.
    Motion(Box<FrozenMotionLog>),
    /// A trial commit, and the record of its successor's questions among
    /// the log's records. A planner can commit thousands of trials each on
    /// the result of the last, so records are a flat list walked in a loop,
    /// never nested.
    Trial {
        replay: Replay,
        successor: usize,
    },
    /// Clearance verdicts, asked again by their regions alone. A matching
    /// material key certifies them unless they read the cutting history.
    Decided {
        decisions: Box<Decisions>,
        history: bool,
    },
}

/// Clearance verdicts whose callers read nothing else of the answer. A
/// planner can ask hundreds of thousands, nearly all boxes, so each is kept
/// as bits with no check of its own, and each question once.
#[derive(Default)]
struct Decisions {
    /// Box corners then tolerance, by verdict: not proved clear, then clear.
    boxes: [Vec<[u64; 7]>; 2],
    /// Other regions with their tolerance, by verdict.
    regions: [Vec<(Region, f64)>; 2],
    /// Verdicts kept at the last removal of repeats.
    distinct: usize,
}

/// A region and tolerance as bits, so that repeats sort together. `None`
/// for a kind listed nowhere here, which is kept each time it is asked.
fn region_bits(&(region, tolerance): &(Region, f64)) -> Option<(u8, [u64; 12])> {
    let (kind, values) = match region {
        Region::Cylinder { start, end, radius } => {
            let [a, b, c] = start.to_array();
            let [d, e, f] = end.to_array();
            (0, [a, b, c, d, e, f, radius, 0.0, 0.0, 0.0, 0.0])
        }
        Region::FlatCutterSweep {
            from,
            to,
            axis,
            radius,
            flute,
        } => {
            let [a, b, c] = from.to_array();
            let [d, e, f] = to.to_array();
            let [g, h, i] = axis.get().to_array();
            (1, [a, b, c, d, e, f, g, h, i, radius, flute])
        }
        _ => return None,
    };
    let mut bits = [tolerance.to_bits(); 12];
    for (bits, value) in bits.iter_mut().zip(values) {
        *bits = value.to_bits();
    }
    Some((kind, bits))
}

impl Decisions {
    const BOX: usize = size_of::<[u64; 7]>();
    const REGION: usize = size_of::<(Region, f64)>();

    /// Keep a verdict, returning the bytes it takes.
    fn push(&mut self, region: &Region, tolerance: f64, clear: bool) -> usize {
        let verdict = usize::from(clear);
        match *region {
            Region::Box(bounds) | Region::CutHistoryBox(bounds) => {
                let [a, b, c] = bounds.min.to_array();
                let [d, e, f] = bounds.max.to_array();
                self.boxes[verdict].push([a, b, c, d, e, f, tolerance].map(f64::to_bits));
                Self::BOX
            }
            region => {
                self.regions[verdict].push((region, tolerance));
                Self::REGION
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.boxes.iter().all(Vec::is_empty) && self.regions.iter().all(Vec::is_empty)
    }

    fn boxes(&self) -> usize {
        self.boxes.iter().map(Vec::len).sum()
    }

    fn regions(&self) -> usize {
        self.regions.iter().map(Vec::len).sum()
    }

    /// Drop repeated verdicts, returning the bytes freed. Unless `force`,
    /// only once half as many verdicts again have been asked since the last
    /// time, so a log near its budget is not sorted on every question.
    fn dedup(&mut self, force: bool) -> usize {
        let (boxes, regions) = (self.boxes(), self.regions());
        if !force && boxes + regions - self.distinct < self.distinct / 2 {
            return 0;
        }
        for boxes in &mut self.boxes {
            boxes.sort_unstable();
            boxes.dedup();
        }
        for regions in &mut self.regions {
            regions.sort_unstable_by_key(region_bits);
            regions
                .dedup_by(|a, b| region_bits(a).is_some_and(|bits| Some(bits) == region_bits(b)));
        }
        self.distinct = self.boxes() + self.regions();
        (boxes - self.boxes()) * Self::BOX + (regions - self.regions()) * Self::REGION
    }

    /// Retained heap bytes after [Self::seal].
    fn heap_bytes(&self) -> usize {
        size_of::<Self>() + self.boxes() * Self::BOX + self.regions() * Self::REGION
    }

    fn seal(&mut self) {
        self.dedup(true);
        self.boxes.iter_mut().for_each(Vec::shrink_to_fit);
        self.regions.iter_mut().for_each(Vec::shrink_to_fit);
    }

    /// Whether `stock` gives every verdict again. The boxes of the cutting
    /// history are [Region::CutHistoryBox]es.
    fn hold(&self, stock: &dyn StockView, history: bool, cancel: &CancellationToken) -> bool {
        let boxes = self
            .boxes
            .iter()
            .zip([false, true])
            .flat_map(|(asked, clear)| {
                asked.iter().map(move |bits| {
                    let [a, b, c, d, e, f, tolerance] = bits.map(f64::from_bits);
                    let bounds = Aabb3 {
                        min: Point3::new(a, b, c),
                        max: Point3::new(d, e, f),
                    };
                    let region = if history {
                        Region::CutHistoryBox(bounds)
                    } else {
                        Region::Box(bounds)
                    };
                    (region, tolerance, clear)
                })
            });
        let regions = self
            .regions
            .iter()
            .zip([false, true])
            .flat_map(|(asked, clear)| {
                asked
                    .iter()
                    .map(move |&(region, tolerance)| (region, tolerance, clear))
            });
        boxes.chain(regions).all(|(region, tolerance, clear)| {
            !cancel.is_cancelled() && stock.proves_clear(&region, tolerance) == clear
        })
    }
}

struct SizedCheck {
    verify: Evidence,
    bytes: usize,
}

impl SizedCheck {
    fn new(verify: Check, heap_bytes: usize) -> Self {
        let bytes = size_of_val(&*verify).saturating_add(heap_bytes);
        Self {
            verify: Evidence::Material(verify),
            bytes,
        }
    }

    fn replay(verify: Check, heap_bytes: usize) -> Self {
        let bytes = size_of_val(&*verify).saturating_add(heap_bytes);
        Self {
            verify: Evidence::Replay(verify),
            bytes,
        }
    }

    /// The questions and answers of a frozen distance source. `heap_bytes`
    /// includes its footprint.
    fn source(
        log: FrozenSourceLog,
        ask: impl Fn(&dyn StockView, &FrozenSourceLog) -> bool + Send + Sync + 'static,
    ) -> Self {
        let heap_bytes = log.retained_bytes();
        let tiles = log.tiles().cloned();
        let verify: Check = Box::new(move |stock| ask(stock, &log));
        let bytes = size_of_val(&*verify).saturating_add(heap_bytes);
        Self {
            verify: match tiles {
                Some(tiles) => Evidence::Footprinted { tiles, verify },
                None => Evidence::Material(verify),
            },
            bytes,
        }
    }
}

enum PendingCheck {
    Ready(SizedCheck),
    /// Distance sources keep accepting questions until
    /// the planner returns. Freeze their evidence before charging the entry.
    Deferred(Box<dyn FnOnce() -> Option<SizedCheck> + Send>),
    /// The successor keeps recording until the planner returns.
    Trial {
        replay: Replay,
        bytes: usize,
        successor: Arc<Reads>,
    },
}

/// Questions being recorded while one operation plans.
#[derive(Default)]
pub(crate) struct Reads {
    recording: Mutex<Option<Recording>>,
    full_record: bool,
    /// Kept whether or not the questions are, and shared with the reads of
    /// trial successors.
    seen: Arc<Seen>,
}

/// What a plan read beyond the material, which every stock with the same
/// content key answers the same.
#[derive(Default)]
struct Seen {
    motion: OnceLock<MotionBudget>,
    cutting: AtomicBool,
    history: AtomicBool,
}

/// Whether a plan read the cutting history, or the record of the commit
/// that made its incoming stock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Observed {
    pub(crate) cutting: bool,
    pub(crate) history: bool,
}

#[derive(Default)]
struct Recording {
    motion: Option<MotionLog>,
    checks: Vec<PendingCheck>,
    /// Verdicts of the material, then of the cutting history.
    decisions: [Decisions; 2],
    known_bytes: usize,
    tiles: Option<StockReadTiles>,
    /// The planner's snapshot with nothing read, for the footprints of its
    /// distance sources. Kept when [Self::tiles] is lost.
    unread: Option<StockReadTiles>,
}

// Dropping a chain of unsealed trial successors one inside the next would
// recurse once per trial. Take each successor's recording out instead.
impl Drop for Recording {
    fn drop(&mut self) {
        let mut checks = std::mem::take(&mut self.checks);
        while let Some(pending) = checks.pop() {
            if let PendingCheck::Trial { successor, .. } = pending
                && let Some(reads) = Arc::into_inner(successor)
                && let Some(mut recording) = reads
                    .recording
                    .into_inner()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
            {
                checks.append(&mut recording.checks);
            }
        }
    }
}

impl Reads {
    pub(crate) fn new() -> Self {
        Self::with_full_record(false)
    }

    /// Registered planners can inspect every field of a trial commit.
    pub(crate) fn exact() -> Self {
        Self::with_full_record(true)
    }

    fn with_full_record(full_record: bool) -> Self {
        Self {
            recording: Mutex::new(Some(Recording::default())),
            full_record,
            seen: Arc::default(),
        }
    }

    /// Reads of a trial successor, which count as this plan's.
    fn successor(&self) -> Self {
        Self {
            seen: self.seen.clone(),
            ..Self::with_full_record(self.full_record)
        }
    }

    pub(crate) fn observed(&self) -> Observed {
        Observed {
            cutting: self.seen.cutting.load(Ordering::Relaxed),
            history: self.seen.history.load(Ordering::Relaxed),
        }
    }

    /// The planner read stock in a way that cannot be replayed.
    pub(crate) fn opaque(&self) {
        *self.recording.lock().expect("stock read log") = None;
    }

    /// Some inputs escape the decorator entirely, e.g. a restored operation
    /// or a trial successor whose arguments could not be captured. A later
    /// read on such a view cannot set the corresponding observed flag.
    pub(crate) fn unrecorded(&self) {
        self.seen.history.store(true, Ordering::Relaxed);
        self.seen.cutting.store(true, Ordering::Relaxed);
        self.opaque();
    }

    fn recording(&self) -> bool {
        self.recording.lock().expect("stock read log").is_some()
    }

    fn push_replay(&self, check: Check, heap_bytes: usize) {
        let check = SizedCheck::replay(check, heap_bytes);
        let bytes = check.bytes;
        self.enqueue(PendingCheck::Ready(check), bytes, |_| false);
    }

    fn push_local(
        &self,
        check: Check,
        heap_bytes: usize,
        describe: impl FnOnce(&mut StockReadTiles) -> bool,
    ) {
        let check = SizedCheck::new(check, heap_bytes);
        let bytes = check.bytes;
        self.enqueue(PendingCheck::Ready(check), bytes, describe);
    }

    /// A distance source's questions. Its footprint, if it has one, joins
    /// [Recording::tiles] when the log is sealed.
    fn defer(
        &self,
        heap_bytes: usize,
        freeze: impl FnOnce() -> Option<SizedCheck> + Send + 'static,
    ) {
        let bytes = size_of_val(&freeze).saturating_add(heap_bytes);
        self.enqueue(PendingCheck::Deferred(Box::new(freeze)), bytes, |_| true);
    }

    /// A log for a distance source of the planner's snapshot, keeping
    /// where it is read when that snapshot has pages.
    fn source_log(&self) -> SourceLog {
        let log = SourceLog::bounded(MAX_EVIDENCE_BYTES);
        let unread = self
            .recording
            .lock()
            .expect("stock read log")
            .as_ref()
            .and_then(|recording| recording.unread.clone());
        match unread {
            Some(tiles) => log.with_tiles(tiles),
            None => log,
        }
    }

    /// A clearance verdict. Repeats are dropped when the log would
    /// overflow, and every one is when it is sealed.
    fn decide(&self, region: &Region, tolerance: f64, clear: bool, history: bool) {
        let mut slot = self.recording.lock().expect("stock read log");
        let Some(recording) = slot.as_mut() else {
            return;
        };
        let bytes = recording.decisions[usize::from(history)].push(region, tolerance, clear);
        recording.known_bytes = recording.known_bytes.saturating_add(bytes);
        if recording.known_bytes > MAX_EVIDENCE_BYTES {
            for decisions in &mut recording.decisions {
                recording.known_bytes -= decisions.dedup(false);
            }
            if recording.known_bytes > MAX_EVIDENCE_BYTES {
                *slot = None;
                return;
            }
        }
        // Only a box of material has a footprint.
        if let Some(tiles) = recording.tiles.as_mut()
            && !tiles.probe(region)
        {
            recording.tiles = None;
        }
    }

    fn enqueue(
        &self,
        check: PendingCheck,
        bytes: usize,
        describe: impl FnOnce(&mut StockReadTiles) -> bool,
    ) {
        let mut slot = self.recording.lock().expect("stock read log");
        if let Some(recording) = slot.as_mut() {
            recording.known_bytes = recording
                .known_bytes
                .saturating_add(size_of::<PendingCheck>())
                .saturating_add(bytes);
            if recording.known_bytes > MAX_EVIDENCE_BYTES {
                *slot = None;
                return;
            }
            if recording
                .tiles
                .as_mut()
                .is_some_and(|tiles| !describe(tiles))
            {
                recording.tiles = None;
            }
            recording.checks.push(check);
        }
    }

    pub(crate) fn finish(self) -> Option<ReadLog> {
        self.seal()
    }

    /// Detach the log, and its trial successors' logs, even if a caller
    /// kept a trial successor. Further queries cannot mutate the checks held
    /// by the cache.
    fn seal(&self) -> Option<ReadLog> {
        let mut root = self.recording.lock().expect("stock read log").take()?;
        let mut tiles = root.tiles.take();
        let mut bytes = size_of::<ReadLog>() + 2 * size_of::<usize>();
        let mut records: Vec<Box<[Evidence]>> = vec![Box::default()];
        let mut unsealed = vec![(0, root)];
        while let Some((index, mut recording)) = unsealed.pop() {
            let pending = std::mem::take(&mut recording.checks);
            bytes = bytes
                .saturating_add(size_of::<Box<[Evidence]>>())
                .saturating_add(pending.len() * size_of::<Evidence>());
            if bytes > MAX_EVIDENCE_BYTES {
                return None;
            }
            let mut checks = Vec::with_capacity(pending.len());
            for pending in pending {
                let check = match pending {
                    PendingCheck::Ready(check) => check,
                    PendingCheck::Deferred(freeze) => {
                        let check = freeze()?;
                        // Only the planner's own snapshot has pages.
                        if index == 0 {
                            let read = match &check.verify {
                                Evidence::Footprinted { tiles, .. } => Some(tiles),
                                _ => None,
                            };
                            let joined = read
                                .zip(tiles.as_mut())
                                .is_some_and(|(read, tiles)| tiles.include(read));
                            if !joined {
                                tiles = None;
                            }
                        }
                        check
                    }
                    PendingCheck::Trial {
                        replay,
                        bytes,
                        successor,
                    } => {
                        let recording =
                            successor.recording.lock().expect("stock read log").take()?;
                        unsealed.push((records.len(), recording));
                        records.push(Box::default());
                        SizedCheck {
                            bytes,
                            verify: Evidence::Trial {
                                replay,
                                successor: records.len() - 1,
                            },
                        }
                    }
                };
                bytes = bytes.saturating_add(check.bytes);
                if bytes > MAX_EVIDENCE_BYTES {
                    return None;
                }
                checks.push(check.verify);
            }
            for (history, decisions) in [false, true].into_iter().zip(&mut recording.decisions) {
                if decisions.is_empty() {
                    continue;
                }
                decisions.seal();
                bytes = bytes
                    .saturating_add(size_of::<Evidence>())
                    .saturating_add(decisions.heap_bytes());
                if bytes > MAX_EVIDENCE_BYTES {
                    return None;
                }
                checks.push(Evidence::Decided {
                    decisions: Box::new(std::mem::take(decisions)),
                    history,
                });
            }
            if let Some(motion) = recording.motion.take() {
                let log = motion.freeze()?;
                bytes = bytes
                    .saturating_add(size_of::<Evidence>())
                    .saturating_add(log.retained_bytes());
                if bytes > MAX_EVIDENCE_BYTES {
                    return None;
                }
                checks.push(Evidence::Motion(Box::new(log)));
            }
            records[index] = checks.into();
        }
        if let Some(tiles) = &tiles {
            bytes = bytes.saturating_add(2 * size_of::<usize>() + tiles.retained_bytes());
            if bytes > MAX_EVIDENCE_BYTES {
                return None;
            }
        }
        Some(ReadLog {
            records: records.into(),
            tiles: tiles.map(Arc::new),
            bytes,
            material_key: None,
            plan_ms: None,
        })
    }
}

/// Every stock question an operation's planner asked, with its answer.
#[derive(Clone)]
pub(crate) struct ReadLog {
    /// The questions asked of the planner's stock first, then those asked
    /// of each trial successor.
    records: Arc<[Box<[Evidence]>]>,
    material_key: Option<[u8; 32]>,
    tiles: Option<Arc<StockReadTiles>>,
    bytes: usize,
    /// How long the plan took that this log records, when it was planned.
    plan_ms: Option<f64>,
}

impl ReadLog {
    /// This log, recording that its plan took `plan_ms`.
    pub(crate) fn planned_in(self, plan_ms: f64, material_key: [u8; 32]) -> Self {
        Self {
            material_key: Some(material_key),
            plan_ms: Some(plan_ms),
            ..self
        }
    }

    /// Whether checking this log took `check_ms`, longer than planning
    /// again would have.
    pub(crate) fn costs_more_than_its_plan(&self, check_ms: f64) -> bool {
        self.plan_ms.is_some_and(|plan_ms| check_ms > plan_ms)
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        self.bytes
    }

    /// Whether this stock answers every recorded question as before.
    #[cfg(test)]
    pub(crate) fn holds(&self, stock: &dyn StockView) -> bool {
        self.answers(stock, None, false, &CancellationToken::default())
    }

    /// A matching material key certifies the material questions asked of
    /// the planner's stock, not those asked of trial successors. So do the
    /// pages a distance source read, when `snapshot` holds the same there.
    fn answers(
        &self,
        stock: &dyn StockView,
        snapshot: Option<&dyn StockSnapshot>,
        same_material: bool,
        cancel: &CancellationToken,
    ) -> bool {
        let mut successors: Vec<(usize, Arc<dyn StockView>)> = Vec::new();
        let holds = |record: usize,
                     stock: &dyn StockView,
                     snapshot: Option<&dyn StockSnapshot>,
                     same_material: bool,
                     successors: &mut Vec<(usize, Arc<dyn StockView>)>| {
            self.records[record].iter().all(|check| {
                !cancel.is_cancelled()
                    && match check {
                        Evidence::Material(check) => same_material || check(stock),
                        Evidence::Footprinted { tiles, verify } => {
                            same_material
                                || snapshot.is_some_and(|snapshot| tiles.holds(snapshot))
                                || verify(stock)
                        }
                        Evidence::Replay(check) => check(stock),
                        Evidence::Motion(log) => log.holds(stock, &|| cancel.is_cancelled()),
                        Evidence::Decided { decisions, history } => {
                            (same_material && !history) || decisions.hold(stock, *history, cancel)
                        }
                        Evidence::Trial { replay, successor } => {
                            replay(stock).is_some_and(|next| {
                                successors.extend(next.map(|next| (*successor, next)));
                                true
                            })
                        }
                    }
            })
        };
        if !holds(0, stock, snapshot, same_material, &mut successors) {
            return false;
        }
        while let Some((record, stock)) = successors.pop() {
            if cancel.is_cancelled() || !holds(record, stock.as_ref(), None, false, &mut successors)
            {
                return false;
            }
        }
        true
    }

    /// Every read must have a complete footprint before the material of the
    /// tiles read alone can certify the operation. A missing proof replays
    /// the original log.
    #[cfg(test)]
    pub(crate) fn holds_snapshot(&self, stock: &dyn StockSnapshot) -> bool {
        self.held_by(stock, None).is_some()
    }

    #[cfg(test)]
    fn held_by(&self, stock: &dyn StockSnapshot, material_key: Option<[u8; 32]>) -> Option<HeldBy> {
        self.held_by_until(stock, material_key, &CancellationToken::default())
    }

    /// Which check certified the stock, for the timing log. The caller
    /// distinguishes interruption from a failed check using the same token.
    pub(crate) fn held_by_until(
        &self,
        stock: &dyn StockSnapshot,
        material_key: Option<[u8; 32]>,
        cancel: &CancellationToken,
    ) -> Option<HeldBy> {
        if cancel.is_cancelled() {
            return None;
        }
        if material_key.is_some() && material_key == self.material_key {
            return self
                .answers(stock, None, true, cancel)
                .then_some(HeldBy::Material);
        }
        if self.tiles.as_ref().is_some_and(|tiles| tiles.holds(stock)) {
            Some(HeldBy::Tiles)
        } else if self.answers(stock, Some(stock), false, cancel) {
            Some(HeldBy::Answers)
        } else {
            None
        }
    }

    /// Whether every read had a footprint, so tiles can certify the log.
    pub(crate) fn has_tiles(&self) -> bool {
        self.tiles.is_some()
    }
}

/// The level of [ReadLog::held_by].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldBy {
    /// Same material, with any history-dependent questions replayed.
    Material,
    /// Every tile read holds the same material.
    Tiles,
    /// Every recorded question has the same answer.
    Answers,
}

/// A commit record as its readers see it. Planners read its collisions,
/// with their times, and whether it removed any material, never how much.
/// A record without collisions is the same answer at any position on the
/// replay clock, so a cut that only lengthens earlier machining does not
/// change it. A cut elsewhere that leaves less for the commit to remove
/// does not change it either.
fn commit_answer(record: &CommitRecord, full: bool) -> Option<[u8; 32]> {
    if full {
        return input_key(record);
    }
    let CommitRecord {
        op,
        move_count,
        removed_mm3,
        time_s,
        collisions,
        chord_bound_mm,
        profile_bound_mm,
    } = record;
    input_key(&(
        op,
        move_count,
        *removed_mm3 > 0.0,
        (!collisions.is_empty()).then_some(time_s),
        collisions,
        chord_bound_mm,
        profile_bound_mm,
    ))
}

/// A stock view that records each question and its answer.
pub(crate) struct Recorder<'a> {
    inner: View<'a>,
    reads: Log<'a>,
    recorded_sampling_error: OnceLock<f64>,
}

enum View<'a> {
    Borrowed(&'a dyn StockView),
    /// The successor of a recorded commit.
    Owned(Arc<dyn StockView>),
}

enum Log<'a> {
    Borrowed(&'a Reads),
    /// Questions asked of a successor, replayed on the successor of the
    /// same commit to another stock.
    Owned(Arc<Reads>),
}

impl<'a> Recorder<'a> {
    pub(crate) fn new(inner: &'a dyn StockSnapshot, reads: &'a Reads) -> Self {
        if let Some(recording) = reads.recording.lock().expect("stock read log").as_mut() {
            recording.unread = StockReadTiles::for_snapshot(inner);
            let unasked = recording.motion.is_none()
                && recording.checks.is_empty()
                && recording.decisions.iter().all(Decisions::is_empty);
            recording.tiles = unasked.then(|| recording.unread.clone()).flatten();
        }
        Self {
            inner: View::Borrowed(inner),
            reads: Log::Borrowed(reads),
            recorded_sampling_error: OnceLock::new(),
        }
    }
}

impl Recorder<'_> {
    fn inner(&self) -> &dyn StockView {
        match &self.inner {
            View::Borrowed(inner) => *inner,
            View::Owned(inner) => inner.as_ref(),
        }
    }

    fn reads(&self) -> &Reads {
        match &self.reads {
            Log::Borrowed(reads) => reads,
            Log::Owned(reads) => reads,
        }
    }

    /// A commit whose successor records the questions asked of it. The
    /// record holds for a stock on which the same commit gives the same
    /// outcome and a successor that answers those questions as before.
    fn record_commit(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        prepared: bool,
    ) -> Answer<Arc<dyn StockView>> {
        // A trial can itself fail a continuous shoulder check before
        // anyone reads the successor. Its outcome needs the same prefix
        // or a fresh commit, even if the sampled material still matches.
        self.reads().seen.history.store(true, Ordering::Relaxed);
        let result = if prepared {
            self.inner().commit_prepared(path, tools, options)
        } else {
            self.inner().commit(path, tools, options)
        };
        if !self.reads().recording() {
            self.reads().unrecorded();
            return result;
        }
        let Some(inputs) = TrialInputs::new(path, tools) else {
            self.reads().unrecorded();
            return result;
        };
        let after = Arc::new(self.reads().successor());
        let expected_error = result.as_ref().err().map(input_key);
        let heap = inputs.retained_bytes();
        let replay: Replay = Box::new(move |stock| {
            match (expected_error, inputs.commit(stock, options, prepared)) {
                (None, Ok(next)) => Some(Some(next)),
                (Some(Some(key)), Err(error)) => (input_key(&error) == Some(key)).then_some(None),
                _ => None,
            }
        });
        // The successor's own questions are charged when it is sealed.
        let bytes = size_of_val(&*replay).saturating_add(heap);
        self.reads().enqueue(
            PendingCheck::Trial {
                replay,
                bytes,
                successor: after.clone(),
            },
            bytes,
            |_| false,
        );
        result.map(|next| {
            Arc::new(Recorder {
                inner: View::Owned(next),
                reads: Log::Owned(after),
                recorded_sampling_error: OnceLock::new(),
            }) as Arc<dyn StockView>
        })
    }

    fn ask<T: InlineAnswer + serde::Serialize + PartialEq + Send + Sync + 'static>(
        &self,
        question: impl Fn(&dyn StockView) -> T + Send + Sync + 'static,
    ) -> T
    where
        T: Clone,
    {
        self.ask_local(question, |_| false)
    }

    fn ask_local<T: InlineAnswer + serde::Serialize + Clone + PartialEq + Send + Sync + 'static>(
        &self,
        question: impl Fn(&dyn StockView) -> T + Send + Sync + 'static,
        describe: impl FnOnce(&mut StockReadTiles) -> bool,
    ) -> T {
        let answer = question(self.inner());
        if !answer.is_inline() {
            self.reads().opaque();
            return answer;
        }
        let expected = answer.clone();
        // Native equality also checks the fields a wire representation skips.
        // Compare exact serialized bits on replay, including the sign of zero.
        // A plan that is never verified pays no hashing cost for these reads.
        let bits = OnceLock::new();
        self.reads().push_local(
            Box::new(move |stock| {
                let actual = question(stock);
                actual == expected
                    && bits
                        .get_or_init(|| input_key(&expected))
                        .is_some_and(|key| input_key(&actual) == Some(key))
            }),
            0,
            describe,
        );
        answer
    }

    /// Bulk answers keep their exact fingerprint. The verifier owns only
    /// the arguments (whose heap storage is charged) and the digest.
    fn ask_keyed<T>(
        &self,
        question: impl Fn(&dyn StockView) -> T + Send + Sync + 'static,
        key: impl Fn(&T) -> Option<[u8; 32]> + Send + Sync + 'static,
        heap_bytes: usize,
        describe: impl FnOnce(&mut StockReadTiles) -> bool,
    ) -> T {
        let answer = question(self.inner());
        if !self.reads().recording() {
            return answer;
        }
        if let Some(expected) = key(&answer) {
            self.reads().push_local(
                Box::new(move |stock| key(&question(stock)) == Some(expected)),
                heap_bytes,
                describe,
            );
        } else {
            self.reads().opaque();
        }
        answer
    }

    fn opaque(&self) -> &dyn StockView {
        self.reads().opaque();
        self.inner()
    }
}

// Successful scalar questions contain no indirect storage. Unknown error
// payloads make the trace opaque instead of cloning an unbounded error.
trait InlineAnswer {
    fn is_inline(&self) -> bool;
}
macro_rules! inline_answers {
    ($($ty:ty),*) => { $(impl InlineAnswer for $ty { fn is_inline(&self) -> bool { true } })* };
}
inline_answers!(
    bool,
    f64,
    Option<f64>,
    Option<Aabb3>,
    Option<StockBlank>,
    Presence
);
impl<T: Copy> InlineAnswer for Answer<T> {
    fn is_inline(&self) -> bool {
        self.is_ok()
    }
}

impl StockView for Recorder<'_> {
    fn motion_source(&self) -> MotionSource {
        // A direct key hit always requires the full history. A miss can
        // replay just the decisions, including rejected forks, for callers
        // that opt in. Unrestricted reads go through continuous_stock.
        let reads = self.reads();
        reads.seen.history.store(true, Ordering::Relaxed);
        let log = reads
            .recording
            .lock()
            .expect("stock read log")
            .as_mut()
            .map(|recording| {
                recording.tiles = None;
                recording
                    .motion
                    .get_or_insert_with(|| {
                        reads
                            .seen
                            .motion
                            .get_or_init(|| MotionBudget::new(MAX_EVIDENCE_BYTES))
                            .begin()
                    })
                    .clone()
            });
        match log {
            Some(log) => log.source(self.inner()),
            None => MotionSource::from_stock(self.inner()),
        }
    }

    fn continuous_stock(&self) -> Option<chipwise_stockview::proof::Prefix> {
        // Neither equal material nor matching local ray tiles imply equal
        // removed volumes. The history key binds the original blank, every
        // preceding path, assembly and builder. A trial inherits this read.
        self.reads().seen.history.store(true, Ordering::Relaxed);
        let prefix = self.inner().continuous_stock();
        match prefix.as_ref().and_then(|prefix| prefix.fingerprint()) {
            Some(key) => self.reads().push_replay(
                Box::new(move |stock| {
                    stock.continuous_stock().and_then(|p| p.fingerprint()) == Some(key)
                }),
                0,
            ),
            None => self.reads().opaque(),
        }
        prefix
    }

    fn occupied(&self, point: Point3) -> Answer<Occupancy> {
        self.ask_local(
            move |stock| stock.occupied(point),
            |tiles| tiles.occupied(&[point]),
        )
    }

    fn occupied_batch(&self, points: &[Point3]) -> Vec<Answer<Occupancy>> {
        let bytes = size_of_val(points);
        if bytes > MAX_EVIDENCE_BYTES || !self.reads().recording() {
            return self.opaque().occupied_batch(points);
        }
        let owned: Box<[_]> = points.into();
        self.ask_keyed(
            move |stock| stock.occupied_batch(&owned),
            input_key,
            bytes,
            |tiles| tiles.occupied(points),
        )
    }

    fn heightfield(&self, frame: &PlaneFrame, grid: Grid2) -> Answer<Arc<HeightField>> {
        let frame = *frame;
        self.ask_keyed(
            move |stock| stock.heightfield(&frame, grid),
            |answer| {
                input_key(&(
                    answer,
                    answer
                        .as_ref()
                        .ok()
                        .map(|field| field.grid.sampling_bits().collect::<Vec<_>>()),
                ))
            },
            0,
            |tiles| tiles.heightfield(&frame, grid),
        )
    }

    fn contact_heights(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        footprint: RoundFootprint,
    ) -> Answer<ContactHeights> {
        let frame = *frame;
        self.ask_local(
            move |stock| stock.contact_heights(&frame, grid, footprint),
            |tiles| tiles.heightfield(&frame, grid),
        )
    }

    fn top_height(&self, frame: &PlaneFrame, grid: Grid2) -> Answer<Option<f64>> {
        let frame = *frame;
        self.ask_local(
            move |stock| stock.top_height(&frame, grid),
            |tiles| tiles.heightfield(&frame, grid),
        )
    }

    fn top_within(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        center: Point2,
        reach: f64,
    ) -> Answer<Option<f64>> {
        let frame = *frame;
        self.ask_local(
            move |stock| stock.top_within(&frame, grid, center, reach),
            |tiles| tiles.heightfield(&frame, grid),
        )
    }

    fn top_below(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        center: Point2,
        reach: f64,
        origin: f64,
        limit: f64,
    ) -> Answer<bool> {
        let frame = *frame;
        self.ask_local(
            move |stock| stock.top_below(&frame, grid, center, reach, origin, limit),
            |tiles| tiles.heightfield(&frame, grid),
        )
    }

    fn top_along(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        from: Point2,
        to: Point2,
        steps: usize,
        reach: f64,
    ) -> Answer<Option<f64>> {
        let frame = *frame;
        self.ask_local(
            move |stock| stock.top_along(&frame, grid, from, to, steps, reach),
            |tiles| tiles.heightfield(&frame, grid),
        )
    }

    fn section(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Answer<Arc<PlaneSection>> {
        let frame = *frame;
        self.ask_keyed(
            move |stock| stock.section(&frame, clip, pitch),
            input_key,
            0,
            |tiles| clip.is_some_and(|domain| tiles.plane(&frame, domain, false)),
        )
    }

    fn section_above(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Answer<Arc<PlaneSection>> {
        let frame = *frame;
        self.ask_keyed(
            move |stock| stock.section_above(&frame, clip, pitch),
            input_key,
            0,
            |tiles| clip.is_some_and(|domain| tiles.plane(&frame, domain, true)),
        )
    }

    fn section_near(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
        band: f64,
    ) -> Answer<Arc<PlaneSection>> {
        let frame = *frame;
        let ask = move |stock: &dyn StockView| stock.section_near(&frame, clip, pitch, band);
        let answer = ask(self.inner());
        // Equal material does not imply equal cutting history, which
        // proves the floors this read leaves out.
        self.reads().seen.cutting.store(true, Ordering::Relaxed);
        if !self.reads().recording() {
            return answer;
        }
        match input_key(&answer) {
            Some(expected) => self.reads().push_replay(
                Box::new(move |stock| input_key(&ask(stock)) == Some(expected)),
                0,
            ),
            None => self.reads().opaque(),
        }
        answer
    }

    fn sampling_error(&self) -> f64 {
        if let Some(error) = self.recorded_sampling_error.get() {
            return *error;
        }
        // Publish only after recording the dependency. Concurrent first
        // reads can both log this scalar without waiting on another reader.
        let error = self.ask_local(|stock| stock.sampling_error(), |_| true);
        let _ = self.recorded_sampling_error.set(error);
        error
    }

    fn sampling_pitch(&self) -> Option<f64> {
        self.ask_local(|stock| stock.sampling_pitch(), |_| true)
    }

    fn material_intervals_on(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        fixed: f64,
        limits: [f64; 2],
        pitch: f64,
    ) -> Answer<Vec<[f64; 2]>> {
        self.opaque()
            .material_intervals_on(chart, depth, fixed, limits, pitch)
    }

    fn rest_regions_in(
        &self,
        part: &TriMesh,
        tolerance: f64,
        bounds: Aabb3,
    ) -> Answer<SampledRest> {
        self.opaque().rest_regions_in(part, tolerance, bounds)
    }

    fn engagement_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Answer<Engagement>> {
        let bytes = cutter.retained_bytes().saturating_add(size_of_val(queries));
        if bytes > MAX_EVIDENCE_BYTES || !self.reads().recording() {
            return self.opaque().engagement_batch(cutter, queries, density);
        }
        let (cutter, queries) = (cutter.clone(), Box::<[_]>::from(queries));
        self.ask_keyed(
            move |stock| stock.engagement_batch(&cutter, &queries, density),
            input_key,
            bytes,
            |_| false,
        )
    }

    fn engaged_flanks_above(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
        height: f64,
    ) -> Vec<Answer<Vec<EngagementBand>>> {
        let bytes = cutter.retained_bytes().saturating_add(size_of_val(queries));
        if bytes > MAX_EVIDENCE_BYTES || !self.reads().recording() {
            return self
                .opaque()
                .engaged_flanks_above(cutter, queries, density, height);
        }
        let (cutter, queries) = (cutter.clone(), Box::<[_]>::from(queries));
        self.ask_keyed(
            move |stock| stock.engaged_flanks_above(&cutter, &queries, density, height),
            input_key,
            bytes,
            |_| false,
        )
    }

    fn material_bounds(&self) -> Option<Aabb3> {
        self.ask(|stock| stock.material_bounds())
    }

    fn material_extent(&self, direction: Unit3) -> Answer<Option<[f64; 2]>> {
        self.ask(move |stock| stock.material_extent(direction))
    }

    fn distance_source(&self) -> Answer<StockDistance<'_>> {
        // A registered planner can replace the recording decorator.
        if self.reads().full_record || !self.reads().recording() {
            return self.opaque().distance_source();
        }
        let log = self.reads().source_log();
        let source = self.inner().logged_distance_source(log.clone());
        if source.is_err() {
            self.reads().opaque();
        } else {
            self.reads().defer(0, move || {
                Some(SizedCheck::source(log.freeze()?, |stock, log| {
                    stock
                        .logged_distance_source(SourceLog::default())
                        .is_ok_and(|source| log.holds(&source))
                }))
            });
        }
        source
    }

    fn clearance_scenes(&self, backend: ContactBackend) -> Answer<Arc<StockScenes<'_>>> {
        if self.reads().full_record || !self.reads().recording() {
            return self.opaque().clearance_scenes(backend);
        }
        let log = self.reads().source_log();
        let scenes = self.inner().logged_clearance_scenes(backend, log.clone());
        if scenes.is_err() {
            self.reads().opaque();
        } else {
            self.reads().defer(0, move || {
                Some(SizedCheck::source(log.freeze()?, move |stock, log| {
                    stock
                        .logged_clearance_scenes(backend, SourceLog::default())
                        .is_ok_and(|scenes| log.holds(&scenes.source))
                }))
            });
        }
        scenes
    }

    // Installing a caller-owned log replaces the decorator we use for
    // verification. The outer trace can only reuse by its complete key.
    fn logged_distance_source(&self, log: SourceLog) -> Answer<StockDistance<'_>> {
        self.opaque().logged_distance_source(log)
    }

    fn logged_clearance_scenes(
        &self,
        backend: ContactBackend,
        log: SourceLog,
    ) -> Answer<Arc<StockScenes<'_>>> {
        self.opaque().logged_clearance_scenes(backend, log)
    }

    fn probe(&self, region: &Region, tolerance: f64) -> ProbeResult {
        let region = *region;
        let answer = self.inner().probe(&region, tolerance);
        // A contour can ask tens of thousands of these questions. Keep a
        // box as six coordinates, and a unit verdict without a witness or
        // lazy digest. Clear and Unknown must still be distinguished.
        fn verifier(
            region: impl Fn() -> Region + Send + Sync + 'static,
            tolerance: f64,
            answer: ProbeResult,
        ) -> Check {
            let ask = move |stock: &dyn StockView| stock.probe(&region(), tolerance);
            let columns_tested = answer.columns_tested;
            match answer.presence {
                Presence::Clear => Box::new(move |stock| {
                    let actual = ask(stock);
                    actual.is_clear() && actual.columns_tested == columns_tested
                }),
                Presence::Unknown => Box::new(move |stock| {
                    let actual = ask(stock);
                    actual.presence == Presence::Unknown && actual.columns_tested == columns_tested
                }),
                Presence::Material { .. } => Box::new(move |stock| {
                    let actual = ask(stock);
                    actual == answer
                        && input_key(&answer).is_some_and(|key| input_key(&actual) == Some(key))
                }),
            }
        }
        let check = match region {
            Region::Box(bounds) => verifier(move || Region::Box(bounds), tolerance, answer),
            _ => verifier(move || region, tolerance, answer),
        };
        match region {
            // Equal material does not imply equal cutting history.
            Region::CutHistoryBox(_) => {
                self.reads().seen.cutting.store(true, Ordering::Relaxed);
                self.reads().push_replay(check, 0);
            }
            // Prepared travel also observes the number of columns examined.
            Region::FlatCutterSweep { .. } => self.reads().push_replay(check, 0),
            _ => self
                .reads()
                .push_local(check, 0, |tiles| tiles.probe(&region)),
        }
        answer
    }

    /// Only the verdict is kept, so a witness or column count that moved
    /// with the material does not change the answer. A sweep's verdict
    /// depends on the material alone; the cutting history decides a
    /// [Region::CutHistoryBox], as for [Self::probe].
    fn proves_clear(&self, region: &Region, tolerance: f64) -> bool {
        let clear = self.inner().proves_clear(region, tolerance);
        let history = matches!(region, Region::CutHistoryBox(_));
        if history {
            self.reads().seen.cutting.store(true, Ordering::Relaxed);
        }
        self.reads().decide(region, tolerance, clear, history);
        clear
    }

    fn cell_support(
        &self,
        frame: &PlaneFrame,
        local: [[f64; 2]; 3],
    ) -> Answer<
        Option<(
            chipwise_stockview::measure::Basis,
            chipwise_stockview::measure::Support,
        )>,
    > {
        self.reads().seen.cutting.store(true, Ordering::Relaxed);
        self.opaque().cell_support(frame, local)
    }

    fn cutting_history_covers(&self, corners: &[Point3; 8]) -> bool {
        let corners = *corners;
        let covered = self.inner().cutting_history_covers(&corners);
        self.reads().seen.cutting.store(true, Ordering::Relaxed);
        if self.reads().recording() {
            self.reads().push_replay(
                Box::new(move |stock| stock.cutting_history_covers(&corners) == covered),
                0,
            );
        }
        covered
    }

    fn boundary_within_bounds(&self) -> bool {
        self.ask(|stock| stock.boundary_within_bounds())
    }

    fn enclosing_blank(&self) -> Option<StockBlank> {
        self.ask(|stock| stock.enclosing_blank())
    }

    fn entry_support_height(&self, origin: Point3, axis: Unit3) -> Option<f64> {
        self.ask(move |stock| stock.entry_support_height(origin, axis))
    }

    fn commit(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Answer<Arc<dyn StockView>> {
        self.record_commit(toolpath, tools, options, false)
    }

    fn commit_prepared(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Answer<Arc<dyn StockView>> {
        self.record_commit(toolpath, tools, options, true)
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        // A trial successor's last record is the trial's own.
        if matches!(self.inner, View::Borrowed(_)) {
            self.reads().seen.history.store(true, Ordering::Relaxed);
        }
        let record = self.inner().last_commit();
        let full = self.reads().full_record;
        let expected = record.map(|value| commit_answer(value, full));
        self.reads().push_replay(
            Box::new(move |stock| {
                expected != Some(None)
                    && stock.last_commit().map(|value| commit_answer(value, full)) == expected
            }),
            0,
        );
        record
    }

    // Not a question a planner asks: only the commit of the plan's own
    // path reads it, and that commit's result does not depend on it.
    fn handoff(&self) -> Option<StockHandoff> {
        self.inner().handoff()
    }

    /// A sweep's final answer, not the boxes it asked on the way: a box
    /// can change where the sweep does not. The sweep is asked again whole
    /// on another stock, with that stock's bounds and the same budget; a
    /// scope's cache only saves work. A motion that cannot be kept leaves
    /// the sweep to ask this view each box, cached ones included.
    fn swept(&self, query: &SweptQuery<'_>) -> Option<SweptAnswer> {
        if !self.reads().recording() {
            return None;
        }
        let owned = query.owned()?;
        // Asked of the snapshot itself, so no box is recorded as well.
        let answer = query.ask_same_snapshot(self.inner());
        let bytes = owned.retained_bytes();
        let history = owned.reads_cutting_history();
        let key = OnceLock::new();
        let check: Check = Box::new(move |stock| {
            let actual = owned.ask(stock);
            actual == answer
                && key
                    .get_or_init(|| input_key(&answer))
                    .is_some_and(|key| input_key(&actual) == Some(key))
        });
        if history {
            // Equal material does not imply equal cutting history.
            self.reads().seen.cutting.store(true, Ordering::Relaxed);
            self.reads().push_replay(check, bytes);
        } else {
            self.reads().push_local(check, bytes, |_| false);
        }
        Some(answer)
    }
}

#[cfg(test)]
mod tests;
