//! The stock questions one operation's planner asked, with their answers.
//!
//! A planner reads incoming stock only through the [StockView] it is given.
//! Planning is deterministic, so a planner given the same answers to every
//! question it asked produces the same result. A later plan whose incoming
//! stock answers every recorded question the same way can therefore reuse
//! the result although cuts elsewhere changed the stock. A live view is
//! replayable when every question asked of it is recorded too: distance
//! sources and clearance scenes log theirs, and a trial commit is replayed
//! on the other stock with the questions asked of its successor. Questions
//! whose arguments cannot be kept make the record opaque, and the operation
//! keeps the whole-stock key.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use crate::traces::input_key;

use chipwise_contact::ContactBackend;
use chipwise_geom::{Aabb2, Aabb3, ChartGeometry, Point2, Point3, TriMesh, Unit3};
use chipwise_stockview::{
    Bitmap, CommitOptions, CommitRecord, ContactHeights, CutterColumnAudit, Engagement,
    EngagementBand, EngagementDensity, FlatCutterSweep, Grid2, HeightField, Occupancy, PlaneFrame,
    PlaneSection, Pose, Presence, Profile, Region, RestRegion, RoundFootprint, SourceLog,
    StockDistance, StockError, StockReadTiles, StockScenes, StockSnapshot, StockView, ToolTable,
    Toolpath,
};

mod inputs;
use inputs::TrialInputs;

type Answer<T> = Result<T, StockError>;
type Check = Box<dyn Fn(&dyn StockView) -> bool + Send + Sync>;

// A large record falls back to the complete snapshot key. The retained
// evidence and the operation result also share the read table's byte budget.
const MAX_EVIDENCE_BYTES: usize = 16 * 1024 * 1024;

// Each trial commit nests its successor's record inside its own, and
// sealing, replaying and dropping a record walk that nesting recursively.
// A planner that commits pass after pass on each result (a rest rough
// over a fin field made thousands) falls back to the complete snapshot key
// past this depth, before the walk can overflow a worker's stack.
// Replaying so long a chain would cost about as much as planning again.
const MAX_TRIAL_DEPTH: usize = 64;

// A matching operation key certifies material queries, even if a different
// sequence of cuts produced it. Trial commits, cutting history and the last
// commit record still require the candidate's answers.
enum Evidence {
    Material(Check),
    Replay(Check),
}

impl Evidence {
    fn holds(&self, stock: &dyn StockView, same_material: bool) -> bool {
        match self {
            Self::Material(check) => same_material || check(stock),
            Self::Replay(check) => check(stock),
        }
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
}

enum PendingCheck {
    Ready(SizedCheck),
    /// Distance sources and trial successors keep accepting questions until
    /// the planner returns. Freeze their evidence before charging the entry.
    Deferred(Box<dyn FnOnce() -> Option<SizedCheck> + Send>),
}

/// Questions being recorded while one operation plans.
#[derive(Default)]
pub(crate) struct Reads {
    recording: Mutex<Option<Recording>>,
    full_record: bool,
    /// How many trial commits this log's stock is the successor of.
    depth: usize,
    /// Kept whether or not the questions are, and shared with the reads of
    /// trial successors.
    seen: Arc<Seen>,
}

/// What a plan read beyond the material, which every stock with the same
/// content key answers the same.
#[derive(Default)]
struct Seen {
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
    checks: Vec<PendingCheck>,
    known_bytes: usize,
    tiles: Option<StockReadTiles>,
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
            depth: 0,
            seen: Arc::default(),
        }
    }

    /// Reads of a trial successor, which count as this plan's.
    fn successor(&self) -> Self {
        Self {
            seen: self.seen.clone(),
            depth: self.depth + 1,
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

    fn recording(&self) -> bool {
        self.recording.lock().expect("stock read log").is_some()
    }

    fn push_replay(&self, check: Check) {
        let check = SizedCheck::replay(check, 0);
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

    fn defer(
        &self,
        heap_bytes: usize,
        freeze: impl FnOnce() -> Option<SizedCheck> + Send + 'static,
    ) {
        let bytes = size_of_val(&freeze).saturating_add(heap_bytes);
        self.enqueue(PendingCheck::Deferred(Box::new(freeze)), bytes, |_| false);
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

    /// Detach the log even if a caller kept a trial successor. Further
    /// queries cannot mutate the checks held by the cache.
    fn seal(&self) -> Option<ReadLog> {
        let recording = self.recording.lock().expect("stock read log").take()?;
        let mut bytes = size_of::<ReadLog>()
            + 2 * size_of::<usize>()
            + recording.checks.len() * size_of::<Evidence>();
        if let Some(tiles) = &recording.tiles {
            bytes = bytes.saturating_add(2 * size_of::<usize>() + tiles.retained_bytes());
        }
        if bytes > MAX_EVIDENCE_BYTES {
            return None;
        }
        let mut checks = Vec::with_capacity(recording.checks.len());
        for pending in recording.checks {
            let check = match pending {
                PendingCheck::Ready(check) => check,
                PendingCheck::Deferred(freeze) => freeze()?,
            };
            bytes = bytes.saturating_add(check.bytes);
            if bytes > MAX_EVIDENCE_BYTES {
                return None;
            }
            checks.push(check.verify);
        }
        Some(ReadLog {
            checks: checks.into(),
            tiles: recording.tiles.map(Arc::new),
            bytes,
            material_key: None,
            plan_ms: None,
        })
    }
}

/// Every stock question an operation's planner asked, with its answer.
#[derive(Clone)]
pub(crate) struct ReadLog {
    checks: Arc<[Evidence]>,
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
    pub(crate) fn holds(&self, stock: &dyn StockView) -> bool {
        self.checks.iter().all(|check| check.holds(stock, false))
    }

    /// Every read must have a complete footprint before the material of the
    /// tiles read alone can certify the operation. A missing proof replays
    /// the original log.
    #[cfg(test)]
    pub(crate) fn holds_snapshot(&self, stock: &dyn StockSnapshot) -> bool {
        self.held_by(stock, None).is_some()
    }

    /// Which check certified the stock, for the timing log.
    pub(crate) fn held_by(
        &self,
        stock: &dyn StockSnapshot,
        material_key: Option<[u8; 32]>,
    ) -> Option<HeldBy> {
        if material_key.is_some() && material_key == self.material_key {
            return self
                .checks
                .iter()
                .all(|check| check.holds(stock, true))
                .then_some(HeldBy::Material);
        }
        if self.tiles.as_ref().is_some_and(|tiles| tiles.holds(stock)) {
            Some(HeldBy::Tiles)
        } else if self.holds(stock) {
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

impl ReadLog {}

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
            recording.tiles = recording
                .checks
                .is_empty()
                .then(|| StockReadTiles::for_snapshot(inner))
                .flatten();
        }
        Self {
            inner: View::Borrowed(inner),
            reads: Log::Borrowed(reads),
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
        let result = if prepared {
            self.inner().commit_prepared(path, tools, options)
        } else {
            self.inner().commit(path, tools, options)
        };
        if !self.reads().recording() {
            return result;
        }
        if self.reads().depth >= MAX_TRIAL_DEPTH {
            self.reads().opaque();
            return result;
        }
        let Some(inputs) = TrialInputs::new(path, tools) else {
            self.reads().opaque();
            return result;
        };
        let after = Arc::new(self.reads().successor());
        let expected_error = result.as_ref().err().map(input_key);
        let child = after.clone();
        let heap = inputs.retained_bytes();
        self.reads().defer(heap, move || {
            let successor = child.seal()?;
            let bytes = heap.saturating_add(successor.retained_bytes());
            Some(SizedCheck::replay(
                Box::new(move |stock| {
                    match (expected_error, inputs.commit(stock, options, prepared)) {
                        (None, Ok(next)) => successor.holds(next.as_ref()),
                        (Some(Some(key)), Err(error)) => input_key(&error) == Some(key),
                        _ => false,
                    }
                }),
                bytes,
            ))
        });
        result.map(|next| {
            Arc::new(Recorder {
                inner: View::Owned(next),
                reads: Log::Owned(after),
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
inline_answers!(bool, f64, Option<f64>, Option<Aabb3>, Presence);
impl<T: Copy> InlineAnswer for Answer<T> {
    fn is_inline(&self) -> bool {
        self.is_ok()
    }
}

impl StockView for Recorder<'_> {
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

    fn sampling_error(&self) -> f64 {
        self.ask_local(|stock| stock.sampling_error(), |_| true)
    }

    fn sampling_pitch(&self) -> Option<f64> {
        self.ask_local(|stock| stock.sampling_pitch(), |_| true)
    }

    fn section_on(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        domain: Aabb2,
        pitch: f64,
    ) -> Answer<Arc<Bitmap>> {
        self.opaque().section_on(chart, depth, domain, pitch)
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
    ) -> Answer<Vec<RestRegion>> {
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
        let log = SourceLog::bounded(MAX_EVIDENCE_BYTES);
        let source = self.inner().logged_distance_source(log.clone());
        if source.is_err() {
            self.reads().opaque();
        } else {
            self.reads().defer(0, move || {
                let log = log.freeze()?;
                let bytes = log.retained_bytes();
                Some(SizedCheck::new(
                    Box::new(move |stock| {
                        stock
                            .logged_distance_source(SourceLog::default())
                            .is_ok_and(|source| log.holds(&source))
                    }),
                    bytes,
                ))
            });
        }
        source
    }

    fn clearance_scenes(&self, backend: ContactBackend) -> Answer<Arc<StockScenes<'_>>> {
        if self.reads().full_record || !self.reads().recording() {
            return self.opaque().clearance_scenes(backend);
        }
        let log = SourceLog::bounded(MAX_EVIDENCE_BYTES);
        let scenes = self.inner().logged_clearance_scenes(backend, log.clone());
        if scenes.is_err() {
            self.reads().opaque();
        } else {
            self.reads().defer(0, move || {
                let log = log.freeze()?;
                let bytes = log.retained_bytes();
                Some(SizedCheck::new(
                    Box::new(move |stock| {
                        stock
                            .logged_clearance_scenes(backend, SourceLog::default())
                            .is_ok_and(|scenes| log.holds(&scenes.source))
                    }),
                    bytes,
                ))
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

    fn probe(&self, region: &Region, tolerance: f64) -> Presence {
        let region = *region;
        let answer = self.inner().probe(&region, tolerance);
        // A contour can ask tens of thousands of these questions. Keep a
        // box as six coordinates, and a unit verdict without a witness or
        // lazy digest. Clear and Unknown must still be distinguished.
        fn verifier(
            region: impl Fn() -> Region + Send + Sync + 'static,
            tolerance: f64,
            answer: Presence,
        ) -> Check {
            let ask = move |stock: &dyn StockView| stock.probe(&region(), tolerance);
            match answer {
                Presence::Clear => Box::new(move |stock| ask(stock) == Presence::Clear),
                Presence::Unknown => Box::new(move |stock| ask(stock) == Presence::Unknown),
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
        self.reads()
            .push_local(check, 0, |tiles| tiles.probe(&region));
        answer
    }

    fn boundary_within_bounds(&self) -> bool {
        self.ask(|stock| stock.boundary_within_bounds())
    }

    fn entry_support_height(&self, axis: Unit3) -> Option<f64> {
        self.ask(move |stock| stock.entry_support_height(axis))
    }

    fn cutting_history_covers_box(&self, bounds: Aabb3) -> bool {
        self.reads().seen.cutting.store(true, Ordering::Relaxed);
        let expected = self.inner().cutting_history_covers_box(bounds);
        self.reads().push_replay(Box::new(move |stock| {
            stock.cutting_history_covers_box(bounds) == expected
        }));
        expected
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
        self.reads().push_replay(Box::new(move |stock| {
            expected != Some(None)
                && stock.last_commit().map(|value| commit_answer(value, full)) == expected
        }));
        record
    }

    fn audit_flat_cutter(&self, motion: FlatCutterSweep) -> CutterColumnAudit {
        let audit = self.inner().audit_flat_cutter(motion);
        let expected = input_key(&audit);
        self.reads().push_replay(Box::new(move |stock| {
            expected.is_some() && input_key(&stock.audit_flat_cutter(motion)) == expected
        }));
        audit
    }
}

#[cfg(test)]
mod tests;
