//! Whole-setup stock traces. Posting, decoding, clearance, coverage and
//! thread findings still use their own inputs on every revision. A hit here
//! saves reassembling tiles and judging the swept stock a second time.
use super::*;
use chipwise_cam::traces::{TraceStats, TraceStore, input_key};
use chipwise_sim::motion::{Interpolation, JointMove, MoveSemantic};
use std::sync::{Mutex, Weak};

type Key = [u8; 32];
pub(super) struct Played {
    pub tools: Vec<Tool>,
    pub stock: Arc<Unjudged>,
    pub volume_key: Option<Key>,
    pub blank: Option<StockShape>,
}

// The host already bounds the lifetime and count of complete setups.
// Don't retain another copy of their (potentially very large) grids.
pub(super) struct Completed<T>(Mutex<TraceStore<Key, (), Weak<T>>>);

impl<T> Default for Completed<T> {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(128, 32 << 10)))
    }
}

impl<T> Completed<T> {
    pub(super) fn stats(&self) -> TraceStats {
        self.0.lock().expect("sweeps").stats()
    }
}

pub(super) fn get_or_build<T>(
    store: Option<&Completed<T>>,
    key: Option<Key>,
    canceled: &AtomicBool,
    build: impl FnOnce() -> Result<T, SweepError>,
) -> Result<Arc<T>, SweepError> {
    if canceled.load(Ordering::Relaxed) {
        return Err(SUPERSEDED.to_owned().into());
    }
    let entry = store.zip(key);
    if let Some((store, key)) = entry
        && let Some(stock) = store
            .0
            .lock()
            .expect("sweeps")
            .get(&key, |_, weak| weak.strong_count() > 0)
            .and_then(Weak::upgrade)
    {
        return Ok(stock);
    }
    let result = Arc::new(build()?);
    if let Some((store, key)) = entry {
        store.0.lock().expect("sweeps").insert(
            key,
            (),
            Arc::downgrade(&result),
            size_of::<Weak<T>>(),
        );
    }
    Ok(result)
}

impl StockSweep<'_> {
    /// Motion is either the posted and decoded program input key (including
    /// controller state and timing), or the ordered commands below. These
    /// are disjoint stores. Tool bindings, the actual part mesh in this
    /// frame and the inherited stock participate even on a program hit.
    pub(super) fn key(
        &self,
        motion: Key,
        tools: &[Tool],
        removal: &Option<RemovalAuthorization>,
        shape: StockShape,
        settings: Settings,
    ) -> Option<Key> {
        let transferred = match &self.transfer {
            Some(source) => Some(source.replay_key()?),
            None => None,
        };
        let authorization = match removal {
            Some(query) => Some(query.key()?),
            None => None,
        };
        input_key(&(
            motion,
            self.lowered.lowering.machine.machine(),
            tools,
            shape,
            settings.spacing,
            settings.finish_tolerance,
            transferred,
            self.simulation_mesh.surface_fingerprint(),
            authorization,
        ))
    }
}

/// A move of the playback sweep. The view interpolates over each move,
/// including arcs, on its actual clock. Store that move's ordinal and
/// fraction in the stock so the same bytes play at any feed.
#[derive(serde::Serialize)]
pub(super) struct Ordered {
    kind: MoveKind,
    tcp: bool,
    from: chipwise_kinematics::Joints,
    to: chipwise_kinematics::Joints,
    gauge: f64,
    tool: Option<usize>,
    op: Option<usize>,
    source: Option<MoveSource>,
    semantic: Option<MoveSemantic>,
}

pub(super) fn ordered(moves: &[JointMove]) -> impl Iterator<Item = Ordered> {
    moves.iter().map(|m| Ordered {
        kind: m.kind,
        tcp: m.interp == Interpolation::Tcp,
        from: m.from,
        to: m.to,
        gauge: m.gauge_length,
        tool: m.tool,
        op: m.op,
        source: m.source,
        semantic: m.semantic,
    })
}

impl Ordered {
    pub(super) fn at(self, index: usize) -> JointMove {
        let mut movement = JointMove::new(
            self.kind,
            self.from,
            self.to,
            index as f64,
            (index + 1) as f64,
        );
        if self.tcp {
            movement.interp = Interpolation::Tcp;
        }
        movement.gauge_length = self.gauge;
        movement.tool = self.tool;
        movement.op = self.op;
        movement.source = self.source;
        movement.semantic = self.semantic;
        // Unposted moves can all have line zero. Stock contact queries
        // need a unique owner of the active sweep, even on a retrace.
        // This private clock never changes the original or posted lines.
        movement.line = Playback::contact_line(index);
        movement
    }
}
