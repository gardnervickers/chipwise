use std::{cell::Cell, time::Instant};

use serde::Serialize;

use crate::section::Point;

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Fields,
    FieldSolve,
    Tracing,
    EngagementControl,
    Checks,
    EngagementReplay,
    Links,
    Entries,
    Order,
}

#[derive(Default)]
pub(super) struct Profile {
    times: [Cell<f64>; 9],
    children: Cell<f64>,
    pub(super) link_nodes: Cell<usize>,
    work: [Cell<usize>; 14],
    ordering: Cell<OrderTotals>,
    pub(super) last_guard: Cell<Option<GuardCheck>>,
}

#[derive(Clone, Copy)]
pub(super) enum Work {
    DistanceUpdates,
    ContourTraces,
    CandidateTrials,
    ChordChecks,
    ClearChords,
    EngagementSamples,
    DirectLinks,
    RetracedLinks,
    LatticeLinks,
    BlockedLinkEndpoints,
    SlowerLinks,
    OrderEdges,
    SourceEntryGroups,
    SourceEntryChords,
}

#[derive(Default, Serialize)]
pub(super) struct Counters {
    distance_updates: usize,
    contour_traces: usize,
    candidate_trials: usize,
    chord_checks: usize,
    clear_chords: usize,
    engagement_samples: usize,
    direct_links: usize,
    retraced_links: usize,
    lattice_links: usize,
    blocked_link_endpoints: usize,
    slower_links: usize,
    link_nodes: usize,
    order_edges: usize,
    source_entry_groups: usize,
    source_entry_chords: usize,
    ordering: OrderTotals,
}

/// Aggregate the order estimates over every candidate group considered on a
/// level, including groups in front trials that were later discarded.
#[derive(Clone, Copy, Default, Serialize)]
struct OrderTotals {
    exact_groups: usize,
    heuristic_groups: usize,
    reordered_groups: usize,
    input_order_s: f64,
    selected_order_s: f64,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct GuardCheck {
    pub check: &'static str,
    pub at: Point,
    pub measured: f64,
    pub limit: f64,
}

#[derive(Default, Serialize)]
pub(super) struct StageMs {
    fields: f64,
    field_solve: f64,
    tracing: f64,
    engagement_control: f64,
    checks: f64,
    engagement_replay: f64,
    links: f64,
    entries: f64,
    order: f64,
}

impl Profile {
    pub(super) fn record_order(&self, exact: bool, reordered: bool, before: f64, after: f64) {
        let mut totals = self.ordering.get();
        totals.exact_groups += usize::from(exact);
        totals.heuristic_groups += usize::from(!exact);
        totals.reordered_groups += usize::from(reordered);
        totals.input_order_s += before;
        totals.selected_order_s += after;
        self.ordering.set(totals);
    }

    pub(super) fn count(&self, work: Work) {
        self.add(work, 1);
    }

    pub(super) fn add(&self, work: Work, n: usize) {
        let counter = &self.work[work as usize];
        counter.set(counter.get() + n);
    }

    pub(super) fn guard(&self, check: &'static str, at: Point, measured: f64, limit: f64) {
        self.last_guard.set(Some(GuardCheck {
            check,
            at,
            measured,
            limit,
        }));
    }

    pub(super) fn counters(&self) -> Counters {
        let [
            distance_updates,
            contour_traces,
            candidate_trials,
            chord_checks,
            clear_chords,
            engagement_samples,
            direct_links,
            retraced_links,
            lattice_links,
            blocked_link_endpoints,
            slower_links,
            order_edges,
            source_entry_groups,
            source_entry_chords,
        ] = std::array::from_fn(|i| self.work[i].get());
        Counters {
            distance_updates,
            contour_traces,
            candidate_trials,
            chord_checks,
            clear_chords,
            engagement_samples,
            direct_links,
            retraced_links,
            lattice_links,
            blocked_link_endpoints,
            slower_links,
            order_edges,
            source_entry_groups,
            source_entry_chords,
            ordering: self.ordering.get(),
            link_nodes: self.link_nodes.get(),
        }
    }

    #[track_caller]
    pub(super) fn measure(&self, stage: Stage) -> Timer<'_> {
        // Front construction already wraps its solves in Fields spans.
        // Attribute those spans without adding timers to the front files.
        let caller = std::panic::Location::caller().file();
        let stage = if matches!(stage, Stage::Fields)
            && ["/solved_front.rs", "/fronts_pde.rs"]
                .iter()
                .any(|suffix| caller.ends_with(suffix))
        {
            Stage::FieldSolve
        } else {
            stage
        };
        Timer {
            profile: self,
            stage,
            started: Instant::now(),
            children: self.children.replace(0.0),
        }
    }

    pub(super) fn report(&self) -> StageMs {
        let [
            fields,
            field_solve,
            tracing,
            engagement_control,
            checks,
            engagement_replay,
            links,
            entries,
            order,
        ] = std::array::from_fn(|i| self.times[i].get());
        StageMs {
            fields: fields + field_solve,
            field_solve,
            tracing,
            engagement_control,
            checks,
            engagement_replay,
            links,
            entries,
            order,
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
