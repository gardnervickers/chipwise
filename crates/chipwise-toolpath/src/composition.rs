//! Compose linked parts before the host starts and validates an operation.
use crate::{Clearance, MachineEvent, MoveTag, Pose, RepositionReason, Span, Toolpath};

/// Where the second path's spans and pass IDs sit in a joined path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shift {
    /// Added to each span index of the second path.
    pub spans: usize,
    /// Added to each pass ID of the second path.
    pub passes: u32,
    /// The index of the reposition between the paths, if one was needed.
    pub connector: Option<usize>,
}

impl Shift {
    /// The joined index of the second path's span `index`, which a
    /// diagnostic may name past the path's own spans.
    pub fn span(&self, index: usize) -> Result<usize, JoinError> {
        index.checked_add(self.spans).ok_or(JoinError::Spans)
    }

    /// The joined ID of the second path's pass `id`, which a diagnostic may
    /// name though no move is tagged with it.
    pub fn pass(&self, id: u32) -> Result<u32, JoinError> {
        id.checked_add(self.passes).ok_or(JoinError::PassIds)
    }
}

/// Why two paths cannot be joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    /// The paths belong to different operations.
    Operation,
    /// The paths use different tools.
    Tool,
    /// The second path's pass IDs do not fit after the first's.
    PassIds,
    /// A span index of the second path does not fit after the first's.
    Spans,
    /// The requested transition cannot connect the two poses.
    Transition,
    /// A part sets the spindle, coolant or tool itself, or the parts would
    /// start the spindle differently.
    ProcessState,
}

/// One toolpath that runs `first`, then `then`, both drafts of one
/// operation and tool. Pass IDs of `then` move past every ID `first` uses,
/// in its moves or in `first_passes`, the IDs its diagnostics name; its span
/// indices move by [`Shift::spans`]. Tolerance use merges stage by stage.
///
/// A draft carries no spindle, coolant or tool change: the joined operation
/// is started once when it is finished, so a part that sets any of them is
/// refused.
///
/// The caller supplies a reposition policy when the end poses differ.
/// Return `None` if the linker already owns that transition. The host
/// must validate continuity under the operation's limits after all edits,
/// and lowering must clear any new reposition against the live setup.
pub fn join_drafts(
    mut first: Toolpath,
    mut then: Toolpath,
    first_passes: impl IntoIterator<Item = u32>,
    connect: impl FnOnce(Pose, Pose) -> Result<Option<(Clearance, RepositionReason)>, JoinError>,
) -> Result<(Toolpath, Shift), JoinError> {
    if first.op != then.op {
        return Err(JoinError::Operation);
    }
    if first.tool != then.tool {
        return Err(JoinError::Tool);
    }
    if first.spans.iter().chain(&then.spans).any(sets_process) {
        return Err(JoinError::ProcessState);
    }
    let mut used = first_passes.into_iter().max();
    for_each_tag(&mut first.spans, |tag| used = used.max(tag.pass));
    let passes = match used {
        Some(id) => id.checked_add(1).ok_or(JoinError::PassIds)?,
        None => 0,
    };
    let mut overflow = false;
    for_each_tag(&mut then.spans, |tag| {
        if let Some(id) = &mut tag.pass {
            match id.checked_add(passes) {
                Some(shifted) => *id = shifted,
                None => overflow = true,
            }
        }
    });
    if overflow {
        return Err(JoinError::PassIds);
    }
    let connector = match (first.end_pose(), then.start_pose()) {
        (Some(from), Some(to)) if from != to => connect(from, to)?.map(|(via, reason)| {
            first.spans.push(Span::Reposition {
                from,
                to,
                via,
                reason,
            });
            first.spans.len() - 1
        }),
        _ => None,
    };
    let shift = Shift {
        spans: first.spans.len(),
        passes,
        connector,
    };
    first.spans.append(&mut then.spans);
    first.tolerance.merge(&then.tolerance);
    Ok((first, shift))
}

/// Whether a span is an event that only a finished operation may carry.
fn sets_process(span: &Span) -> bool {
    matches!(
        span,
        Span::Event(
            MachineEvent::Spindle { .. }
                | MachineEvent::SpindleStop
                | MachineEvent::Coolant(_)
                | MachineEvent::ToolChange { .. }
        )
    )
}

/// Visit the tags of every move, sample and spline in span order.
pub fn for_each_tag(spans: &mut [Span], mut visit: impl FnMut(&mut MoveTag)) {
    for span in spans {
        match span {
            Span::ConstantAxis { moves, .. } => moves.iter_mut().for_each(|m| visit(&mut m.tag)),
            Span::Spline { tag, .. } => visit(tag),
            Span::Simultaneous { samples, .. } => {
                samples.iter_mut().for_each(|sample| visit(&mut sample.tag))
            }
            Span::Cycle { .. } | Span::Reposition { .. } | Span::Event(_) => {}
        }
    }
}
