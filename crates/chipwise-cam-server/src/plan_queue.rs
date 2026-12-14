//! Who plans next. Two plans run at a time, so one long plan never holds
//! every other job behind it, and at most one of them is a background
//! plan. A job someone is working in
//! (an import, a reopen, an edit) goes before a saved job resumed in the
//! background, such as one a stale tab asked for after a restart. It also
//! takes the planner from a background plan that is running: that plan is
//! cancelled and runs again once no foreground plan is waiting.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use chipwise_cam::CancellationToken;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

/// Plans that may run at once, across all jobs.
const PLANNERS: usize = 2;

pub(crate) struct PlanQueue {
    planners: Arc<Semaphore>,
    /// Foreground plans waiting or running.
    foreground: watch::Sender<usize>,
    /// The background plan running now, to stop when a foreground one comes.
    running: Mutex<Option<Running>>,
}

struct Running {
    token: CancellationToken,
    preempted: Arc<AtomicBool>,
}

impl Default for PlanQueue {
    fn default() -> Self {
        Self {
            // Two plans run at once, so one long plan never holds every
            // other job's plan behind it.
            planners: Arc::new(Semaphore::new(PLANNERS)),
            foreground: watch::Sender::new(0),
            running: Mutex::default(),
        }
    }
}

/// Held while a foreground plan waits or runs.
pub(crate) struct Foreground(Arc<PlanQueue>);

impl Drop for Foreground {
    fn drop(&mut self) {
        self.0.foreground.send_modify(|count| *count -= 1);
    }
}

/// A background plan's turn: its permit, and whether a foreground plan
/// stopped it.
pub(crate) struct Turn {
    _permit: OwnedSemaphorePermit,
    queue: Arc<PlanQueue>,
    preempted: Arc<AtomicBool>,
}

impl Turn {
    pub(crate) fn preempted(&self) -> bool {
        self.preempted.load(Ordering::SeqCst)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Ok(mut running) = self.queue.running.lock()
            && running
                .as_ref()
                .is_some_and(|run| Arc::ptr_eq(&run.preempted, &self.preempted))
        {
            *running = None;
        }
    }
}

impl PlanQueue {
    /// A foreground plan is on its way: background plans wait, and a running
    /// one stops.
    pub(crate) fn foreground(self: &Arc<Self>) -> Foreground {
        let running = self.running.lock().expect("plan queue");
        self.foreground.send_modify(|count| *count += 1);
        if let Some(run) = running.as_ref() {
            run.preempted.store(true, Ordering::SeqCst);
            run.token.cancel();
        }
        Foreground(self.clone())
    }

    /// Once no foreground plan is waiting or running.
    pub(crate) async fn idle(&self) {
        let mut idle = self.foreground.subscribe();
        let _ = idle.wait_for(|count| *count == 0).await;
    }

    /// Keep a submitted job queued until the test releases the whole pool.
    #[cfg(test)]
    pub(crate) async fn hold_all(&self) -> OwnedSemaphorePermit {
        self.planners
            .clone()
            .acquire_many_owned(PLANNERS as u32)
            .await
            .expect("planner queue")
    }

    pub(crate) async fn permit(&self) -> OwnedSemaphorePermit {
        self.planners
            .clone()
            .acquire_owned()
            .await
            .expect("planner open")
    }

    /// The planner for a background plan, once no foreground plan waits.
    /// `token` cancels the plan if a foreground plan arrives while it runs.
    pub(crate) async fn background(self: &Arc<Self>, token: CancellationToken) -> Turn {
        loop {
            self.idle().await;
            let permit = self.permit().await;
            let preempted = {
                let mut running = self.running.lock().expect("plan queue");
                if *self.foreground.borrow() > 0 {
                    continue;
                }
                // Another background plan holds the other planner.
                if running.is_some() {
                    None
                } else {
                    let preempted = Arc::new(AtomicBool::new(false));
                    *running = Some(Running {
                        token: token.clone(),
                        preempted: preempted.clone(),
                    });
                    Some(preempted)
                }
            };
            let Some(preempted) = preempted else {
                drop(permit);
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                continue;
            };
            return Turn {
                _permit: permit,
                queue: self.clone(),
                preempted,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A long plan holds one planner; another job's plan gets the other.
    #[tokio::test]
    async fn two_plans_run_at_once() {
        let queue = Arc::new(PlanQueue::default());
        let _long = queue.permit().await;
        let _second = tokio::time::timeout(Duration::from_secs(1), queue.permit())
            .await
            .expect("a second plan runs beside a long one");
    }

    #[tokio::test]
    async fn a_foreground_plan_stops_a_background_one_and_goes_first() {
        let queue = Arc::new(PlanQueue::default());
        let token = CancellationToken::default();
        let turn = queue.background(token.clone()).await;
        assert!(!turn.preempted());

        let foreground = queue.foreground();
        assert!(token.is_cancelled() && turn.preempted());
        drop(turn);
        let permit = tokio::time::timeout(Duration::from_secs(1), queue.permit())
            .await
            .expect("the foreground plan gets the planner");

        // The background plan waits while the foreground one runs.
        let waiting = tokio::spawn({
            let queue = queue.clone();
            async move {
                queue
                    .background(CancellationToken::default())
                    .await
                    .preempted()
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());
        drop(permit);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !waiting.is_finished(),
            "still waiting for the foreground plan to end"
        );
        drop(foreground);
        let preempted = tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .expect("the background plan runs once the foreground is done")
            .unwrap();
        assert!(!preempted);
    }
}
