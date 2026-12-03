//! Protect same-family paths before and after replay chart quantization.

use std::cell::{Cell, RefCell};

use crate::{
    eval::Frame,
    section::{Level, Point},
};

use super::super::{
    Planner,
    geometry::{CutChords, distance},
};
use super::chart::Chart;

thread_local! {
    static CROSSING_FRAME: Cell<Option<(Chart, Frame)>> = const { Cell::new(None) };
    static WORLD_SECTION: RefCell<Option<(Level, Chart)>> = const { RefCell::new(None) };
}

pub(super) fn with_frame<T>(
    level: &Level,
    chart: Chart,
    plan: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let frame = Frame::new(level, &level.before_path)?;
    let saved = CROSSING_FRAME.replace(Some((chart, frame)));
    let world = WORLD_SECTION.replace(Some((level.clone(), chart)));
    let result = plan();
    WORLD_SECTION.replace(world);
    CROSSING_FRAME.set(saved);
    result
}

pub(super) fn in_world<T>(check: impl FnOnce(&Level, Chart) -> T) -> Option<T> {
    WORLD_SECTION.with_borrow(|frame| frame.as_ref().map(|(level, chart)| check(level, *chart)))
}

pub(super) fn crosses_prior(planner: &Planner<'_>, prior: &CutChords, chord: &[Point]) -> bool {
    let [a, b] = [chord[0], chord[1]];
    prior.crosses(a, b, planner.step)
        || CROSSING_FRAME.get().is_some_and(|(chart, frame)| {
            // Nearly coincident chords can cross after the independent
            // replay quantizes them. Check them in its actual chart.
            let project = |p| frame.local(chart.world(p));
            let [u, v] = [a, b].map(project);
            prior
                .near(b, distance(a, b) + planner.material.pitch, planner.step)
                .any(|edge| {
                    let [s, t] = edge.map(project);
                    crate::eval::cut_chords_cross(u, v, s, t)
                })
        })
}
