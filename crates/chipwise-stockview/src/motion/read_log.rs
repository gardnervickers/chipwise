//! Replay the decisions made on a private continuous-stock branch. Keep the
//! commands, not the stock, its index or a reusable clearance certificate.
//! Both accepted and rejected trials affect a planner's choices. A fork sees
//! the removals preceding it and none of its sibling's.
use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

/// A restricted view of the same provider's continuous stock. Only motion
/// queries can access it. An unrestricted read still names the whole prefix.
pub struct MotionSource {
    pub(super) prefix: Option<Prefix>,
    pub(super) log: Option<MotionLog>,
}

impl MotionSource {
    pub fn from_stock(stock: &(impl StockView + ?Sized)) -> Self {
        Self {
            prefix: stock.continuous_stock(),
            log: None,
        }
    }
}

/// Shared motion recording allowance for one operation, including all
/// trial successors. Running out discards the log, never a question.
pub struct MotionBudget(Arc<AtomicUsize>);

impl MotionBudget {
    pub fn new(bytes: usize) -> Self {
        Self(Arc::new(AtomicUsize::new(bytes)))
    }

    pub fn begin(&self) -> MotionLog {
        let ok = consume(&self.0, size_of::<FrozenMotionLog>());
        MotionLog(Arc::new(Mutex::new(ok.then(|| Recording {
            log: FrozenMotionLog {
                prefix: None,
                bounds: [[0; 3]; 2],
                events: Vec::new(),
                profiles: 0,
            },
            remaining: self.0.clone(),
            next: 0,
            live: 0,
        }))))
    }
}

fn consume(remaining: &AtomicUsize, bytes: usize) -> bool {
    remaining
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            v.checked_sub(bytes)
        })
        .is_ok()
}

/// One bounded log per immutable input. Only for consumers of motion
/// decisions. Consumers inspecting budget statistics or the prefix itself
/// must depend on the exact history instead.
#[derive(Clone)]
pub struct MotionLog(Arc<Mutex<Option<Recording>>>);

struct Recording {
    log: FrozenMotionLog,
    remaining: Arc<AtomicUsize>,
    next: usize,
    live: usize,
}

/// A completed log with no references to the original stock or caller.
pub struct FrozenMotionLog {
    prefix: Option<[u8; 32]>,
    bounds: [[u64; 3]; 2],
    events: Vec<Event>,
    profiles: usize,
}

fn bits(bounds: crate::proof::Bounds) -> [[u64; 3]; 2] {
    [bounds.min.map(f64::to_bits), bounds.max.map(f64::to_bits)]
}

enum Event {
    Start(Profile),
    Fork(usize),
    End(usize),
    Tighten(chipwise_geom::Aabb3, [[u64; 3]; 2]),
    Decision(usize, Limit, Question),
}

pub(super) enum Question {
    Fixed(Point3, Point3, Unit3, bool, f64, Result<Clearance, Stop>),
    Advance(Pose, Pose, bool, bool, f64, Policy, Result<Clearance, Stop>),
    Feed(Point3, Point3, Unit3, f64, Result<bool, Stop>),
    Rise(Pose, Point3, f64, Policy, Result<Clearance, Stop>),
    Withdrawal(Point3, Point3, Unit3, f64, Result<bool, Stop>),
    Park(Point3, f64, Result<bool, Stop>),
    Repeat(Point3, Point3, Unit3, f64, Result<bool, Stop>),
}

impl MotionLog {
    pub fn source(&self, stock: &dyn StockView) -> MotionSource {
        let mut source = MotionSource::from_stock(stock);
        let mut slot = self.0.lock().expect("motion log");
        if let Some(recording) = slot.as_mut() {
            if let Some(prefix) = &source.prefix
                && let Some(key) = prefix.fingerprint()
                && *recording.log.prefix.get_or_insert(key) == key
            {
                recording.log.bounds = bits(prefix.bounds());
                source.log = Some(self.clone());
            } else {
                *slot = None;
            }
        }
        source
    }

    pub fn freeze(&self) -> Option<FrozenMotionLog> {
        let recording = self.0.lock().expect("motion log").take()?;
        // A retained speculative branch could still ask questions after
        // this point. Do not admit a partial sequence.
        if recording.live != 0 {
            return None;
        }
        let mut log = recording.log;
        log.prefix?;
        log.events.shrink_to_fit();
        Some(log)
    }

    pub(super) fn discard(&self) {
        *self.0.lock().expect("motion log") = None;
    }

    fn push(&self, event: Event) -> Option<usize> {
        let mut slot = self.0.lock().expect("motion log");
        let recording = slot.as_mut()?;
        let extra = match &event {
            Event::Start(profile) => profile.retained_bytes(),
            _ => 0,
        };
        let events = &mut recording.log.events;
        // Charge vector growth before allocating. A very long path must
        // not double again all at once at the edge of the allowance.
        let growth = if events.len() == events.capacity() {
            events.capacity().clamp(1, 512)
        } else {
            0
        };
        let charge = growth * size_of::<Event>() + extra;
        if charge > 0
            && (!consume(&recording.remaining, charge) || events.try_reserve_exact(growth).is_err())
        {
            *slot = None;
            return None;
        }
        recording.log.profiles += extra;
        let id = recording.next;
        if matches!(event, Event::Start(..) | Event::Fork(_)) {
            recording.next += 1;
            recording.live += 1;
        } else if matches!(event, Event::End(_)) {
            recording.live -= 1;
        }
        recording.log.events.push(event);
        Some(id)
    }

    pub(super) fn start(self, profile: &Profile) -> Option<Branch> {
        let id = self.push(Event::Start(profile.clone()))?;
        Some(Branch { log: self, id })
    }

    pub(super) fn tighten(&self, sample: chipwise_geom::Aabb3, answer: crate::proof::Bounds) {
        self.push(Event::Tighten(sample, bits(answer)));
    }
}

pub(super) struct Branch {
    log: MotionLog,
    id: usize,
}

impl Clone for Branch {
    fn clone(&self) -> Self {
        let id = self.log.push(Event::Fork(self.id)).unwrap_or_default();
        Self {
            log: self.log.clone(),
            id,
        }
    }
}

impl Drop for Branch {
    fn drop(&mut self) {
        self.log.push(Event::End(self.id));
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Used {
    work: usize,
    bytes: usize,
}

impl Used {
    fn of(budget: &Budget<'_>) -> Self {
        let stats = budget.stats();
        Self {
            work: stats.work,
            bytes: stats.bytes,
        }
    }
}

pub(super) struct Limit {
    work: usize,
    bytes: usize,
    before: Used,
    after: Used,
}

impl Limit {
    pub(super) fn begin(budget: &Budget<'_>) -> Self {
        let (work, bytes) = budget.remaining();
        let before = Used::of(budget);
        Self {
            work: work + before.work,
            bytes: bytes + before.bytes,
            before,
            after: before,
        }
    }
}

impl Branch {
    pub(super) fn discard(&self) {
        self.log.discard();
    }

    pub(super) fn record<T>(
        &self,
        mut limit: Limit,
        budget: &Budget<'_>,
        result: Result<T, Stop>,
        encode: impl FnOnce(Result<T, Stop>) -> Question,
    ) {
        // A rejected probe can affect the chosen route. Reproducing an
        // exhaustion confirms only that rejection, never positive clearance.
        if matches!(result, Err(Stop::Canceled | Stop::Invalid)) {
            self.discard();
            return;
        }
        limit.after = Used::of(budget);
        self.log
            .push(Event::Decision(self.id, limit, encode(result)));
    }
}

#[derive(Clone)]
struct Trial {
    stock: StockMotion,
    last: Used,
    actual: Used,
}

impl Trial {
    fn check(&mut self, limit: &Limit, query: &Question, canceled: &dyn Fn() -> bool) -> bool {
        let before = if limit.before == Used::default() {
            Used::default()
        } else if limit.before == self.last {
            self.actual
        } else if limit.before.work == 0 && limit.before.bytes == self.last.bytes {
            // The next leg renews work, retaining its private branch. A
            // change in the length of the incoming prefix can change the
            // number of nodes allocated by each append.
            Used {
                work: 0,
                bytes: self.actual.bytes,
            }
        } else {
            return false;
        };
        let mut budget = Budget::new(limit.work, limit.bytes, canceled);
        if budget.charge(before.work).is_err()
            || budget.reserve(before.bytes).is_err()
            || !query.holds(&mut self.stock, &mut budget)
        {
            return false;
        }
        self.last = limit.after;
        self.actual = Used::of(&budget);
        true
    }
}

impl FrozenMotionLog {
    pub fn retained_bytes(&self) -> usize {
        size_of::<Self>() + self.events.capacity() * size_of::<Event>() + self.profiles
    }

    /// Recheck every branch on the new prefix, under the original limits.
    /// No old margin, removal or negative result is assumed to hold.
    pub fn holds(&self, stock: &dyn StockView, canceled: &dyn Fn() -> bool) -> bool {
        // A conservative bounds query may consume a stop as "no tighter
        // bound". Keep the stop sticky for the whole replay in that case.
        let stopped = std::cell::Cell::new(false);
        let canceled = &|| {
            stopped.set(stopped.get() || canceled());
            stopped.get()
        };
        let Some(prefix) = stock.continuous_stock() else {
            return false;
        };
        let Some(key) = prefix.fingerprint() else {
            return false;
        };
        if canceled() || self.bounds != bits(prefix.bounds()) {
            return false;
        }
        if self.prefix == Some(key) {
            return true;
        }
        let mut branches: Vec<Option<Box<Trial>>> = Vec::new();
        for event in &self.events {
            if canceled() {
                return false;
            }
            match event {
                Event::Start(profile) => branches.push(Some(Box::new(Trial {
                    stock: StockMotion::start(prefix.clone(), profile.clone(), None),
                    last: Used::default(),
                    actual: Used::default(),
                }))),
                Event::Fork(id) => branches.push(branches[*id].clone()),
                Event::End(id) => branches[*id] = None,
                Event::Tighten(sample, expected) => {
                    if bits(tighten(&prefix, *sample, canceled)) != *expected {
                        return false;
                    }
                }
                Event::Decision(id, limit, question) => {
                    let Some(branch) = &mut branches[*id] else {
                        return false;
                    };
                    if !branch.check(limit, question, canceled) {
                        return false;
                    }
                }
            }
        }
        !canceled()
    }
}

impl Question {
    fn holds(&self, stock: &mut StockMotion, budget: &mut Budget<'_>) -> bool {
        fn same(actual: Result<Clearance, Stop>, expected: Result<Clearance, Stop>) -> bool {
            match (actual, expected) {
                (
                    Ok(Clearance::Contact {
                        component: a,
                        point: x,
                    }),
                    Ok(Clearance::Contact {
                        component: b,
                        point: y,
                    }),
                ) => a == b && x.map(f64::to_bits) == y.map(f64::to_bits),
                (actual, expected) => actual == expected,
            }
        }
        match *self {
            Self::Fixed(from, to, axis, cutting, gap, expected) => {
                same(stock.fixed(from, to, axis, cutting, gap, budget), expected)
            }
            Self::Advance(from, to, cutting, credit, deviation, policy, expected) => same(
                stock.advance(from, to, cutting, credit, deviation, policy, budget),
                expected,
            ),
            Self::Feed(from, to, axis, gap, expected) => {
                stock.covered_feed(from, to, axis, gap, budget) == expected
            }
            Self::Rise(from, to, rise, policy, expected) => {
                same(stock.axial_rise(from, to, rise, policy, budget), expected)
            }
            Self::Withdrawal(from, to, axis, gap, expected) => {
                stock.withdrawal(from, to, axis, gap, budget) == expected
            }
            Self::Park(tip, radius, expected) => stock.park_inner(tip, radius, budget) == expected,
            Self::Repeat(from, to, axis, tolerance, expected) => {
                stock.already_cut(from, to, axis, tolerance, budget) == expected
            }
        }
    }
}
