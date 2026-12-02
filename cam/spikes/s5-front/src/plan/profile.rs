use std::{cell::Cell, time::Instant};

use serde::Serialize;

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Fields,
    Tracing,
    EngagementControl,
    Checks,
    Links,
}

#[derive(Default)]
pub(super) struct Profile {
    times: [Cell<f64>; 5],
    children: Cell<f64>,
}

#[derive(Serialize)]
pub(super) struct StageMs {
    fields: f64,
    tracing: f64,
    engagement_control: f64,
    checks: f64,
    links: f64,
}

impl Profile {
    pub(super) fn measure(&self, stage: Stage) -> Timer<'_> {
        Timer {
            profile: self,
            stage,
            started: Instant::now(),
            children: self.children.replace(0.0),
        }
    }

    pub(super) fn report(&self) -> StageMs {
        let [fields, tracing, engagement_control, checks, links] =
            std::array::from_fn(|i| self.times[i].get());
        StageMs {
            fields,
            tracing,
            engagement_control,
            checks,
            links,
        }
    }
}

pub(super) struct Timer<'a> {
    profile: &'a Profile,
    stage: Stage,
    started: Instant,
    children: f64,
}

impl Drop for Timer<'_> {
    fn drop(&mut self) {
        let elapsed = self.started.elapsed().as_secs_f64() * 1_000.0;
        let children = self.profile.children.replace(self.children + elapsed);
        let slot = &self.profile.times[self.stage as usize];
        slot.set(slot.get() + elapsed - children);
    }
}
