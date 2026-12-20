//! Publication for chronological motion stored in the caller's path buffer.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// The end and material state of one exact prefix. Indices address the
/// caller's actual motion, which must remain unchanged before that end.
pub(crate) struct MotionHead<S> {
    sequence: Arc<AtomicU64>,
    prefix: u64,
    end: usize,
    state: S,
}

pub(crate) struct MotionTrial<S> {
    base: u64,
    head: MotionHead<S>,
}

impl<S> MotionHead<S> {
    pub(crate) fn new(state: S) -> Self {
        Self {
            sequence: Arc::new(AtomicU64::new(0)),
            prefix: 0,
            end: 0,
            state,
        }
    }

    pub(crate) fn end(&self) -> usize {
        self.end
    }

    pub(crate) fn state(&self) -> &S {
        &self.state
    }

    /// Try another suffix on the exact accepted prefix. Clone only the
    /// caller's checkpoint state, never the motion already accepted.
    pub(crate) fn fork(&self) -> MotionTrial<S>
    where
        S: Clone,
    {
        MotionTrial {
            base: self.prefix,
            head: Self {
                sequence: self.sequence.clone(),
                prefix: self.prefix,
                end: self.end,
                state: self.state.clone(),
            },
        }
    }

    /// Cancelled and superseded trials leave the prefix and stock intact.
    /// Return the replaced or rejected checkpoint for retirement.
    pub(crate) fn publish<E>(
        &mut self,
        trial: MotionTrial<S>,
        check: impl FnOnce() -> Result<(), E>,
        stale: impl FnOnce() -> E,
    ) -> Result<Option<S>, (E, S)> {
        if !Arc::ptr_eq(&self.sequence, &trial.head.sequence) || self.prefix != trial.base {
            return Err((stale(), trial.into_state()));
        }
        if trial.head.prefix == trial.base {
            return Ok(None);
        }
        if let Err(error) = check() {
            return Err((error, trial.into_state()));
        }
        Ok(Some(std::mem::replace(self, trial.head).state))
    }
}

impl<S> MotionTrial<S> {
    pub(crate) fn end(&self) -> usize {
        self.head.end
    }

    /// Stage the actual suffix once all of its required checks succeed.
    /// Travel and air cuts advance the same clock as material removal.
    pub(crate) fn record(&mut self, end: usize) {
        assert!(end > self.head.end, "motion must advance the prefix");
        let previous = self
            .head
            .sequence
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("trial sequence exhausted");
        self.head.prefix = previous + 1;
        self.head.end = end;
    }

    pub(crate) fn state(&self) -> &S {
        &self.head.state
    }

    pub(crate) fn state_mut(&mut self) -> &mut S {
        &mut self.head.state
    }

    pub(crate) fn into_state(self) -> S {
        self.head.state
    }

    /// Give a nested group its own view of the evolving head.
    pub(crate) fn head_mut(&mut self) -> &mut MotionHead<S> {
        &mut self.head
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_uses_exact_prefix_even_when_motion_preserves_stock() {
        let mut head = MotionHead::new(10);
        let mut empty = head.fork();
        *empty.state_mut() = 1;
        assert_eq!(
            head.publish(empty, || panic!("no motion"), || "stale"),
            Ok(None)
        );
        assert_eq!((head.end(), *head.state()), (0, 10));
        let mut air = head.fork();
        let mut sibling = head.fork();
        air.record(2);
        sibling.record(2);
        *sibling.state_mut() = 9;
        let mut cancelled = head.fork();
        cancelled.record(1);
        *cancelled.state_mut() = 8;
        assert_eq!(
            head.publish(cancelled, || Err("stop"), || "stale"),
            Err(("stop", 8))
        );
        assert_eq!((head.end(), *head.state()), (0, 10));
        assert_eq!(head.publish(air, || Ok(()), || "stale"), Ok(Some(10)));
        assert_eq!((head.end(), *head.state()), (2, 10));
        assert_eq!(
            head.publish(sibling, || Ok(()), || "stale"),
            Err(("stale", 9))
        );
        let mut other = MotionHead::new(10).fork();
        other.record(2);
        assert_eq!(
            head.publish(other, || Ok(()), || "stale"),
            Err(("stale", 10))
        );
        let mut dropped = head.fork();
        let mut inner = dropped.head.fork();
        inner.record(4);
        *inner.state_mut() = 7;
        assert_eq!(
            dropped.head.publish(inner, || Ok(()), || "stale"),
            Ok(Some(10))
        );
        drop(dropped);
        assert_eq!((head.end(), *head.state()), (2, 10));
    }
}
