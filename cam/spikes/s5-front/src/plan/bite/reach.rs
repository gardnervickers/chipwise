//! Removal-free travel from the cursor to an earlier swept floor station.

use crate::{
    clearance::ClearedColumns,
    eval::{SectionTravelStock, TravelDomain, posted_block_seconds, posted_rapid_seconds},
    section::{MoveKind, PathPoint},
};

use super::{
    LINK_MARGIN,
    bite_api::{BiteReach, ReachKind, SweptStart},
    link::choice,
    motion::{at, lifted_path},
};

const MAX_REACH_TRIALS: usize = 64;

pub(super) struct ReachedStart {
    pub(super) start: SweptStart,
    pub(super) reach: BiteReach,
}

pub(super) fn rank(
    mut starts: Vec<SweptStart>,
    cursor: PathPoint,
    depth: f64,
    radius: f64,
    stock: &ClearedColumns,
    section: &SectionTravelStock,
    domain: &TravelDomain,
) -> (Vec<ReachedStart>, bool) {
    let target = |start: &SweptStart| at(start.position_mm, depth, MoveKind::Link);
    let lower_bound = |start: &SweptStart| posted_rapid_seconds(cursor, target(start));
    let by_geometry = |a: &SweptStart, b: &SweptStart| {
        a.position_mm[0]
            .total_cmp(&b.position_mm[0])
            .then_with(|| a.position_mm[1].total_cmp(&b.position_mm[1]))
            .then_with(|| a.heading[0].total_cmp(&b.heading[0]))
            .then_with(|| a.heading[1].total_cmp(&b.heading[1]))
            .then(a.source_vertex.cmp(&b.source_vertex))
    };
    starts.sort_by(|a, b| {
        lower_bound(a)
            .total_cmp(&lower_bound(b))
            .then_with(|| by_geometry(a, b))
    });
    starts.dedup_by(|a, b| a.position_mm == b.position_mm && a.heading == b.heading);
    let truncated = starts.len() > MAX_REACH_TRIALS;
    let mut reached = Vec::new();
    for start in starts.into_iter().take(MAX_REACH_TRIALS) {
        let to = target(&start);
        let reach = if same_position(cursor, to) {
            // A committed cursor already at the station has no arrival motion.
            Some(BiteReach {
                kind: ReachKind::Standing,
                seconds: 0.0,
                path: Vec::new(),
            })
        } else {
            choice::choose_stay_down(choice::Request {
                from: cursor,
                to,
                depth,
                radius,
                stock,
                section,
                domain,
            })
            .map(|route| BiteReach {
                kind: match route.kind {
                    choice::Kind::DirectFed => ReachKind::DirectFed,
                    _ => ReachKind::StayDown,
                },
                seconds: route.seconds,
                path: route.points,
            })
            .or_else(|| {
                (cursor.z_chart_depth > depth || domain.legal(cursor.xy(), cursor.xy()))
                    .then(|| full_lift(cursor, to, stock))
                    .flatten()
            })
        };
        if let Some(reach) = reach {
            reached.push(ReachedStart { start, reach });
        }
    }
    reached.sort_by(|a, b| {
        (a.reach.kind == ReachKind::Lift)
            .cmp(&(b.reach.kind == ReachKind::Lift))
            .then_with(|| a.reach.seconds.total_cmp(&b.reach.seconds))
            .then_with(|| by_geometry(&a.start, &b.start))
    });
    (reached, truncated)
}

fn full_lift(from: PathPoint, to: PathPoint, stock: &ClearedColumns) -> Option<BiteReach> {
    let blank_top = stock.model.blank_max[2];
    for pose in [from, to] {
        if pose.z_chart_depth < blank_top + LINK_MARGIN
            && !stock.clear_posted_axial(pose.xy(), pose.z_chart_depth)
        {
            return None;
        }
    }
    let height = (blank_top + LINK_MARGIN).max(from.z_chart_depth);
    let mut previous = from;
    let path: Vec<_> = lifted_path(from, to, stock, height, [to.xy()])
        .into_iter()
        .filter(|&p| {
            let keep = !same_position(previous, p);
            previous = p;
            keep
        })
        .collect();
    for (a, b) in std::iter::once(from)
        .chain(path.iter().copied())
        .zip(path.iter().copied())
    {
        let low = a.z_chart_depth.min(b.z_chart_depth);
        if matches!(b.kind, MoveKind::Rapid | MoveKind::Retract)
            && low < blank_top + LINK_MARGIN
            && !stock.clear_link(a.xy(), b.xy(), low)
        {
            return None;
        }
    }
    let seconds = std::iter::once(from)
        .chain(path.iter().copied())
        .zip(path.iter().copied())
        .map(|(a, b)| posted_block_seconds(a, b, stock.model))
        .sum();
    Some(BiteReach {
        kind: ReachKind::Lift,
        seconds,
        path,
    })
}

pub(super) fn reverse(cursor: PathPoint, reach: &BiteReach, stock: &ClearedColumns) -> BiteReach {
    let mut path = Vec::with_capacity(reach.path.len());
    let mut seconds = 0.0;
    for (i, next) in reach.path.iter().enumerate().rev() {
        let mut to = i.checked_sub(1).map_or(cursor, |j| reach.path[j]);
        // Both rapid and fed segments stay at their certified heights when
        // reversed. Retraction is a rapid class in the timing model.
        to.kind = if matches!(next.kind, MoveKind::Rapid | MoveKind::Retract) {
            MoveKind::Rapid
        } else {
            MoveKind::Link
        };
        seconds += posted_block_seconds(*next, to, stock.model);
        path.push(to);
    }
    BiteReach {
        kind: reach.kind,
        seconds,
        path,
    }
}

pub(super) fn same_position(a: PathPoint, b: PathPoint) -> bool {
    a.xy() == b.xy() && a.z_chart_depth == b.z_chart_depth
}
