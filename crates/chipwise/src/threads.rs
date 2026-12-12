//! The holes the part means to be threaded whose thread the job did not
//! cut.
//!
//! The judgement is [chipwise_verify::threads_not_cut], on the stock the
//! job's last program leaves. The holes meant to be threaded are those the
//! part asks for ([chipwise_cam::verification::threaded_holes]), and those
//! a thread or tap toolpath was picked to thread, at the size the plan
//! resolved ([chipwise_cam::verification::picked_threaded_holes]). A hole
//! that only has a tap drill's diameter, or only a suggested toolpath, is
//! not one: it may as well be plain.

use chipwise_cam::{
    Part, Planned,
    verification::{picked_threaded_holes, threaded_holes},
};
use chipwise_finding::Finding;
use chipwise_sim::verdict::Simulation;
use chipwise_verify::{Context, ThreadedHole, threads_not_cut};

use crate::frame::setup_frame;

/// One note for each threaded hole of the part still unthreaded when
/// `setup`, the job's last, has run. `stock` is that setup's replayed
/// stock, carried through every setup before it, and `context` the
/// replay's.
pub(crate) fn findings(
    part: &Part,
    planned: &Planned,
    setup: &str,
    stock: &Simulation,
    context: &Context<'_>,
) -> Result<Vec<Finding>, String> {
    let into = setup_frame(planned, Some(setup))?;
    let mut meant = threaded_holes(part);
    for hole in picked_threaded_holes(part, &planned.job, &planned.plan) {
        if !meant.iter().any(|known| known.feature == hole.feature) {
            meant.push(hole);
        }
    }
    let holes: Vec<_> = meant
        .into_iter()
        .filter_map(|hole| {
            Some(ThreadedHole {
                face: *hole.faces.first()?,
                designation: hole.designation,
                mouth: into.work(hole.mouth),
                axis: into.direction(hole.axis),
                radius: hole.diameter / 2.0,
                major_radius: hole.major / 2.0,
                depth: hole.depth,
            })
        })
        .collect();
    Ok(threads_not_cut(stock, context, &holes))
}
