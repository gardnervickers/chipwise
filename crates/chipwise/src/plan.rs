//! Layer 3: toolpath generation.

mod alternatives;

use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::Duration,
};

use chipwise_cam::{Planned, Planner};
use chipwise_stockview::{StockBuilder, StockView};
use chipwise_toolpath::Toolpath;

pub use chipwise_cam::{
    CancellationToken, DraftGeometry, PlanBuilt, PlanWarning, PlanWarningCode, RetainedOperation,
    WarningTarget,
};

use crate::{Document, Error, Rev, strategy::Registry};

/// What an [Engine] is built with.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct EngineOptions {
    /// The stock model plans run on: it makes each job's first snapshot
    /// from its blank. The built-in model when `None`.
    pub stock: Option<Arc<dyn StockBuilder>>,
    /// Machine profiles beside the bundled ones. Empty by default.
    pub machines: crate::machines::Catalog,
    /// Byte limit for the snapshot cache and separately for its tile cache.
    /// Defaults to 512 MiB each. Zero disables both.
    pub stock_cache_bytes: Option<u64>,
    /// Reserve tile bytes for native material sections and weak references
    /// to live native boundary meshes.
    /// Zero by default. At or above the tile limit this replaces all cut
    /// tiles. Ignored with a custom stock builder. Snapshots keep their limit.
    pub section_cache_bytes: usize,
    /// A frozen set of operation planners. Start with [crate::strategy::defaults]
    /// and replace the kinds the host supplies. None uses the workbench set.
    pub strategies: Option<Arc<Registry>>,
}

/// The planners and the caches shared between calls. One engine serves any
/// number of documents, from any thread.
pub struct Engine {
    // The planner's caches are warm across edits of one document. Plans
    // through one engine run one at a time.
    planner: PlannerSlot,
    sections: Option<Arc<chipwise_stockview::SectionStore>>,
    machines: crate::machines::Catalog,
    strategies: Arc<Registry>,
    pub(crate) replay: crate::replay::ReplayMemo,
}

/// One operation is about to be planned.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Progress<'a> {
    pub operation: &'a str,
    /// Operations finished in this pass.
    pub done: usize,
    pub total: usize,
    /// Shared tool assemblies can require the operations to be planned again.
    pub pass: usize,
}

/// How the host follows and stops one [Engine::plan] call.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct PlanControl {
    /// Cancel this to stop the plan. A waiting call checks its own token
    /// while another call owns the planner and can return [Error::Canceled]
    /// before that call finishes. Cancellation does not preempt the owner.
    pub cancel: CancellationToken,
    /// Called synchronously before each operation with exclusive planner access.
    /// Do not call [Engine::plan] on this engine from the callback.
    pub progress: Option<Arc<dyn Fn(Progress<'_>) + Send + Sync>>,
    /// Observe each resolved objective before cutting passes are generated.
    /// A synchronous borrowed event on a cache miss, under the same exclusive
    /// access as progress. Never re-enter this engine. Discard tentative
    /// observations on retry, supersession, cancellation or failure and use
    /// [Plan::intent] on completion, including after cache hits.
    pub intent: Option<chipwise_cam::intent::IntentObserver>,
    /// Optional display of [DraftGeometry] before linking. Runs synchronously
    /// with exclusive planner access. Borrow only during the callback. Do not call
    /// or wait for another plan on this engine from the callback.
    ///
    /// Scope drafts to this request. A later attempt, linked preview or
    /// refusal replaces the operation's draft. Discard drafts on a new pass,
    /// supersession, cancellation, failure or unwind, even if no replacement
    /// arrives. On success replace all drafts with the returned plan.
    /// No event is guaranteed, including on cache hits. Only direct built-in
    /// standard submissions report. A held setup may still have geometry.
    /// Drafts carry no verification or release authority.
    pub draft_geometry: Option<Arc<dyn Fn(DraftGeometry<'_>) + Send + Sync>>,
    /// Called synchronously with exclusive planner access, reporting paths
    /// and refusals provisionally. Each event borrows data for the duration of the
    /// callback. Do not call or wait for another plan on this engine from
    /// the callback. A later pass can replace a preview, and the call can
    /// still fail or be canceled. Scope previews to this request (revision
    /// numbers can coincide between documents), discard them on supersession
    /// and replace them with the returned plan on success. Only a plan can
    /// be verified.
    ///
    /// Paths use part coordinates. The setup record describes the parent
    /// setup. Use the final [Plan::rotary_index] for an indexed pose.
    /// Events need not cover every operation on every pass. Clear earlier
    /// previews when a new pass starts.
    pub preview: Option<Arc<dyn Fn(PlanBuilt<'_>) + Send + Sync>>,
    /// Keep the stock the last toolpath leaves, for [Plan::final_stock].
    /// It is one more stock snapshot held for as long as the plan is.
    pub keep_final_stock: bool,
    /// Keep the stock each operation is planned on, for
    /// [Plan::stock_before]. It changes no toolpath. The built-in stock
    /// shares what a cut left unchanged, so this costs about what each
    /// operation removed; heavy roughing approaches one stock per operation.
    pub record_stock: bool,
}

// One owner runs the planner. Keep the mutex only while exchanging
// ownership so a queued caller can check its own token during a long plan.
struct PlannerSlot {
    idle: Mutex<Option<Box<Planner>>>,
    available: Condvar,
}

struct Lease<'a> {
    slot: &'a PlannerSlot,
    planner: Option<Box<Planner>>,
}

impl PlannerSlot {
    fn acquire(&self, canceled: impl Fn() -> bool) -> Result<Lease<'_>, Error> {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if canceled() {
                return Err(Error::Canceled);
            }
            if idle.is_some() {
                return Ok(Lease {
                    slot: self,
                    planner: idle.take(),
                });
            }
            #[cfg(test)]
            if let Some(signal) = tests::ON_WAIT.take() {
                signal.send(()).unwrap();
            }
            // The cancellation flag does not notify. A normal release
            // wakes waiters immediately, without waiting for this timeout.
            (idle, _) = self
                .available
                .wait_timeout(idle, Duration::from_millis(4))
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        *self
            .slot
            .idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = self.planner.take();
        // A single notified caller could itself be canceled.
        self.slot.available.notify_all();
    }
}

// Even on unwind the request releases callbacks before returning the lease.
struct Request<'a>(&'a mut Planner);

impl Drop for Request<'_> {
    fn drop(&mut self) {
        self.0.set_progress(None);
        self.0.set_built(None);
        self.0.set_intent_observer(None);
        self.0.set_draft_geometry(None);
        self.0.set_stock_record(false);
    }
}

impl Engine {
    pub fn new(options: EngineOptions) -> Self {
        let limit = options.stock_cache_bytes.unwrap_or(512 * 1024 * 1024);
        let (planner, sections) = if let Some(stock) = options.stock {
            (
                Planner::with_stock_cache_bytes(limit).with_stock_builder(stock),
                None,
            )
        } else {
            Planner::with_native_sections(limit, options.section_cache_bytes)
        };
        Self {
            sections,
            planner: PlannerSlot {
                idle: Mutex::new(Some(Box::new(planner))),
                available: Condvar::new(),
            },
            machines: options.machines,
            strategies: options
                .strategies
                .unwrap_or_else(|| Arc::clone(shared_defaults())),
            replay: Default::default(),
        }
    }

    /// Section and weak boundary index retention and counters, if enabled.
    pub fn section_cache_stats(&self) -> Option<chipwise_stockview::SectionStats> {
        self.sections.as_ref().map(|store| store.stats())
    }

    /// Generate the toolpaths of every enabled operation, each checked
    /// against the stock the operations before it leave.
    pub fn plan(&self, document: &Document, control: &PlanControl) -> Result<Plan, Error> {
        if control.cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        let mut lease = self.planner.acquire(|| control.cancel.is_cancelled())?;
        let request = Request(lease.planner.as_deref_mut().expect("acquired planner"));
        let planner = &mut *request.0;
        planner.set_cancellation(control.cancel.clone());
        planner.set_progress(control.progress.clone().map(|report| {
            Box::new(move |progress: chipwise_cam::PlanProgress<'_>| {
                report(Progress {
                    operation: progress.operation,
                    done: progress.done,
                    total: progress.total,
                    pass: progress.pass,
                })
            }) as Box<dyn Fn(chipwise_cam::PlanProgress<'_>) + Send>
        }));
        planner.set_intent_observer(control.intent.clone());
        planner.set_draft_geometry(control.draft_geometry.clone());
        planner.set_built(control.preview.clone().map(|report| {
            Box::new(move |built: PlanBuilt<'_>| report(built)) as Box<dyn Fn(PlanBuilt<'_>) + Send>
        }));
        planner.set_stock_record(control.record_stock);
        let part = document.part().inner();
        let job = document.job();
        if !job.bodies.is_empty() {
            job.check_step_frame(part).map_err(Error::plan)?;
        }
        // CAM applies stock and fixture roles to the job. Qualifying a
        // rotary route and replaying it need the very same target as CAM.
        // Restriction preserves the other solids for role resolution.
        let target = chipwise_cam::bodies::machined(part, &job.bodies)
            .map_err(Error::plan)?
            .map(Arc::new);
        // A document can originate on a different engine.
        let planned = plan_with_machine(
            planner,
            target.as_deref().unwrap_or(part),
            || {
                let mut job = document.job().clone();
                job.machine_catalog = Some(self.machines.clone());
                job
            },
            &self.strategies,
            &control.cancel,
            &self.replay,
            control.keep_final_stock,
        )?;
        Ok(Plan {
            snapshot: Arc::clone(document.snapshot()),
            target,
            planned: Arc::new(planned),
        })
    }

    /// The planners this engine plans with, and the gate evidence each
    /// carries ([Registry::evidence]).
    pub fn strategies(&self) -> &Registry {
        &self.strategies
    }
}

/// Native host adapter. Pass the machining target selected by
/// [chipwise_cam::bodies::machined]. The job factory must reproduce the same prepared
/// inputs for every attempt. The host owns the planner lease and observers.
#[doc(hidden)]
pub fn plan_with_machine(
    planner: &mut Planner,
    part: &chipwise_cam::Part,
    job: impl Fn() -> chipwise_cam::Job,
    registry: &Registry,
    cancel: &CancellationToken,
    memo: &crate::replay::ReplayMemo,
    keep_final_stock: bool,
) -> Result<Planned, Error> {
    let (mut selected, bindings) = alternatives::select(cancel, memo, part, planner, |trial| {
        if keep_final_stock {
            trial.plan_with_final_stock_with_registry(part, job(), registry)
        } else {
            trial.plan_with_stock_checks(part, job(), registry)
        }
    })?;
    selected.bind_motion(bindings).map_err(Error::plan)?;
    Ok(selected)
}

/// The toolpaths planned for one revision of a document.
#[derive(Clone)]
pub struct Plan {
    snapshot: Arc<Rev>,
    // None when the original document is already the machining target.
    target: Option<Arc<chipwise_cam::Part>>,
    planned: Arc<Planned>,
}

impl Plan {
    /// The document revision this plan was made from.
    pub fn rev(&self) -> Rev {
        *self.snapshot
    }

    pub(crate) fn matches_document(&self, document: &Document) -> bool {
        Arc::ptr_eq(&self.snapshot, document.snapshot())
    }

    pub(crate) fn target<'a>(&'a self, document: &'a Document) -> &'a chipwise_cam::Part {
        debug_assert!(self.matches_document(document));
        self.target
            .as_deref()
            .unwrap_or_else(|| document.part().inner())
    }

    /// Setup ids, in machining order.
    pub fn setups(&self) -> impl Iterator<Item = &str> {
        self.planned
            .programs
            .iter()
            .map(|program| program.setup.as_str())
    }

    /// A setup's toolpaths in execution order, in the part frame. Empty for
    /// an unknown setup.
    pub fn toolpaths(&self, setup: &str) -> &[Toolpath] {
        self.planned
            .programs
            .iter()
            .find(|program| program.setup == setup)
            .map_or(&[], |program| &program.toolpaths[..])
    }

    /// The objective retained with an operation's chosen candidate. Absent
    /// for a refusal, an unresolved operation or a provider without a target.
    /// The actual linked cuts and omissions are reported separately.
    pub fn intent(&self, setup: &str, operation: &str) -> Option<&crate::intent::MachiningIntent> {
        self.outcome(setup, operation)?.intent
    }

    /// The operation's retained objective, path and gaps, or its empty or
    /// refused result. None for an unknown setup/operation pair.
    pub fn outcome(&self, setup: &str, operation: &str) -> Option<RetainedOperation<'_>> {
        self.planned.outcome(setup, operation)
    }

    /// The physical fixed index selected for this operation, in the machine's
    /// XYZABC joint slots (mm and unwrapped degrees). The rotary slots retain
    /// the selected winding. This is not a tool position along the path.
    /// Returns `None` for an unknown setup or operation, or no fixed index.
    pub fn rotary_index(
        &self,
        setup: &str,
        operation: &str,
    ) -> Option<chipwise_kinematics::Joints> {
        self.planned.rotary_index(setup, operation)
    }

    /// The stock a setup starts from, in the part frame, when the setups
    /// before it have cut it. `None` for a setup that starts from the blank.
    pub fn stock_at_entry(&self, setup: &str) -> Option<Arc<dyn StockView>> {
        let program = self.program(setup)?;
        Some(program.entry_stock.clone()?)
    }

    /// The stock an operation was planned on, in the part frame. Every
    /// planned operation has one when the plan was asked to record them
    /// with [PlanControl::record_stock]; the blank until something is cut.
    /// Without that, only operations cut at a rotary index have one.
    pub fn stock_before(&self, operation: &str) -> Option<Arc<dyn StockView>> {
        let programs = &self.planned.programs;
        programs
            .iter()
            .find_map(|program| program.stock_before.get(operation))
            .or_else(|| {
                programs
                    .iter()
                    .find_map(|program| program.incoming_stock.get(operation))
            })
            .map(|snapshot| snapshot.clone() as Arc<dyn StockView>)
    }

    /// The stock after the last toolpath, in the part frame, when the plan
    /// was asked to keep it with [PlanControl::keep_final_stock].
    pub fn final_stock(&self) -> Option<Arc<dyn StockView>> {
        Some(self.planned.committed_stock()?.clone())
    }

    fn program(&self, setup: &str) -> Option<&chipwise_cam::SetupProgram> {
        self.planned
            .programs
            .iter()
            .find(|program| program.setup == setup)
    }

    /// The job as planned: the authored job with the setups and operations
    /// the plan proposed or resolved.
    pub fn job(&self) -> &chipwise_cam::Job {
        &self.planned.job
    }

    /// Workholding estimates, independent of post eligibility. The producer
    /// supplies the setup, the limiting operation when known, and the units
    /// documented by each finding code.
    pub fn workholding_findings(&self) -> &[crate::Finding] {
        &self.planned.workholding_findings
    }

    /// Located planner refusals and omissions in operation order.
    /// These describe work that could not be planned. Verification covers
    /// the program actually produced and its replay.
    pub fn planning_findings(&self) -> impl Iterator<Item = &crate::Finding> {
        self.planned
            .operation_outcomes
            .iter()
            .filter_map(|outcome| outcome.planning_finding.as_ref())
    }

    /// The contacts kept on the planned toolpaths, in operation order. Each
    /// blocks posting and is one finding of its own: the witness in the
    /// part frame, the move of [Plan::toolpaths] it is on (`source`) with
    /// the place on that move (`move_fraction`) where known, and what met
    /// what. A release hold for a toolpath's collisions names them by
    /// [Finding::id](crate::Finding::id).
    pub fn retained_contacts(&self) -> impl Iterator<Item = &crate::Finding> {
        self.planned
            .operation_outcomes
            .iter()
            .flat_map(|outcome| outcome.retained_contacts())
    }

    /// Plan-wide notes for the operator, each with its code and target. A
    /// warning's `Display` is the full line.
    pub fn warnings(&self) -> &[PlanWarning] {
        &self.planned.warnings
    }

    /// Whether this is the same plan, not merely an equal one.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.planned, &other.planned)
    }

    /// The core plan record, for crates of this workspace.
    #[doc(hidden)]
    pub fn planned(&self) -> &Planned {
        &self.planned
    }
}

/// The workbench and the default engine use the same frozen registry.
#[doc(hidden)]
pub fn registry() -> &'static Registry {
    shared_defaults()
}

fn shared_defaults() -> &'static Arc<Registry> {
    static REGISTRY: std::sync::OnceLock<Arc<Registry>> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| Arc::new(crate::strategy::defaults()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread};

    // Only the first occupied observation from each participating thread
    // counts. A timeout or spurious wake cannot stand in for a second caller.
    thread_local! {
        pub(super) static ON_WAIT: std::cell::Cell<Option<mpsc::Sender<()>>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn queued_cancel_then_owner_unwind_releases_only_the_surviving_plan() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // A watchdog for broken synchronization, never a latency assertion.
        let watchdog = Duration::from_secs(30);
        let doc = Document::new(
            crate::Part::from_step(include_bytes!(
                "../../../cam/fixtures/step-units/cube-mm.step"
            ))
            .unwrap(),
            serde_json::from_value(serde_json::json!({
                "machine":"pm728vt","material":"aluminum","workholding":"none",
                "setups":[{"id":"top","work_offset":"G54",
                    "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
                    "origin":{"custom":[0.,0.,0.]}}],
                "operations":[{"id":"40000000-0000-4000-8000-000000000001","setup":"top",
                    "kind":"facing","enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
            }))
            .unwrap(),
        );
        let engine = Engine::new(EngineOptions::default());
        let (entered, active) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        let proceed = Mutex::new(proceed);
        let mut owner = PlanControl::default();
        owner.progress = Some(Arc::new(move |_| {
            entered.send(()).unwrap();
            proceed.lock().unwrap().recv_timeout(watchdog).unwrap();
            panic!("owner stopped");
        }));
        let callback = Arc::downgrade(owner.progress.as_ref().unwrap());
        let mut obsolete = PlanControl::default();
        obsolete.progress = Some(Arc::new(|_| panic!("canceled caller started")));
        let cancel = obsolete.cancel.clone();
        let mut survivor = PlanControl::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let progress = calls.clone();
        survivor.progress = Some(Arc::new(move |_| {
            progress.fetch_add(1, Ordering::Relaxed);
        }));
        let (signal, queued) = mpsc::channel();
        let (sent, received) = mpsc::channel();
        let plan = thread::scope(|scope| {
            let (shared, input) = (&engine, &doc);
            let running = scope.spawn(move || shared.plan(input, &owner));
            active.recv_timeout(watchdog).unwrap();
            let wait = |control: &PlanControl| {
                ON_WAIT.set(Some(signal.clone()));
                shared.plan(input, control)
            };
            let stale = scope.spawn(move || {
                sent.send(matches!(wait(&obsolete), Err(Error::Canceled)))
                    .unwrap()
            });
            let live = scope.spawn(move || wait(&survivor));
            queued.recv_timeout(watchdog).unwrap();
            queued.recv_timeout(watchdog).unwrap();
            cancel.cancel();
            let stopped = received.recv_timeout(watchdog);
            release.send(()).unwrap();
            assert!(stopped.expect("canceled caller needed owner to release"));
            stale.join().unwrap();
            let panic = running.join().err().expect("owner callback did not unwind");
            assert_eq!(panic.downcast_ref::<&str>(), Some(&"owner stopped"));
            live.join().unwrap().unwrap()
        });
        assert!(callback.upgrade().is_none());
        assert!(calls.load(Ordering::Relaxed) > 0);
        let fresh = Engine::new(EngineOptions::default())
            .plan(&doc, &PlanControl::default())
            .unwrap();
        assert!(!plan.toolpaths("top").is_empty());
        assert_eq!(plan.toolpaths("top"), fresh.toolpaths("top"));
    }

    #[test]
    fn queued_cancel_returns_while_owner_and_next_request_are_live() {
        let engine = Engine::new(EngineOptions::default());
        let slot = &engine.planner;
        let cancel = CancellationToken::default();
        let (ready, started) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        thread::scope(|scope| {
            let owner = slot.acquire(|| false).unwrap();
            let original = std::ptr::from_ref(owner.planner.as_deref().unwrap());
            let obsolete = scope.spawn(|| {
                let once = std::sync::Once::new();
                let result = slot.acquire(|| {
                    let stopped = cancel.is_cancelled();
                    once.call_once(|| ready.send(()).unwrap());
                    stopped
                });
                done.send(matches!(result, Err(Error::Canceled))).unwrap();
            });
            let next = scope.spawn(|| {
                let once = std::sync::Once::new();
                slot.acquire(|| {
                    once.call_once(|| ready.send(()).unwrap());
                    false
                })
                .unwrap()
            });
            started.recv_timeout(Duration::from_secs(30)).unwrap();
            started.recv_timeout(Duration::from_secs(30)).unwrap();
            // Both have observed an occupied slot. Neither a new plan
            // nor a release notification is needed to cancel a waiter.
            cancel.cancel();
            let result = finished.recv_timeout(Duration::from_secs(30));
            drop(owner);
            obsolete.join().unwrap();
            let lease = next.join().unwrap();
            assert!(result.expect("queued cancellation blocked until release"));
            assert_eq!(
                original,
                std::ptr::from_ref(lease.planner.as_deref().unwrap())
            );
        });
        assert!(slot.acquire(|| false).is_ok());
    }
}
